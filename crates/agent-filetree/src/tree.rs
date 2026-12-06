//! The file tree model: lazily loaded folders, sorting, and the flattened visible rows.

mod fs;
mod scan;
mod sort;

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub use fs::{DirEntry, EntryKind, Fs, RealFs};
pub use scan::{
    CancelToken, SCAN_WORKERS, ScanDone, ScanJob, ScanLimits, ScanState, Scanner, Totals,
};
pub use sort::{GitStatus, SortOrder};

/// `expand_all` expands folders at row depths `0..=EXPAND_ALL_MAX_DEPTH`.
pub const EXPAND_ALL_MAX_DEPTH: usize = 2;
/// The most folders one `expand_all` call expands.
pub const EXPAND_ALL_MAX_FOLDERS: usize = 150;

const ROOT: NodeId = NodeId(0);

/// A node's handle within its [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

/// Where a symlink points, relative to the tree's root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymlinkTarget {
    InRoot,
    OutOfRoot,
    Broken,
}

/// What a node is. Symlinks are leaves, never expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink {
        link: PathBuf,
        target: SymlinkTarget,
    },
}

/// One visible line of the tree. Depth 0 is a child of the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub id: NodeId,
    pub depth: usize,
    pub dimmed: bool,
}

/// A file, folder or symlink in the tree.
#[derive(Debug, Clone)]
pub struct Node {
    parent: Option<NodeId>,
    name: OsString,
    kind: Kind,
    len: u64,
    modified: Option<SystemTime>,
    git_status: Option<GitStatus>,
    expanded: bool,
    /// `None` until the folder is first loaded.
    children: Option<Vec<NodeId>>,
    scan: ScanState,
}

impl Node {
    #[must_use]
    pub fn name(&self) -> &OsStr {
        &self.name
    }

    #[must_use]
    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    #[must_use]
    pub fn size(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    #[must_use]
    pub fn git_status(&self) -> Option<GitStatus> {
        self.git_status
    }

    #[must_use]
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// The folder's background scan state; files and symlinks stay `Unscanned`.
    #[must_use]
    pub fn scan(&self) -> &ScanState {
        &self.scan
    }

    fn is_dir(&self) -> bool {
        matches!(self.kind, Kind::Dir)
    }
}

/// A folder's tree, loaded one folder at a time as folders expand.
#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    canonical_root: PathBuf,
    sort: SortOrder,
    statuses: HashMap<PathBuf, GitStatus>,
    nodes: Vec<Node>,
}

impl Tree {
    /// Builds the tree of `root` and loads the root's children.
    ///
    /// # Errors
    ///
    /// Returns an error when `root` cannot be resolved or listed.
    pub fn new(root: &Path, sort: SortOrder, fs: &impl Fs) -> io::Result<Tree> {
        let mut tree = Tree {
            root: std::path::absolute(root)?,
            canonical_root: fs.canonicalize(root)?,
            sort,
            statuses: HashMap::new(),
            nodes: vec![Node {
                parent: None,
                name: OsString::new(),
                kind: Kind::Dir,
                len: 0,
                modified: None,
                git_status: None,
                expanded: true,
                children: None,
                scan: ScanState::Unscanned,
            }],
        };

        tree.load(ROOT, fs)?;

        Ok(tree)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    /// The node's absolute path: `root()` joined with its root-relative path.
    #[must_use]
    pub fn path(&self, id: NodeId) -> PathBuf {
        self.root.join(self.relative(id))
    }

    /// Finds a loaded node by its root-relative path, or an absolute path under the root.
    #[must_use]
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        self.relative_components(path)?
            .iter()
            .try_fold(ROOT, |dir, name| self.child(dir, name))
            .filter(|&id| id != ROOT)
    }

    /// Shows a folder's children, listing the folder on its first expand. Files and
    /// symlinks are left as they are.
    ///
    /// # Errors
    ///
    /// Returns the listing error; the folder then stays collapsed and unloaded.
    pub fn expand(&mut self, id: NodeId, fs: &impl Fs) -> io::Result<()> {
        if !self.node(id).is_dir() {
            return Ok(());
        }

        if self.node(id).children.is_none() {
            self.load(id, fs)?;
        }

        self.nodes[id.0].expanded = true;

        Ok(())
    }

    /// Hides a folder's children and keeps them loaded, cancelling their folders' scans.
    pub fn collapse(&mut self, id: NodeId) {
        self.nodes[id.0].expanded = false;

        let mut stack = self.children(id).to_vec();
        while let Some(child) = stack.pop() {
            self.cancel_scan(child);
            stack.extend_from_slice(self.children(child));
        }
    }

    /// Expands folders breadth-first down to [`EXPAND_ALL_MAX_DEPTH`], skipping `.git`,
    /// and stops after expanding [`EXPAND_ALL_MAX_FOLDERS`].
    ///
    /// # Errors
    ///
    /// Returns the first listing error.
    pub fn expand_all(&mut self, fs: &impl Fs) -> io::Result<()> {
        let mut queue: VecDeque<(NodeId, usize)> =
            self.children(ROOT).iter().map(|&id| (id, 0)).collect();
        let mut expanded = 0;

        while let Some((id, depth)) = queue.pop_front() {
            let node = self.node(id);
            if !node.is_dir() || node.name == ".git" {
                continue;
            }

            if !node.expanded {
                if expanded == EXPAND_ALL_MAX_FOLDERS {
                    break;
                }
                self.expand(id, fs)?;
                expanded += 1;
            }

            if depth < EXPAND_ALL_MAX_DEPTH {
                queue.extend(self.children(id).iter().map(|&child| (child, depth + 1)));
            }
        }

        Ok(())
    }

    /// Collapses every folder.
    pub fn collapse_all(&mut self) {
        for id in 1..self.nodes.len() {
            self.nodes[id].expanded = false;
            if self.nodes[id].parent != Some(ROOT) {
                self.cancel_scan(NodeId(id));
            }
        }
    }

    /// Marks visible, unscanned folders as scanning and returns their jobs. Heavy
    /// folders such as `.git` go `Blank` instead.
    pub fn take_scan_requests(&mut self) -> Vec<ScanJob> {
        let mut jobs = Vec::new();

        for row in self.visible_rows() {
            let node = self.node(row.id);
            if !node.is_dir() || !matches!(node.scan, ScanState::Unscanned) {
                continue;
            }

            if scan::HEAVY_DIRS.iter().any(|&heavy| node.name == heavy) {
                self.nodes[row.id.0].scan = ScanState::Blank;
                continue;
            }

            let cancel = CancelToken::new();
            self.nodes[row.id.0].scan = ScanState::Scanning(cancel.clone());
            jobs.push(ScanJob {
                path: self.path(row.id),
                cancel,
            });
        }

        jobs
    }

    /// Records a finished scan on its folder, unless that scan was cancelled.
    pub fn apply_scan(&mut self, done: ScanDone) {
        let ScanDone { path, totals } = done;
        let Some(id) = self.find(&path) else {
            return;
        };
        let node = &mut self.nodes[id.0];
        let ScanState::Scanning(cancel) = &node.scan else {
            return;
        };
        if cancel.is_cancelled() {
            return;
        }

        node.scan = totals.map_or(ScanState::Blank, ScanState::Done);
    }

    fn cancel_scan(&mut self, id: NodeId) {
        let node = &mut self.nodes[id.0];
        if let ScanState::Scanning(cancel) = &node.scan {
            cancel.cancel();
            node.scan = ScanState::Unscanned;
        }
    }

    /// Expands each ancestor of `path` and returns its index in [`Tree::visible_rows`].
    /// `path` is root-relative, or absolute under the root or the canonical root.
    ///
    /// Returns `Ok(None)` when the path is outside the root, a component is missing, or
    /// a component before the last is a file or symlink.
    ///
    /// # Errors
    ///
    /// Returns the error from listing an ancestor folder.
    pub fn reveal(&mut self, path: &Path, fs: &impl Fs) -> io::Result<Option<usize>> {
        let Some(names) = self.relative_components(path) else {
            return Ok(None);
        };

        let mut id = ROOT;
        for name in &names {
            if !self.node(id).is_dir() {
                return Ok(None);
            }
            self.expand(id, fs)?;
            let Some(child) = self.child(id, name) else {
                return Ok(None);
            };
            id = child;
        }

        if id == ROOT {
            return Ok(None);
        }

        Ok(self.visible_rows().iter().position(|row| row.id == id))
    }

    /// The rows a renderer shows, in order: a pre-order walk of the expanded folders.
    #[must_use]
    pub fn visible_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut stack: Vec<(NodeId, usize, bool)> = self
            .children(ROOT)
            .iter()
            .rev()
            .map(|&id| (id, 0, false))
            .collect();

        while let Some((id, depth, parent_dimmed)) = stack.pop() {
            let node = self.node(id);
            let dimmed = parent_dimmed || node.git_status == Some(GitStatus::Ignored);
            rows.push(Row { id, depth, dimmed });

            if node.expanded {
                stack.extend(
                    self.children(id)
                        .iter()
                        .rev()
                        .map(|&child| (child, depth + 1, dimmed)),
                );
            }
        }

        rows
    }

    /// Re-sorts every loaded folder.
    pub fn set_sort(&mut self, order: SortOrder) {
        self.sort = order;
        for id in 0..self.nodes.len() {
            self.sort_children(NodeId(id));
        }
    }

    /// Replaces the git status snapshot, keyed by root-relative path.
    pub fn set_git_statuses(&mut self, statuses: HashMap<PathBuf, GitStatus>) {
        self.statuses = statuses;
        for id in 1..self.nodes.len() {
            let status = self.statuses.get(&self.relative(NodeId(id))).copied();
            self.nodes[id].git_status = status;
        }

        if self.sort == SortOrder::GitStatus {
            self.set_sort(SortOrder::GitStatus);
        }
    }

    fn load(&mut self, dir: NodeId, fs: &impl Fs) -> io::Result<()> {
        let dir_path = self.path(dir);
        let entries = fs.read_dir(&dir_path)?;

        let mut children = Vec::with_capacity(entries.len());
        for entry in entries {
            let kind = match entry.kind {
                EntryKind::File => Kind::File,
                EntryKind::Dir => Kind::Dir,
                EntryKind::Symlink { link } => {
                    let target = self.classify(&dir_path.join(&entry.name), fs);
                    Kind::Symlink { link, target }
                }
            };
            let id = NodeId(self.nodes.len());
            self.nodes.push(Node {
                parent: Some(dir),
                name: entry.name,
                kind,
                len: entry.len,
                modified: entry.modified,
                git_status: None,
                expanded: false,
                children: None,
                scan: ScanState::Unscanned,
            });
            self.nodes[id.0].git_status = self.statuses.get(&self.relative(id)).copied();
            children.push(id);
        }

        self.nodes[dir.0].children = Some(children);
        self.sort_children(dir);

        Ok(())
    }

    fn classify(&self, link: &Path, fs: &impl Fs) -> SymlinkTarget {
        match fs.canonicalize(link) {
            Err(_) => SymlinkTarget::Broken,
            Ok(target) if target.starts_with(&self.canonical_root) => SymlinkTarget::InRoot,
            Ok(_) => SymlinkTarget::OutOfRoot,
        }
    }

    fn sort_children(&mut self, dir: NodeId) {
        let Some(mut children) = self.nodes[dir.0].children.take() else {
            return;
        };
        children.sort_by(|a, b| sort::compare(self.sort, &self.nodes[a.0], &self.nodes[b.0]));
        self.nodes[dir.0].children = Some(children);
    }

    fn children(&self, dir: NodeId) -> &[NodeId] {
        self.node(dir).children.as_deref().unwrap_or_default()
    }

    fn child(&self, dir: NodeId, name: &OsStr) -> Option<NodeId> {
        self.children(dir)
            .iter()
            .copied()
            .find(|&id| self.node(id).name == name)
    }

    fn relative(&self, id: NodeId) -> PathBuf {
        let mut names = Vec::new();
        let mut current = id;
        while let Some(parent) = self.node(current).parent {
            names.push(&self.node(current).name);
            current = parent;
        }

        names.iter().rev().collect()
    }

    /// The names along `path` below the root, or `None` when it leaves the root.
    fn relative_components<'a>(&self, path: &'a Path) -> Option<Vec<&'a OsStr>> {
        let relative = if path.is_absolute() {
            path.strip_prefix(&self.root)
                .or_else(|_| path.strip_prefix(&self.canonical_root))
                .ok()?
        } else {
            path
        };

        relative
            .components()
            .filter(|c| *c != Component::CurDir)
            .map(|c| match c {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect()
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        for node in &self.nodes {
            if let ScanState::Scanning(cancel) = &node.scan {
                cancel.cancel();
            }
        }
    }
}

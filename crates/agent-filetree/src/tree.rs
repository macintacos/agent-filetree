//! The file tree model: lazily loaded folders, sorting, and the flattened visible rows.
//!
//! Expanding, revealing and listing again read one folder at a time through an [`Fs`] on
//! the caller's thread, so [`Tree::reveal`] can return a row. Recursive walks run on a
//! [`Scanner`]: submit each job from [`Tree::take_scan_requests`] and feed each
//! [`ScanDone`] to [`Tree::apply_scan`].

mod filter;
mod fs;
mod scan;
mod sort;

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::iter;
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub use filter::NameFilter;
pub use fs::{DirEntry, EntryKind, Fs, RealFs};
pub use scan::{
    CancelToken, SCAN_WORKERS, ScanDone, ScanJob, ScanLimits, ScanState, Scanner, Totals,
};
pub(crate) use scan::{HEAVY_DIRS, looks_binary, walker};
pub(crate) use sort::status_rank;
pub use sort::{GitStatus, SortOrder};

/// [`Tree::expand_all`] expands folders at row depths `0..=EXPAND_ALL_MAX_DEPTH`. Depth 0
/// is the root's children, so three levels of folders expand.
pub const EXPAND_ALL_MAX_DEPTH: usize = 2;
/// The most folders one [`Tree::expand_all`] call expands.
pub const EXPAND_ALL_MAX_FOLDERS: usize = 150;

const ROOT: NodeId = NodeId(0);

/// A node's handle, valid only for the [`Tree`] that returned it. A node whose entry went
/// stays in the arena, so its id still resolves for that tree's life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

/// Where a symlink points, relative to the tree's root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymlinkTarget {
    /// Resolves to a path under the canonical root.
    InRoot,
    /// Resolves outside the canonical root.
    OutOfRoot,
    /// Does not resolve: missing target, loop or no permission.
    Broken,
}

/// What a node is. Symlinks are leaves, never expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink {
        /// The link's own text, as `read_link` returns it; may be relative.
        link: PathBuf,
        target: SymlinkTarget,
    },
}

/// One visible line of the tree. Depth 0 is a child of the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// The node its folds act on; look it up with [`Tree::node`]. On a row that several folders
    /// share, the deepest, and on a [`RowKind::Rest`], the folder that leaves entries out. What the
    /// row itself names is [`Row::entry`].
    pub id: NodeId,
    pub depth: usize,
    /// The node or an ancestor is git-ignored.
    pub dimmed: bool,
    pub kind: RowKind,
}

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A listed entry.
    Entry {
        /// How many folders above it share its row; see [`Tree::sift`].
        joined: usize,
    },
    /// A file the agent deleted, shown where it was; see [`Tree::rows_with_ghosts`].
    Ghost,
    /// How many entries a sifted folder leaves out, on the row after its others.
    Rest(NonZeroUsize),
}

impl Row {
    /// The node it names; `None` on the row for what a folder leaves out, which names none.
    #[must_use]
    pub fn entry(&self) -> Option<NodeId> {
        match self.kind {
            RowKind::Entry { .. } | RowKind::Ghost => Some(self.id),
            RowKind::Rest(_) => None,
        }
    }

    #[must_use]
    pub fn is_ghost(&self) -> bool {
        self.kind == RowKind::Ghost
    }

    #[must_use]
    pub fn is_rest(&self) -> bool {
        matches!(self.kind, RowKind::Rest(_))
    }

    /// What tells it from every other row of its tree, for as long as it shows.
    #[must_use]
    pub fn key(&self) -> RowKey {
        RowKey {
            id: self.id,
            is_rest: self.is_rest(),
        }
    }
}

/// One row, whatever else shows; see [`Row::key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RowKey {
    id: NodeId,
    is_rest: bool,
}

impl RowKey {
    /// The key of the row that names `id`.
    #[must_use]
    pub fn of(id: NodeId) -> Self {
        Self { id, is_rest: false }
    }

    /// The row's [`Row::id`].
    #[must_use]
    pub fn id(self) -> NodeId {
        self.id
    }
}

/// How much of a folder shows; the default is a collapsed one.
#[derive(Debug, Default, Clone)]
struct Fold {
    expanded: bool,
    /// The names of the only children an expanded folder shows, once [`Tree::sift`] opened it;
    /// `None` shows all. By name, because a file deleted and written again is a new node.
    sifted: Option<HashSet<OsString>>,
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
    fold: Fold,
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

    /// The entry's own length, without following symlinks: a file's bytes, a symlink's
    /// link-text length. Meaningless for folders; see [`Node::scan`].
    #[must_use]
    pub fn size(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// `None` until [`Tree::set_git_statuses`] supplies one.
    #[must_use]
    pub fn git_status(&self) -> Option<GitStatus> {
        self.git_status
    }

    #[must_use]
    pub fn is_expanded(&self) -> bool {
        self.fold.expanded
    }

    /// The file's or folder's background scan state; symlinks stay `Unscanned`.
    #[must_use]
    pub fn scan(&self) -> &ScanState {
        &self.scan
    }

    fn is_dir(&self) -> bool {
        matches!(self.kind, Kind::Dir)
    }
}

/// What a collapsed folder on the way to a path shows once it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// Every child.
    Whole,
    /// The next name on the way alone.
    Sifted,
}

/// The paths a tree is cut down to; see [`Tree::show_only`].
#[derive(Debug)]
struct Cut {
    /// Each path given and the folders above it, relative to the root.
    paths: HashSet<PathBuf>,
    /// How each node was folded before the cut, by its place in the arena.
    folds: Vec<Fold>,
}

/// What changed in a folder listed again. A later variant outranks an earlier one, so `max` merges
/// two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relisted {
    Unchanged,
    /// Only what its entries say of themselves, such as a size or a time.
    Details,
    /// An entry came or went.
    Entries,
}

/// A folder's tree, loaded one folder at a time as folders expand. Dropping it cancels
/// its outstanding scans.
#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    canonical_root: PathBuf,
    sort: SortOrder,
    filter: NameFilter,
    statuses: HashMap<PathBuf, GitStatus>,
    nodes: Vec<Node>,
    /// Ghost nodes by root-relative path. They hang off their folder but are never among
    /// its children.
    ghosts: HashMap<PathBuf, NodeId>,
    /// `None` while the tree shows every path.
    cut: Option<Cut>,
}

impl Tree {
    /// Builds the tree of `root` and loads the root's children. A relative `root` resolves
    /// against the process's current directory.
    ///
    /// # Errors
    ///
    /// Returns an error when `root` cannot be resolved or listed.
    pub fn new(root: &Path, sort: SortOrder, fs: &impl Fs) -> io::Result<Tree> {
        let mut tree = Tree {
            root: std::path::absolute(root)?,
            canonical_root: fs.canonicalize(root)?,
            sort,
            filter: NameFilter::default(),
            statuses: HashMap::new(),
            nodes: vec![Node {
                parent: None,
                name: OsString::new(),
                kind: Kind::Dir,
                len: 0,
                modified: None,
                git_status: None,
                fold: Fold {
                    expanded: true,
                    sifted: None,
                },
                children: None,
                scan: ScanState::Unscanned,
            }],
            ghosts: HashMap::new(),
            cut: None,
        };

        tree.load(ROOT, fs)?;

        Ok(tree)
    }

    /// The root as given, made absolute but not canonicalized.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    /// The folder holding the node; `None` only for the root.
    #[must_use]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// Whether its folder lists nothing at all, hidden or not.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.children(ROOT).is_empty()
    }

    #[must_use]
    pub fn sort(&self) -> SortOrder {
        self.sort
    }

    #[must_use]
    pub fn name_filter(&self) -> &NameFilter {
        &self.filter
    }

    /// Replaces the name filter. Hidden nodes stay loaded, so they come back with their folds.
    pub fn set_name_filter(&mut self, filter: NameFilter) {
        self.filter = filter;
    }

    /// Whether the name filter hides any name along `path` below the root. `path` takes the
    /// forms [`Tree::find`] takes; one outside the root is never hidden.
    #[must_use]
    pub fn hides(&self, path: &Path) -> bool {
        self.relative_components(path)
            .is_some_and(|names| names.iter().any(|name| self.filter.hides(name)))
    }

    /// Whether any folder besides the root is shown open. The root's children decide it: a
    /// deeper folder shows only through an expanded one of them.
    #[must_use]
    pub fn has_open_folder(&self) -> bool {
        self.children(ROOT).iter().any(|&id| {
            let node = self.node(id);
            node.fold.expanded && !self.filter.hides(&node.name)
        })
    }

    /// Whether the folder `id` is expanded and shows every child it can: all the name filter does,
    /// or in a cut tree, all the cut does.
    #[must_use]
    pub fn shows_whole(&self, id: NodeId) -> bool {
        if self.is_cut() {
            return self.node(id).fold.expanded;
        }

        self.node(id).fold.expanded
            && self
                .children(id)
                .iter()
                .map(|&child| &self.node(child).name)
                .all(|name| self.lets_through(id, name) || self.filter.hides(name))
    }

    /// Whether the open folder `dir` shows its child `name`, whatever the name filter does.
    fn lets_through(&self, dir: NodeId, name: &OsStr) -> bool {
        let fold = &self.node(dir).fold;

        fold.expanded
            && match &self.cut {
                Some(cut) => cut.paths.contains(&self.relative_path(dir).join(name)),
                None => fold
                    .sifted
                    .as_ref()
                    .is_none_or(|shown| shown.contains(name)),
            }
    }

    /// Whether the tree is cut down to some paths; see [`Tree::show_only`].
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.cut.is_some()
    }

    /// Whether the tree is cut and leaves out `path`, which takes the forms [`Tree::find`] takes. One
    /// outside the root is not left out.
    #[must_use]
    pub fn cuts(&self, path: &Path) -> bool {
        self.cut.as_ref().is_some_and(|cut| {
            self.relative_components(path).is_some_and(|names| {
                !names.is_empty() && !cut.paths.contains(&names.iter().collect::<PathBuf>())
            })
        })
    }

    /// Cuts the tree down to `paths` and the folders above them, opening those above each path new
    /// to the cut. A folder left with one folder and nothing else shares that folder's row.
    /// [`Tree::show_all`] puts the folds back as they were before the first cut. Paths take the
    /// forms [`Tree::find`] takes, and one outside the root is left out.
    ///
    /// # Errors
    ///
    /// Returns the first error from listing a folder, after the rest of the paths open.
    pub fn show_only<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a Path>,
        fs: &impl Fs,
    ) -> io::Result<()> {
        let paths: BTreeSet<PathBuf> = paths
            .into_iter()
            .filter_map(|path| Some(self.relative_components(path)?.iter().collect()))
            .collect();
        let old = self.cut.take();
        let is_new = |path: &PathBuf| old.as_ref().is_none_or(|cut| !cut.paths.contains(path));
        let added: Vec<PathBuf> = paths.iter().filter(|path| is_new(path)).cloned().collect();
        let folds = old.map_or_else(
            || self.nodes.iter().map(|node| node.fold.clone()).collect(),
            |cut| cut.folds,
        );

        let mut first_err = None;
        for path in added {
            if let Err(err) = self.open_down_to(&path, Opening::Whole, fs) {
                first_err.get_or_insert(err);
            }
        }

        let with_folders = paths.iter().flat_map(|path| path.ancestors());
        self.cut = Some(Cut {
            paths: with_folders.map(Path::to_path_buf).collect(),
            folds,
        });

        first_err.map_or(Ok(()), Err)
    }

    /// Ends the cut and folds each folder as it was before; one first listed since is closed.
    pub fn show_all(&mut self, fs: &impl Fs) {
        let Some(cut) = self.cut.take() else {
            return;
        };

        let folds = cut.folds.into_iter().chain(iter::repeat(Fold::default()));
        for (node, fold) in self.nodes.iter_mut().zip(folds) {
            node.fold = fold;
        }

        // One closed during the cut was not listed again as its files changed.
        self.relist_expanded_below(ROOT, fs);
    }

    /// The node's absolute path: `root()` joined with its root-relative path.
    #[must_use]
    pub fn path(&self, id: NodeId) -> PathBuf {
        self.root.join(self.relative_path(id))
    }

    /// Finds a loaded node by its root-relative path, or an absolute path under the root
    /// or the canonical root. A node the name filter hides is found too; see [`Tree::hides`].
    #[must_use]
    pub fn find(&self, path: &Path) -> Option<NodeId> {
        self.relative_components(path)?
            .iter()
            .try_fold(ROOT, |dir, name| self.child(dir, name))
            .filter(|&id| id != ROOT)
    }

    /// Whether `path` is below the root with only folders above it, as far as the listed ones
    /// show. A path that no longer exists still counts, so a deleted file does.
    // ponytail: a symlinked folder not listed yet passes; list the ancestors if one ever
    // matters.
    #[must_use]
    pub fn reaches(&self, path: &Path) -> bool {
        let Some(names) = self.relative_components(path) else {
            return false;
        };
        let Some((_, folders)) = names.split_last() else {
            return false;
        };

        let mut dir = ROOT;
        for name in folders {
            let Some(child) = self.child(dir, name) else {
                return true;
            };
            if !self.node(child).is_dir() {
                return false;
            }
            dir = child;
        }

        true
    }

    /// Whether an open folder on the way to `path` does not list the next name, so `path` shows
    /// only once that folder is listed again. `path` takes the forms [`Tree::find`] takes.
    #[must_use]
    pub fn lacks(&self, path: &Path) -> bool {
        let Some(names) = self.relative_components(path) else {
            return false;
        };

        let mut dir = ROOT;
        for name in names {
            if !self.node(dir).fold.expanded {
                return false;
            }
            let Some(child) = self.child(dir, name) else {
                return true;
            };
            dir = child;
        }

        false
    }

    /// Whether every folder above `path` lists the next name on the way to it and shows it. A path
    /// the name filter hides counts too. `path` takes the forms [`Tree::find`] takes.
    #[must_use]
    pub fn shows(&self, path: &Path) -> bool {
        let Some(names) = self.relative_components(path) else {
            return false;
        };

        names
            .iter()
            .try_fold(ROOT, |dir, name| {
                self.child(dir, name)
                    .filter(|_| self.lets_through(dir, name))
            })
            .is_some()
    }

    /// Shows a collapsed folder's children, listing the folder, and on a re-expand every
    /// expanded folder below it that the expansion shows. A sifted folder shows the children it
    /// left out. Files, symlinks and other expanded folders are left as they are.
    ///
    /// # Errors
    ///
    /// Returns the folder's listing error; it then stays collapsed with its last listing.
    pub fn expand(&mut self, id: NodeId, fs: &impl Fs) -> io::Result<()> {
        self.nodes[id.0].fold.sifted = None;
        self.open(id, fs)
    }

    /// [`Tree::expand`], leaving a sifted folder sifted.
    fn open(&mut self, id: NodeId, fs: &impl Fs) -> io::Result<()> {
        let node = self.node(id);
        if !node.is_dir() || node.fold.expanded {
            return Ok(());
        }

        let relisting = node.children.is_some();
        // ponytail: re-lists even a folder load_ancestors just listed; skip a fresh listing
        // if reveal gets slow.
        self.load(id, fs)?;
        self.nodes[id.0].fold.expanded = true;

        if relisting {
            self.relist_expanded_below(id, fs);
        }

        Ok(())
    }

    /// Hides a folder's children and keeps them loaded, cancelling the scans of every
    /// node below it. Each sifted folder below it collapses too, so expanding it again shows no
    /// folder with entries left out.
    pub fn collapse(&mut self, id: NodeId) {
        let mut stack = vec![id];
        while let Some(folder) = stack.pop() {
            stack.extend(self.expanded_children(folder));
            let fold = &mut self.nodes[folder.0].fold;
            if fold.sifted.take().is_some() || folder == id {
                fold.expanded = false;
            }
        }

        self.cancel_scans(self.children(id).to_vec());
    }

    /// Expands folders breadth-first down to [`EXPAND_ALL_MAX_DEPTH`], skipping `.git`
    /// and hidden folders, and stops after expanding [`EXPAND_ALL_MAX_FOLDERS`].
    ///
    /// # Errors
    ///
    /// A folder that fails to list stays collapsed; the first such error is returned
    /// after the rest expand.
    pub fn expand_all(&mut self, fs: &impl Fs) -> io::Result<()> {
        let mut queue: VecDeque<(NodeId, usize)> =
            self.children(ROOT).iter().map(|&id| (id, 0)).collect();
        let mut expanded_count = 0;
        let mut first_err = None;

        while let Some((id, depth)) = queue.pop_front() {
            let node = self.node(id);
            if !node.is_dir() || node.name == ".git" || self.filter.hides(&node.name) {
                continue;
            }

            if !node.fold.expanded || node.fold.sifted.is_some() {
                if expanded_count == EXPAND_ALL_MAX_FOLDERS {
                    break;
                }
                if let Err(err) = self.expand(id, fs) {
                    first_err.get_or_insert(err);
                    continue;
                }
                expanded_count += 1;
            }

            if depth < EXPAND_ALL_MAX_DEPTH {
                queue.extend(self.children(id).iter().map(|&child| (child, depth + 1)));
            }
        }

        first_err.map_or(Ok(()), Err)
    }

    /// Collapses every folder and cancels the scans below depth 0.
    pub fn collapse_all(&mut self) {
        for node in &mut self.nodes[1..] {
            node.fold = Fold::default();
            // Depth-0 rows stay visible, so their scans keep running.
            if node.parent != Some(ROOT) {
                node.scan.cancel();
            }
        }
    }

    /// Marks visible, unscanned files and folders as scanning and returns their jobs.
    /// Symlinks are skipped, and heavy folders such as `.git` go `Blank` instead. Submit
    /// every returned job to a [`Scanner`]; a node whose job is dropped stays `Scanning`.
    pub fn take_scan_requests(&mut self) -> Vec<ScanJob> {
        let mut jobs = Vec::new();

        for id in self.visible_rows().iter().filter_map(Row::entry) {
            let node = self.node(id);
            if matches!(node.kind, Kind::Symlink { .. })
                || !matches!(node.scan, ScanState::Unscanned)
            {
                continue;
            }

            if node.is_dir() && scan::is_heavy(&node.name) {
                self.nodes[id.0].scan = ScanState::Blank;
                continue;
            }

            let cancel = CancelToken::new();
            self.nodes[id.0].scan = ScanState::Scanning(cancel.clone());
            jobs.push(ScanJob {
                path: self.path(id),
                cancel,
            });
        }

        jobs
    }

    /// Records a finished scan on its file or folder, if that node's scan is outstanding.
    pub fn apply_scan(&mut self, done: ScanDone) {
        let ScanDone { path, totals } = done;
        let Some(id) = self.find(&path) else {
            return;
        };
        let node = &mut self.nodes[id.0];
        if !matches!(node.scan, ScanState::Scanning(_)) {
            return;
        }

        node.scan = totals.map_or(ScanState::Blank, ScanState::Done);
    }

    /// Expands each ancestor of `path` and returns its index in [`Tree::visible_rows`]. One already
    /// sifted shows the next name on the way and stays sifted.
    /// `path` is root-relative, or absolute under the root or the canonical root.
    ///
    /// Returns `Ok(None)` when the path is outside the root, a component is missing, or
    /// a component before the last is a file or symlink. A path the name filter hides also
    /// returns `Ok(None)`, before any folder is expanded. Ancestors expanded before a
    /// missing component stay expanded. A folder already expanded is not listed again
    /// here, so a path created since its last listing reads as missing.
    ///
    /// # Errors
    ///
    /// Returns the error from listing an ancestor folder.
    pub fn reveal(&mut self, path: &Path, fs: &impl Fs) -> io::Result<Option<usize>> {
        let id = self.open_down_to(path, Opening::Whole, fs)?;

        Ok(id.and_then(|id| {
            let rows = self.visible_rows();
            rows.iter().position(|row| self.is_on_row(row, id))
        }))
    }

    /// Shows `path` with as few other rows as it can: each collapsed folder above it expands to the
    /// next name on the way alone, and one already sifted shows that name too. The rest of a sifted
    /// folder is one row that counts it, and a sifted folder that shows one folder and nothing else
    /// shares that folder's row. A folder expanded whole stays so.
    ///
    /// A path [`Tree::reveal`] has no index for is left out as it says there.
    ///
    /// # Errors
    ///
    /// Returns the error from listing an ancestor folder.
    pub fn sift(&mut self, path: &Path, fs: &impl Fs) -> io::Result<()> {
        self.open_down_to(path, Opening::Sifted, fs)?;

        Ok(())
    }

    /// Opens each folder above `path` that is collapsed, as `opening` says, lets the next name
    /// through one that is sifted, and returns the node of `path`.
    fn open_down_to(
        &mut self,
        path: &Path,
        opening: Opening,
        fs: &impl Fs,
    ) -> io::Result<Option<NodeId>> {
        if self.hides(path) {
            return Ok(None);
        }
        let Some(names) = self.relative_components(path) else {
            return Ok(None);
        };

        let mut id = ROOT;
        for name in &names {
            if !self.node(id).is_dir() {
                return Ok(None);
            }
            if !self.node(id).fold.expanded {
                self.open(id, fs)?;
                self.nodes[id.0].fold.sifted = (opening == Opening::Sifted).then(HashSet::new);
            }
            let Some(child) = self.child(id, name) else {
                return Ok(None);
            };
            if let Some(shown) = &mut self.nodes[id.0].fold.sifted {
                shown.insert((*name).to_owned());
            }
            id = child;
        }

        Ok((id != ROOT).then_some(id))
    }

    /// Lists every folder above `path` not listed yet, expanding none, and returns whether
    /// it listed one. Stops at a component that is missing or not a folder.
    ///
    /// # Errors
    ///
    /// Returns the error from listing a folder; folders listed before it stay listed.
    pub fn load_ancestors(&mut self, path: &Path, fs: &impl Fs) -> io::Result<bool> {
        let Some(names) = self.relative_components(path) else {
            return Ok(false);
        };

        let mut listed = false;
        let mut id = ROOT;
        for name in names.iter().take(names.len().saturating_sub(1)) {
            if self.node(id).children.is_none() {
                self.load(id, fs)?;
                listed = true;
            }
            match self.child(id, name) {
                Some(child) if self.node(child).is_dir() => id = child,
                _ => return Ok(listed),
            }
        }

        if self.node(id).children.is_none() {
            self.load(id, fs)?;
            listed = true;
        }

        Ok(listed)
    }

    /// Lists the folder again when its listing shows — the root, or an expanded folder
    /// below expanded ones — keeping the nodes of entries still there. Returns what changed
    /// in it; `Unchanged` without listing when the folder is outside the root, missing, or
    /// under a collapsed folder. `folder` takes the forms [`Tree::find`] takes, or the root
    /// itself.
    ///
    /// # Errors
    ///
    /// Returns the listing error; the folder keeps its last listing.
    pub fn relist(&mut self, folder: &Path, fs: &impl Fs) -> io::Result<Relisted> {
        let Some(names) = self.relative_components(folder) else {
            return Ok(Relisted::Unchanged);
        };

        let mut id = ROOT;
        for name in names {
            match self.child(id, name) {
                Some(child) if self.node(child).fold.expanded => id = child,
                _ => return Ok(Relisted::Unchanged),
            }
        }

        self.load(id, fs)
    }

    /// The root's path and the path of every expanded folder reachable from the root
    /// through expanded folders.
    #[must_use]
    pub fn shown_folders(&self) -> BTreeSet<PathBuf> {
        let mut folders = BTreeSet::new();
        let mut stack = vec![ROOT];
        while let Some(id) = stack.pop() {
            folders.insert(self.path(id));
            stack.extend(self.expanded_children(id));
        }

        folders
    }

    /// The listed rows the name filter shows, in order: a pre-order walk of the expanded folders.
    #[must_use]
    pub fn visible_rows(&self) -> Vec<Row> {
        self.rows(&HashMap::new())
    }

    /// [`Tree::visible_rows`] plus a ghost row for each of the paths given that the name
    /// filter shows and that sits under the root in a listed folder that no longer lists
    /// it, after that folder's listed rows, by name. A path seen for the first time gets a
    /// file node outside its folder's children, kept for the tree's life, so a ghost's id
    /// is stable across calls.
    pub fn rows_with_ghosts<'a>(
        &mut self,
        deleted: impl IntoIterator<Item = &'a Path>,
    ) -> Vec<Row> {
        let mut ghosts_by_folder: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for path in deleted {
            if let Some((folder, id)) = self.ghost_node(path) {
                ghosts_by_folder.entry(folder).or_default().push(id);
            }
        }
        for ids in ghosts_by_folder.values_mut() {
            ids.sort_by(|&a, &b| sort::compare_names(&self.node(a).name, &self.node(b).name));
            // The root and canonical-root forms of one path resolve to the same ghost.
            ids.dedup();
        }

        self.rows(&ghosts_by_folder)
    }

    /// What `row` names: its node, after each folder that shares the row, with a `/` between two.
    #[must_use]
    pub fn row_name(&self, row: &Row) -> Cow<'_, OsStr> {
        let mut names: Vec<&OsStr> = self.nodes_on(row).map(|id| self.node(id).name()).collect();
        names.reverse();

        match names.as_slice() {
            [name] => Cow::Borrowed(name),
            names => Cow::Owned(names.join(OsStr::new("/"))),
        }
    }

    /// Whether `row` is the row of `id`: its own, or the one it shares with a folder below it.
    #[must_use]
    pub fn is_on_row(&self, row: &Row, id: NodeId) -> bool {
        !row.is_rest() && self.nodes_on(row).any(|on_row| on_row == id)
    }

    /// Whether `path` is below the sifted folder of `row`, the row for what it leaves out, by a name
    /// it leaves out.
    #[must_use]
    pub fn is_in_rest(&self, row: &Row, path: &Path) -> bool {
        row.is_rest()
            && path
                .strip_prefix(self.path(row.id))
                .ok()
                .and_then(|below| below.components().next())
                .is_some_and(|name| self.leaves_out(row.id, name.as_os_str()))
    }

    /// Whether the open folder `id` lists `name` and leaves it out.
    #[must_use]
    pub fn leaves_out(&self, id: NodeId, name: &OsStr) -> bool {
        !self.lets_through(id, name) && self.child(id, name).is_some()
    }

    /// The nodes `row` names, the deepest first; on the row for what a folder leaves out, the folder.
    pub fn nodes_on(&self, row: &Row) -> impl Iterator<Item = NodeId> {
        let joined = match row.kind {
            RowKind::Entry { joined } => joined,
            RowKind::Ghost | RowKind::Rest(_) => 0,
        };

        iter::successors(Some(row.id), |&id| self.parent(id)).take(joined + 1)
    }

    /// A pre-order walk of the expanded folders, each folder's `ghosts_by_folder` after its listed
    /// rows, leaving out hidden names and everything below them, and what a sift or the cut leaves
    /// out.
    fn rows(&self, ghosts_by_folder: &HashMap<NodeId, Vec<NodeId>>) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut stack = Vec::new();
        self.push_listing(ROOT, 0, false, ghosts_by_folder, &mut stack);

        while let Some(next) = stack.pop() {
            let row = self.join_folders(next, ghosts_by_folder);
            rows.push(row);
            if let Some(id) = row.entry().filter(|&id| self.node(id).fold.expanded) {
                self.push_listing(id, row.depth + 1, row.dimmed, ghosts_by_folder, &mut stack);
            }
        }

        rows
    }

    /// Pushes a row for each entry `dir` shows onto `stack`, the last first, so they and what is
    /// below them pop in order: those listed, then its ghosts, then the one for what it leaves out.
    fn push_listing(
        &self,
        dir: NodeId,
        depth: usize,
        is_dir_dimmed: bool,
        ghosts_by_folder: &HashMap<NodeId, Vec<NodeId>>,
        stack: &mut Vec<Row>,
    ) {
        let row = |id: NodeId, kind: RowKind| Row {
            id,
            depth,
            dimmed: is_dir_dimmed || self.node(id).git_status == Some(GitStatus::Ignored),
            kind,
        };
        let is_named = |id: &NodeId| !self.filter.hides(&self.node(*id).name);
        let (shown, left_out): (Vec<NodeId>, Vec<NodeId>) = self
            .children(dir)
            .iter()
            .copied()
            .filter(is_named)
            .partition(|&id| self.lets_through(dir, &self.node(id).name));
        let gone = ghosts_by_folder.get(&dir).into_iter().flatten().copied();

        if !self.is_cut()
            && let Some(count) = NonZeroUsize::new(left_out.len())
        {
            stack.push(Row {
                dimmed: is_dir_dimmed,
                ..row(dir, RowKind::Rest(count))
            });
        }
        let gone: Vec<Row> = gone
            .filter(is_named)
            .map(|id| row(id, RowKind::Ghost))
            .collect();
        stack.extend(gone.into_iter().rev());
        let listed = RowKind::Entry { joined: 0 };
        stack.extend(shown.into_iter().rev().map(|id| row(id, listed)));
    }

    /// `row`, moved down to the folder that shares it: while its folder is sifted, or cut, to one
    /// folder and has no ghost, that one.
    fn join_folders(&self, mut row: Row, ghosts_by_folder: &HashMap<NodeId, Vec<NodeId>>) -> Row {
        while let RowKind::Entry { joined } = row.kind
            && !ghosts_by_folder.contains_key(&row.id)
            && let Some(only) = self.only_folder(row.id)
        {
            row = Row {
                id: only,
                dimmed: row.dimmed || self.node(only).git_status == Some(GitStatus::Ignored),
                kind: RowKind::Entry { joined: joined + 1 },
                ..row
            };
        }

        row
    }

    /// The folder that is all a sifted, or cut, folder `id` shows.
    fn only_folder(&self, id: NodeId) -> Option<NodeId> {
        let fold = &self.node(id).fold;
        if !fold.expanded || (fold.sifted.is_none() && !self.is_cut()) {
            return None;
        }

        let mut shown = self.children(id).iter().copied().filter(|&child| {
            let name = &self.node(child).name;
            self.lets_through(id, name) && !self.filter.hides(name)
        });
        let only = shown.next().filter(|&child| self.node(child).is_dir())?;

        shown.next().is_none().then_some(only)
    }

    /// The folder and ghost node for a deleted `path` in a listed folder that lacks it,
    /// making the node the first time the path is seen, or `None` when it gets no ghost.
    fn ghost_node(&mut self, path: &Path) -> Option<(NodeId, NodeId)> {
        let components = self.relative_components(path)?;
        let (name, folders) = components.split_last()?;

        let folder = folders
            .iter()
            .try_fold(ROOT, |dir, component| self.child(dir, component))?;
        if self.node(folder).children.is_none() || self.child(folder, name).is_some() {
            return None;
        }

        let relative: PathBuf = components.iter().collect();
        if let Some(&id) = self.ghosts.get(&relative) {
            self.nodes[id.0].parent = Some(folder);
            return Some((folder, id));
        }

        // ponytail: a deleted folder's ghost draws as a file, because the store does not
        // record what kind of entry went; carry the entry kind on the Activity to fix.
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            parent: Some(folder),
            name: (*name).to_owned(),
            kind: Kind::File,
            len: 0,
            modified: None,
            git_status: self.statuses.get(&relative).copied(),
            fold: Fold::default(),
            children: None,
            scan: ScanState::Blank,
        });
        self.ghosts.insert(relative, id);

        Some((folder, id))
    }

    /// Orders two paths as their rows would show once revealed, exactly once every folder
    /// above both is listed. Below a folder not listed yet, a name its path goes on past is
    /// a folder and comes first, then names decide; a path its listed folder lacks sorts
    /// after that folder's rows. Paths take the forms
    /// [`Tree::find`] takes; a path outside the root sorts after every path under it.
    #[must_use]
    pub fn row_order(&self, a: &Path, b: &Path) -> Ordering {
        match (self.relative_components(a), self.relative_components(b)) {
            (Some(a), Some(b)) => self.order_components(&a, &b),
            (a, b) => a.is_none().cmp(&b.is_none()),
        }
    }

    /// An ancestor comes first; at the first differing name, listed names in their
    /// folder's order, then unlisted ones, folders first, by name.
    fn order_components(&self, a: &[&OsStr], b: &[&OsStr]) -> Ordering {
        let mut dir = Some(ROOT);
        for (depth, (x, y)) in a.iter().zip(b).enumerate() {
            if x != y {
                let position = |name: &OsStr| {
                    self.children(dir?)
                        .iter()
                        .position(|&id| self.node(id).name == name)
                };
                return match (position(x), position(y)) {
                    (Some(i), Some(j)) => i.cmp(&j),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => {
                        let is_folder = |path: &[&OsStr]| path.len() > depth + 1;
                        is_folder(b)
                            .cmp(&is_folder(a))
                            .then_with(|| sort::compare_names(x, y))
                    }
                };
            }
            dir = dir.and_then(|dir| self.child(dir, x));
        }

        a.len().cmp(&b.len())
    }

    /// Re-sorts every loaded folder.
    pub fn set_sort(&mut self, order: SortOrder) {
        self.sort = order;
        self.resort();
    }

    /// The git status snapshot, keyed by root-relative path.
    #[must_use]
    pub fn git_statuses(&self) -> &HashMap<PathBuf, GitStatus> {
        &self.statuses
    }

    /// Whether the node lies inside a folder git reports wholly untracked, which the snapshot
    /// marks only on the folder: its nearest folder with a status is `Untracked`, with no
    /// changed path under it that rolled that status up.
    #[must_use]
    pub fn in_untracked_folder(&self, id: NodeId) -> bool {
        let Some(folder) = iter::successors(self.parent(id), |&dir| self.parent(dir))
            .find(|&dir| self.node(dir).git_status.is_some())
        else {
            return false;
        };
        let folder_path = self.relative_path(folder);

        self.node(folder).git_status == Some(GitStatus::Untracked)
            && !self.statuses.iter().any(|(path, &status)| {
                status != GitStatus::Ignored
                    && *path != folder_path
                    && path.starts_with(&folder_path)
            })
    }

    /// Whether git ignores the absolute `path`, or a folder above it, by the snapshot.
    #[must_use]
    pub fn is_ignored(&self, path: &Path) -> bool {
        self.ignored_at(path).next().is_some()
    }

    /// What shows a change to the gitignored `path`: the first closed folder on the way there from
    /// the topmost one git ignores, else `path` itself. `None` when git does not ignore it.
    #[must_use]
    pub fn ignored_front(&self, path: &Path) -> Option<PathBuf> {
        let top = self.ignored_at(path).last()?;
        let mut front = self.root.join(top);
        for name in path.strip_prefix(&front).ok()? {
            let is_open = |id| self.node(id).is_expanded();
            if !self.find(&front).is_some_and(is_open) {
                break;
            }
            front.push(name);
        }

        Some(front)
    }

    /// Each of the absolute `path` and the folders above it that git's snapshot says it ignores,
    /// relative to the root, the lowest first.
    fn ignored_at<'p>(&self, path: &'p Path) -> impl Iterator<Item = &'p Path> {
        let relative = path.strip_prefix(&self.root).ok();
        relative
            .into_iter()
            .flat_map(Path::ancestors)
            .filter(|path| self.statuses.get(*path) == Some(&GitStatus::Ignored))
    }

    /// Replaces the git status snapshot, keyed by root-relative path.
    pub fn set_git_statuses(&mut self, statuses: HashMap<PathBuf, GitStatus>) {
        self.statuses = statuses;
        for id in 1..self.nodes.len() {
            let status = self.statuses.get(&self.relative_path(NodeId(id))).copied();
            self.nodes[id].git_status = status;
        }

        if self.sort == SortOrder::GitStatus {
            self.resort();
        }
    }

    fn resort(&mut self) {
        for id in 0..self.nodes.len() {
            self.sort_children(NodeId(id));
        }
    }

    /// Lists `dir` and merges the listing into its children by name, returning what changed;
    /// to a first listing, every entry is new. Kept nodes whose entry changed, the subtrees
    /// of entries that went, and a re-listed `dir` that changed lose their scans.
    fn load(&mut self, dir: NodeId, fs: &impl Fs) -> io::Result<Relisted> {
        let dir_relative = self.relative_path(dir);
        let dir_path = self.root.join(&dir_relative);
        let entries = fs.read_dir(&dir_path)?;

        let relisting = self.node(dir).children.is_some();
        let mut old_children: HashMap<OsString, NodeId> = self
            .children(dir)
            .iter()
            .map(|&id| (self.node(id).name.clone(), id))
            .collect();
        let mut found = if relisting {
            Relisted::Unchanged
        } else {
            Relisted::Entries
        };

        let mut children = Vec::with_capacity(entries.len());
        for entry in entries {
            let kind = match entry.kind {
                EntryKind::File => Kind::File,
                EntryKind::Dir => Kind::Dir,
                EntryKind::Symlink { link } => {
                    let target = self.symlink_target(&dir_path.join(&entry.name), fs);
                    Kind::Symlink { link, target }
                }
            };

            if let Some(&id) = old_children.get(&entry.name)
                && self.node(id).is_dir() == matches!(kind, Kind::Dir)
            {
                old_children.remove(&entry.name);
                let node = &mut self.nodes[id.0];
                if node.kind != kind || node.len != entry.len || node.modified != entry.modified {
                    node.kind = kind;
                    node.len = entry.len;
                    node.modified = entry.modified;
                    node.scan.cancel();
                    node.scan = ScanState::Unscanned;
                    found = found.max(Relisted::Details);
                }
                children.push(id);
                continue;
            }

            found = Relisted::Entries;
            children.push(NodeId(self.nodes.len()));
            self.nodes.push(Node {
                parent: Some(dir),
                git_status: self.statuses.get(&dir_relative.join(&entry.name)).copied(),
                name: entry.name,
                kind,
                len: entry.len,
                modified: entry.modified,
                fold: Fold::default(),
                children: None,
                scan: ScanState::Unscanned,
            });
        }

        // ponytail: gone nodes stay in the arena until the tree is replaced; compact if
        // long-lived trees grow.
        let gone: Vec<NodeId> = old_children.into_values().collect();
        if !gone.is_empty() {
            found = Relisted::Entries;
        }
        self.cancel_scans(gone);

        if relisting && found != Relisted::Unchanged {
            // ponytail: folders above a re-listed one keep their last totals; reset their
            // scans if that shows.
            let scan = &mut self.nodes[dir.0].scan;
            scan.cancel();
            *scan = ScanState::Unscanned;
        }

        self.nodes[dir.0].children = Some(children);
        self.sort_children(dir);

        Ok(found)
    }

    /// Lists again every expanded folder below `id` that its expansion shows. A folder
    /// that fails to list keeps its last listing, is logged, and is not descended into.
    fn relist_expanded_below(&mut self, id: NodeId, fs: &impl Fs) {
        let mut stack = self.expanded_children(id);
        while let Some(folder) = stack.pop() {
            match self.load(folder, fs) {
                Ok(_) => stack.extend(self.expanded_children(folder)),
                Err(error) => {
                    let path = self.path(folder);
                    tracing::warn!(path = %path.display(), %error, "listing a folder failed");
                }
            }
        }
    }

    fn expanded_children(&self, id: NodeId) -> Vec<NodeId> {
        self.children(id)
            .iter()
            .copied()
            .filter(|&child| self.node(child).fold.expanded)
            .collect()
    }

    /// Cancels the scans of `ids` and of every loaded node below them.
    fn cancel_scans(&mut self, mut stack: Vec<NodeId>) {
        while let Some(id) = stack.pop() {
            self.nodes[id.0].scan.cancel();
            stack.extend_from_slice(self.children(id));
        }
    }

    fn symlink_target(&self, link: &Path, fs: &impl Fs) -> SymlinkTarget {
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
        children
            .sort_unstable_by(|a, b| sort::compare(self.sort, &self.nodes[a.0], &self.nodes[b.0]));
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

    /// `id`'s path below the root; empty for the root itself.
    #[must_use]
    pub fn relative_path(&self, id: NodeId) -> PathBuf {
        let mut names = Vec::new();
        let mut current = id;
        while let Some(parent) = self.node(current).parent {
            names.push(&self.node(current).name);
            current = parent;
        }

        names.iter().rev().collect()
    }

    /// `path`, in the forms [`Tree::reveal`] takes, relative to the root; `None` when it leaves
    /// the root.
    #[must_use]
    pub fn relative(&self, path: &Path) -> Option<PathBuf> {
        Some(self.relative_components(path)?.into_iter().collect())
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
        self.nodes.iter_mut().for_each(|node| node.scan.cancel());
    }
}

//! In-memory filesystems and a fixture tree for the binary's view tests.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::follow::{Followed, SessionIds, Target};
use agent_filetree::preview::{LineKind, PatchLine};
use agent_filetree::tree::{DirEntry, EntryKind, Fs, GitStatus, ScanDone, SortOrder, Totals, Tree};
use agent_filetree::version::Version;
use agent_filetree_core::{Activity, Agent, Kind, Phase};
use ratatui::text::Line;

use crate::app::Sections;

/// Folders mapped to their listings, symlinks to their resolved target (`None` when broken), and
/// files to their text. A path exists when it is one of these, a symlink's target, a folder above
/// any of them, or an entry of a listing. A symlink canonicalizes to its target, and every other
/// path to itself. A folder without a listing lists empty, and a path without text reads as a
/// folder.
#[derive(Debug, Default)]
pub struct MemFs {
    pub dirs: HashMap<PathBuf, Vec<DirEntry>>,
    pub links: HashMap<PathBuf, Option<PathBuf>>,
    pub files: HashMap<PathBuf, String>,
}

impl MemFs {
    /// Whether `path` exists, a broken symlink included.
    fn holds(&self, path: &Path) -> bool {
        let mut known_paths = self
            .dirs
            .keys()
            .chain(self.files.keys())
            .chain(self.links.keys())
            .chain(self.links.values().flatten());
        let is_listed = || {
            let listing = path.parent().and_then(|dir| self.dirs.get(dir));
            listing
                .is_some_and(|entries| entries.iter().any(|e| Some(&*e.name) == path.file_name()))
        };

        known_paths.any(|known_path| known_path.starts_with(path)) || is_listed()
    }
}

impl Fs for MemFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.canonicalize(dir)?;
        if self.files.contains_key(dir) {
            return Err(io::ErrorKind::NotADirectory.into());
        }

        Ok(self.dirs.get(dir).cloned().unwrap_or_default())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        match self.links.get(path) {
            Some(Some(target)) => Ok(target.clone()),
            None if self.holds(path) => Ok(path.to_path_buf()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        self.canonicalize(path)?;

        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::IsADirectory.into())
    }
}

/// `/synthetic` lists 100 folders of 199 files each: 20,000 rows fully expanded.
#[derive(Debug)]
pub struct SyntheticFs;

impl Fs for SyntheticFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        Ok(if dir == Path::new("/synthetic") {
            (0..100)
                .map(|i| entry(&format!("d{i:03}"), EntryKind::Dir, 0, None))
                .collect()
        } else {
            (0..199)
                .map(|i| entry(&format!("f{i:03}"), EntryKind::File, 0, None))
                .collect()
        })
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }

    fn read_to_string(&self, _path: &Path) -> io::Result<String> {
        Err(io::ErrorKind::IsADirectory.into())
    }
}

/// Which folders of [`synthetic_tree`] are open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folders {
    Open,
    Closed,
}

/// The tree of [`SyntheticFs`]: 100 rows with its folders closed, 20,000 with them open.
pub fn synthetic_tree(folders: Folders) -> Tree {
    let mut tree = Tree::new(Path::new("/synthetic"), SortOrder::default(), &SyntheticFs).unwrap();
    if folders == Folders::Open {
        for row in tree.visible_rows() {
            tree.expand(row.id, &SyntheticFs).unwrap();
        }
    }

    tree
}

pub fn entry(name: &str, kind: EntryKind, len: u64, modified: Option<SystemTime>) -> DirEntry {
    DirEntry {
        name: OsString::from(name),
        kind,
        len,
        modified,
    }
}

pub fn file(name: &str, len: u64, age_secs: u64) -> DirEntry {
    entry(name, EntryKind::File, len, Some(ago(age_secs)))
}

pub fn dir(name: &str, age_secs: u64) -> DirEntry {
    entry(name, EntryKind::Dir, 0, Some(ago(age_secs)))
}

pub fn link(name: &str, text: &str, age_secs: u64) -> DirEntry {
    let kind = EntryKind::Symlink {
        link: PathBuf::from(text),
    };
    entry(name, kind, 0, Some(ago(age_secs)))
}

/// The fixed instant the fixture's ages count back from.
pub fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(NOW_MS)
}

/// [`now`] in epoch milliseconds, as an Activity's `at`.
pub const NOW_MS: u64 = 1_700_000_000_000;

fn ago(secs: u64) -> SystemTime {
    now() - Duration::from_secs(secs)
}

pub const ROOT: &str = "/work/agent-filetree";

/// A build three commits past its release.
pub const VERSION: Version = Version {
    number: "0.1.0",
    commit: Some("4f2a91c7d03be58a6c1f9e2457b80d3ac6e91f52"),
    described: Some("v0.1.0-3-g4f2a91c"),
};

/// An `Agent::Opencode` call by the root session `ses_a` at `ROOT`, its other fields empty.
pub fn activity(call_id: &str, kind: Kind, phase: Phase) -> Activity {
    Activity {
        agent: Agent::Opencode,
        session_id: "ses_a".into(),
        root_session_id: "ses_a".into(),
        parent_session_id: None,
        agent_id: None,
        agent_type: None,
        call_id: call_id.into(),
        tool: "tool".into(),
        kind,
        write_kind: None,
        git_action: None,
        commit: None,
        paths: Vec::new(),
        location: PathBuf::from(ROOT),
        commands: Vec::new(),
        phase,
        reason: None,
        error: None,
        truncated: None,
        at: 0,
    }
}

/// A line of a diff, `number` 0 for one that has none.
pub fn patch_line(kind: LineKind, number: usize, text: &str) -> PatchLine {
    PatchLine {
        kind,
        number: NonZeroUsize::new(number),
        text: Line::from(text.to_owned()),
        source: None,
    }
}

/// The event that shows root session `id`, running in `directory`.
pub fn shows(id: &str, directory: impl Into<PathBuf>) -> Followed {
    Followed::Target(Target {
        directory: directory.into(),
        session: Some(SessionIds {
            id: id.into(),
            root: id.into(),
        }),
        at: 0,
    })
}

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// A `/w` folder holding `files` files, `f000` onwards.
pub fn flat_fs(files: usize) -> MemFs {
    MemFs {
        dirs: HashMap::from([(
            PathBuf::from("/w"),
            (0..files)
                .map(|i| file(&format!("f{i:03}"), 1, 1))
                .collect(),
        )]),
        ..MemFs::default()
    }
}

/// The listings [`fixture`] is built from; `/work` and `docs` stay unread until a test
/// re-roots or expands.
pub fn fixture_fs() -> MemFs {
    let root = Path::new(ROOT);
    MemFs {
        dirs: HashMap::from([
            (
                root.parent().unwrap().to_path_buf(),
                vec![
                    dir("a-sibling", DAY),
                    dir("agent-filetree", 2 * HOUR),
                    dir("other", DAY),
                ],
            ),
            (root.join("docs"), vec![file("config.md", 1_200, 3 * DAY)]),
            (
                root.to_path_buf(),
                vec![
                    dir(".git", 5 * MINUTE),
                    dir("crates", 2 * HOUR),
                    dir("docs", 3 * DAY),
                    file("AGENTS.md", 2_400, 2 * 7 * DAY),
                    file("CLAUDE.md", 180, 3 * 30 * DAY),
                    file("README.md", 5_300, 2 * 365 * DAY),
                    file("a-file-name-longer-than-thirty-cells.txt", 12, 40 * MINUTE),
                    file("image.png", 2_300_000, 6 * DAY),
                    file("ignored.log", 88_000, 10),
                    file("modified.rs", 15_000, 20),
                    link("link-in-root", "README.md", 4 * HOUR),
                    link("link-out", "/etc/hosts", 9 * DAY),
                    link("link-broken", "missing.txt", 400 * DAY),
                ],
            ),
            (
                root.join("crates"),
                vec![dir("core", 2 * HOUR), file("Cargo.toml", 900, 5 * DAY)],
            ),
            (
                root.join("crates/core"),
                vec![
                    file("lib.rs", 42_000, 2 * HOUR),
                    file("CLAUDE.md", 600, 7 * DAY),
                ],
            ),
        ]),
        links: HashMap::from([
            (root.join("link-in-root"), Some(root.join("README.md"))),
            (root.join("link-out"), Some(PathBuf::from("/etc/hosts"))),
            (root.join("link-broken"), None),
        ]),
        ..MemFs::default()
    }
}

/// [`fixture_fs`], with a rule that ignores `docs`.
pub fn fs_ignoring_docs() -> MemFs {
    let mut fs = fixture_fs();
    fs.files
        .insert(Path::new(ROOT).join(".gitignore"), "docs/\n".into());

    fs
}

/// The settings `text` holds. Unless it says which names the tree hides, the tree hides none, so
/// the fixture's `.git` keeps its row.
pub fn sections(text: &str) -> Sections {
    let mut sections = crate::load_config(text).unwrap();
    if !text.contains("ignore") {
        sections.tree.ignore.clear();
    }
    sections
}

/// A small repo with every symlink state, both instruction-file cases, an ignored and a
/// modified file, and every scan state.
pub fn fixture() -> Tree {
    let root = Path::new(ROOT);
    let fs = fixture_fs();

    let mut tree = Tree::new(root, SortOrder::default(), &fs).unwrap();
    tree.expand(tree.find(Path::new("crates")).unwrap(), &fs)
        .unwrap();
    tree.expand(tree.find(Path::new("crates/core")).unwrap(), &fs)
        .unwrap();

    let still_scanning = [root.join("crates"), root.join("crates/core/lib.rs")];
    for job in tree.take_scan_requests() {
        if still_scanning.contains(&job.path) {
            continue;
        }
        let totals = scan_totals(job.path.strip_prefix(root).unwrap());
        tree.apply_scan(ScanDone {
            path: job.path,
            totals: Some(totals),
        });
    }

    tree.set_git_statuses(HashMap::from([
        (PathBuf::from("ignored.log"), GitStatus::Ignored),
        (PathBuf::from("modified.rs"), GitStatus::Modified),
    ]));
    tree
}

/// The fixture's scan results, spanning plain, `k` and `M` values; `image.png` counts no
/// lines, as the scanner reports for binary content.
fn scan_totals(path: &Path) -> Totals {
    let (bytes, lines) = match path.to_str().unwrap() {
        "crates/core" => (42_600, 1_200),
        "docs" => (3_000_000, 2_500_000),
        "image.png" => (2_300_000, 0),
        _ => (4_000, 100),
    };
    Totals { bytes, lines }
}

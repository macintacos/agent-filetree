use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::tree::{
    DirEntry, EXPAND_ALL_MAX_FOLDERS, EntryKind, Fs, GitStatus, Kind, NameFilter, NodeId, RealFs,
    Relisted, Row, RowKind, ScanDone, SortOrder, SymlinkTarget, Totals, Tree,
};
use nix::time::ClockId;

use crate::support::fixture_repo;

#[derive(Default)]
struct RecordingFs {
    calls: RefCell<Vec<PathBuf>>,
}

impl RecordingFs {
    fn names_dot_git(&self) -> bool {
        self.calls
            .borrow()
            .iter()
            .any(|p| p.components().any(|c| c.as_os_str() == ".git"))
    }
}

impl Fs for RecordingFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        self.calls.borrow_mut().push(dir.to_path_buf());
        RealFs.read_dir(dir)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        RealFs.canonicalize(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        RealFs.read_to_string(path)
    }
}

fn names(tree: &Tree) -> Vec<String> {
    tree.visible_rows()
        .iter()
        .map(|r| tree.node(r.id).name().to_string_lossy().into_owned())
        .collect()
}

fn id(tree: &Tree, path: &str) -> NodeId {
    tree.find(Path::new(path)).unwrap()
}

fn src_tree() -> (tempfile::TempDir, Tree, RecordingFs) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/a.rs"), "").unwrap();
    fs::write(dir.path().join("top.txt"), "").unwrap();
    let rec = RecordingFs::default();
    let tree = Tree::new(dir.path(), SortOrder::Name, &rec).unwrap();
    (dir, tree, rec)
}

/// [`src_tree`] with `src/inner` added, and `src` and `src/inner` expanded; also returns
/// `src`'s id.
fn inner_tree() -> (tempfile::TempDir, Tree, RecordingFs, NodeId) {
    let (dir, mut tree, rec) = src_tree();
    fs::create_dir(dir.path().join("src/inner")).unwrap();
    let src = id(&tree, "src");
    tree.expand(src, &rec).unwrap();
    tree.expand(id(&tree, "src/inner"), &rec).unwrap();
    (dir, tree, rec, src)
}

#[test]
fn expand_loads_children_lazily() {
    let (_dir, mut tree, rec) = src_tree();
    assert_eq!(rec.calls.borrow().len(), 1);

    let src = id(&tree, "src");
    tree.expand(src, &rec).unwrap();
    assert_eq!(rec.calls.borrow().len(), 2);
    assert!(rec.calls.borrow()[1].ends_with("src"));
}

#[test]
fn parent_names_the_containing_folder() {
    let (_dir, mut tree, rec) = src_tree();
    let src = id(&tree, "src");
    tree.expand(src, &rec).unwrap();

    assert_eq!(tree.parent(id(&tree, "src/a.rs")), Some(src));
    let root = tree.parent(src).unwrap();
    assert_ne!(root, src);
    assert_eq!(tree.parent(root), None);
}

#[test]
fn sort_reports_the_current_order() {
    let (_dir, mut tree, _rec) = src_tree();

    tree.set_sort(SortOrder::Modified);

    assert_eq!(tree.sort(), SortOrder::Modified);
}

#[test]
fn has_open_folder_says_whether_any_folder_shows_its_children() {
    let (dir, mut tree, rec, src) = inner_tree();
    assert!(tree.has_open_folder());

    tree.collapse(src);
    assert!(tree.node(id(&tree, "src/inner")).is_expanded());
    assert!(!tree.has_open_folder());

    tree.expand_all(&rec).unwrap();
    assert!(tree.has_open_folder());

    tree.collapse_all();
    assert!(!tree.has_open_folder());

    tree.reveal(Path::new("src/a.rs"), &rec).unwrap();
    assert!(tree.has_open_folder());

    fs::remove_dir_all(dir.path().join("src")).unwrap();
    tree.relist(dir.path(), &rec).unwrap();
    assert!(!tree.has_open_folder());
}

#[test]
fn collapse_hides_children_and_reexpanding_lists_them_again() {
    let (_dir, mut tree, rec) = src_tree();
    let src = id(&tree, "src");
    tree.expand(src, &rec).unwrap();
    assert_eq!(names(&tree), ["src", "a.rs", "top.txt"]);

    tree.collapse(src);
    assert_eq!(names(&tree), ["src", "top.txt"]);

    tree.expand(src, &rec).unwrap();
    assert_eq!(names(&tree), ["src", "a.rs", "top.txt"]);
    assert_eq!(rec.calls.borrow().len(), 3);
}

#[test]
fn relist_lists_a_new_file_and_drops_a_deleted_one() {
    let (dir, mut tree, rec) = src_tree();
    tree.expand(id(&tree, "src"), &rec).unwrap();
    fs::write(dir.path().join("src/b.rs"), "").unwrap();
    fs::remove_file(dir.path().join("src/a.rs")).unwrap();

    assert_eq!(
        tree.relist(Path::new("src"), &rec).unwrap(),
        Relisted::Entries
    );
    assert_eq!(names(&tree), ["src", "b.rs", "top.txt"]);

    fs::write(dir.path().join("new.txt"), "").unwrap();
    assert_eq!(tree.relist(dir.path(), &rec).unwrap(), Relisted::Entries);
    assert!(names(&tree).contains(&"new.txt".to_owned()));
}

#[test]
fn relist_keeps_a_folders_node_and_its_expansion() {
    let (dir, mut tree, rec, _src) = inner_tree();
    let inner = id(&tree, "src/inner");
    fs::write(dir.path().join("src/z.rs"), "").unwrap();

    tree.relist(Path::new("src"), &rec).unwrap();

    assert_eq!(id(&tree, "src/inner"), inner);
    assert!(tree.node(inner).is_expanded());
}

#[test]
fn relist_says_what_changed_in_the_listing() {
    let (dir, mut tree, rec) = src_tree();
    tree.expand(id(&tree, "src"), &rec).unwrap();

    assert_eq!(
        tree.relist(Path::new("src"), &rec).unwrap(),
        Relisted::Unchanged
    );

    fs::write(dir.path().join("src/a.rs"), "longer than it was").unwrap();
    assert_eq!(
        tree.relist(Path::new("src"), &rec).unwrap(),
        Relisted::Details
    );

    fs::write(dir.path().join("src/b.rs"), "").unwrap();
    assert_eq!(
        tree.relist(Path::new("src"), &rec).unwrap(),
        Relisted::Entries
    );
}

#[test]
fn relist_skips_a_collapsed_folder_and_one_below_it() {
    let (_dir, mut tree, rec, src) = inner_tree();
    tree.collapse(src);
    let listings = rec.calls.borrow().len();

    assert_eq!(
        tree.relist(Path::new("src"), &rec).unwrap(),
        Relisted::Unchanged
    );
    assert_eq!(
        tree.relist(Path::new("src/inner"), &rec).unwrap(),
        Relisted::Unchanged
    );
    assert_eq!(rec.calls.borrow().len(), listings);
}

#[test]
fn relist_rescans_only_what_changed() {
    let (dir, mut tree, rec) = src_tree();
    tree.expand(id(&tree, "src"), &rec).unwrap();
    for job in tree.take_scan_requests() {
        tree.apply_scan(ScanDone {
            path: job.path,
            totals: Some(Totals { bytes: 0, lines: 0 }),
        });
    }
    fs::write(dir.path().join("src/a.rs"), "changed").unwrap();

    tree.relist(Path::new("src"), &rec).unwrap();

    let mut paths: Vec<PathBuf> = tree
        .take_scan_requests()
        .into_iter()
        .map(|job| job.path)
        .collect();
    paths.sort();
    assert_eq!(paths, [dir.path().join("src"), dir.path().join("src/a.rs")]);
}

#[test]
fn relist_replaces_a_file_that_became_a_folder() {
    let (dir, mut tree, rec) = src_tree();
    let file = id(&tree, "top.txt");
    fs::remove_file(dir.path().join("top.txt")).unwrap();
    fs::create_dir(dir.path().join("top.txt")).unwrap();

    tree.relist(dir.path(), &rec).unwrap();

    let folder = id(&tree, "top.txt");
    assert_ne!(folder, file);
    assert_eq!(tree.node(folder).kind(), &Kind::Dir);
}

#[test]
fn reexpanding_lists_a_folder_and_its_expanded_folders_again() {
    let (dir, mut tree, rec, src) = inner_tree();
    tree.collapse(src);
    fs::write(dir.path().join("src/b.rs"), "").unwrap();
    fs::write(dir.path().join("src/inner/c.rs"), "").unwrap();

    tree.expand(src, &rec).unwrap();

    let shown = names(&tree);
    assert!(shown.contains(&"b.rs".to_owned()));
    assert!(shown.contains(&"c.rs".to_owned()));
}

#[test]
fn shown_folders_are_the_root_and_expanded_folders_below_expanded_ones() {
    let (_dir, mut tree, _rec, src) = inner_tree();
    let root = tree.root().to_path_buf();

    assert_eq!(
        tree.shown_folders(),
        BTreeSet::from([root.clone(), root.join("src"), root.join("src/inner")])
    );

    tree.collapse(src);
    assert_eq!(tree.shown_folders(), BTreeSet::from([root]));
}

#[test]
fn dot_git_starts_collapsed_and_unloaded() {
    let repo = fixture_repo();
    let rec = RecordingFs::default();
    let tree = Tree::new(repo.path(), SortOrder::Name, &rec).unwrap();

    assert!(names(&tree).contains(&".git".to_owned()));
    assert!(!tree.node(id(&tree, ".git")).is_expanded());
    assert!(!rec.names_dot_git());
}

#[test]
fn sort_by_name_puts_directories_first() {
    let dir = tempfile::tempdir().unwrap();
    for f in ["b.txt", "A.txt", "c.txt"] {
        fs::write(dir.path().join(f), "").unwrap();
    }
    for d in ["Zeta", "alpha"] {
        fs::create_dir(dir.path().join(d)).unwrap();
    }
    let tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    assert_eq!(names(&tree), ["alpha", "Zeta", "A.txt", "b.txt", "c.txt"]);
}

#[test]
fn sort_by_modified_puts_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    for (name, secs) in [("old.txt", 0), ("new.txt", 200), ("mid.txt", 100)] {
        let f = File::create(dir.path().join(name)).unwrap();
        f.set_modified(base + Duration::from_secs(secs)).unwrap();
    }
    fs::create_dir(dir.path().join("dir")).unwrap();
    let tree = Tree::new(dir.path(), SortOrder::Modified, &RealFs).unwrap();
    assert_eq!(names(&tree), ["dir", "new.txt", "mid.txt", "old.txt"]);
}

#[test]
fn sort_by_git_status_ranks_conflicts_first() {
    let dir = tempfile::tempdir().unwrap();
    for f in ["plain", "ign", "mod_b", "mod_a", "conf", "untr", "add"] {
        fs::write(dir.path().join(f), "").unwrap();
    }
    let mut tree = Tree::new(dir.path(), SortOrder::GitStatus, &RealFs).unwrap();
    tree.set_git_statuses(HashMap::from([
        (PathBuf::from("ign"), GitStatus::Ignored),
        (PathBuf::from("mod_b"), GitStatus::Modified),
        (PathBuf::from("mod_a"), GitStatus::Modified),
        (PathBuf::from("conf"), GitStatus::Conflicted),
        (PathBuf::from("untr"), GitStatus::Untracked),
        (PathBuf::from("add"), GitStatus::Added),
    ]));
    assert_eq!(
        names(&tree),
        ["conf", "mod_a", "mod_b", "add", "untr", "plain", "ign"]
    );
}

#[test]
fn ignored_rows_and_their_descendants_are_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("build")).unwrap();
    fs::write(dir.path().join("build/out.o"), "").unwrap();
    fs::write(dir.path().join("sibling"), "").unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.set_git_statuses(HashMap::from([(
        PathBuf::from("build"),
        GitStatus::Ignored,
    )]));
    tree.expand(id(&tree, "build"), &RealFs).unwrap();

    let dimmed: Vec<(String, bool)> = tree
        .visible_rows()
        .iter()
        .map(|r| {
            (
                tree.node(r.id).name().to_string_lossy().into_owned(),
                r.dimmed,
            )
        })
        .collect();
    assert_eq!(
        dimmed,
        [
            ("build".to_owned(), true),
            ("out.o".to_owned(), true),
            ("sibling".to_owned(), false)
        ]
    );
}

#[test]
fn reveal_expands_ancestors_and_returns_row_index() {
    let repo = fixture_repo();
    let mut tree = Tree::new(repo.path(), SortOrder::Name, &RealFs).unwrap();

    let index = tree
        .reveal(Path::new("src/main.rs"), &RealFs)
        .unwrap()
        .unwrap();
    let rows = tree.visible_rows();
    assert_eq!(tree.path(rows[index].id), tree.root().join("src/main.rs"));
    assert!(tree.node(id(&tree, "src")).is_expanded());

    tree.collapse_all();
    let index = tree
        .reveal(&repo.path().join("src/main.rs"), &RealFs)
        .unwrap()
        .unwrap();
    let rows = tree.visible_rows();
    assert_eq!(tree.node(rows[index].id).name(), OsStr::new("main.rs"));
}

#[test]
fn reveal_of_missing_path_is_none() {
    let repo = fixture_repo();
    let mut tree = Tree::new(repo.path(), SortOrder::Name, &RealFs).unwrap();
    for path in [
        "nope.txt",
        "src/nope.rs",
        "README.md/x",
        "link-good/x",
        "/elsewhere/a",
    ] {
        assert_eq!(
            tree.reveal(Path::new(path), &RealFs).unwrap(),
            None,
            "{path}"
        );
    }
}

#[test]
fn symlinks_are_in_root_out_of_root_or_broken() {
    let repo = fixture_repo();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), repo.path().join("link-outside")).unwrap();
    let mut tree = Tree::new(repo.path(), SortOrder::Name, &RealFs).unwrap();

    let target = |tree: &Tree, path: &str| match tree.node(id(tree, path)).kind() {
        Kind::Symlink { target, .. } => *target,
        other => panic!("{path} is {other:?}"),
    };
    assert_eq!(target(&tree, "link-good"), SymlinkTarget::InRoot);
    assert_eq!(target(&tree, "link-outside"), SymlinkTarget::OutOfRoot);
    assert_eq!(target(&tree, "link-broken"), SymlinkTarget::Broken);

    let outside_link = id(&tree, "link-outside");
    tree.expand(outside_link, &RealFs).unwrap();
    assert!(!tree.node(outside_link).is_expanded());
}

#[test]
fn expand_all_stops_at_three_levels() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b/c/d/e")).unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand_all(&RealFs).unwrap();

    for path in ["a", "a/b", "a/b/c"] {
        assert!(tree.node(id(&tree, path)).is_expanded(), "{path}");
    }
    assert!(!tree.node(id(&tree, "a/b/c/d")).is_expanded());
    assert_eq!(names(&tree), ["a", "b", "c", "d"]);
}

#[test]
fn expand_all_stops_at_150_folders() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..160 {
        fs::create_dir_all(dir.path().join(format!("f{i:03}/sub"))).unwrap();
    }
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand_all(&RealFs).unwrap();

    let expanded = tree
        .visible_rows()
        .iter()
        .filter(|r| tree.node(r.id).is_expanded())
        .count();
    assert_eq!(expanded, EXPAND_ALL_MAX_FOLDERS);
}

#[test]
fn expand_all_skips_dot_git() {
    let repo = fixture_repo();
    let rec = RecordingFs::default();
    let mut tree = Tree::new(repo.path(), SortOrder::Name, &rec).unwrap();
    tree.expand_all(&rec).unwrap();

    assert!(!tree.node(id(&tree, ".git")).is_expanded());
    assert!(tree.node(id(&tree, "src")).is_expanded());
    assert!(!rec.names_dot_git());
}

#[test]
fn collapse_all_collapses_every_folder() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b/c")).unwrap();
    fs::create_dir_all(dir.path().join("x/y")).unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand_all(&RealFs).unwrap();
    tree.collapse_all();

    for path in ["a", "a/b", "a/b/c", "x", "x/y"] {
        assert!(!tree.node(id(&tree, path)).is_expanded(), "{path}");
    }
    assert!(tree.visible_rows().iter().all(|r| r.depth == 0));
    assert_eq!(names(&tree), ["a", "x"]);
}

/// Fails to list any folder named `failing`.
struct FailingFs<'a> {
    failing: &'a str,
}

impl Fs for FailingFs<'_> {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        if dir.ends_with(self.failing) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        RealFs.read_dir(dir)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        RealFs.canonicalize(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        RealFs.read_to_string(path)
    }
}

#[test]
fn expand_all_carries_on_past_a_folder_that_fails_to_list() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/inner")).unwrap();
    fs::create_dir_all(dir.path().join("b/inner")).unwrap();
    let failing = FailingFs { failing: "a" };
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &failing).unwrap();

    let err = tree.expand_all(&failing).unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(!tree.node(id(&tree, "a")).is_expanded());
    assert!(tree.node(id(&tree, "b")).is_expanded());
    assert!(tree.node(id(&tree, "b/inner")).is_expanded());
}

#[test]
fn revealing_through_a_reexpanded_folder_lists_past_a_folder_below_that_fails() {
    let (dir, mut tree, rec, src) = inner_tree();
    fs::create_dir(dir.path().join("src/other")).unwrap();
    tree.relist(Path::new("src"), &rec).unwrap();
    tree.expand(id(&tree, "src/other"), &rec).unwrap();
    tree.collapse(src);
    fs::write(dir.path().join("src/inner/c.rs"), "").unwrap();
    fs::write(dir.path().join("src/other/d.rs"), "").unwrap();
    let failing = FailingFs { failing: "inner" };

    let row = tree.reveal(&dir.path().join("src/other/d.rs"), &failing);

    assert!(row.unwrap().is_some());
    assert!(tree.node(src).is_expanded());
    let shown = names(&tree);
    assert!(!shown.contains(&"c.rs".to_owned()));
    assert!(shown.contains(&"d.rs".to_owned()));
}

#[test]
fn expand_error_leaves_folder_collapsed_and_retries_on_next_expand() {
    let (dir, mut tree, rec) = src_tree();
    let src = id(&tree, "src");
    fs::remove_file(dir.path().join("src/a.rs")).unwrap();
    fs::remove_dir(dir.path().join("src")).unwrap();

    assert_eq!(
        tree.expand(src, &rec).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert!(!tree.node(src).is_expanded());

    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/b.rs"), "").unwrap();
    tree.expand(src, &rec).unwrap();
    assert_eq!(names(&tree), ["src", "b.rs", "top.txt"]);
}

#[test]
fn set_sort_resorts_loaded_folders() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    for (name, secs) in [("a.txt", 0), ("b.txt", 100)] {
        let f = File::create(dir.path().join("sub").join(name)).unwrap();
        f.set_modified(base + Duration::from_secs(secs)).unwrap();
    }
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand(id(&tree, "sub"), &RealFs).unwrap();
    assert_eq!(names(&tree), ["sub", "a.txt", "b.txt"]);

    tree.set_sort(SortOrder::Modified);

    assert_eq!(names(&tree), ["sub", "b.txt", "a.txt"]);
}

#[test]
fn reveal_and_find_accept_paths_under_the_canonical_root() {
    let repo = fixture_repo();
    let canonical = fs::canonicalize(repo.path()).unwrap();
    if canonical == repo.path() {
        return;
    }
    let mut tree = Tree::new(repo.path(), SortOrder::Name, &RealFs).unwrap();
    let main_rs = canonical.join("src/main.rs");

    let index = tree.reveal(&main_rs, &RealFs).unwrap().unwrap();

    let rows = tree.visible_rows();
    assert_eq!(tree.find(&main_rs), Some(rows[index].id));
    assert_eq!(tree.node(rows[index].id).name(), OsStr::new("main.rs"));
}

#[test]
fn reaches_only_paths_under_the_roots_folders() {
    let (dir, _, _) = src_tree();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), dir.path().join("link")).unwrap();
    let tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    let root = dir.path();

    for (path, expected) in [
        (root.join("top.txt"), true),
        (root.join("missing.txt"), true),
        (root.join("missing/deeper.txt"), true),
        (root.join("src/a.rs"), true),
        (root.join("link"), true),
        (root.join("link/x"), false),
        (root.join("top.txt/x"), false),
        (root.to_path_buf(), false),
        (outside.path().join("x"), false),
        (root.join("../x"), false),
    ] {
        assert_eq!(tree.reaches(&path), expected, "{}", path.display());
    }
}

#[test]
fn collapse_all_cancels_scans_below_depth_0_only() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b")).unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand(id(&tree, "a"), &RealFs).unwrap();
    let jobs = tree.take_scan_requests();
    let cancelled = |name: &str| {
        jobs.iter()
            .find(|job| job.path.ends_with(name))
            .unwrap()
            .cancel
            .is_cancelled()
    };

    tree.collapse_all();

    assert!(cancelled("a/b"));
    assert!(!cancelled("a"));
}

struct SyntheticFs;

impl Fs for SyntheticFs {
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        let entry = |name: String, kind| DirEntry {
            name: OsString::from(name),
            kind,
            len: 0,
            modified: None,
        };
        Ok(if dir == Path::new("/synthetic") {
            (0..100)
                .map(|i| entry(format!("d{i:03}"), EntryKind::Dir))
                .collect()
        } else {
            (0..199)
                .map(|i| entry(format!("f{i:03}"), EntryKind::File))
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

#[test]
fn row_order_follows_each_folders_sort() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("b_dir")).unwrap();
    fs::create_dir_all(root.join("c_dir")).unwrap();
    for file in ["b_dir/inner.txt", "a.txt", "c_dir/Z.txt", "c_dir/a.txt"] {
        fs::write(root.join(file), "").unwrap();
    }
    let mut tree = Tree::new(root, SortOrder::Name, &RealFs).unwrap();
    tree.expand(id(&tree, "b_dir"), &RealFs).unwrap();
    let order = |a: &str, b: &str| tree.row_order(Path::new(a), Path::new(b));

    assert_eq!(order("b_dir", "a.txt"), Ordering::Less);
    assert_eq!(order("b_dir", "b_dir/inner.txt"), Ordering::Less);
    assert_eq!(order("c_dir/Z.txt", "c_dir/a.txt"), Ordering::Greater);
    assert_eq!(order("/elsewhere/x", "a.txt"), Ordering::Greater);
}

#[test]
fn row_order_puts_a_name_its_listed_folder_lacks_after_that_folders_rows() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("zdir")).unwrap();
    fs::write(root.join("a.txt"), "").unwrap();
    let tree = Tree::new(root, SortOrder::Name, &RealFs).unwrap();
    let order = |a: &str, b: &str| tree.row_order(Path::new(a), Path::new(b));

    assert_eq!(order("zdir", "a.txt"), Ordering::Less);
    assert_eq!(order("a.txt", "b.txt"), Ordering::Less);
    assert_eq!(order("zdir", "b.txt"), Ordering::Less);
}

fn docs_tree() -> (tempfile::TempDir, Tree) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("docs/zz")).unwrap();
    for file in ["docs/config.md", "docs/zz/config-old.md"] {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    (dir, tree)
}

#[test]
fn load_ancestors_lists_the_folders_above_a_path_without_expanding_them() {
    let (_dir, mut tree) = docs_tree();
    let rows = tree.visible_rows();

    assert!(
        tree.load_ancestors(Path::new("docs/zz/config-old.md"), &RealFs)
            .unwrap()
    );

    assert_eq!(tree.visible_rows(), rows);
    let order = tree.row_order(
        Path::new("docs/zz/config-old.md"),
        Path::new("docs/config.md"),
    );
    assert_eq!(order, Ordering::Less);
    assert!(
        !tree
            .load_ancestors(Path::new("docs/zz/config-old.md"), &RealFs)
            .unwrap()
    );
}

#[test]
fn load_ancestors_stops_at_a_missing_component() {
    let (_dir, mut tree) = docs_tree();

    assert!(
        tree.load_ancestors(Path::new("docs/gone/x/y"), &RealFs)
            .unwrap()
    );

    assert!(tree.find(Path::new("docs/config.md")).is_some());
    assert!(
        !tree
            .load_ancestors(Path::new("docs/gone/x/y"), &RealFs)
            .unwrap()
    );
}

#[test]
fn flattening_20000_visible_rows_takes_under_5ms() {
    let mut tree = Tree::new(Path::new("/synthetic"), SortOrder::Name, &SyntheticFs).unwrap();
    for row in tree.visible_rows() {
        tree.expand(row.id, &SyntheticFs).unwrap();
    }
    let rows = tree.visible_rows();
    assert_eq!(rows.len(), 20_000);

    // The thread's own time, which other work on the machine doesn't add to.
    let cpu_time = || Duration::from(ClockId::CLOCK_THREAD_CPUTIME_ID.now().unwrap());
    let fastest = (0..5)
        .map(|_| {
            let start = cpu_time();
            let rows = tree.visible_rows();
            let took = cpu_time().checked_sub(start).unwrap();
            assert_eq!(rows.len(), 20_000);
            took
        })
        .min()
        .unwrap();
    assert!(fastest < Duration::from_millis(5), "{fastest:?}");
}

fn ghost_tree() -> (tempfile::TempDir, Tree) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("folder")).unwrap();
    fs::create_dir(dir.path().join("sibling")).unwrap();
    fs::write(dir.path().join("folder/a"), "").unwrap();
    fs::write(dir.path().join("folder/c"), "").unwrap();
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand(id(&tree, "folder"), &RealFs).unwrap();
    (dir, tree)
}

fn row_names(tree: &Tree, rows: &[Row]) -> Vec<(String, usize, bool)> {
    rows.iter()
        .map(|r| {
            let name = tree.node(r.id).name().to_string_lossy().into_owned();
            (name, r.depth, r.is_ghost())
        })
        .collect()
}

#[test]
fn a_deleted_file_trails_its_folder_as_a_ghost_row() {
    let (dir, mut tree) = ghost_tree();

    let deleted = [dir.path().join("gone.txt"), dir.path().join("folder/b")];
    let rows = tree.rows_with_ghosts(deleted.iter().map(PathBuf::as_path));

    let row = |n: &str, d, g| (n.to_owned(), d, g);
    assert_eq!(
        row_names(&tree, &rows),
        [
            row("folder", 0, false),
            row("a", 1, false),
            row("c", 1, false),
            row("b", 1, true),
            row("sibling", 0, false),
            row("gone.txt", 0, true),
        ]
    );
}

#[test]
fn a_ghost_under_a_collapsed_folder_has_no_row() {
    let (dir, mut tree) = ghost_tree();

    let deleted = dir.path().join("sibling/x");
    let rows = tree.rows_with_ghosts([deleted.as_path()]);

    assert_eq!(rows.len(), tree.visible_rows().len());
}

#[test]
fn a_file_back_on_disk_is_not_a_ghost() {
    let (dir, mut tree) = ghost_tree();

    let back = dir.path().join("folder/a");
    let rows = tree.rows_with_ghosts([back.as_path()]);

    let rows_named_a: Vec<_> = row_names(&tree, &rows)
        .into_iter()
        .filter(|(name, ..)| name == "a")
        .collect();
    assert_eq!(rows_named_a, [("a".to_owned(), 1, false)]);
}

#[test]
fn a_ghost_keeps_its_node_across_refreshes() {
    let (dir, mut tree) = ghost_tree();
    let deleted = dir.path().join("folder/b");
    let ghost_id = |rows: Vec<Row>| rows.into_iter().find(Row::is_ghost).unwrap().id;

    let first = ghost_id(tree.rows_with_ghosts([deleted.as_path()]));
    let second = ghost_id(tree.rows_with_ghosts([deleted.as_path()]));

    assert_eq!(first, second);
    assert_eq!(tree.path(first), deleted);
    assert_eq!(tree.find(&deleted), None);
}

#[test]
fn a_path_outside_the_root_is_no_ghost() {
    let (_dir, mut tree) = ghost_tree();
    let outside = tempfile::tempdir().unwrap();

    let deleted = outside.path().join("b");
    let rows = tree.rows_with_ghosts([deleted.as_path()]);

    assert!(!rows.iter().any(Row::is_ghost));
}

#[test]
fn an_expanded_folder_under_a_collapsed_one_shows_no_ghost() {
    let (dir, mut tree) = ghost_tree();
    fs::create_dir(dir.path().join("folder/sub")).unwrap();
    tree.relist(Path::new("folder"), &RealFs).unwrap();
    tree.expand(id(&tree, "folder/sub"), &RealFs).unwrap();
    tree.collapse(id(&tree, "folder"));

    let deleted = dir.path().join("folder/sub/x");
    let rows = tree.rows_with_ghosts([deleted.as_path()]);

    assert!(!rows.iter().any(Row::is_ghost));
}

#[test]
fn ghosts_in_nested_folders_each_trail_their_own_folders_rows() {
    let (dir, mut tree) = ghost_tree();
    fs::create_dir(dir.path().join("folder/sub")).unwrap();
    fs::write(dir.path().join("folder/sub/y"), "").unwrap();
    fs::remove_file(dir.path().join("folder/a")).unwrap();
    fs::remove_file(dir.path().join("folder/c")).unwrap();
    tree.relist(Path::new("folder"), &RealFs).unwrap();
    tree.expand(id(&tree, "folder/sub"), &RealFs).unwrap();

    let deleted = [dir.path().join("folder/b"), dir.path().join("folder/sub/x")];
    let rows = tree.rows_with_ghosts(deleted.iter().map(PathBuf::as_path));

    let row = |n: &str, d, g| (n.to_owned(), d, g);
    assert_eq!(
        row_names(&tree, &rows),
        [
            row("folder", 0, false),
            row("sub", 1, false),
            row("y", 2, false),
            row("x", 2, true),
            row("b", 1, true),
            row("sibling", 0, false),
        ]
    );
}

#[test]
fn a_ghost_follows_its_folder_when_the_folder_is_listed_anew() {
    let (dir, mut tree) = ghost_tree();
    let deleted = dir.path().join("folder/b");
    let ghost = tree
        .rows_with_ghosts([deleted.as_path()])
        .into_iter()
        .find(Row::is_ghost)
        .unwrap()
        .id;
    fs::rename(dir.path().join("folder"), dir.path().join("moved")).unwrap();
    tree.relist(dir.path(), &RealFs).unwrap();
    fs::rename(dir.path().join("moved"), dir.path().join("folder")).unwrap();
    tree.relist(dir.path(), &RealFs).unwrap();
    let folder = id(&tree, "folder");
    tree.expand(folder, &RealFs).unwrap();

    tree.rows_with_ghosts([deleted.as_path()]);

    assert_eq!(tree.parent(ghost), Some(folder));
}

fn hide_dotfiles() -> NameFilter {
    NameFilter {
        hides_dotfiles: true,
        hidden_names: Vec::new(),
    }
}

fn hide_names(names: &[&str]) -> NameFilter {
    NameFilter {
        hides_dotfiles: false,
        hidden_names: names.iter().map(|&name| name.to_owned()).collect(),
    }
}

/// `.config/a/b`, `src/.env`, `src/lib.rs`, `src/vendor/x` and `top.txt`, every folder closed.
fn dotfile_tree() -> (tempfile::TempDir, Tree) {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".config/a")).unwrap();
    fs::create_dir_all(dir.path().join("src/vendor")).unwrap();
    for file in [
        ".config/a/b",
        "src/.env",
        "src/lib.rs",
        "src/vendor/x",
        "top.txt",
    ] {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    (dir, tree)
}

#[test]
fn hidden_names_leave_the_rows_at_any_depth_and_come_back_with_their_folds() {
    let (_dir, mut tree) = dotfile_tree();
    tree.expand_all(&RealFs).unwrap();
    let all = tree.visible_rows();
    assert_eq!(all.len(), 9);

    tree.set_name_filter(NameFilter {
        hides_dotfiles: true,
        hidden_names: vec!["vendor".to_owned()],
    });
    assert_eq!(names(&tree), ["src", "lib.rs", "top.txt"]);

    tree.set_name_filter(NameFilter::default());
    assert_eq!(tree.visible_rows(), all);
}

#[test]
fn a_listed_name_hides_only_its_exact_match() {
    let dir = tempfile::tempdir().unwrap();
    // `target` and `Target` are one entry on a case-insensitive file system, so they sit apart.
    for folder in ["target", "targets", "sub/Target"] {
        fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.expand(id(&tree, "sub"), &RealFs).unwrap();

    tree.set_name_filter(hide_names(&["target"]));

    assert_eq!(names(&tree), ["sub", "Target", "targets"]);
}

#[test]
fn a_root_inside_a_dot_folder_lists_its_files_with_dotfiles_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(".config/app");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("settings.toml"), "").unwrap();
    let mut tree = Tree::new(&root, SortOrder::Name, &RealFs).unwrap();

    tree.set_name_filter(hide_dotfiles());

    assert_eq!(names(&tree), ["settings.toml"]);
    let revealed = tree.reveal(&root.join("settings.toml"), &RealFs).unwrap();
    assert_eq!(revealed, Some(0));
}

#[test]
fn hides_judges_only_the_names_below_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(".dots");
    fs::create_dir(&root).unwrap();
    let mut tree = Tree::new(&root, SortOrder::Name, &RealFs).unwrap();
    tree.set_name_filter(hide_dotfiles());

    for (path, expected) in [
        (root.join(".env"), true),
        (root.join(".git/config"), true),
        (root.join("src/.env"), true),
        (PathBuf::from("src/.env"), true),
        (root.join("src/a.rs"), false),
        (root.clone(), false),
        (dir.path().join(".env"), false),
        (root.join("../.env"), false),
    ] {
        assert_eq!(tree.hides(&path), expected, "{}", path.display());
    }
}

#[test]
fn a_hidden_name_gets_a_ghost_row_only_when_shown_and_deleted() {
    let (dir, mut tree) = dotfile_tree();
    tree.expand(id(&tree, "src"), &RealFs).unwrap();
    let given = [dir.path().join("src/.gone"), dir.path().join("src/.env")];
    let ghosts = |tree: &mut Tree| {
        let rows = tree.rows_with_ghosts(given.iter().map(PathBuf::as_path));
        row_names(tree, &rows)
            .into_iter()
            .filter_map(|(name, _, ghost)| ghost.then_some(name))
            .collect::<Vec<_>>()
    };

    tree.set_name_filter(hide_dotfiles());
    assert_eq!(ghosts(&mut tree), Vec::<String>::new());

    tree.set_name_filter(NameFilter::default());
    assert_eq!(ghosts(&mut tree), [".gone"]);
}

#[test]
fn reveal_of_a_hidden_path_is_none_and_opens_no_folder() {
    let (_dir, mut tree) = dotfile_tree();
    tree.set_name_filter(hide_dotfiles());

    for path in ["src/.env", ".config/a/b"] {
        let revealed = tree.reveal(Path::new(path), &RealFs).unwrap();

        assert_eq!(revealed, None, "{path}");
        assert_eq!(
            tree.shown_folders(),
            BTreeSet::from([tree.root().to_path_buf()]),
            "{path}"
        );
    }
}

#[test]
fn expand_all_opens_every_shown_folder_beside_hidden_ones() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..10 {
        fs::create_dir(dir.path().join(format!(".h{i}"))).unwrap();
    }
    for i in 0..EXPAND_ALL_MAX_FOLDERS {
        fs::create_dir(dir.path().join(format!("f{i:03}"))).unwrap();
    }
    let mut tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();
    tree.set_name_filter(hide_dotfiles());

    tree.expand_all(&RealFs).unwrap();

    tree.set_name_filter(NameFilter::default());
    let rows = tree.visible_rows();
    assert_eq!(rows.len(), 160);
    for row in rows {
        let node = tree.node(row.id);
        let hidden = node.name().to_string_lossy().starts_with('.');
        assert_eq!(node.is_expanded(), !hidden, "{}", node.name().display());
    }
}

#[test]
fn has_open_folder_ignores_a_hidden_open_folder() {
    let (_dir, mut tree) = dotfile_tree();
    tree.expand(id(&tree, ".config"), &RealFs).unwrap();
    assert!(tree.has_open_folder());

    tree.set_name_filter(hide_dotfiles());

    assert!(!tree.has_open_folder());
}

#[test]
fn hidden_files_and_folders_are_not_scanned() {
    let (dir, mut tree) = dotfile_tree();
    tree.expand_all(&RealFs).unwrap();
    tree.set_name_filter(NameFilter {
        hides_dotfiles: true,
        hidden_names: vec!["vendor".to_owned()],
    });

    let mut paths: Vec<PathBuf> = tree
        .take_scan_requests()
        .into_iter()
        .map(|job| job.path)
        .collect();

    paths.sort();
    assert_eq!(
        paths,
        ["src", "src/lib.rs", "top.txt"].map(|path| dir.path().join(path))
    );
}

/// Files in two crates, for [`Tree::sift`].
fn crates_tree() -> (tempfile::TempDir, Tree) {
    let dir = tempfile::tempdir().unwrap();
    for file in [
        "crates/app/Cargo.toml",
        "crates/app/src/ui/feed.rs",
        "crates/app/src/ui/rail.rs",
        "crates/app/src/ui/tree.rs",
        "crates/app/src/main.rs",
        "crates/core/src/lib.rs",
        "crates/core/src/store.rs",
        "docs/guide.md",
        "README.md",
    ] {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let tree = Tree::new(dir.path(), SortOrder::Name, &RealFs).unwrap();

    (dir, tree)
}

fn sift(tree: &mut Tree, path: &str) {
    tree.sift(Path::new(path), &RealFs).unwrap();
}

/// Each row's indent and name, a row for what a folder leaves out as `<count> more`.
fn outline(tree: &Tree) -> Vec<String> {
    tree.visible_rows()
        .iter()
        .map(|row| {
            let text = match row.kind {
                RowKind::Rest(count) => format!("{count} more"),
                _ => tree.row_name(row).to_string_lossy().into_owned(),
            };
            format!("{}{text}", "  ".repeat(row.depth))
        })
        .collect()
}

#[test]
fn a_sifted_folder_shows_the_file_and_counts_the_rest() {
    let (_dir, mut tree) = crates_tree();

    sift(&mut tree, "crates/app/src/ui/rail.rs");
    assert_eq!(
        outline(&tree),
        [
            "crates/app/src/ui",
            "  rail.rs",
            "  2 more",
            "docs",
            "README.md"
        ]
    );

    sift(&mut tree, "crates/app/src/ui/feed.rs");
    sift(&mut tree, "crates/app/src/ui/tree.rs");
    assert_eq!(
        outline(&tree),
        [
            "crates/app/src/ui",
            "  feed.rs",
            "  rail.rs",
            "  tree.rs",
            "docs",
            "README.md"
        ]
    );
}

#[test]
fn sifted_folders_share_a_row_down_to_where_their_files_part() {
    let (_dir, mut tree) = crates_tree();

    sift(&mut tree, "crates/app/src/ui/rail.rs");
    sift(&mut tree, "crates/app/src/main.rs");
    assert_eq!(
        outline(&tree),
        [
            "crates/app/src",
            "  ui",
            "    rail.rs",
            "    2 more",
            "  main.rs",
            "docs",
            "README.md"
        ]
    );

    sift(&mut tree, "crates/core/src/lib.rs");
    assert_eq!(
        outline(&tree),
        [
            "crates",
            "  app/src",
            "    ui",
            "      rail.rs",
            "      2 more",
            "    main.rs",
            "  core/src",
            "    lib.rs",
            "    1 more",
            "docs",
            "README.md"
        ]
    );
}

#[test]
fn opening_a_sifted_folder_shows_all_of_it_and_closing_it_forgets_the_sift() {
    let (_dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/app/src/ui/rail.rs");
    let ui = id(&tree, "crates/app/src/ui");

    tree.expand(ui, &RealFs).unwrap();
    assert_eq!(
        outline(&tree),
        [
            "crates/app/src/ui",
            "  feed.rs",
            "  rail.rs",
            "  tree.rs",
            "docs",
            "README.md"
        ]
    );

    let crates = id(&tree, "crates");
    tree.collapse(crates);
    tree.expand(crates, &RealFs).unwrap();
    assert_eq!(
        outline(&tree),
        ["crates", "  app", "  core", "docs", "README.md"]
    );
}

#[test]
fn a_file_sifted_in_an_open_folder_leaves_it_open() {
    let (_dir, mut tree) = crates_tree();
    tree.reveal(Path::new("crates/app/src/ui/rail.rs"), &RealFs)
        .unwrap();
    let whole = outline(&tree);

    sift(&mut tree, "crates/app/src/ui/feed.rs");

    assert_eq!(outline(&tree), whole);
}

#[test]
fn revealing_a_file_that_a_sift_left_out_adds_it_alone() {
    let (_dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/app/src/ui/rail.rs");

    let index = tree
        .reveal(Path::new("crates/app/src/ui/tree.rs"), &RealFs)
        .unwrap();

    assert_eq!(index, Some(2));
    assert_eq!(
        outline(&tree),
        [
            "crates/app/src/ui",
            "  rail.rs",
            "  tree.rs",
            "  1 more",
            "docs",
            "README.md"
        ]
    );
}

#[test]
fn shows_says_whether_every_folder_above_a_path_lets_it_through() {
    let (_dir, mut tree) = crates_tree();
    let shows = |tree: &Tree, path: &str| tree.shows(Path::new(path));
    assert!(shows(&tree, "README.md"));
    assert!(!shows(&tree, "crates/app/src/ui/rail.rs"));

    sift(&mut tree, "crates/app/src/ui/rail.rs");

    assert!(shows(&tree, "crates/app/src/ui/rail.rs"));
    assert!(!shows(&tree, "crates/app/src/ui/feed.rs"));
    assert!(!shows(&tree, "crates/app/src/ui/new.rs"));
}

/// `crates_tree` sifted to `rail.rs`, whose path comes last, once that file is deleted.
fn tree_without_rail() -> (tempfile::TempDir, Tree, PathBuf) {
    let (dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/app/src/ui/rail.rs");
    let rail = dir.path().join("crates/app/src/ui/rail.rs");
    fs::remove_file(&rail).unwrap();
    tree.relist(rail.parent().unwrap(), &RealFs).unwrap();

    (dir, tree, rail)
}

#[test]
fn a_sifted_folder_still_shows_a_file_deleted_from_it() {
    let (_dir, mut tree, rail) = tree_without_rail();

    let rows = tree.rows_with_ghosts([rail.as_path()]);

    let ghosts: Vec<_> = rows.iter().filter(|row| row.is_ghost()).collect();
    assert_eq!(ghosts.len(), 1);
    assert_eq!(
        tree.path(ghosts[0].id),
        tree.root().join("crates/app/src/ui/rail.rs")
    );
    let rest = RowKind::Rest(NonZeroUsize::new(2).unwrap());
    assert!(rows.iter().any(|row| row.kind == rest));
}

#[test]
fn a_sifted_file_written_again_after_it_was_deleted_still_shows() {
    let (_dir, mut tree, rail) = tree_without_rail();

    fs::write(&rail, "").unwrap();
    tree.relist(rail.parent().unwrap(), &RealFs).unwrap();

    assert!(tree.shows(&rail));
    assert_eq!(
        outline(&tree)[..3],
        ["crates/app/src/ui", "  rail.rs", "  2 more"]
    );
}

#[test]
fn expanding_all_opens_a_sifted_folder_whole() {
    let (_dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/core/src/lib.rs");

    tree.expand_all(&RealFs).unwrap();

    assert!(!tree.visible_rows().iter().any(Row::is_rest));
    assert!(tree.shows(Path::new("crates/core/src/store.rs")));
}

#[test]
fn a_row_holds_every_folder_that_shares_it() {
    let (_dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/app/src/ui/rail.rs");
    let rows = tree.visible_rows();

    for folder in [
        "crates",
        "crates/app",
        "crates/app/src",
        "crates/app/src/ui",
    ] {
        assert!(tree.is_on_row(&rows[0], id(&tree, folder)), "{folder}");
    }
    assert!(!tree.is_on_row(&rows[0], id(&tree, "docs")));
    assert!(!tree.is_on_row(&rows[2], id(&tree, "crates/app/src/ui")));
}

#[test]
fn a_folder_shows_whole_once_nothing_is_left_out() {
    let (_dir, mut tree) = crates_tree();
    let docs = id(&tree, "docs");
    assert!(!tree.shows_whole(docs));

    sift(&mut tree, "docs/guide.md");
    sift(&mut tree, "crates/core/src/lib.rs");

    assert!(tree.shows_whole(docs));
    assert!(!tree.shows_whole(id(&tree, "crates/core/src")));
}

fn show_only(tree: &mut Tree, paths: &[&str]) {
    tree.show_only(paths.iter().map(Path::new), &RealFs)
        .unwrap();
}

#[test]
fn a_cut_tree_shows_its_files_alone_and_counts_no_rest() {
    let (_dir, mut tree) = crates_tree();

    show_only(&mut tree, &["crates/app/src/ui/rail.rs", "README.md"]);

    assert_eq!(
        outline(&tree),
        ["crates/app/src/ui", "  rail.rs", "README.md"]
    );
    assert!(tree.is_cut());
}

#[test]
fn an_uncut_tree_has_the_folds_it_had_before() {
    let (_dir, mut tree) = crates_tree();
    sift(&mut tree, "crates/app/src/ui/rail.rs");
    let before = outline(&tree);

    show_only(&mut tree, &["README.md", "crates/app/src/ui/feed.rs"]);
    let crates = id(&tree, "crates");
    tree.collapse(crates);
    assert_eq!(outline(&tree), ["crates", "README.md"]);
    tree.show_all(&RealFs);

    assert_eq!(outline(&tree), before);
    assert!(!tree.is_cut());
}

#[test]
fn a_file_added_to_a_cut_opens_its_folders_and_leaves_the_users_folds() {
    let (_dir, mut tree) = crates_tree();
    show_only(&mut tree, &["crates/app/src/ui/rail.rs"]);
    let crates = id(&tree, "crates");
    tree.collapse(crates);

    show_only(&mut tree, &["crates/app/src/ui/rail.rs", "README.md"]);
    assert_eq!(outline(&tree), ["crates", "README.md"]);

    show_only(
        &mut tree,
        &["crates/app/src/ui/rail.rs", "crates/app/src/ui/feed.rs"],
    );
    assert_eq!(
        outline(&tree),
        ["crates/app/src/ui", "  feed.rs", "  rail.rs"]
    );
}

#[test]
fn a_cut_tree_shows_a_deleted_file_where_it_was() {
    let (dir, mut tree) = crates_tree();
    let rail = Path::new("crates/app/src/ui/rail.rs");
    fs::remove_file(dir.path().join(rail)).unwrap();

    show_only(&mut tree, &["crates/app/src/ui/rail.rs"]);
    let rows = tree.rows_with_ghosts([rail]);

    let names = rows.iter().map(|row| tree.row_name(row).into_owned());
    assert_eq!(names.collect::<Vec<_>>(), ["crates/app/src/ui", "rail.rs"]);
}

#[test]
fn a_cut_leaves_out_every_path_it_was_not_given() {
    let (_dir, mut tree) = crates_tree();
    let readme = Path::new("README.md");
    assert!(!tree.cuts(readme));

    show_only(&mut tree, &["crates/app/src/ui/rail.rs"]);

    assert!(tree.cuts(readme));
    assert!(!tree.cuts(Path::new("crates/app")));
    assert!(!tree.cuts(Path::new("crates/app/src/ui/rail.rs")));
}

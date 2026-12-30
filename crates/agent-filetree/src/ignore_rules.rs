//! What git's ignore rules, as they are on disk now, say of a path. git's own answer comes from
//! `git_status`, but a read of it knows nothing of a folder made since.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{fs, io};

use ignore::gitignore::{Gitignore, GitignoreBuilder, gitconfig_excludes_path};

use crate::tree::Fs;
use crate::watch::repository_of;

/// The user's own rules for every repo, from the file git's `core.excludesFile` names; empty without
/// one.
#[must_use]
pub fn global_rules() -> String {
    gitconfig_excludes_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// The rules for the paths below a root. Reads each folder's once, so make one for each batch of
/// paths.
#[derive(Debug)]
pub struct IgnoreRules<'a, F> {
    root: &'a Path,
    /// What [`global_rules`] returns.
    global: &'a str,
    /// Root-relative files that git tracks although a rule names them.
    // shortcut: knows none in a repo below the root, so one there counts as ignored; list each
    // repo's own if agents work in such files.
    tracked: &'a HashSet<PathBuf>,
    fs: &'a F,
    folders: HashMap<PathBuf, Rc<Folder>>,
}

/// What the rules say of a folder, and of what is in it.
#[derive(Debug, Default)]
struct Folder {
    /// The rules for what is in it, the strongest last; `None` outside git, and in a folder ignored
    /// whole.
    rules: Option<Vec<Rc<Gitignore>>>,
    verdict: Verdict,
}

/// What a path is, as far as the rules care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    File,
    Folder,
    /// A folder whose own rules ignore all in it, as those of a tool's cache do.
    SelfIgnored,
}

/// What the rules say of a path below the root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Verdict {
    #[default]
    Kept,
    /// Ignored, but git tracks it or a file in it.
    HoldsTracked,
    /// Ignored with all in it, by the topmost such path at or above it.
    Whole(PathBuf),
}

impl<'a, F: Fs> IgnoreRules<'a, F> {
    #[must_use]
    pub fn new(root: &'a Path, global: &'a str, tracked: &'a HashSet<PathBuf>, fs: &'a F) -> Self {
        Self {
            root,
            global,
            tracked,
            fs,
            folders: HashMap::new(),
        }
    }

    /// The topmost of `path`, a file or a folder, and the folders above it, below the root, that git
    /// ignores with all in it; `None` when it does not ignore `path`. A path that is gone counts as a
    /// folder, though git takes it for a file: a call that deletes an ignored folder still names it.
    /// Only a path in a folder shows that the folder's own rules ignore all in it.
    pub fn top_ignored(&mut self, path: &Path) -> Option<PathBuf> {
        let above = self.folder(path.parent()?);
        let as_file = self.verdict(path, Entry::File, &above);
        let as_folder = self.verdict(path, Entry::Folder, &above);

        let is_file = || {
            let listed = self.fs.read_dir(path);
            listed.is_err_and(|error| error.kind() == io::ErrorKind::NotADirectory)
        };
        let verdict = if as_file != as_folder && is_file() {
            as_file
        } else {
            as_folder
        };

        match verdict {
            Verdict::Whole(top) => Some(top),
            Verdict::Kept | Verdict::HoldsTracked => None,
        }
    }

    fn folder(&mut self, path: &Path) -> Rc<Folder> {
        if let Some(folder) = self.folders.get(path) {
            return Rc::clone(folder);
        }

        let folder = Rc::new(self.read_folder(path));
        self.folders.insert(path.to_path_buf(), Rc::clone(&folder));

        folder
    }

    fn read_folder(&mut self, path: &Path) -> Folder {
        let is_below_root = path != self.root && path.starts_with(self.root);
        let parent_path = path.parent().filter(|_| is_below_root);
        let containing_folder = parent_path.map(|parent| self.folder(parent));
        // Nothing in a folder ignored whole changes what git says of it, so nothing there is read.
        if let Some(containing_folder) = &containing_folder
            && matches!(containing_folder.verdict, Verdict::Whole(_))
        {
            return Folder {
                rules: None,
                verdict: containing_folder.verdict.clone(),
            };
        }

        let own_text = self.fs.read_to_string(&path.join(".gitignore"));
        let own_text = own_text.unwrap_or_default();
        let is_repo = self.fs.canonicalize(&path.join(".git")).is_ok();
        let entry = if !is_repo && ignores_all(&own_text) {
            Entry::SelfIgnored
        } else {
            Entry::Folder
        };
        let verdict = containing_folder.map_or(Verdict::Kept, |containing_folder| {
            self.verdict(path, entry, &containing_folder)
        });
        if matches!(verdict, Verdict::Whole(_)) {
            return Folder {
                rules: None,
                verdict,
            };
        }

        let own = rules_of(path, &own_text);
        if is_repo {
            let exclude = repository_of(path, self.fs)
                .and_then(|shared| self.fs.read_to_string(&shared.join("info/exclude")).ok())
                .and_then(|text| rules_of(path, &text));
            let global = rules_of(path, self.global);
            return Folder {
                rules: Some([global, exclude, own].into_iter().flatten().collect()),
                verdict: Verdict::Kept,
            };
        }
        let Some(above) = path.parent().map(|parent| self.folder(parent)) else {
            return Folder::default();
        };

        Folder {
            rules: above
                .rules
                .as_ref()
                .map(|rules| rules.iter().cloned().chain(own).collect()),
            verdict,
        }
    }

    fn verdict(&self, path: &Path, entry: Entry, above: &Folder) -> Verdict {
        // The user chose the root, whatever a rule says of it or of a folder above it.
        let Some(relative) = path
            .strip_prefix(self.root)
            .ok()
            .filter(|relative| !relative.as_os_str().is_empty())
        else {
            return Verdict::Kept;
        };
        let Some(rules) = &above.rules else {
            return above.verdict.clone();
        };

        // git never looks into an ignored folder, so no rule brings back what is in one.
        let is_in_ignored = above.verdict != Verdict::Kept;
        let is_ignored = is_in_ignored || entry == Entry::SelfIgnored || {
            let strongest_first = rules.iter().rev();
            strongest_first
                .map(|rules| rules.matched(path, entry != Entry::File))
                .find(|found| !found.is_none())
                .is_some_and(|found| found.is_ignore())
        };
        let holds_tracked = || self.tracked.iter().any(|file| file.starts_with(relative));

        if !is_ignored {
            Verdict::Kept
        } else if holds_tracked() {
            Verdict::HoldsTracked
        } else {
            Verdict::Whole(path.to_path_buf())
        }
    }
}

/// The rules in `text`, for what is in `folder`; `None` when it holds none.
// shortcut: always minds case, though git with `core.ignorecase`, its default on macOS, does not;
// read that setting and pass it to `case_insensitive` if a folder named in another case opens.
fn rules_of(folder: &Path, text: &str) -> Option<Rc<Gitignore>> {
    let mut rules = GitignoreBuilder::new(folder);
    for line in text.lines() {
        // git passes over a line it can't read too.
        let _ = rules.add_line(None, line);
    }

    let rules = rules.build().ok()?;
    (!rules.is_empty()).then(|| Rc::new(rules))
}

/// Whether the rules in `text`, a folder's own, ignore all in it.
fn ignores_all(text: &str) -> bool {
    let mut rules = text.lines().map(str::trim_end);

    rules.clone().any(|rule| matches!(rule, "*" | "**" | "/*"))
        && !rules.any(|rule| rule.starts_with('!'))
}

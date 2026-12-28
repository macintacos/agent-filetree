//! Finds which existing files and folders a tool call names, in its command, its input or its
//! output, under fixed limits on the time and the number of files.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_filetree_core::{Activity, GitAction, Kind, Phase, WriteKind};
use regex::Regex;
use serde_json::Value;

use crate::mentions::{Unlogged, locate, path_in};
use crate::shell::{
    self, Access, Effect, Finish, Glob, Names, Prints, SubCommand, Takes, join_normalized,
};
use crate::tree::RealFs;
use crate::watch::{project_of, repository_of};

/// How long recognizing one batch may take before it gives up.
pub const RECOGNITION_LIMIT: Duration = Duration::from_millis(250);
/// The most paths one record may find in its input and output.
pub const FOUND_LIMIT: usize = 200;
/// Linux's `PATH_MAX`, above macOS's: a longer text, such as a whole output, can be no path.
const LONGEST_PATH: usize = 4096;

/// One record of a call, before anything looks its paths up on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved {
    pub activity: Activity,
    /// The folder the session works in, which decides what the project is.
    pub home: PathBuf,
    /// The absolute paths the call itself names, looked up whatever the limits say; only a search
    /// may name a folder.
    pub named: Vec<PathBuf>,
    /// What its input or output may name, looked up only inside the project and the limits, or what
    /// its deletes take or its move moved, looked up inside the limits.
    pub found: Found,
    /// Kept even when no path is left; false for a record that only adds paths to its call. Ignored
    /// for [`Found::Gone`], whose targets alone decide.
    pub stands_alone: bool,
}

/// What only a lookup turns into paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Nothing,
    /// A move of `from`, to `to` or into it when it is a folder.
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    /// What is at these targets, of the kind each takes.
    Matches(Vec<Target>),
    /// None: nothing that these targets take may be left, or the record is dropped.
    Gone(Vec<Target>),
    /// A search's output, and each folder searched with the paths it was given.
    Lines {
        output: Unlogged,
        searches: Vec<Searched>,
    },
    Text(Vec<Text>),
}

/// What a word of a command stands for on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Looked up only inside the project.
    Glob(Glob),
    /// One absolute path, whatever characters it holds, looked up wherever it is.
    Path { path: PathBuf, takes: Takes },
}

/// One search whose output starts each line with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Searched {
    /// What its output's paths are relative to.
    pub dir: PathBuf,
    /// The files and folders it looked through.
    pub roots: Vec<PathBuf>,
}

/// One string of a tool's input or output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub text: Unlogged,
    /// Its JSON key says it is a path.
    pub is_path: bool,
}

/// What is at a path, links followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    File,
    Folder,
}

/// The outside world a lookup reads.
pub struct World<'a> {
    /// What is at a path; `None` when nothing is.
    pub entry: &'a dyn Fn(&Path) -> Option<Entry>,
    /// The names in a folder, sorted; none when it can't be listed.
    pub names: &'a dyn Fn(&Path) -> Vec<String>,
    pub clock: &'a dyn Fn() -> Instant,
    /// The project's folders, for a session's home and a record's location.
    pub projects: &'a dyn Fn(&Path, &Path) -> Vec<PathBuf>,
}

impl Unresolved {
    /// A record with nothing to look up.
    #[must_use]
    pub fn settled(activity: Activity, home: PathBuf) -> Self {
        Self {
            activity,
            home,
            named: Vec::new(),
            found: Found::Nothing,
            stands_alone: true,
        }
    }

    pub(crate) fn needs_lookup(&self) -> bool {
        !self.named.is_empty() || self.found != Found::Nothing
    }
}

/// Each record of `batch` with the paths it had, then those of its named and found ones that
/// exist, without the records that only add paths and have none, or whose [`Found::Gone`] does not
/// hold. A record that finds more than [`FOUND_LIMIT`] paths, or is still looking after
/// [`RECOGNITION_LIMIT`], keeps none it found.
#[must_use]
pub fn resolve(batch: Vec<Unresolved>, world: &World) -> Vec<Activity> {
    let mut lookup = Lookup::new(world);

    // Newest first, because only a call that runs or has just ended still shimmers.
    let mut activities: Vec<Activity> = batch
        .into_iter()
        .rev()
        .filter_map(|record| lookup.resolve(record))
        .collect();
    activities.reverse();

    activities
}

/// [`resolve`] against the real disk and clock.
#[must_use]
pub fn resolve_on_disk(batch: Vec<Unresolved>) -> Vec<Activity> {
    resolve(
        batch,
        &World {
            entry: &entry_on_disk,
            names: &names_on_disk,
            clock: &Instant::now,
            projects: &projects_on_disk,
        },
    )
}

fn entry_on_disk(path: &Path) -> Option<Entry> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_dir() {
        Some(Entry::Folder)
    } else {
        meta.is_file().then_some(Entry::File)
    }
}

fn names_on_disk(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();

    names
}

/// The worktree holding `home`, then the one holding `location` when it is another of the same
/// repository.
fn projects_on_disk(home: &Path, location: &Path) -> Vec<PathBuf> {
    let project = project_of(home, &RealFs);
    let other = project_of(location, &RealFs);
    let mut projects = vec![project.to_path_buf()];

    if other != project {
        let repository = repository_of(home, &RealFs);
        if repository.is_some() && repository == repository_of(location, &RealFs) {
            projects.push(other.to_path_buf());
        }
    }

    projects
}

/// The lookups of one batch, each made once.
struct Lookup<'a> {
    world: &'a World<'a>,
    // shortcut: the deadline covers a whole batch, so the oldest calls of a very long history may
    // show only what their commands name; give each call its own deadline if that shows.
    deadline: Instant,
    entries: RefCell<HashMap<PathBuf, Option<Entry>>>,
    /// The names in each folder a glob looked in.
    names: RefCell<HashMap<PathBuf, Vec<String>>>,
    /// The project's folders, by a session's home and a record's location.
    projects: HashMap<(PathBuf, PathBuf), Vec<PathBuf>>,
}

impl<'a> Lookup<'a> {
    fn new(world: &'a World<'a>) -> Self {
        Self {
            world,
            deadline: (world.clock)() + RECOGNITION_LIMIT,
            entries: RefCell::default(),
            names: RefCell::default(),
            projects: HashMap::new(),
        }
    }

    fn resolve(&mut self, record: Unresolved) -> Option<Activity> {
        if let Found::Gone(targets) = &record.found {
            let projects = self.projects_of(&record);
            return self.are_gone(targets, &projects).then_some(record.activity);
        }

        let found = self.found(&record);
        let mut activity = record.activity;
        let takes_folders = activity.kind == Kind::Search;
        let named = record.named.into_iter().filter(|path| {
            let entry = self.entry(path);
            entry.is_some_and(|entry| takes_folders || entry == Entry::File)
        });
        for path in named.chain(found) {
            push_new(&mut activity.paths, path);
        }

        (record.stands_alone || !activity.paths.is_empty()).then_some(activity)
    }

    /// The paths `record` finds; none once a limit is passed.
    fn found(&mut self, record: &Unresolved) -> Vec<PathBuf> {
        if record.found == Found::Nothing || self.is_late() {
            return Vec::new();
        }

        match &record.found {
            Found::Nothing | Found::Gone(_) => Vec::new(),
            Found::Move { from, to } => self
                .landed(from, to)
                .map_or_default(|landed| vec![from.clone(), landed]),
            Found::Matches(targets) => {
                let projects = self.projects_of(record);
                self.within_limits(
                    targets
                        .iter()
                        .flat_map(|target| self.taken(target, &projects))
                        .take_while(|_| !self.is_late()),
                )
            }
            Found::Lines { output, searches } => {
                let projects = self.projects_of(record);
                self.within_limits(
                    printed_files(output.as_str(), searches)
                        .take_while(|_| !self.is_late())
                        .filter(|path| self.find(path, &projects) == Some(Entry::File)),
                )
            }
            Found::Text(texts) => {
                let projects = self.projects_of(record);
                let bases: Vec<&Path> = std::iter::once(&record.activity.location)
                    .chain(&projects)
                    .map(PathBuf::as_path)
                    .collect();
                let place = |path: &str| {
                    (path.len() <= LONGEST_PATH)
                        .then(|| locate(path, &bases, |path| self.find(path, &projects).is_some()))
                        .flatten()
                };
                let is_late = || self.is_late();
                self.within_limits(
                    texts
                        .iter()
                        .flat_map(|text| paths_in(text, &place, &is_late)),
                )
            }
        }
    }

    /// Whether none of `targets` has anything left that it takes; false when time ran out first.
    fn are_gone(&self, targets: &[Target], projects: &[PathBuf]) -> bool {
        let mut left = targets
            .iter()
            .flat_map(|target| self.taken(target, projects));
        let is_any_left = left.next().is_some();

        targets.is_empty() || !is_any_left && !self.is_late()
    }

    /// The paths that `target` takes, a glob's only in `projects`, as far as time allows.
    fn taken(&self, target: &Target, projects: &[PathBuf]) -> Vec<PathBuf> {
        let is_taken = |takes, entry| match takes {
            Takes::Files => entry == Entry::File,
            Takes::Folders => entry == Entry::Folder,
            Takes::FilesAndFolders => true,
        };

        match target {
            Target::Glob(Glob { pattern, takes }) => {
                let mut paths = self.matches(pattern);
                paths.retain(|path| {
                    self.find(path, projects)
                        .is_some_and(|entry| is_taken(*takes, entry))
                });
                paths
            }
            Target::Path { path, takes } => (!self.is_late())
                .then(|| self.entry(path))
                .flatten()
                .filter(|&entry| is_taken(*takes, entry))
                .map(|_| path.clone())
                .into_iter()
                .collect(),
        }
    }

    /// The paths that the shell puts in place of `pattern`, as far as time allows.
    fn matches(&self, pattern: &Path) -> Vec<PathBuf> {
        let mut matched = vec![PathBuf::new()];
        for part in pattern.components() {
            let part = part.as_os_str().to_string_lossy();
            matched = if let Some(pattern) = wildcard(&part) {
                let is_match = |name: &str| {
                    pattern.is_match(name) && (part.starts_with('.') || !name.starts_with('.'))
                };
                matched
                    .iter()
                    .take_while(|_| !self.is_late())
                    .flat_map(|folder| self.names_where(folder, is_match))
                    .collect()
            } else {
                matched.iter().map(|path| path.join(&*part)).collect()
            };
        }

        matched
    }

    /// The paths in `folder` whose names `is_match` takes.
    fn names_where(&self, folder: &Path, is_match: impl Fn(&str) -> bool) -> Vec<PathBuf> {
        let mut listed = self.names.borrow_mut();
        let names = listed
            .entry(folder.to_path_buf())
            .or_insert_with(|| (self.world.names)(folder));

        names
            .iter()
            .filter(|name| is_match(name))
            .map(|name| folder.join(name))
            .collect()
    }

    /// The folders of the project `record` belongs to.
    fn projects_of(&mut self, record: &Unresolved) -> Vec<PathBuf> {
        let location = &record.activity.location;

        self.projects
            .entry((record.home.clone(), location.clone()))
            .or_insert_with(|| (self.world.projects)(&record.home, location))
            .clone()
    }

    /// The file a move of `from` to `to` left; `None` when what is on disk doesn't show it.
    fn landed(&self, from: &Path, to: &Path) -> Option<PathBuf> {
        let landed = match self.entry(to)? {
            Entry::File => to.to_path_buf(),
            Entry::Folder => to.join(from.file_name()?),
        };
        let has_moved = self.entry(from).is_none() && self.entry(&landed) == Some(Entry::File);

        has_moved.then_some(landed)
    }

    /// `paths` without repeats, or none when there are too many or they took too long.
    fn within_limits(&self, paths: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for path in paths {
            push_new(&mut found, path);
            if found.len() > FOUND_LIMIT {
                return Vec::new();
            }
        }

        if self.is_late() { Vec::new() } else { found }
    }

    /// What is at a found `path`, looked up only in time and only below one of `projects`.
    fn find(&self, path: &Path, projects: &[PathBuf]) -> Option<Entry> {
        let is_inside = || {
            projects.iter().any(|project| path.starts_with(project))
                && projects.iter().all(|project| path != project)
        };

        (!self.is_late() && is_inside())
            .then(|| self.entry(path))
            .flatten()
    }

    fn entry(&self, path: &Path) -> Option<Entry> {
        if let Some(entry) = self.entries.borrow().get(path) {
            return *entry;
        }

        let entry = (self.world.entry)(path);
        self.entries.borrow_mut().insert(path.to_path_buf(), entry);

        entry
    }

    fn is_late(&self) -> bool {
        (self.world.clock)() >= self.deadline
    }
}

/// What the names that `part` of a glob matches look like; `None` when it matches only itself.
fn wildcard(part: &str) -> Option<Regex> {
    let escaped = regex::escape(part);
    let pattern = escaped.replace(r"\*", ".*").replace(r"\?", ".");

    (pattern != escaped)
        .then(|| Regex::new(&format!("(?s)^{pattern}$")).ok())
        .flatten()
}

fn push_new(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

/// The path each distinct start of a line of `output` gives in each of `searches`, when it lies
/// under what that search looked through.
fn printed_files<'a>(
    output: &'a str,
    searches: &'a [Searched],
) -> impl Iterator<Item = PathBuf> + 'a {
    let mut seen = HashSet::new();

    output
        .lines()
        .map(|line| line.split_once(':').map_or(line, |(start, _)| start))
        .filter(move |&start| !start.is_empty() && seen.insert(start))
        .flat_map(move |start| {
            searches.iter().filter_map(move |search| {
                let path = join_normalized(&search.dir, start);
                let is_searched = search.roots.iter().any(|root| path.starts_with(root));
                is_searched.then_some(path)
            })
        })
}

/// The paths `text` names, each as `place` locates it: the whole text when it is one, else those
/// among its words. Stops at the first word that finds `is_late` true.
fn paths_in(
    text: &Text,
    place: &impl Fn(&str) -> Option<PathBuf>,
    is_late: &impl Fn() -> bool,
) -> Vec<PathBuf> {
    let whole = text.text.as_str();
    let place_word = |word: &str| looks_like_path(word).then(|| place(word)).flatten();
    let place_whole = |whole: &str| {
        if text.is_path {
            place(whole)
        } else {
            place_word(whole)
        }
    };

    if let Some(path) = place_whole(whole) {
        return vec![path];
    }

    // The whole text again, since a path before a line number may hold spaces.
    let whole = path_in(without_line(whole), place_whole);
    let words = text
        .text
        .as_str()
        .lines()
        .filter(|line| !is_numbered_source(line))
        .flat_map(|line| line.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`')))
        .take_while(|_| !is_late())
        .filter(|word| looks_like_path(word))
        .filter_map(|word| path_in(without_line(word), place_word));

    whole.into_iter().chain(words).collect()
}

/// Whether a word is written as a path: it holds a `/` or a `.`, and not only those.
fn looks_like_path(word: &str) -> bool {
    word.contains(['/', '.']) && word.contains(|c| !matches!(c, '/' | '.'))
}

/// `text` up to its first `:<line>`.
fn without_line(text: &str) -> &str {
    let line = text.match_indices(':').find(|&(at, _)| {
        let after = &text[at + 1..];
        after.starts_with(|c: char| c.is_ascii_digit())
    });

    line.map_or(text, |(at, _)| &text[..at])
}

/// Whether `line` is a line of a file as `cat -n` prints it.
fn is_numbered_source(line: &str) -> bool {
    line.split_once('\t').is_some_and(|(number, _)| {
        let number = number.trim_start();
        !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The records of a shell call with no output to read: `plain`, which names the call in the feed,
/// then, while it starts, what it surely deletes, then what `subs` name.
#[must_use]
pub fn shell_call(plain: Unresolved, subs: &[SubCommand]) -> Vec<Unresolved> {
    let accesses = [Access::Read, Access::Edit, Access::Search, Access::Run];
    let named = shell_records(&plain, subs, &accesses, None);
    // Once the call has ended, what is still there was not deleted.
    let deletes = (plain.activity.phase == Phase::Started)
        .then(|| sure_deletes(subs))
        .filter(|deletes| !deletes.is_empty())
        .map(|deletes| {
            let targets = deletes.into_iter().map(|(_, target)| target);
            deleting(&plain, Found::Matches(targets.collect()))
        });

    // The deletes lead, because a touch keeps the first badge that its call starts with.
    std::iter::once(plain).chain(deletes).chain(named).collect()
}

/// What each of `subs` that surely runs deletes, with its index.
fn sure_deletes(subs: &[SubCommand]) -> Vec<(usize, Target)> {
    let targets_of = |effect: &Effect, takes: Takes| -> Vec<Target> {
        match effect {
            Effect::Delete { globs } => globs.iter().cloned().map(Target::Glob).collect(),
            Effect::Write {
                paths,
                kind: Some(WriteKind::Deleted),
            } => paths
                .iter()
                .map(|path| Target::Path {
                    path: path.clone(),
                    takes,
                })
                .collect(),
            Effect::Git { .. } | Effect::Write { .. } | Effect::Move { .. } => Vec::new(),
        }
    };

    subs.iter()
        .enumerate()
        .filter_map(|(sub_index, sub)| Some((sub_index, sub, sub.deletes?)))
        .flat_map(|(sub_index, sub, takes)| {
            let targets = sub
                .effects
                .iter()
                .flat_map(move |effect| targets_of(effect, takes));
            targets.map(move |target| (sub_index, target))
        })
        .collect()
}

/// A delete by `plain`'s call of what `found` says.
fn deleting(plain: &Unresolved, found: Found) -> Unresolved {
    Unresolved {
        activity: Activity {
            kind: Kind::Write,
            write_kind: Some(WriteKind::Deleted),
            ..plain.activity.clone()
        },
        home: plain.home.clone(),
        named: Vec::new(),
        found,
        stands_alone: false,
    }
}

/// The record that says all the deletes that `subs` started happened, with the index of the last
/// that needs it; `None` when none does or the call did not exit `0`. A plain name that the exit
/// status proves needs none, because its write says so. The disk must prove the deletes whose exit
/// status is lost, such as a loop's, by holding nothing they take.
fn ended_deletes(
    plain: &Unresolved,
    subs: &[SubCommand],
    finish: &Finish,
) -> Option<(usize, Unresolved)> {
    let is_proven = |sub_index: usize| subs[sub_index].is_proven_by(finish);
    let mut deletes = sure_deletes(subs);
    let &(last_index, _) = deletes
        .iter()
        .rfind(|(sub_index, target)| matches!(target, Target::Glob(_)) || !is_proven(*sub_index))
        .filter(|_| finish.exited_cleanly)?;
    // The record speaks for every path the call started to delete, so a plain name that a later
    // command wrote again must hold it back even when its delete is proven.
    deletes.retain(|(sub_index, target)| {
        matches!(target, Target::Path { .. }) || !is_proven(*sub_index)
    });
    let targets = deletes.into_iter().map(|(_, target)| target).collect();

    Some((last_index, deleting(plain, Found::Gone(targets))))
}

/// The records of a shell call that ended as `finish` says: its proven writes, deletes, git actions
/// and in-place edits in the order of `subs`, so a file's last change decides its badge, then what
/// else `subs` name and the output lists. The first record is `plain`, or a proven write or git
/// action at `plain`'s own location.
#[must_use]
pub fn shell_success(plain: Unresolved, subs: &[SubCommand], finish: &Finish) -> Vec<Unresolved> {
    let edits = subs.iter().enumerate().flat_map(|(sub_index, sub)| {
        let edit = shell_records(&plain, std::slice::from_ref(sub), &[Access::Edit], None);
        edit.into_iter().map(move |edit| (sub_index, edit))
    });
    let mut changes: Vec<(usize, Unresolved)> = proven(&plain, subs, finish)
        .chain(ended_deletes(&plain, subs, finish))
        .chain(unsettled_moves(&plain, subs, finish))
        .chain(edits)
        .collect();
    changes.sort_by_key(|&(sub_index, _)| sub_index);
    let changes = changes.into_iter().map(|(_, change)| change).collect();

    let prints_paths = |sub: &SubCommand| {
        let names = sub.names.as_ref();
        names.is_some_and(|names| names.prints != Prints::Nothing)
    };
    let output = subs
        .iter()
        .any(prints_paths)
        .then(|| finish.output.join("\n"));
    let accesses = [Access::Read, Access::Search, Access::Run];
    let named = shell_records(&plain, subs, &accesses, output.as_deref());

    let mut records = led_by(plain, changes);
    records.extend(named);
    records
}

/// The records of a shell call that ended as `finish` says and counts as `failed`: the commits it
/// proves, then `failed` and what `subs` name. The first record sits at `failed`'s location.
#[must_use]
pub fn shell_failure(failed: Unresolved, subs: &[SubCommand], finish: &Finish) -> Vec<Unresolved> {
    let succeeded = Activity {
        phase: Phase::Succeeded,
        error: None,
        ..failed.activity.clone()
    };
    let succeeded = Unresolved::settled(succeeded, failed.home.clone());
    let commits: Vec<Unresolved> = proven(&succeeded, subs, finish)
        .map(|(_, commit)| commit)
        .filter(|commit| commit.activity.git_action == Some(GitAction::Commit))
        .collect();

    let mut records = if commits.is_empty() {
        commits
    } else {
        led_by(succeeded, commits)
    };
    records.extend(shell_call(failed, subs));
    records
}

/// The writes and git actions `finish` proves, each with the index of its sub-command.
fn proven<'a>(
    plain: &'a Unresolved,
    subs: &[SubCommand],
    finish: &Finish,
) -> impl Iterator<Item = (usize, Unresolved)> + use<'a> {
    shell::proven_activities(&plain.activity, subs, finish)
        .into_iter()
        .map(|(sub_index, activity)| (sub_index, Unresolved::settled(activity, plain.home.clone())))
}

/// The moves `finish` proves were made, whose destinations the disk has yet to say, each with the
/// index of its sub-command.
fn unsettled_moves<'a>(
    plain: &'a Unresolved,
    subs: &'a [SubCommand],
    finish: &'a Finish,
) -> impl Iterator<Item = (usize, Unresolved)> {
    subs.iter()
        .enumerate()
        .filter(|(_, sub)| sub.is_proven_by(finish))
        .flat_map(|(sub_index, sub)| sub.effects.iter().map(move |effect| (sub_index, effect)))
        .filter_map(|(sub_index, effect)| {
            let Effect::Move { from, to } = effect else {
                return None;
            };
            let record = Unresolved {
                activity: Activity {
                    kind: Kind::Write,
                    write_kind: Some(WriteKind::Moved),
                    ..plain.activity.clone()
                },
                home: plain.home.clone(),
                named: Vec::new(),
                found: Found::Move {
                    from: from.clone(),
                    to: to.clone(),
                },
                stands_alone: false,
            };

            Some((sub_index, record))
        })
}

/// `changes` after `plain`, or alone when the first is a proven one at `plain`'s location: a
/// call's first record says where it ended, and gives a call whose start was never seen its kind.
fn led_by(plain: Unresolved, changes: Vec<Unresolved>) -> Vec<Unresolved> {
    let leads = |first: &Unresolved| {
        first.stands_alone && first.activity.location == plain.activity.location
    };

    if changes.first().is_some_and(leads) {
        changes
    } else {
        std::iter::once(plain).chain(changes).collect()
    }
}

/// One record per kind of access in `accesses` that `subs` make, and one for the globs of each,
/// cloned from `plain`; `output` only when the call succeeded.
fn shell_records(
    plain: &Unresolved,
    subs: &[SubCommand],
    accesses: &[Access],
    output: Option<&str>,
) -> Vec<Unresolved> {
    accesses
        .iter()
        .flat_map(|&access| {
            let of_access: Vec<&Names> = subs
                .iter()
                .filter_map(|sub| sub.names.as_ref())
                .filter(|names| names.access == access)
                .collect();
            let kind = match access {
                Access::Read => Kind::Read,
                Access::Edit => Kind::Write,
                Access::Search => Kind::Search,
                Access::Run => plain.activity.kind,
            };
            let named: Vec<PathBuf> = of_access
                .iter()
                .flat_map(|names| &names.paths)
                .cloned()
                .collect();
            let found = output.map_or(Found::Nothing, |output| printed(&of_access, output));
            let globs: Vec<Target> = of_access
                .iter()
                .flat_map(|names| &names.globs)
                .map(|pattern| {
                    Target::Glob(Glob {
                        pattern: pattern.clone(),
                        takes: Takes::Files,
                    })
                })
                .collect();
            let globbed = if globs.is_empty() {
                Found::Nothing
            } else {
                Found::Matches(globs)
            };

            [(named, found), (Vec::new(), globbed)]
                .into_iter()
                .filter(|(named, found)| !named.is_empty() || *found != Found::Nothing)
                .map(move |(named, found)| Unresolved {
                    activity: Activity {
                        kind,
                        ..plain.activity.clone()
                    },
                    home: plain.home.clone(),
                    named,
                    found,
                    stands_alone: false,
                })
        })
        .collect()
}

/// What `output` may name, printed by the sub-commands of `names`.
fn printed(names: &[&Names], output: &str) -> Found {
    if names.iter().any(|names| names.prints == Prints::Text) {
        let mut texts = Vec::new();
        collect_text(output, false, &mut texts);
        return found_among(texts);
    }

    let searches: Vec<Searched> = names
        .iter()
        .filter(|names| !names.paths.is_empty())
        .filter_map(|names| match &names.prints {
            Prints::Files { dir } => Some(Searched {
                dir: dir.clone(),
                roots: names.paths.clone(),
            }),
            Prints::Nothing | Prints::Text => None,
        })
        .collect();
    if searches.is_empty() || output.is_empty() {
        return Found::Nothing;
    }

    Found::Lines {
        output: output.to_owned().into(),
        searches,
    }
}

/// `plain` with whatever paths the strings in `values` name.
#[must_use]
pub fn unknown_tool(plain: Unresolved, values: &[&Value]) -> Unresolved {
    Unresolved {
        found: found_in(values),
        ..plain
    }
}

fn found_in(values: &[&Value]) -> Found {
    let mut texts = Vec::new();
    for value in values {
        collect_texts(value, false, &mut texts);
    }

    found_among(texts)
}

fn found_among(texts: Vec<Text>) -> Found {
    if texts.is_empty() {
        Found::Nothing
    } else {
        Found::Text(texts)
    }
}

/// Adds each string in `value` to `texts`. `is_path` says whether the key holding `value` names a
/// path.
fn collect_texts(value: &Value, is_path: bool, texts: &mut Vec<Text>) {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
        Value::Array(values) => {
            for value in values {
                collect_texts(value, is_path, texts);
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                collect_texts(value, names_path(key), texts);
            }
        }
        Value::String(text) => collect_text(text, is_path, texts),
    }
}

/// Adds `text` to `texts`, or each string in it when it is itself a JSON object or array.
fn collect_text(text: &str, is_path: bool, texts: &mut Vec<Text>) {
    if let Some(nested) = nested_json(text) {
        collect_texts(&nested, is_path, texts);
    } else if !text.is_empty() {
        texts.push(Text {
            text: text.to_owned().into(),
            is_path,
        });
    }
}

fn nested_json(text: &str) -> Option<Value> {
    text.trim_start()
        .starts_with(['{', '['])
        .then(|| serde_json::from_str(text).ok())
        .flatten()
}

fn names_path(key: &str) -> bool {
    let key = key.to_ascii_lowercase();

    ["path", "file", "dir", "folder", "root"]
        .iter()
        .any(|word| key.contains(word))
}

/// `found`, or `searched` alone when there are more than [`FOUND_LIMIT`].
pub(crate) fn capped(found: Vec<PathBuf>, searched: PathBuf) -> Vec<PathBuf> {
    if found.len() > FOUND_LIMIT {
        vec![searched]
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use agent_filetree_core::Agent;
    use serde_json::json;

    use super::*;
    use crate::shell::parse;

    const PROJECT: &str = "/w";

    /// A disk that holds only the paths it lists, folders with a trailing `/`, and records each
    /// lookup.
    struct Disk {
        entries: Vec<&'static str>,
        lookups: RefCell<Vec<PathBuf>>,
        listings: RefCell<Vec<PathBuf>>,
        project_lookups: Cell<usize>,
    }

    impl Disk {
        fn new(entries: &[&'static str]) -> Self {
            Self {
                entries: entries.to_vec(),
                lookups: RefCell::default(),
                listings: RefCell::default(),
                project_lookups: Cell::new(0),
            }
        }

        fn entry(&self, path: &Path) -> Option<Entry> {
            self.lookups.borrow_mut().push(path.to_path_buf());
            self.entries.iter().find_map(|entry| {
                let (listed, kind) = match entry.strip_suffix('/') {
                    Some(folder) => (folder, Entry::Folder),
                    None => (*entry, Entry::File),
                };
                (Path::new(listed) == path).then_some(kind)
            })
        }

        fn names(&self, folder: &Path) -> Vec<String> {
            self.listings.borrow_mut().push(folder.to_path_buf());
            let listed = self.entries.iter().map(Path::new);
            let inside = listed.filter(|path| path.parent() == Some(folder));
            let mut names: Vec<String> = inside
                .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
                .collect();
            names.sort_unstable();

            names
        }

        fn resolve_at(
            &self,
            batch: Vec<Unresolved>,
            project: &str,
            clock: &dyn Fn() -> Instant,
        ) -> Vec<Activity> {
            resolve(
                batch,
                &World {
                    entry: &|path| self.entry(path),
                    names: &|folder| self.names(folder),
                    clock,
                    projects: &|_, _| {
                        self.project_lookups.set(self.project_lookups.get() + 1);
                        vec![project.into()]
                    },
                },
            )
        }

        fn resolve(&self, batch: Vec<Unresolved>) -> Vec<Activity> {
            let now = Instant::now();
            self.resolve_at(batch, PROJECT, &|| now)
        }

        /// The paths a tool with `value` in its input lights, run in `location`.
        fn lit_by(&self, value: &Value, location: &str) -> Vec<String> {
            let record = unknown_tool(plain(Kind::Other, location), &[value]);
            paths(&self.resolve(vec![record])[0])
        }
    }

    fn plain(kind: Kind, location: &str) -> Unresolved {
        let activity = Activity {
            agent: Agent::ClaudeCode,
            session_id: "s1".into(),
            root_session_id: "s1".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: "1".into(),
            tool: "tool".into(),
            kind,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: Vec::new(),
            location: location.into(),
            commands: Vec::new(),
            phase: Phase::Succeeded,
            reason: None,
            error: None,
            truncated: None,
            at: 1,
        };

        Unresolved::settled(activity, PROJECT.into())
    }

    /// The records of `command`, run in `/w`, that exited `0` and printed `output`.
    fn succeeded(command: &str, output: &str) -> Vec<Unresolved> {
        let finish = Finish {
            exited_cleanly: true,
            output: output.split('\n').collect(),
        };
        let subs = parse(command, Path::new(PROJECT));

        shell_success(plain(Kind::Shell, PROJECT), &subs, &finish)
    }

    /// Those records of [`succeeded`] that only add paths to the call.
    fn shell(command: &str, output: &str) -> Vec<Unresolved> {
        let mut records = succeeded(command, output);
        records.retain(|record| !record.stands_alone);
        records
    }

    fn paths(activity: &Activity) -> Vec<String> {
        let paths = activity.paths.iter();
        paths.map(|path| path.display().to_string()).collect()
    }

    fn lit(activities: &[Activity]) -> Vec<(Kind, Vec<String>)> {
        let lit = activities.iter();
        lit.map(|activity| (activity.kind, paths(activity)))
            .collect()
    }

    fn numbered_files(count: usize) -> Vec<&'static str> {
        (0..count)
            .map(|i| &*format!("/w/src/{i}.rs").leak())
            .collect()
    }

    #[test]
    fn a_command_gives_one_record_per_kind_of_access() {
        let disk = Disk::new(&["/w/a.rs", "/w/b.rs", "/w/c.rs", "/w/src/", "/w/check.sh"]);

        for (command, expected) in [
            ("cat a.rs", vec![(Kind::Read, vec!["/w/a.rs"])]),
            (
                "cat a.rs && head b.rs a.rs",
                vec![(Kind::Read, vec!["/w/a.rs", "/w/b.rs"])],
            ),
            ("sed -i s/a/b/ a.rs", vec![(Kind::Write, vec!["/w/a.rs"])]),
            ("ls src", vec![(Kind::Search, vec!["/w/src"])]),
            ("sh check.sh", vec![(Kind::Shell, vec!["/w/check.sh"])]),
            (
                "sh check.sh; ls src; sed -i s/a/b/ b.rs; cat a.rs",
                vec![
                    (Kind::Write, vec!["/w/b.rs"]),
                    (Kind::Read, vec!["/w/a.rs"]),
                    (Kind::Search, vec!["/w/src"]),
                    (Kind::Shell, vec!["/w/check.sh"]),
                ],
            ),
            // Only a search takes a folder.
            ("cat src; make src", vec![]),
            ("cat missing.rs", vec![]),
            ("rm a.rs", vec![]),
        ] {
            let expected: Vec<(Kind, Vec<String>)> = expected
                .into_iter()
                .map(|(kind, paths)| (kind, paths.into_iter().map(str::to_owned).collect()))
                .collect();
            assert_eq!(
                lit(&disk.resolve(shell(command, ""))),
                expected,
                "{command}"
            );
        }
    }

    #[test]
    fn a_glob_lights_the_files_it_matches_by_what_the_command_does() {
        let disk = Disk::new(&[
            "/w/src/",
            "/w/src/a.rs",
            "/w/src/b.rs",
            "/w/src/.c.rs",
            "/w/src/notes.md",
            "/w/src/dir.rs/",
            "/w/lib/",
            "/w/lib/a.rs",
        ]);
        let a_and_b = || vec!["/w/src/a.rs".to_owned(), "/w/src/b.rs".to_owned()];

        for (command, kind, expected) in [
            ("wc -l src/*.rs", Kind::Read, a_and_b()),
            (
                "for f in src/*.rs; do wc -l $f; done",
                Kind::Read,
                a_and_b(),
            ),
            ("sed -i s/a/b/ src/?.rs", Kind::Write, a_and_b()),
            ("sh -x src/[ab].rs src/?.rs", Kind::Shell, a_and_b()),
            ("cat src/.*.rs", Kind::Read, vec!["/w/src/.c.rs".to_owned()]),
            (
                "cat */a.rs",
                Kind::Read,
                vec!["/w/lib/a.rs".to_owned(), "/w/src/a.rs".to_owned()],
            ),
        ] {
            let lit = lit(&disk.resolve(shell(command, "")));
            assert_eq!(lit, [(kind, expected)], "{command}");
        }

        let crowd = numbered_files(FOUND_LIMIT);
        for (command, kind) in [
            ("cat src/*", Kind::Read),
            ("sed -i s/a/b/ src/*", Kind::Write),
        ] {
            let lit = lit(&Disk::new(&crowd).resolve(shell(command, "")));
            assert_eq!(lit.len(), 1, "{command}");
            assert_eq!((lit[0].0, lit[0].1.len()), (kind, crowd.len()), "{command}");
        }
    }

    #[test]
    fn a_started_delete_names_the_files_its_globs_match_and_no_other_phase_does() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs", "/w/src/b.md"]);
        let in_phase = |phase| {
            let mut plain = plain(Kind::Shell, PROJECT);
            plain.activity.phase = phase;
            let subs = parse("cat src/a.rs && rm src/*.rs", Path::new(PROJECT));
            let activities = disk.resolve(shell_call(plain, &subs));
            let lit = activities.iter().map(|it| (it.write_kind, paths(it)));
            lit.filter(|(_, paths)| !paths.is_empty())
                .collect::<Vec<_>>()
        };

        let a = || vec!["/w/src/a.rs".to_owned()];
        // The delete comes first, since a touch keeps the first badge its call starts with.
        assert_eq!(
            in_phase(Phase::Started),
            [(Some(WriteKind::Deleted), a()), (None, a())]
        );
        assert_eq!(in_phase(Phase::Failed), [(None, a())]);
    }

    #[test]
    fn a_started_delete_names_a_folder_only_when_it_is_recursive() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs", "/w/src/deep/", "/w/src/deep/x.rs"]);

        for (command, expected) in [
            ("rm -r src", &["/w/src"][..]),
            ("rm src src/a.rs", &["/w/src/a.rs"]),
            ("rm -rf sr*", &["/w/src"]),
            ("rm -r src/*", &["/w/src/a.rs", "/w/src/deep"]),
            ("rm -r src/*/", &["/w/src/deep"]),
            ("rm src/*", &["/w/src/a.rs"]),
        ] {
            let mut plain = plain(Kind::Shell, PROJECT);
            plain.activity.phase = Phase::Started;
            let subs = parse(command, Path::new(PROJECT));

            let activities = disk.resolve(shell_call(plain, &subs));

            assert_eq!(paths(&activities[1]), expected, "{command}");
        }
    }

    #[test]
    fn an_ended_delete_counts_once_its_exit_or_the_disk_proves_it() {
        let is_delete_proven = |command: &str, entries: &[&'static str]| {
            let activities = Disk::new(entries).resolve(succeeded(command, ""));
            let mut deletes = activities
                .iter()
                .filter(|it| it.write_kind == Some(WriteKind::Deleted));
            deletes.any(|it| it.paths.is_empty())
        };
        let looped = "for f in src/*.rs; do rm $f; done";
        let left = numbered_files(FOUND_LIMIT + 1);

        assert!(is_delete_proven("rm src/*.rs", &["/w/src/new.rs"]));
        assert!(is_delete_proven(looped, &["/w/src/b.md"]));
        assert!(!is_delete_proven(looped, &["/w/src/a.rs"]));
        assert!(!is_delete_proven(looped, &left));
        // Only a recursive one takes the folder.
        let with_folder = &["/w/src/deep/"];
        assert!(is_delete_proven("rm src/*; ls", with_folder));
        assert!(!is_delete_proven("rm -r src/*; ls", with_folder));
        // One that is left leaves the whole call unproven.
        assert!(!is_delete_proven(
            &format!("{looped}; rm *.md"),
            &["/w/src/a.rs"]
        ));
        assert!(!is_delete_proven("rm a.rs", &[]));
        // A plain name that is still there, or there again, holds the record back.
        let left = &["/w/a.rs", "/w/src/deep/"];
        for command in [
            "rm a.rs; ls",
            "rm a.rs; echo x > a.rs",
            "rm a.rs && echo x > a.rs && rm *.md",
            "rm -r src/deep; ls",
        ] {
            assert!(!is_delete_proven(command, left), "{command}");
        }
        // A plain name may lie outside the project.
        assert!(is_delete_proven("rm /tmp/a.rs; ls", &[]));
        assert!(!is_delete_proven("rm /tmp/a.rs; ls", &["/tmp/a.rs"]));
    }

    #[test]
    fn a_delete_the_disk_must_prove_is_not_claimed_past_the_deadline() {
        let start = Instant::now();
        let is_started = Cell::new(false);
        let clock = || {
            if is_started.replace(true) {
                start + RECOGNITION_LIMIT
            } else {
                start
            }
        };
        let records = succeeded("rm src/*.rs; ls", "");

        let activities = Disk::new(&[]).resolve_at(records, PROJECT, &clock);

        assert!(activities.iter().all(|it| it.write_kind.is_none()));
    }

    #[test]
    fn a_folder_is_listed_once_however_many_globs_look_in_it() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs", "/w/src/b.md"]);
        let mut batch = shell("cat src/*.rs", "");
        batch.extend(shell("cat src/*.md", ""));

        let activities = disk.resolve(batch);

        assert_eq!(
            lit(&activities),
            [
                (Kind::Read, vec!["/w/src/a.rs".to_owned()]),
                (Kind::Read, vec!["/w/src/b.md".to_owned()]),
            ]
        );
        assert_eq!(*disk.listings.borrow(), [Path::new("/w/src")]);
    }

    #[test]
    fn a_calls_first_record_sits_where_it_ended_and_its_changes_keep_their_order() {
        const OTHER: &str = "/work/other";

        for (command, expected) in [
            (
                "git -C /work/other push && git push",
                vec![
                    (Kind::Shell, PROJECT),
                    (Kind::Git, OTHER),
                    (Kind::Git, PROJECT),
                ],
            ),
            (
                "git -C /work/other push && touch notes.md",
                vec![
                    (Kind::Shell, PROJECT),
                    (Kind::Git, OTHER),
                    (Kind::Write, PROJECT),
                ],
            ),
            (
                "git push && git -C /work/other push",
                vec![(Kind::Git, PROJECT), (Kind::Git, OTHER)],
            ),
            // An edit never leads.
            (
                "sed -i s/a/b/ a.rs && git push",
                vec![
                    (Kind::Shell, PROJECT),
                    (Kind::Write, PROJECT),
                    (Kind::Git, PROJECT),
                ],
            ),
            (
                "git push && sed -i s/a/b/ a.rs",
                vec![(Kind::Git, PROJECT), (Kind::Write, PROJECT)],
            ),
        ] {
            let records = succeeded(command, "");

            let produced: Vec<_> = records
                .iter()
                .filter(|record| record.stands_alone || record.activity.kind == Kind::Write)
                .map(|record| {
                    let activity = &record.activity;
                    (activity.kind, activity.location.to_str().unwrap())
                })
                .collect();
            assert_eq!(produced, expected, "{command}");
        }
    }

    #[test]
    fn a_search_lights_the_files_its_lines_start_with() {
        let disk = Disk::new(&[
            "/w/src/",
            "/w/src/a.rs",
            "/w/src/b.rs",
            "/w/other.rs",
            "/w/needle/",
            "/w/needle/keep.txt",
        ]);

        for (command, output, expected) in [
            (
                "grep -rn needle src",
                "src/a.rs:1:fn needle() {\nsrc/b.rs:3:needle()",
                vec!["/w/src", "/w/src/a.rs", "/w/src/b.rs"],
            ),
            (
                "rg needle src",
                "src/a.rs:needle",
                vec!["/w/src", "/w/src/a.rs"],
            ),
            (
                "grep -l needle src/a.rs src/b.rs",
                "src/b.rs",
                vec!["/w/src/a.rs", "/w/src/b.rs"],
            ),
            (
                "grep -rc needle ./src",
                "./src/a.rs:2",
                vec!["/w/src", "/w/src/a.rs"],
            ),
            (
                "find src -name '*.rs'",
                "src/a.rs\nsrc/b.rs",
                vec!["/w/src", "/w/src/a.rs", "/w/src/b.rs"],
            ),
            (
                "cd src && rg needle .",
                "./a.rs:needle",
                vec!["/w/src", "/w/src/a.rs"],
            ),
            // `other.rs` lies outside the folder searched.
            ("rg needle src", "other.rs:needle", vec!["/w/src"]),
            // The last line's path was cut.
            (
                "rg needle src",
                "src/a.rs:1\nsrc/b.r",
                vec!["/w/src", "/w/src/a.rs"],
            ),
            // The pattern names a folder too.
            ("grep -r needle src", "needle", vec!["/w/src"]),
            (
                "find needle",
                "needle\nneedle/keep.txt",
                vec!["/w/needle", "/w/needle/keep.txt"],
            ),
            (
                "grep needle src/a.rs",
                "needle: other.rs",
                vec!["/w/src/a.rs"],
            ),
        ] {
            let activities = disk.resolve(shell(command, output));

            assert_eq!(activities.len(), 1, "{command}");
            assert_eq!(paths(&activities[0]), expected, "{command}: {output:?}");
        }
    }

    #[test]
    fn a_search_that_failed_lights_only_what_its_command_names() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs"]);
        let subs = parse("rg needle src", Path::new(PROJECT));

        let records = shell_call(plain(Kind::Shell, PROJECT), &subs);

        let expected = [
            (Kind::Shell, vec![]),
            (Kind::Search, vec!["/w/src".to_owned()]),
        ];
        assert_eq!(lit(&disk.resolve(records)), expected);
    }

    #[test]
    fn a_program_that_prints_text_lights_the_paths_in_it() {
        let disk = Disk::new(&["/w/crates/a.rs"]);

        let records = shell("codegraph explore needle", "defined at `crates/a.rs:1`;");

        let expected = [(Kind::Shell, vec!["/w/crates/a.rs".to_owned()])];
        assert_eq!(lit(&disk.resolve(records)), expected);
    }

    #[test]
    fn a_found_path_outside_the_project_is_never_looked_up() {
        let disk = Disk::new(&["/etc/hosts", "/other/a.rs", "/w-old/a.rs"]);
        let text = "/etc/hosts /other/a.rs ../other/a.rs ../../etc/hosts ../w-old/a.rs src/../..";
        let mut search = shell("rg needle /etc", "/etc/hosts:needle");
        search[0].named.clear();
        search[0].stands_alone = true;
        search.push(unknown_tool(plain(Kind::Other, PROJECT), &[&json!(text)]));
        search.push(unknown_tool(
            plain(Kind::Other, "/other"),
            &[&json!({"path": "a.rs"})],
        ));

        for activity in disk.resolve(search) {
            assert_eq!(paths(&activity), [""; 0]);
        }

        for path in &*disk.lookups.borrow() {
            assert!(path.starts_with(PROJECT), "{}", path.display());
        }
    }

    #[test]
    fn a_named_path_outside_the_project_lights() {
        let disk = Disk::new(&["/etc/hosts"]);

        let activities = disk.resolve(shell("cat /etc/hosts", ""));

        assert_eq!(paths(&activities[0]), ["/etc/hosts"]);
    }

    #[test]
    fn a_text_longer_than_any_path_is_looked_up_only_word_by_word() {
        let disk = Disk::new(&["/w/src/a.rs"]);
        let text = format!("{} src/a.rs", "word ".repeat(1_000));

        assert_eq!(disk.lit_by(&json!(text), PROJECT), ["/w/src/a.rs"]);

        assert_eq!(*disk.lookups.borrow(), [Path::new("/w/src/a.rs")]);
    }

    #[test]
    fn past_the_deadline_the_oldest_calls_light_only_named_paths() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs", "/w/src/b.rs"]);
        let start = Instant::now();
        // Jumps past the limit once the first found path has been looked up.
        let clock = || {
            if disk.lookups.borrow().contains(&"/w/src/a.rs".into()) {
                start + RECOGNITION_LIMIT
            } else {
                start
            }
        };
        let older = unknown_tool(plain(Kind::Other, PROJECT), &[&json!("src/b.rs")]);
        let mut adds_only = older.clone();
        adds_only.stands_alone = false;
        let mut batch = vec![adds_only, older];
        batch.extend(shell("ls src/b.rs", ""));
        batch.extend(shell("rg needle src", "src/a.rs:1\nsrc/b.rs:1"));
        let newest = json!({ "path": "src" });
        batch.push(unknown_tool(plain(Kind::Other, PROJECT), &[&newest]));

        let activities = disk.resolve_at(batch, PROJECT, &clock);

        assert_eq!(
            lit(&activities),
            [
                (Kind::Other, vec![]),
                (Kind::Search, vec!["/w/src/b.rs".to_owned()]),
                (Kind::Search, vec!["/w/src".to_owned()]),
                (Kind::Other, vec!["/w/src".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_record_finds_at_most_200_files() {
        let mut entries = numbered_files(FOUND_LIMIT + 1);
        entries.push("/w/src/");
        let disk = Disk::new(&entries);
        let lines = |count: usize| {
            let lines = (0..count).map(|i| format!("src/{i}.rs:1:needle"));
            lines.collect::<Vec<_>>().join("\n")
        };

        for (found, lit) in [(200, 201), (201, 1)] {
            let activities = disk.resolve(shell("rg needle src", &lines(found)));

            assert_eq!(activities[0].paths.len(), lit, "{found} found");
            assert_eq!(activities[0].paths[0], Path::new("/w/src"));
        }

        let text = unknown_tool(plain(Kind::Other, PROJECT), &[&json!(lines(201))]);
        assert_eq!(paths(&disk.resolve(vec![text])[0]), [""; 0]);
    }

    #[test]
    fn a_file_is_looked_up_once_however_many_lines_name_it() {
        let disk = Disk::new(&["/w/src/", "/w/src/a.rs"]);
        let output: Vec<String> = (0..2_000).map(|i| format!("src/a.rs:{i}:needle")).collect();

        disk.resolve(shell("rg needle src", &output.join("\n")));

        let lookups = disk.lookups.borrow();
        let of_file = lookups.iter().filter(|path| path.ends_with("a.rs"));
        assert_eq!(of_file.count(), 1);
    }

    #[test]
    fn the_project_is_worked_out_once_and_only_to_find_paths() {
        let disk = Disk::new(&["/w/a.rs"]);

        disk.resolve(shell("cat a.rs", "text"));
        assert_eq!(disk.project_lookups.get(), 0);

        let record = unknown_tool(plain(Kind::Other, PROJECT), &[&json!("a.rs")]);
        disk.resolve(vec![record.clone(), record]);
        assert_eq!(disk.project_lookups.get(), 1);
    }

    #[test]
    fn a_tool_lights_the_paths_its_strings_name() {
        let disk = Disk::new(&[
            "/w/",
            "/w/a.rs",
            "/w/src/",
            "/w/src/a.rs",
            "/w/src/b.rs",
            "/w/src/12/",
            "/w/12/",
            "/w/my notes.md",
            "/w/notes.md",
            "/w/needle/",
        ]);

        for (value, expected) in [
            (json!("src/a.rs"), vec!["/w/src/a.rs"]),
            (json!("/w/src/a.rs"), vec!["/w/src/a.rs"]),
            (json!({"a": [{"b": "src/a.rs"}]}), vec!["/w/src/a.rs"]),
            (
                json!("{\"a\": [\"src/a.rs\", \"{\\\"b\\\": \\\"src/b.rs\\\"}\"]}"),
                vec!["/w/src/a.rs", "/w/src/b.rs"],
            ),
            (
                json!("see 'src/a.rs' or\n\"src/b.rs\", `src/a.rs`."),
                vec!["/w/src/a.rs", "/w/src/b.rs"],
            ),
            (json!("src/a.rs:12:5: error"), vec!["/w/src/a.rs"]),
            (
                json!("src/a.rs:12: then src/b.rs:3-9"),
                vec!["/w/src/a.rs", "/w/src/b.rs"],
            ),
            (json!("**[a](src/a.rs)."), vec!["/w/src/a.rs"]),
            // A whole string may hold spaces.
            (json!("my notes.md"), vec!["/w/my notes.md"]),
            (json!("needle/"), vec!["/w/needle"]),
            // A bare word is a path only under a key that says so.
            (json!("needle"), vec![]),
            (json!("found the needle. And (needle)..."), vec![]),
            (json!({"query": "needle"}), vec![]),
            (json!({"path": "needle"}), vec!["/w/needle"]),
            (json!({"targetFile": "needle"}), vec!["/w/needle"]),
            (json!({"WORKDIR": "needle"}), vec!["/w/needle"]),
            (json!({"Folder": "needle"}), vec!["/w/needle"]),
            (json!({"rootUri": "needle"}), vec!["/w/needle"]),
            (json!({"paths": ["needle"]}), vec!["/w/needle"]),
            (json!({"path": {"query": "needle"}}), vec![]),
            (json!({"path": "the needle"}), vec![]),
            (json!({"path": ""}), vec![]),
            // Numbered source.
            (
                json!("12\tuse src/a.rs\n  13\tsrc/a.rs\nsrc/b.rs"),
                vec!["/w/src/b.rs"],
            ),
            // A time is no path.
            (json!("at 12:30."), vec![]),
            // The project's own root.
            (json!({"path": "/w"}), vec![]),
            (json!("/w/ ./"), vec![]),
            (json!("missing.rs"), vec![]),
            (json!(12), vec![]),
        ] {
            assert_eq!(disk.lit_by(&value, PROJECT), expected, "{value}");
        }
    }

    #[test]
    fn a_tools_paths_are_relative_to_its_folder_then_the_project() {
        let disk = Disk::new(&["/w/a.rs", "/w/src/", "/w/src/a.rs", "/w/b.rs"]);

        for (value, expected) in [
            (json!("a.rs"), vec!["/w/src/a.rs"]),
            (json!("b.rs"), vec!["/w/b.rs"]),
            (json!({"path": "."}), vec!["/w/src"]),
            // Punctuation in prose, which would name the folder itself.
            (json!("and so on ... or . or"), vec![]),
        ] {
            assert_eq!(disk.lit_by(&value, "/w/src"), expected, "{value}");
        }
    }

    #[test]
    fn a_records_own_paths_come_first_and_none_repeats() {
        let disk = Disk::new(&["/w/a.rs", "/w/b.rs", "/w/c.rs"]);
        let mut record = unknown_tool(plain(Kind::Other, PROJECT), &[&json!("c.rs b.rs a.rs")]);
        record.activity.paths = vec!["/w/gone.rs".into(), "/w/a.rs".into()];
        record.named = ["/w/b.rs", "/w/a.rs"].map(PathBuf::from).into();

        let activities = disk.resolve(vec![record]);

        assert_eq!(
            paths(&activities[0]),
            ["/w/gone.rs", "/w/a.rs", "/w/b.rs", "/w/c.rs"]
        );
    }

    /// The payload that ended call `id` of the recorded Claude Code session.
    fn recorded_end(id: &str) -> Value {
        include_str!("../../../tests/fixtures/claude/tools-hooks.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["payload"].take())
            .find(|payload| {
                payload["tool_use_id"] == id && payload["hook_event_name"] == "PostToolUse"
            })
            .unwrap()
    }

    #[test]
    fn recorded_mcp_results_light_the_files_they_name() {
        const SANDBOX: &str = "/work/tools/sandbox";
        let disk = Disk::new(&[
            "/work/tools/sandbox/src/app.rs",
            "/work/tools/sandbox/crates/a.rs",
            "/work/tools/sandbox/crates/b.rs",
            "/work/tools/sandbox/needle/",
            "/etc/hosts",
        ]);
        let now = Instant::now();

        for (id, tool, expected) in [
            (
                "toolu_tools_14",
                "mcp__probe__text_tool",
                ["crates/a.rs", "needle"],
            ),
            (
                "toolu_tools_15",
                "mcp__codegraph__codegraph_explore",
                ["crates/a.rs", "crates/b.rs"],
            ),
        ] {
            let end = recorded_end(id);
            assert_eq!(end["tool_name"], tool);
            let record = unknown_tool(plain(Kind::Other, SANDBOX), &[&end["tool_response"]]);

            let activities = disk.resolve_at(vec![record], SANDBOX, &|| now);

            let expected = expected.map(|path| Path::new(SANDBOX).join(path));
            assert_eq!(activities[0].paths, expected, "{tool}");
        }
    }

    #[test]
    fn debug_shows_no_text() {
        let mut records = shell("rg needle src", "src/a.rs:the secret");
        records.push(unknown_tool(
            plain(Kind::Other, PROJECT),
            &[&json!({"path": "the secret"})],
        ));
        assert_ne!(records[0].found, Found::Nothing);
        assert_ne!(records[1].found, Found::Nothing);

        assert!(!format!("{records:?}").contains("secret"));
    }

    #[test]
    fn more_than_200_files_give_way_to_the_folder_searched() {
        let files = |count| -> Vec<PathBuf> { (0..count).map(|i| i.to_string().into()).collect() };

        assert_eq!(capped(files(200), PROJECT.into()), files(200));
        assert_eq!(capped(files(201), PROJECT.into()), [Path::new(PROJECT)]);
    }
}

//! Finds which existing files and folders a tool call names, in its command, its input or its
//! output, under fixed limits on the time and the number of files.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_filetree_core::{Activity, Kind};
use serde_json::Value;

use crate::mentions::{Unlogged, locate, path_in};
use crate::shell::{Access, Names, Prints, SubCommand, join_normalized};
use crate::tree::RealFs;
use crate::watch::{project_of, repository_of};

/// How long recognizing one batch may take before it gives up.
pub const RECOGNITION_LIMIT: Duration = Duration::from_millis(250);
/// The most files one record's output may light.
pub const FOUND_LIMIT: usize = 200;

/// One record of a call, before anything looks its paths up on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved {
    pub activity: Activity,
    /// The folder the session works in, which decides what the project is.
    pub home: PathBuf,
    /// What the call itself names, looked up whatever the limits say.
    pub named: Vec<Candidate>,
    /// What its input or output may name, looked up only inside the project and the limits.
    pub found: Found,
    /// Kept even when no path is left; false for a record that only adds paths to its call.
    pub stands_alone: bool,
}

/// A path a call names, which may not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Absolute.
    pub path: PathBuf,
    pub want: Want,
}

/// What must be at a [`Candidate`]'s path for it to count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    File,
    Any,
}

/// Text that may name paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Nothing,
    /// A search's output, and each folder searched with the paths it was given.
    Lines {
        output: Unlogged,
        searches: Vec<Searched>,
    },
    Text(Vec<Text>),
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
/// exist, without the records that only add paths and have none. A record that finds more than
/// [`FOUND_LIMIT`] paths, or is still looking after [`RECOGNITION_LIMIT`], keeps none it found.
#[must_use]
pub fn resolve(batch: Vec<Unresolved>, world: &World) -> Vec<Activity> {
    let mut lookup = Lookup::new(world);

    batch
        .into_iter()
        .filter_map(|record| lookup.resolve(record))
        .collect()
}

/// [`resolve`] against the real disk and clock.
#[must_use]
pub fn resolve_on_disk(batch: Vec<Unresolved>) -> Vec<Activity> {
    resolve(
        batch,
        &World {
            entry: &entry_on_disk,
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
    // shortcut: the deadline covers a whole batch, so the newest calls of a very long history may
    // show only what their commands name; give each call its own deadline if that shows.
    deadline: Instant,
    entries: RefCell<HashMap<PathBuf, Option<Entry>>>,
    /// The project's folders, by a session's home and a record's location.
    projects: HashMap<(PathBuf, PathBuf), Vec<PathBuf>>,
}

impl<'a> Lookup<'a> {
    fn new(world: &'a World<'a>) -> Self {
        Self {
            world,
            deadline: (world.clock)() + RECOGNITION_LIMIT,
            entries: RefCell::default(),
            projects: HashMap::new(),
        }
    }

    fn resolve(&mut self, record: Unresolved) -> Option<Activity> {
        let found = self.found(&record);
        let mut activity = record.activity;

        let named = record.named.into_iter().filter(|candidate| {
            let entry = self.entry(&candidate.path);
            match candidate.want {
                Want::File => entry == Some(Entry::File),
                Want::Any => entry.is_some(),
            }
        });
        for path in named.map(|candidate| candidate.path).chain(found) {
            push_new(&mut activity.paths, path);
        }

        (record.stands_alone || !activity.paths.is_empty()).then_some(activity)
    }

    /// The paths `record` finds; none once a limit is passed.
    fn found(&mut self, record: &Unresolved) -> Vec<PathBuf> {
        if record.found == Found::Nothing || self.is_late() {
            return Vec::new();
        }

        let location = &record.activity.location;
        let projects = self
            .projects
            .entry((record.home.clone(), location.clone()))
            .or_insert_with(|| (self.world.projects)(&record.home, location));
        let projects = projects.clone();

        match &record.found {
            Found::Nothing => Vec::new(),
            Found::Lines { output, searches } => self.within_limits(
                printed_files(output.as_str(), searches)
                    .take_while(|_| !self.is_late())
                    .filter(|path| self.find(path, &projects) == Some(Entry::File)),
            ),
            Found::Text(texts) => {
                let bases: Vec<&Path> = std::iter::once(location)
                    .chain(&projects)
                    .map(PathBuf::as_path)
                    .collect();
                let place =
                    |path: &str| locate(path, &bases, |path| self.find(path, &projects).is_some());
                let is_late = || self.is_late();
                self.within_limits(
                    texts
                        .iter()
                        .flat_map(|text| paths_in(text, &place, &is_late)),
                )
            }
        }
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

/// One record per kind of access `subs` make, cloned from `plain`; `output` only when the call
/// succeeded.
#[must_use]
pub fn shell_records(
    plain: &Unresolved,
    subs: &[SubCommand],
    output: Option<&str>,
) -> Vec<Unresolved> {
    let kinds = [
        (Access::Read, Kind::Read),
        (Access::Edit, Kind::Write),
        (Access::Search, Kind::Search),
        (Access::Run, plain.activity.kind),
    ];

    kinds
        .into_iter()
        .filter_map(|(access, kind)| {
            let of_access: Vec<&Names> = subs
                .iter()
                .filter_map(|sub| sub.names.as_ref())
                .filter(|names| names.access == access)
                .collect();
            let want = match access {
                Access::Search => Want::Any,
                Access::Read | Access::Edit | Access::Run => Want::File,
            };
            let named: Vec<Candidate> = of_access
                .iter()
                .flat_map(|names| &names.paths)
                .map(|path| Candidate {
                    path: path.clone(),
                    want,
                })
                .collect();
            let found = output.map_or(Found::Nothing, |output| printed(&of_access, output));

            (!named.is_empty() || found != Found::Nothing).then(|| Unresolved {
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
        return found_in(&[&Value::from(output)]);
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

    if texts.is_empty() {
        Found::Nothing
    } else {
        Found::Text(texts)
    }
}

/// Adds each string in `value` to `texts`, reading a string that is itself a JSON object or array
/// as one. `is_path` says whether the key holding `value` names a path.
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
        Value::String(text) => {
            if let Some(nested) = nested_json(text) {
                collect_texts(&nested, is_path, texts);
            } else if !text.is_empty() {
                texts.push(Text {
                    text: text.clone().into(),
                    is_path,
                });
            }
        }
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
#[must_use]
pub fn capped(found: Vec<PathBuf>, searched: PathBuf) -> Vec<PathBuf> {
    if found.len() > FOUND_LIMIT {
        vec![searched]
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use agent_filetree_core::{Agent, Phase};
    use serde_json::json;

    use super::*;
    use crate::commits::run_git;
    use crate::shell::parse;

    const PROJECT: &str = "/w";

    /// A disk that holds only the paths it lists, folders with a trailing `/`, and records each
    /// lookup.
    struct Disk {
        entries: Vec<&'static str>,
        lookups: RefCell<Vec<PathBuf>>,
        project_lookups: Cell<usize>,
    }

    impl Disk {
        fn new(entries: &[&'static str]) -> Self {
            Self {
                entries: entries.to_vec(),
                lookups: RefCell::default(),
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

        /// Resolves `batch` in the project `project`, reading `clock`.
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

    /// The records of `command`, run in `/w`, that printed `output`.
    fn shell(command: &str, output: &str) -> Vec<Unresolved> {
        let subs = parse(command, Path::new(PROJECT));
        shell_records(&plain(Kind::Shell, PROJECT), &subs, Some(output))
    }

    fn paths(activity: &Activity) -> Vec<String> {
        let paths = activity.paths.iter();
        paths.map(|path| path.display().to_string()).collect()
    }

    /// Each record's kind and paths.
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
                    (Kind::Read, vec!["/w/a.rs"]),
                    (Kind::Write, vec!["/w/b.rs"]),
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

        let records = shell_records(&plain(Kind::Shell, PROJECT), &subs, None);

        let expected = [(Kind::Search, vec!["/w/src".to_owned()])];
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
    fn past_the_deadline_only_named_paths_light() {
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
        let mut batch = shell("rg needle src", "src/a.rs:1\nsrc/b.rs:1");
        batch.extend(shell("ls src/b.rs", ""));
        batch.push(unknown_tool(
            plain(Kind::Other, PROJECT),
            &[&json!("src/b.rs")],
        ));
        let mut adds_only = unknown_tool(plain(Kind::Other, PROJECT), &[&json!("src/b.rs")]);
        adds_only.stands_alone = false;
        batch.push(adds_only);

        let activities = disk.resolve_at(batch, PROJECT, &clock);

        assert_eq!(
            lit(&activities),
            [
                (Kind::Search, vec!["/w/src".to_owned()]),
                (Kind::Search, vec!["/w/src/b.rs".to_owned()]),
                (Kind::Other, vec![]),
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
        record.named = ["/w/b.rs", "/w/a.rs"]
            .map(|path| Candidate {
                path: path.into(),
                want: Want::File,
            })
            .into();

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
    fn a_folder_in_another_worktree_counts_as_the_project_and_an_unrelated_one_does_not() {
        let temp = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(temp.path()).unwrap();
        let [main, linked, unrelated] = ["main", "linked", "unrelated"].map(|name| dir.join(name));
        fs::create_dir(&main).unwrap();
        run_git(&main, &["init", "-q"]).unwrap();
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ];
        run_git(&main, &commit).unwrap();
        let worktree = ["worktree", "add", "-q", linked.to_str().unwrap()];
        run_git(&main, &worktree).unwrap();
        for folder in [&main, &linked, &unrelated] {
            fs::create_dir_all(folder.join("src")).unwrap();
        }
        fs::write(linked.join("src/a.rs"), "").unwrap();
        fs::write(linked.join("b.rs"), "").unwrap();
        fs::write(unrelated.join("src/a.rs"), "").unwrap();
        fs::write(main.join("c.rs"), "").unwrap();

        let record = |location: &Path| {
            let mut plain = plain(Kind::Other, "");
            plain.activity.location = location.join("src");
            plain.home = main.join("src");
            unknown_tool(plain, &[&json!("a.rs b.rs c.rs src")])
        };
        let activities = resolve_on_disk(vec![record(&linked), record(&unrelated)]);

        assert_eq!(
            activities[0].paths,
            [
                linked.join("src/a.rs"),
                linked.join("b.rs"),
                main.join("c.rs")
            ]
        );
        assert_eq!(activities[1].paths, [main.join("c.rs")]);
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

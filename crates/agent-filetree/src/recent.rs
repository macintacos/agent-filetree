//! Recent folders for the jump picker, ranked by zoxide when it lists any, else by the
//! companion's own history of roots.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::num::NonZeroUsize;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use crate::worker::Worker;

/// How many folders the picker offers.
const SHOWN: usize = 10;

/// How many folders the history file keeps.
const KEPT: usize = 100;

/// Work for the [`Recent`] worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecentJob {
    /// Rank the folders to offer while `root` is shown; the result excludes `root`.
    Rank { root: PathBuf },
    /// Put `dir` first in the companion's history of roots.
    Record(PathBuf),
}

/// A place the picker offers, with the label it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub kind: PlaceKind,
    pub label: String,
}

/// What a [`Place`]'s path names, which decides what picking it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Folder,
    File,
    /// A file, to open at this line.
    Line(NonZeroUsize),
}

/// The folders ranked for a [`RecentJob::Rank`], with that job's `root` as it gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    pub root: PathBuf,
    pub folders: Vec<Place>,
}

/// Where the worker looks: the zoxide program to run, a name looked up on `PATH` or a path;
/// the history file; and the home folder labels shorten to `~`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sources {
    pub zoxide: OsString,
    pub history: PathBuf,
    pub home: Option<PathBuf>,
}

/// The history of roots: `<state>/agent-filetree/roots`, under [`crate::state_home`].
#[must_use]
pub fn history_file(state_home: &Path) -> PathBuf {
    state_home.join("agent-filetree/roots")
}

/// One background thread that runs [`RecentJob`]s in order. Dropping it joins the thread.
#[derive(Debug)]
pub struct Recent {
    worker: Worker<RecentJob>,
}

impl Recent {
    /// Starts the thread; each [`RecentJob::Rank`]'s folders arrive on the returned receiver.
    #[must_use]
    pub fn spawn(sources: Sources) -> (Recent, Receiver<Ranking>) {
        let (results, ranked) = mpsc::channel();

        // Ignores the token: every root still queued on drop is recorded.
        let worker = Worker::spawn(move |queue: Receiver<RecentJob>, _shutdown| {
            for job in queue {
                match job {
                    RecentJob::Rank { root } => {
                        let folders = rank(&sources, &root);
                        if results.send(Ranking { root, folders }).is_err() {
                            return;
                        }
                    }
                    RecentJob::Record(dir) => {
                        if let Err(error) = record(&sources.history, &dir) {
                            tracing::warn!(
                                %error,
                                file = %sources.history.display(),
                                "recording a recent folder"
                            );
                        }
                    }
                }
            }
        });

        (Recent { worker }, ranked)
    }

    /// Queues `job` behind the ones already sent.
    pub fn submit(&self, job: RecentJob) {
        self.worker.submit(job);
    }
}

/// The folders to offer while `root` is shown: zoxide's, else the history file's.
fn rank(sources: &Sources, root: &Path) -> Vec<Place> {
    // zoxide keeps the logical path, so a symlink to the canonical root must not count as
    // another folder.
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let offered = |path: &Path| {
        path.is_dir() && fs::canonicalize(path).is_ok_and(|path| path != canonical_root)
    };

    let mut paths = top(zoxide(&sources.zoxide, root), root, offered);
    if paths.is_empty() {
        let history = match fs::read(&sources.history) {
            Ok(history) => history,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::warn!(
                    %error,
                    file = %sources.history.display(),
                    "reading the recent folders"
                );
                Vec::new()
            }
        };
        paths = top(paths_by_line(&history), root, offered);
    }

    paths
        .into_iter()
        .map(|path| Place {
            label: label(&path, sources.home.as_deref()),
            path,
            kind: PlaceKind::Folder,
        })
        .collect()
}

/// zoxide's ranked folders, leaving out `root`; empty when zoxide is missing or fails.
fn zoxide(program: &OsStr, root: &Path) -> Vec<PathBuf> {
    let output = Command::new(program)
        .args(["query", "--list", "--exclude"])
        .arg(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();

    match output {
        Ok(output) if output.status.success() => paths_by_line(&output.stdout),
        Ok(output) => {
            tracing::warn!(status = %output.status, "zoxide query failed");
            Vec::new()
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::debug!("zoxide is not installed");
            Vec::new()
        }
        Err(error) => {
            tracing::warn!(%error, "running zoxide");
            Vec::new()
        }
    }
}

/// The non-empty lines of line-per-path text, as zoxide lists and the history file keeps.
fn lines(contents: &[u8]) -> impl Iterator<Item = &[u8]> {
    contents
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
}

/// The paths in line-per-path text, in its order.
fn paths_by_line(contents: &[u8]) -> Vec<PathBuf> {
    lines(contents)
        .map(|line| PathBuf::from(OsStr::from_bytes(line)))
        .collect()
}

/// The first [`SHOWN`] of `paths` that `offered` accepts, leaving out `root`.
fn top(
    paths: impl IntoIterator<Item = PathBuf>,
    root: &Path,
    offered: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|path| path != root && offered(path))
        .take(SHOWN)
        .collect()
}

/// `path` with a leading `home` shown as `~`.
fn label(path: &Path, home: Option<&Path>) -> String {
    let home = home.filter(|home| home.is_absolute());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Puts `dir` first in the history `file`, once, keeping at most [`KEPT`] lines.
// ponytail: recency-only ranking; rank by frecency like zoxide's if users miss it.
// ponytail: two companions racing a write lose one entry (last rename wins); lock the file
// if entries go missing.
fn record(file: &Path, dir: &Path) -> io::Result<()> {
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let dir = dir.as_os_str().as_bytes();
    // A newline would split the path across two lines of the line-per-path file.
    if dir.contains(&b'\n') {
        return Ok(());
    }

    let history = match fs::read(file) {
        Ok(history) => history,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let mut entries = vec![dir];
    entries.extend(lines(&history).filter(|line| *line != dir).take(KEPT - 1));
    let mut contents = entries.join(&b'\n');
    contents.push(b'\n');

    crate::write_atomic(file, &contents)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn script(dir: &Path, body: &str) -> OsString {
        let path = dir.join("zoxide");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.into()
    }

    fn folders(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| {
                let path = dir.join(name);
                fs::create_dir_all(&path).unwrap();
                path
            })
            .collect()
    }

    fn sources(zoxide: OsString, history: PathBuf) -> Sources {
        Sources {
            zoxide,
            history,
            home: None,
        }
    }

    fn paths(ranked: Vec<Place>) -> Vec<PathBuf> {
        ranked.into_iter().map(|folder| folder.path).collect()
    }

    #[test]
    fn top_stops_at_shown() {
        let paths = (0..12).map(|n| PathBuf::from(format!("/f{n}")));

        let kept = top(paths, Path::new("/root"), |_| true);

        assert_eq!(kept.len(), SHOWN);
        assert_eq!(kept[0], PathBuf::from("/f0"));
        assert_eq!(kept[9], PathBuf::from("/f9"));
    }

    #[test]
    fn top_skips_the_root_and_non_directories() {
        let paths = ["/root", "/file", "/dir"].map(PathBuf::from);

        let kept = top(paths, Path::new("/root"), |path| path != Path::new("/file"));

        assert_eq!(kept, [PathBuf::from("/dir")]);
    }

    #[test]
    fn rank_offers_zoxides_folders() {
        let temp = tempfile::tempdir().unwrap();
        let [a, b] = folders(temp.path(), &["a", "b"]).try_into().unwrap();
        let zoxide = script(
            temp.path(),
            &format!("printf '%s\\n' '{}' '{}'", b.display(), a.display()),
        );

        let ranked = rank(&sources(zoxide, temp.path().join("roots")), temp.path());

        assert_eq!(paths(ranked), [b, a]);
    }

    #[test]
    fn rank_asks_zoxide_to_exclude_the_root() {
        let temp = tempfile::tempdir().unwrap();
        let args = temp.path().join("args");
        let zoxide = script(
            temp.path(),
            &format!("printf '%s\\n' \"$@\" > '{}'", args.display()),
        );
        let root = temp.path().join("shown");

        rank(&sources(zoxide, temp.path().join("roots")), &root);

        assert_eq!(
            fs::read_to_string(args).unwrap(),
            format!("query\n--list\n--exclude\n{}\n", root.display())
        );
    }

    #[test]
    fn rank_falls_back_to_the_history_without_zoxide_folders() {
        let temp = tempfile::tempdir().unwrap();
        let [a, b] = folders(temp.path(), &["a", "b"]).try_into().unwrap();
        let history = temp.path().join("roots");
        fs::write(&history, format!("{}\n{}\n", b.display(), a.display())).unwrap();
        let bin = tempfile::tempdir().unwrap();

        for zoxide in [
            bin.path().join("missing").into(),
            script(bin.path(), "exit 1"),
            script(bin.path(), "true"),
        ] {
            let ranked = rank(&sources(zoxide, history.clone()), temp.path());

            assert_eq!(paths(ranked), [b.clone(), a.clone()]);
        }
    }

    #[test]
    fn rank_leaves_out_a_symlink_to_the_root() {
        let temp = tempfile::tempdir().unwrap();
        let [root, other] = folders(temp.path(), &["root", "other"]).try_into().unwrap();
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let history = temp.path().join("roots");
        fs::write(
            &history,
            format!("{}\n{}\n", link.display(), other.display()),
        )
        .unwrap();

        let ranked = rank(&sources(temp.path().join("missing").into(), history), &root);

        assert_eq!(paths(ranked), [other]);
    }

    #[test]
    fn worker_sends_each_ranking() {
        let temp = tempfile::tempdir().unwrap();
        let [a] = folders(temp.path(), &["a"]).try_into().unwrap();
        let history = temp.path().join("state/roots");
        let (recent, ranked) = Recent::spawn(sources(temp.path().join("missing").into(), history));

        recent.submit(RecentJob::Record(a.clone()));
        recent.submit(RecentJob::Rank {
            root: temp.path().into(),
        });

        let ranking = ranked.recv().unwrap();
        assert_eq!(ranking.root, temp.path());
        assert_eq!(paths(ranking.folders), [fs::canonicalize(a).unwrap()]);
    }

    #[test]
    fn dropping_it_records_every_queued_root() {
        let temp = tempfile::tempdir().unwrap();
        let [a, b] = folders(temp.path(), &["a", "b"]).try_into().unwrap();
        let history = temp.path().join("roots");
        let missing = temp.path().join("missing").into();
        let (recent, _ranked) = Recent::spawn(sources(missing, history.clone()));

        recent.submit(RecentJob::Record(a.clone()));
        recent.submit(RecentJob::Record(b.clone()));
        drop(recent);

        let recorded = paths_by_line(&fs::read(history).unwrap());
        assert_eq!(recorded, [b, a].map(|dir| fs::canonicalize(dir).unwrap()));
    }

    #[test]
    fn record_puts_a_folder_first_once() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("roots");

        record(&file, Path::new("/a")).unwrap();
        record(&file, Path::new("/b")).unwrap();
        record(&file, Path::new("/a")).unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), "/a\n/b\n");
    }

    #[test]
    fn record_keeps_the_newest_hundred() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("roots");

        for n in 0..=KEPT {
            record(&file, Path::new(&format!("/f{n}"))).unwrap();
        }

        let history = paths_by_line(&fs::read(&file).unwrap());
        assert_eq!(history.len(), KEPT);
        assert_eq!(history[0], PathBuf::from(format!("/f{KEPT}")));
        assert_eq!(history[KEPT - 1], PathBuf::from("/f1"));
    }

    #[test]
    fn record_creates_the_missing_folder() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state/agent-filetree/roots");

        record(&file, Path::new("/a")).unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), "/a\n");
    }

    #[test]
    fn record_writes_a_symlinked_folder_by_its_canonical_path() {
        let temp = tempfile::tempdir().unwrap();
        let [real] = folders(temp.path(), &["real"]).try_into().unwrap();
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = temp.path().join("roots");

        record(&file, &link).unwrap();

        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("{}\n", fs::canonicalize(&real).unwrap().display())
        );
    }

    #[test]
    fn record_skips_a_path_holding_a_newline() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("roots");
        record(&file, Path::new("/a")).unwrap();

        record(&file, Path::new("/b\nc")).unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), "/a\n");
    }

    #[test]
    fn label_shortens_the_home_folder() {
        let home = Some(Path::new("/h/me"));

        assert_eq!(label(Path::new("/h/me/code"), home), "~/code");
        assert_eq!(label(Path::new("/h/me"), home), "~");
        assert_eq!(label(Path::new("/h/meow"), home), "/h/meow");
        assert_eq!(label(Path::new("/h/me/code"), None), "/h/me/code");
    }

    #[test]
    fn label_ignores_an_empty_home() {
        assert_eq!(label(Path::new("/h/me"), Some(Path::new(""))), "/h/me");
    }

    #[test]
    fn history_file_lives_under_the_state_home() {
        assert_eq!(
            history_file(Path::new("/state")),
            PathBuf::from("/state/agent-filetree/roots")
        );
    }
}

//! Recent folders for the jump picker, ranked by zoxide when it lists any, else by the
//! companion's own history of roots.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

/// How many folders the picker offers.
pub const SHOWN: usize = 10;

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

/// A folder the picker offers, with the label it shows: the path with the home folder as `~`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFolder {
    pub path: PathBuf,
    pub label: String,
}

/// Where the worker looks: the zoxide program (`"zoxide"`, found on `PATH`), the history
/// file, and the home folder labels shorten to `~`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sources {
    pub zoxide: OsString,
    pub history: PathBuf,
    pub home: Option<PathBuf>,
}

/// The history of roots: `<state>/agent-filetree/roots`, under [`crate::state_home`].
#[must_use]
pub fn history_file(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    Some(crate::state_home(xdg_state_home, home)?.join("agent-filetree/roots"))
}

/// One background thread that runs [`RecentJob`]s in order. Dropping it joins the thread.
#[derive(Debug)]
pub struct Recent {
    jobs: Option<Sender<RecentJob>>,
    worker: Option<JoinHandle<()>>,
}

impl Recent {
    /// Starts the thread; each [`RecentJob::Rank`]'s folders arrive on the returned receiver.
    #[must_use]
    pub fn spawn(sources: Sources) -> (Recent, Receiver<Vec<RecentFolder>>) {
        let (jobs, queue) = mpsc::channel::<RecentJob>();
        let (results, ranked) = mpsc::channel();

        let worker = thread::spawn(move || {
            for job in queue {
                match job {
                    RecentJob::Rank { root } => {
                        if results.send(rank(&sources, &root)).is_err() {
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

        let recent = Recent {
            jobs: Some(jobs),
            worker: Some(worker),
        };

        (recent, ranked)
    }

    /// Queues `job` behind the ones already sent.
    pub fn submit(&self, job: RecentJob) {
        if let Some(jobs) = &self.jobs {
            // Fails only after the worker panicked, when nothing would run it.
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Recent {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            // A worker panic was already reported by the panic hook.
            let _ = worker.join();
        }
    }
}

/// The folders to offer while `root` is shown: zoxide's, else the history file's.
fn rank(sources: &Sources, root: &Path) -> Vec<RecentFolder> {
    let is_dir = |path: &Path| path.is_dir();

    let mut paths = top(zoxide(&sources.zoxide, root), root, is_dir);
    if paths.is_empty() {
        let history = fs::read(&sources.history).unwrap_or_default();
        paths = top(read_history(&history), root, is_dir);
    }

    paths
        .into_iter()
        .map(|path| RecentFolder {
            label: label(&path, sources.home.as_deref()),
            path,
        })
        .collect()
}

/// zoxide's ranked folders, leaving out `root`; empty when zoxide is missing or fails.
fn zoxide(program: &OsStr, root: &Path) -> Vec<PathBuf> {
    let output = Command::new(program)
        .args(["query", "--list", "--score", "--exclude"])
        .arg(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();

    match output {
        Ok(output) if output.status.success() => parse_zoxide(&output.stdout),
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

/// The paths in `zoxide query --list --score` output, in its order, without the scores.
fn parse_zoxide(output: &[u8]) -> Vec<PathBuf> {
    output
        .split(|&byte| byte == b'\n')
        .filter_map(|line| {
            let line = line.trim_ascii_start();
            let space = line.iter().position(|&byte| byte == b' ')?;
            Some(PathBuf::from(OsStr::from_bytes(&line[space + 1..])))
        })
        .collect()
}

/// The paths in a history file, most recent first.
fn read_history(contents: &[u8]) -> Vec<PathBuf> {
    contents
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| PathBuf::from(OsStr::from_bytes(line)))
        .collect()
}

/// The first [`SHOWN`] of `paths` that `is_dir` accepts, leaving out `root`.
fn top(
    paths: impl IntoIterator<Item = PathBuf>,
    root: &Path,
    is_dir: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|path| path != root && is_dir(path))
        .take(SHOWN)
        .collect()
}

/// `path` with a leading `home` shown as `~`.
fn label(path: &Path, home: Option<&Path>) -> String {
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
    let dir = dir.as_os_str().as_bytes();
    if dir.contains(&b'\n') {
        return Ok(());
    }

    let old = match fs::read(file) {
        Ok(old) => old,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let mut lines = vec![dir];
    lines.extend(
        old.split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty() && *line != dir)
            .take(KEPT - 1),
    );
    let mut contents = lines.join(&b'\n');
    contents.push(b'\n');

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = file.with_file_name(format!("roots.{}.tmp", std::process::id()));
    fs::write(&temp, contents)?;
    fs::rename(&temp, file)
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

    fn paths(ranked: Vec<RecentFolder>) -> Vec<PathBuf> {
        ranked.into_iter().map(|folder| folder.path).collect()
    }

    #[test]
    fn parse_zoxide_keeps_its_order_and_drops_the_score() {
        let output = b"  12.5 /b\n   3.0 /a dir\n100.0 /c\n";

        assert_eq!(
            parse_zoxide(output),
            [PathBuf::from("/b"), "/a dir".into(), "/c".into()]
        );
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
            &format!("printf '  9.0 %s\\n' '{}' '{}'", b.display(), a.display()),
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
            format!("query\n--list\n--score\n--exclude\n{}\n", root.display())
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
    fn worker_sends_each_ranking() {
        let temp = tempfile::tempdir().unwrap();
        let [a] = folders(temp.path(), &["a"]).try_into().unwrap();
        let history = temp.path().join("state/roots");
        let (recent, ranked) = Recent::spawn(sources(temp.path().join("missing").into(), history));

        recent.submit(RecentJob::Record(a.clone()));
        recent.submit(RecentJob::Rank {
            root: temp.path().into(),
        });

        assert_eq!(paths(ranked.recv().unwrap()), [a]);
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

        let history = read_history(&fs::read(&file).unwrap());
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
    fn history_file_uses_an_absolute_xdg_state_home() {
        assert_eq!(
            history_file(Some("/state".into()), Some("/home/me".into())),
            Some(PathBuf::from("/state/agent-filetree/roots"))
        );
    }

    #[test]
    fn history_file_falls_back_to_home_when_xdg_state_home_is_unset_empty_or_relative() {
        let expected = Some(PathBuf::from("/home/me/.local/state/agent-filetree/roots"));

        assert_eq!(history_file(None, Some("/home/me".into())), expected);
        assert_eq!(
            history_file(Some("".into()), Some("/home/me".into())),
            expected
        );
        assert_eq!(
            history_file(Some("state".into()), Some("/home/me".into())),
            expected
        );
    }

    #[test]
    fn history_file_is_none_without_either() {
        assert_eq!(history_file(None, None), None);
        assert_eq!(history_file(Some("relative".into()), Some("".into())), None);
    }
}

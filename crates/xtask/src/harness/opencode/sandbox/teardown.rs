//! Teardown: the session sweep through [`Api`], stopping the server, and the report.

use std::io;
use std::path::Path;
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use super::curl::session_list_target;

const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_POLL: Duration = Duration::from_millis(100);

/// The ids in a session list, all of which must lie in `project_dir`: the data dir is
/// shared, and teardown deletes every id listed.
pub(super) fn session_ids(list_json: &str, project_dir: &Path) -> anyhow::Result<Vec<String>> {
    let json: serde_json::Value =
        serde_json::from_str(list_json).context("parsing the session list")?;
    let sessions = json["data"]
        .as_array()
        .context("the session list has no data array")?;

    // The server reports dirs as strings, so none can match one that is not UTF-8.
    let Some(dir) = project_dir.to_str() else {
        anyhow::bail!("session outside {}", project_dir.display());
    };
    for session in sessions {
        let location = session["location"]["directory"]
            .as_str()
            .context("a session has no string location.directory")?;
        if location != dir {
            anyhow::bail!("session outside {}", project_dir.display());
        }
    }

    sessions
        .iter()
        .map(|session| {
            session["id"]
                .as_str()
                .map(str::to_owned)
                .context("a session has no string id")
        })
        .collect()
}

/// The sandbox server's HTTP API, as teardown uses it. Each call fails when the request
/// fails or answers an error status.
pub(super) trait Api {
    /// The body of a `GET` of `target`.
    fn get(&self, target: &str) -> anyhow::Result<String>;

    /// `DELETE`s `target`.
    fn delete(&self, target: &str) -> anyhow::Result<()>;
}

/// What a session sweep did: how many sessions it deleted, and why it stopped short.
#[derive(Debug)]
pub(super) struct Sweep {
    pub(super) deleted: usize,
    pub(super) failure: Option<anyhow::Error>,
}

pub(super) const SWEEP_ROUNDS: usize = 5;

/// Deletes every session under `project_dir`, re-listing since the list is paged, for up
/// to five rounds.
pub(super) fn delete_sessions(api: &impl Api, project_dir: &Path) -> Sweep {
    let target = session_list_target(project_dir);
    let mut deleted = 0;
    let mut last_err = None;

    for _ in 0..SWEEP_ROUNDS {
        let ids = match api
            .get(&target)
            .and_then(|list| session_ids(&list, project_dir))
        {
            Ok(ids) => ids,
            Err(err) => {
                return Sweep {
                    deleted,
                    failure: Some(err),
                };
            }
        };
        if ids.is_empty() {
            return Sweep {
                deleted,
                failure: None,
            };
        }
        for id in ids {
            match api.delete(&format!("/api/session/{id}")) {
                Ok(()) => deleted += 1,
                Err(err) => last_err = Some(err),
            }
        }
    }

    let remain = format!("sessions remain after {SWEEP_ROUNDS} rounds");
    Sweep {
        deleted,
        failure: Some(match last_err {
            Some(err) => err.context(remain),
            None => anyhow::anyhow!(remain),
        }),
    }
}

/// What became of the server at teardown.
#[derive(Debug)]
pub(super) enum Server {
    NotStarted,
    Stopped(u32),
    StillRunning(u32),
    SignalFailed(u32, Errno),
}

/// What teardown did: the server's fate, the sweep if one ran, and the root's removal.
#[derive(Debug)]
pub(super) struct Teardown {
    pub(super) server: Server,
    pub(super) sweep: Option<Sweep>,
    pub(super) removed: io::Result<()>,
}

impl Teardown {
    /// The report lines, without the `try sandbox: ` prefix.
    pub(super) fn lines(&self, project_dir: &Path, root: &Path) -> Vec<String> {
        let mut lines = Vec::new();
        let deleted = self
            .sweep
            .as_ref()
            .map_or_else(|| "?".to_owned(), |sweep| sweep.deleted.to_string());

        if let Some(failure) = self.sweep.as_ref().and_then(|sweep| sweep.failure.as_ref()) {
            lines.push(format!("could not delete sessions: {failure:#}"));
        }
        let server_line = match &self.server {
            Server::NotStarted => None,
            Server::Stopped(pid) => Some(format!(
                "deleted {deleted} session(s), stopped server {pid}"
            )),
            Server::StillRunning(pid) => Some(format!(
                "deleted {deleted} session(s); server {pid} did not stop within {} s",
                STOP_TIMEOUT.as_secs()
            )),
            Server::SignalFailed(pid, err) => Some(format!(
                "deleted {deleted} session(s); could not stop server {pid}: {err}"
            )),
        };
        if let Some(line) = server_line {
            lines.push(line);
            if !self.swept() {
                lines.push(format!(
                    "sessions under {} may remain",
                    project_dir.display()
                ));
            }
        }
        if let Err(err) = &self.removed {
            lines.push(format!("could not remove {}: {err}", root.display()));
        }

        lines
    }

    pub(super) fn left_nothing_behind(&self) -> bool {
        self.removed.is_ok()
            && match self.server {
                Server::NotStarted => true,
                Server::Stopped(_) => self.swept(),
                Server::StillRunning(_) | Server::SignalFailed(..) => false,
            }
    }

    fn swept(&self) -> bool {
        self.sweep
            .as_ref()
            .is_some_and(|sweep| sweep.failure.is_none())
    }
}

/// SIGTERMs the server's process group, then waits up to [`STOP_TIMEOUT`]. Never
/// SIGKILLs: the server writes to the shared data dir.
pub(super) fn stop_server(server: &mut Child) -> Server {
    let id = server.id();
    if matches!(server.try_wait(), Ok(Some(_))) {
        return Server::Stopped(id);
    }

    let pid = Pid::from_raw(i32::try_from(id).expect("a pid fits in i32"));
    if let Err(err) = killpg(pid, Signal::SIGTERM)
        && err != Errno::ESRCH
    {
        return Server::SignalFailed(id, err);
    }

    let deadline = Instant::now() + STOP_TIMEOUT;
    while Instant::now() < deadline {
        if matches!(server.try_wait(), Ok(Some(_))) {
            return Server::Stopped(id);
        }
        thread::sleep(STOP_POLL);
    }

    Server::StillRunning(id)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    const DIR: &str = "/private/var/x y";
    const LIST: &str = "/api/session?directory=%2Fprivate%2Fvar%2Fx%20y";

    fn list(dirs: &[(&str, &str)]) -> String {
        let data: Vec<_> = dirs
            .iter()
            .map(|(id, dir)| serde_json::json!({"id": id, "location": {"directory": dir}}))
            .collect();
        serde_json::json!({ "data": data }).to_string()
    }

    /// Answers each `GET` with the next queued list and records every call.
    struct FakeApi {
        lists: RefCell<VecDeque<anyhow::Result<String>>>,
        failing_deletes: RefCell<Vec<String>>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeApi {
        fn new(lists: Vec<anyhow::Result<String>>) -> Self {
            Self {
                lists: RefCell::new(lists.into()),
                failing_deletes: RefCell::new(Vec::new()),
                calls: RefCell::new(Vec::new()),
            }
        }

        fn deletes(&self) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .filter_map(|call| call.strip_prefix("DELETE ").map(str::to_owned))
                .collect()
        }
    }

    impl Api for FakeApi {
        fn get(&self, target: &str) -> anyhow::Result<String> {
            self.calls.borrow_mut().push(format!("GET {target}"));
            self.lists
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| Ok(list(&[("s", DIR)])))
        }

        fn delete(&self, target: &str) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(format!("DELETE {target}"));
            let mut failing = self.failing_deletes.borrow_mut();
            if let Some(at) = failing.iter().position(|t| t == target) {
                failing.remove(at);
                anyhow::bail!("500");
            }
            Ok(())
        }
    }

    #[test]
    fn an_outside_session_aborts_before_any_delete() {
        let api = FakeApi::new(vec![Ok(list(&[("in", DIR), ("out", "/home/me")]))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), Vec::<String>::new());
        assert_eq!(sweep.deleted, 0);
        assert!(
            sweep
                .failure
                .unwrap()
                .to_string()
                .contains("session outside")
        );
    }

    #[test]
    fn a_sweep_deletes_until_the_list_empties() {
        let api = FakeApi::new(vec![Ok(list(&[("a", DIR), ("b", DIR)])), Ok(list(&[]))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), ["/api/session/a", "/api/session/b"]);
        assert_eq!(api.calls.borrow()[0], format!("GET {LIST}"));
        assert_eq!(sweep.deleted, 2);
        assert!(sweep.failure.is_none());
    }

    #[test]
    fn a_sweep_fails_when_the_list_never_empties() {
        let api = FakeApi::new(Vec::new());

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes().len(), 5);
        assert_eq!(sweep.deleted, 5);
        assert!(sweep.failure.is_some());
    }

    #[test]
    fn a_sweep_that_keeps_failing_to_delete_gives_the_cause() {
        let api = FakeApi::new(Vec::new());
        api.failing_deletes
            .borrow_mut()
            .extend(std::iter::repeat_n("/api/session/s".to_owned(), 5));

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(
            format!("{:#}", sweep.failure.unwrap()),
            "sessions remain after 5 rounds: 500"
        );
    }

    #[test]
    fn a_failed_list_fails_before_any_delete() {
        let api = FakeApi::new(vec![Err(anyhow::anyhow!("curl failed"))]);

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(api.deletes(), Vec::<String>::new());
        assert_eq!(sweep.failure.unwrap().to_string(), "curl failed");
    }

    #[test]
    fn a_failed_delete_is_retried_next_round() {
        let api = FakeApi::new(vec![
            Ok(list(&[("a", DIR), ("b", DIR)])),
            Ok(list(&[("a", DIR)])),
            Ok(list(&[])),
        ]);
        api.failing_deletes
            .borrow_mut()
            .push("/api/session/a".to_owned());

        let sweep = delete_sessions(&api, Path::new(DIR));

        assert_eq!(
            api.deletes(),
            ["/api/session/a", "/api/session/b", "/api/session/a"]
        );
        assert_eq!(sweep.deleted, 2);
        assert!(sweep.failure.is_none());
    }

    #[test]
    fn session_ids_lists_sessions_in_the_project_dir() {
        let dir = Path::new(DIR);

        assert_eq!(
            session_ids(&list(&[("a", DIR), ("b", DIR)]), dir).unwrap(),
            ["a", "b"]
        );
        assert_eq!(session_ids(&list(&[]), dir).unwrap(), Vec::<String>::new());
        assert_eq!(
            session_ids(&list(&[("a", "/private/var/x")]), dir)
                .unwrap_err()
                .to_string(),
            format!("session outside {DIR}")
        );
        assert!(session_ids("not json", dir).is_err());
        assert!(session_ids("{}", dir).is_err());
    }

    #[test]
    fn a_session_without_a_location_is_a_shape_error() {
        assert_eq!(
            session_ids(r#"{"data": [{"id": "a"}]}"#, Path::new(DIR))
                .unwrap_err()
                .to_string(),
            "a session has no string location.directory"
        );
    }

    #[test]
    fn a_project_dir_that_is_not_utf8_matches_no_session() {
        let dir = Path::new(OsStr::from_bytes(b"/p\xff"));

        assert_eq!(
            session_ids(r#"{"data": [{"id": "a"}]}"#, dir)
                .unwrap_err()
                .to_string(),
            format!("session outside {}", dir.display())
        );
    }

    fn swept(deleted: usize) -> Sweep {
        Sweep {
            deleted,
            failure: None,
        }
    }

    fn report(
        server: Server,
        sweep: Option<Sweep>,
        removed: io::Result<()>,
    ) -> (Vec<String>, bool) {
        let teardown = Teardown {
            server,
            sweep,
            removed,
        };
        (
            teardown.lines(Path::new("/p"), Path::new("/r")),
            teardown.left_nothing_behind(),
        )
    }

    #[test]
    fn a_clean_teardown_reports_one_line() {
        assert_eq!(
            report(Server::Stopped(7), Some(swept(3)), Ok(())),
            (
                vec!["deleted 3 session(s), stopped server 7".to_owned()],
                true
            )
        );
        assert_eq!(report(Server::NotStarted, None, Ok(())), (vec![], true));
    }

    #[test]
    fn teardown_reports_what_it_left_behind() {
        let failed = Some(Sweep {
            deleted: 1,
            failure: Some(anyhow::anyhow!("session outside /p")),
        });
        let removal_failed = || Err(io::Error::other("busy"));

        assert_eq!(
            report(Server::Stopped(7), failed, Ok(())),
            (
                vec![
                    "could not delete sessions: session outside /p".to_owned(),
                    "deleted 1 session(s), stopped server 7".to_owned(),
                    "sessions under /p may remain".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Server::Stopped(7), None, Ok(())),
            (
                vec![
                    "deleted ? session(s), stopped server 7".to_owned(),
                    "sessions under /p may remain".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Server::StillRunning(7), Some(swept(2)), Ok(())),
            (
                vec!["deleted 2 session(s); server 7 did not stop within 10 s".to_owned()],
                false
            )
        );
        assert_eq!(
            report(Server::Stopped(7), Some(swept(2)), removal_failed()),
            (
                vec![
                    "deleted 2 session(s), stopped server 7".to_owned(),
                    "could not remove /r: busy".to_owned(),
                ],
                false
            )
        );
        assert_eq!(
            report(Server::NotStarted, None, removal_failed()),
            (vec!["could not remove /r: busy".to_owned()], false)
        );
    }

    #[test]
    fn a_server_that_could_not_be_signalled_is_reported_with_the_error() {
        assert_eq!(
            report(
                Server::SignalFailed(7, Errno::EPERM),
                Some(swept(2)),
                Ok(())
            ),
            (
                vec![format!(
                    "deleted 2 session(s); could not stop server 7: {}",
                    Errno::EPERM
                )],
                false
            )
        );
    }
}

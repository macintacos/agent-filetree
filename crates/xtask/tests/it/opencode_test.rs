//! `xtask test opencode` against stub `opencode` and `curl` binaries in a cleared
//! environment.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use crate::support::stub;

const OPENCODE: &str = r#"if [ "$1" = --version ]; then
	echo "opencode v1.2.3"
	exit 0
fi
if [ "$1" = serve ]; then
	echo "server listening on http://127.0.0.1:1"
	exec sleep 600
fi
printf '%s\n' "$*" >>"$RECORD/turns"
echo '{"type":"error","timestamp":1,"sessionID":"ses_1","error":{"type":"provider.no-route","message":"Model unavailable: openai/gpt-6-luna-fast"}}'
exit 1
"#;

/// Answers the guards check, an empty session list, the provider list in
/// `$RECORD/providers` and an event stream that only connects; records each call's argv and
/// stdin.
const CURL: &str = r#"printf '%s\n' "$*" >>"$RECORD/curl-argv"
cat >>"$RECORD/curl-stdin"
for url; do :; done
case "$url" in
*/api/plugin*) echo '{"data":[{"id":"agent-filetree-guards","state":{"status":"active"}}]}' ;;
*/api/session*) echo '{"data":[]}' ;;
*/api/provider*) cat "$RECORD/providers" ;;
*/api/event*)
	printf 'data: {"type":"server.connected","properties":{}}\n\n'
	exec sleep 600
	;;
esac
"#;

const SHARED: &str = r#"{"version":"1.2.3"}"#;

struct Case {
    tmp: tempfile::TempDir,
}

impl Case {
    /// A temp dir with stub `curl` and `opencode` in `bin/`, `providers` as the provider
    /// list, plus `record/`, `tmp/` and the shared service file under `state/`.
    fn new(providers: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        stub(&bin, "curl", CURL);
        stub(&bin, "opencode", OPENCODE);
        for dir in ["record", "tmp", "state/opencode"] {
            fs::create_dir_all(tmp.path().join(dir)).unwrap();
        }
        fs::write(tmp.path().join("record/providers"), providers).unwrap();
        fs::write(tmp.path().join("state/opencode/service.json"), SHARED).unwrap();

        Self { tmp }
    }

    /// A case whose `bin/` has no `opencode`.
    fn without_opencode() -> Self {
        let case = Self::new("");
        fs::remove_file(case.path("bin/opencode")).unwrap();

        case
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn run(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("TMPDIR", self.path("tmp"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("RECORD", self.path("record"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["test", "opencode"])
            .output()
            .unwrap()
    }

    fn record(&self, name: &str) -> String {
        fs::read_to_string(self.path("record").join(name)).unwrap_or_default()
    }

    /// The shared service file is untouched and the sandbox left nothing in `tmp/`.
    #[track_caller]
    fn assert_left_alone(&self) {
        assert_eq!(
            fs::read_to_string(self.path("state/opencode/service.json")).unwrap(),
            SHARED
        );
        assert_eq!(fs::read_dir(self.path("tmp")).unwrap().count(), 0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn without_opencode_it_says_so() {
    let case = Case::without_opencode();

    let output = case.run();

    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("opencode is not on PATH"), "{stderr}");
    case.assert_left_alone();
}

#[test]
fn without_credentials_it_names_the_provider() {
    let case = Case::new(r#"{"data":[{"id":"opencode"}]}"#);

    let output = case.run();

    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("no credentials for openai"), "{stderr}");
    assert!(
        stderr.contains("deleted 0 session(s), stopped server"),
        "{stderr}"
    );
    assert!(text(&output.stdout).contains("ok: shared service file unchanged"));
    assert!(!case.path("record/turns").exists());
    case.assert_left_alone();
}

#[test]
fn a_failed_first_turn_fails_the_run() {
    let case = Case::new(r#"{"data":[{"id":"openai"}]}"#);

    let output = case.run();

    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("the turn failed:"), "{stderr}");
    assert!(
        stderr.contains("Model unavailable: openai/gpt-6-luna-fast"),
        "{stderr}"
    );
    assert_eq!(case.record("turns").lines().count(), 1);
    case.assert_left_alone();

    let password = case
        .record("curl-stdin")
        .lines()
        .next()
        .unwrap()
        .strip_prefix("user = \"opencode:")
        .unwrap()
        .trim_end_matches('"')
        .to_owned();
    assert!(!case.record("curl-argv").contains(&password));
    assert!(!stderr.contains(&password));
}

//! The `Release` workflow, and `xtask release` against a scratch `origin` with stub `gh` and
//! `mise` binaries.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::{git, stub, write};

fn workflow() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/release.yml");
    fs::read_to_string(path).unwrap()
}

/// The lines of the job `name`, up to the next job.
fn job<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let header = format!("  {name}:");
    text.lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| line.trim().is_empty() || line.starts_with("   "))
        .collect()
}

#[test]
fn only_the_publish_job_can_write_and_only_on_a_pushed_tag() {
    let text = workflow();
    let publish = job(&text, "publish");

    assert_eq!(text.matches("contents: write").count(), 1);
    assert!(publish.contains(&"      contents: write"), "{publish:?}");
    assert!(
        publish.contains(&"    if: github.event_name == 'push'"),
        "{publish:?}"
    );
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const PLUGIN: &str = "plugins/claude/.claude-plugin/plugin.json";
const ARCHIVES: [&str; 4] = [
    "agent-filetree-aarch64-apple-darwin.tar.gz",
    "agent-filetree-aarch64-unknown-linux-gnu.tar.gz",
    "agent-filetree-x86_64-apple-darwin.tar.gz",
    "agent-filetree-x86_64-unknown-linux-gnu.tar.gz",
];

/// GitHub, with `$ORIGIN` as its repo and PR 7 from the branch `release`. Every run and check
/// succeeds unless a file in `$STATE` scripts it.
const GH: &str = r#"
unexpected() {
	echo "unexpected: gh $*" >&2
	exit 1
}

# The next outcome scripted in the file $1, whose last line stays.
next() {
	file="$STATE/$1"
	[ -f "$file" ] || { echo success; return; }
	head -n 1 "$file"
	[ "$(wc -l <"$file")" -le 1 ] || { tail -n +2 "$file" >"$file.rest"; mv "$file.rest" "$file"; }
}

run() {
	outcome=$(next "$1-$event")
	case $outcome in
	missing) return ;;
	in_progress) status=in_progress conclusion= ;;
	*) status=completed conclusion=$outcome ;;
	esac
	printf '{"workflowName":"%s","status":"%s","conclusion":"%s","url":"https://example.invalid/%s-%s"}\n' \
		"$1" "$status" "$conclusion" "$1" "$event"
}

origin() { git -C "$ORIGIN" "$@"; }

# Moves main to the commit in the file $1, if it is there.
land() { [ ! -f "$STATE/$1" ] || origin update-ref refs/heads/main "$(cat "$STATE/$1")"; }

head=$(origin rev-parse release)
case "$1 $2" in
"pr view")
	state=OPEN merged=null
	[ ! -f "$STATE/merged" ] || state=MERGED merged="{\"oid\":\"$(cat "$STATE/merged")\"}"
	[ ! -f "$STATE/pr-state" ] || state=$(cat "$STATE/pr-state") merged=null
	base=$(cat "$STATE/base" 2>/dev/null || echo main)
	printf '{"number":7,"state":"%s","baseRefName":"%s","headRefOid":"%s","mergeCommit":%s}\n' \
		"$state" "$base" "$head" "$merged"
	;;
"pr checks")
	land lands-during-checks
	[ "$(next checks)" = success ]
	;;
"pr merge")
	[ "$*" = "pr merge 7 --squash --match-head-commit $head" ] || unexpected "$@"
	land lands-first
	tree=$(origin merge-tree --write-tree main "$head")
	origin commit-tree "$tree" -p main -m release >"$STATE/merged"
	origin update-ref refs/heads/main "$(cat "$STATE/merged")"
	;;
"run list")
	[ "$3 $5" = "--commit --event" ] || unexpected "$@"
	event=$6
	{
		if [ "$event $4" = "pull_request $head" ]; then
			run CI
			run Release
			run docs-gate
		elif [ "$event" = push ]; then
			[ "$(origin rev-parse -q --verify "$TAG^{commit}")" != "$4" ] || run Release
			run CI
		fi
	} | { printf '['; paste -sd , -; printf ']'; }
	;;
"release view")
	cat "$STATE/release.json"
	;;
"release download")
	[ "$3 $4" = "$TAG --dir" ] || unexpected "$@"
	cp "$STATE"/assets/* "$5"
	;;
*) unexpected "$@" ;;
esac
"#;

/// Installs the program under `$MISE_DATA_DIR`, and runs it as built from the tagged commit.
const MISE: &str = r#"
if [ "$1" = --version ]; then
	[ ! -f "$STATE/mise-fails" ]
	exit
fi

case "$3" in
exec)
	commit=$(git -C "$ORIGIN" rev-parse "$TAG^{commit}")
	echo "${PRINTED:-agent-filetree ${TAG#v}}"
	echo "https://github.com/macintacos/agent-filetree/commit/$commit"
	;;
which) echo "${INSTALLED:-$MISE_DATA_DIR/installs/agent-filetree}" ;;
esac
"#;

/// A repo on the branch `release`, one commit ahead of `origin`'s `main` and pushed, which
/// raises the version from 0.0.1 to xtask's own.
struct Release {
    temp: tempfile::TempDir,
}

impl Release {
    fn ready() -> Self {
        let release = Self {
            temp: tempfile::tempdir().unwrap(),
        };
        for dir in ["bin", "state/assets"] {
            fs::create_dir_all(release.path(dir)).unwrap();
        }
        stub(&release.path("bin"), "gh", GH);
        stub(&release.path("bin"), "mise", MISE);
        write(
            release.temp.path(),
            ".gitconfig",
            "[user]\nname = fixture\nemail = fixture@example.invalid\n",
        );

        release.write_version("0.0.1");
        release.git(&["init", "-q", "--bare", "../origin.git"]);
        release.git(&["init", "-q", "-b", "release"]);
        release.git(&["remote", "add", "origin", "../origin.git"]);
        release.commit("last release");
        release.git(&["push", "-q", "origin", "HEAD:main"]);
        release.write_version(VERSION);
        release.commit("release");
        release.git(&["push", "-q", "origin", "release"]);

        release.publish("- Entry");
        release
    }

    fn path(&self, name: &str) -> PathBuf {
        self.temp.path().join(name)
    }

    fn write_version(&self, version: &str) {
        let repo = self.path("repo");
        write(&repo, PLUGIN, &format!(r#"{{ "version": "{version}" }}"#));
        write(&repo, "Cargo.toml", version);
        write(&repo, "Cargo.lock", version);
        write(
            &repo,
            "CHANGELOG.md",
            &format!("# Changelog\n\n## {version}\n\n- Entry\n"),
        );
    }

    /// Makes the release the workflow publishes: the archives, their checksums and `notes`.
    fn publish(&self, notes: &str) {
        let assets = self.path("state/assets");
        for archive in ARCHIVES {
            fs::write(assets.join(archive), archive).unwrap();
        }
        let sums = Command::new("shasum")
            .args(["-a", "256"])
            .args(ARCHIVES)
            .current_dir(&assets)
            .output()
            .unwrap();
        fs::write(assets.join("SHA256SUMS"), sums.stdout).unwrap();

        let names = ARCHIVES.iter().chain(&["SHA256SUMS"]);
        let release = serde_json::json!({
            "assets": names.map(|name| serde_json::json!({ "name": name })).collect::<Vec<_>>(),
            "body": notes,
            "isDraft": false,
            "url": "https://example.invalid/release",
        });
        self.script("release.json", &release.to_string());
    }

    /// Writes a file the stubs read, such as one `outcome` a line for a run.
    fn script(&self, name: &str, contents: &str) {
        write(&self.path("state"), name, contents);
    }

    fn git(&self, args: &[&str]) -> String {
        let output = git(&self.path("repo"), args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    /// A commit on top of `origin`'s `main` that adds a file, pushed to `branch`.
    fn push_another_change(&self, branch: &str) -> String {
        self.git(&["fetch", "-q", "origin"]);
        self.git(&["switch", "-q", "--detach", "origin/main"]);
        write(&self.path("repo"), "another.txt", "");
        self.commit("another change");
        self.git(&["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")]);
        let commit = self.git(&["rev-parse", "HEAD"]);
        self.git(&["switch", "-q", "release"]);
        commit
    }

    fn run(&self) -> Output {
        self.command().output().unwrap()
    }

    fn command(&self) -> Command {
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .args(["release", TAG, "--interval", "0"])
            .current_dir(self.path("repo"))
            .env_clear()
            .env("PATH", format!("{}:{path}", self.path("bin").display()))
            .env("HOME", self.temp.path())
            .env("ORIGIN", self.path("origin.git"))
            .env("STATE", self.path("state"))
            .env("TAG", TAG);
        command
    }

    /// The commit `name` is at on `origin`, or `None` when it isn't there.
    fn on_origin(&self, name: &str) -> Option<String> {
        let output = git(
            &self.path("origin.git"),
            &["rev-parse", "-q", "--verify", &format!("{name}^{{commit}}")],
        );
        let commit = String::from_utf8(output.stdout).unwrap();
        output.status.success().then(|| commit.trim().to_owned())
    }

    /// Runs the command, which must fail, and returns its error.
    fn stopped(&self) -> String {
        failure(&self.run())
    }

    fn assert_not_merged(&self) {
        assert!(!self.path("state/merged").exists());
        assert_eq!(self.on_origin(TAG), None);
    }

    fn assert_merged_without_a_tag(&self) {
        assert!(self.path("state/merged").exists());
        assert_eq!(self.on_origin(TAG), None);
    }
}

fn assert_succeeds(output: &Output) {
    assert!(output.status.success(), "{output:?}");
}

fn failure(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(stderr.starts_with("release: "), "{stderr}");
    stderr
}

#[test]
fn merges_the_release_pr_and_tags_the_merged_commit() {
    let release = Release::ready();
    let before = release.on_origin("main").unwrap();

    let output = release.run();

    assert_succeeds(&output);
    let merged = release.on_origin("main").unwrap();
    assert_eq!(release.on_origin("main^"), Some(before));
    assert_eq!(release.on_origin(TAG), Some(merged));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("https://example.invalid/release"),
        "{stdout}"
    );
}

#[test]
fn waits_for_runs_that_start_late_or_take_a_while() {
    let release = Release::ready();
    for run in ["Release-pull_request", "CI-push", "Release-push"] {
        release.script(run, "missing\nin_progress\nsuccess\n");
    }

    assert_succeeds(&release.run());

    assert!(release.on_origin(TAG).is_some());
}

#[test]
fn releases_a_commit_that_is_already_on_main() {
    let release = Release::ready();
    release.git(&["push", "-q", "origin", "release:main"]);

    assert_succeeds(&release.run());

    assert!(!release.path("state/merged").exists());
    assert_eq!(release.on_origin(TAG), release.on_origin("release"));
}

#[test]
fn picks_up_where_a_failed_run_stopped() {
    let release = Release::ready();

    for stop in ["CI-push", "Release-push"] {
        release.script(stop, "failure\n");
        release.stopped();
        release.script(stop, "success\n");
    }
    let merged = release.on_origin("main");
    assert_succeeds(&release.run());

    assert_eq!(release.on_origin("main"), merged);
    assert_eq!(release.on_origin(TAG), merged);
}

#[test]
fn stops_before_the_merge_when_a_check_fails() {
    for (check, named) in [
        ("CI-pull_request", "https://example.invalid/CI-pull_request"),
        (
            "Release-pull_request",
            "https://example.invalid/Release-pull_request",
        ),
        (
            "docs-gate-pull_request",
            "https://example.invalid/docs-gate-pull_request",
        ),
        ("checks", "gh pr checks 7"),
    ] {
        let release = Release::ready();
        release.script(check, "failure\n");

        let error = release.stopped();

        assert!(error.contains(named), "{check}: {error}");
        release.assert_not_merged();
    }
}

#[test]
fn stops_before_the_merge_when_a_run_never_starts() {
    let release = Release::ready();
    release.script("CI-pull_request", "missing\n");

    let error = failure(&release.command().args(["--limit", "0"]).output().unwrap());

    assert!(error.contains("gave up waiting for CI"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_before_the_merge_when_a_tool_it_needs_later_fails() {
    let release = Release::ready();
    release.script("mise-fails", "");

    let error = release.stopped();

    assert!(error.contains("mise --version"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_when_the_pr_is_neither_open_nor_merged_as_a_known_commit() {
    for (state, named) in [
        ("CLOSED", "closed and never merged"),
        ("QUEUED", "QUEUED"),
        ("MERGED", "no merge commit"),
    ] {
        let release = Release::ready();
        release.script("pr-state", state);

        let error = release.stopped();

        assert!(error.contains(named), "{state}: {error}");
        release.assert_not_merged();
    }
}

#[test]
fn stops_before_the_tag_when_github_does_not_show_the_merge_yet() {
    let release = Release::ready();
    release.script("pr-state", "OPEN");

    let error = release.stopped();

    assert!(error.contains("yet"), "{error}");
    release.assert_merged_without_a_tag();
}

#[test]
fn stops_before_the_merge_when_main_has_a_commit_the_pr_lacks() {
    let release = Release::ready();
    release.push_another_change("main");

    let error = release.stopped();

    assert!(error.contains("another change"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_before_the_merge_when_another_change_lands_during_the_checks() {
    let release = Release::ready();
    let another = release.push_another_change("another");
    release.script("lands-during-checks", &another);

    let error = release.stopped();

    assert!(error.contains("another change"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_before_the_merge_when_the_pr_changes_more_than_a_release_does() {
    let release = Release::ready();
    write(&release.path("repo"), "src/main.rs", "");
    release.commit("a fix");
    release.git(&["push", "-q", "origin", "release"]);

    let error = release.stopped();

    assert!(error.contains("src/main.rs"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_before_the_merge_when_the_pr_is_not_based_on_main() {
    let release = Release::ready();
    release.script("base", "another-branch");

    let error = release.stopped();

    assert!(error.contains("another-branch"), "{error}");
    release.assert_not_merged();
}

#[test]
fn stops_before_the_merge_when_the_pr_lacks_local_work() {
    let uncommitted = Release::ready();
    write(&uncommitted.path("repo"), "Cargo.lock", "newer");
    uncommitted.stopped();
    uncommitted.assert_not_merged();

    let unpushed = Release::ready();
    write(&unpushed.path("repo"), "Cargo.lock", "newer");
    unpushed.commit("not pushed");
    unpushed.stopped();
    unpushed.assert_not_merged();
}

#[test]
fn stops_before_the_tag_when_another_change_lands_during_the_merge() {
    let release = Release::ready();
    let another = release.push_another_change("another");
    release.script("lands-first", &another);

    release.stopped();

    release.assert_merged_without_a_tag();
}

#[test]
fn stops_before_the_tag_when_ci_fails_on_the_merged_commit() {
    let release = Release::ready();
    release.script("CI-push", "in_progress\ncancelled\n");

    let error = release.stopped();

    assert!(error.contains("https://example.invalid/CI-push"), "{error}");
    release.assert_merged_without_a_tag();
}

#[test]
fn stops_when_the_version_is_released_from_another_commit() {
    let release = Release::ready();
    release.git(&["tag", "-a", TAG, "-m", TAG, "HEAD^"]);
    release.git(&["push", "-q", "origin", TAG]);
    let released = release.on_origin(TAG);

    let error_before_the_merge = release.stopped();
    assert!(
        error_before_the_merge.contains(TAG),
        "{error_before_the_merge}"
    );
    assert!(!release.path("state/merged").exists());

    release.git(&["push", "-q", "origin", "release:main"]);
    let error_on_main = release.stopped();
    assert!(error_on_main.contains(TAG), "{error_on_main}");
    assert_eq!(release.on_origin(TAG), released);
}

#[test]
fn replaces_a_tag_that_never_reached_origin() {
    let release = Release::ready();
    release.git(&["tag", "-a", TAG, "-m", TAG, "HEAD^"]);

    assert_succeeds(&release.run());

    assert_eq!(release.on_origin(TAG), release.on_origin("main"));
}

#[test]
fn stops_when_the_release_run_fails() {
    let release = Release::ready();
    release.script("Release-push", "failure\n");

    let error = release.stopped();

    assert!(
        error.contains("https://example.invalid/Release-push"),
        "{error}"
    );
}

#[test]
fn stops_when_the_release_has_other_notes() {
    let release = Release::ready();
    release.publish("- Another entry");

    let error = release.stopped();

    assert!(error.contains("notes"), "{error}");
}

#[test]
fn stops_when_the_release_lacks_an_archive() {
    let release = Release::ready();
    let listed = fs::read_to_string(release.path("state/release.json")).unwrap();
    release.script("release.json", &listed.replace(ARCHIVES[1], "other.tar.gz"));

    let error = release.stopped();

    assert!(error.contains(ARCHIVES[1]), "{error}");
}

#[test]
fn stops_when_the_release_is_a_draft() {
    let release = Release::ready();
    let published = fs::read_to_string(release.path("state/release.json")).unwrap();
    release.script(
        "release.json",
        &published.replace(r#""isDraft":false"#, r#""isDraft":true"#),
    );

    let error = release.stopped();

    assert!(error.contains("draft"), "{error}");
}

#[test]
fn stops_when_an_archive_fails_its_checksum_or_has_none() {
    let changed = Release::ready();
    changed.script(&format!("assets/{}", ARCHIVES[2]), "changed");
    let error = changed.stopped();
    assert!(error.contains(ARCHIVES[2]), "{error}");

    let unlisted = Release::ready();
    let sums = fs::read_to_string(unlisted.path("state/assets/SHA256SUMS")).unwrap();
    let (kept, _) = sums.trim_end().rsplit_once('\n').unwrap();
    unlisted.script("assets/SHA256SUMS", &format!("{kept}\n"));
    let error = unlisted.stopped();
    assert!(error.contains(ARCHIVES[3]), "{error}");
}

#[test]
fn stops_when_the_installed_program_is_not_the_release() {
    for (name, value) in [
        ("PRINTED", "agent-filetree 0.0.1-4f2a91c"),
        ("INSTALLED", "/usr/local/bin/agent-filetree"),
    ] {
        let release = Release::ready();

        let error = failure(&release.command().env(name, value).output().unwrap());

        assert!(error.contains(value), "{error}");
    }
}

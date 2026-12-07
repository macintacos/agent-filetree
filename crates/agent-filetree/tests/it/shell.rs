use std::path::{Path, PathBuf};

use agent_filetree::shell::{Effect, SubCommand, commit_shas, parse};
use agent_filetree_core::WriteKind;

fn run(command: &str) -> Vec<SubCommand> {
    parse(command, Path::new("/w"))
}

fn git(action: &'static str, dir: Option<&str>) -> Effect {
    Effect::Git {
        action,
        dir: dir.map(PathBuf::from),
    }
}

fn write(kind: Option<WriteKind>, paths: &[&str]) -> Effect {
    Effect::Write {
        paths: paths.iter().map(PathBuf::from).collect(),
        kind,
    }
}

fn sub(text: &str, runs_git: bool, effects: Vec<Effect>) -> SubCommand {
    SubCommand {
        text: text.to_owned(),
        runs_git,
        effects,
    }
}

fn plain(text: &str) -> SubCommand {
    sub(text, false, vec![])
}

fn effects(subs: &[SubCommand]) -> Vec<Effect> {
    subs.iter().flat_map(|s| s.effects.clone()).collect()
}

fn texts(subs: &[SubCommand]) -> Vec<&str> {
    subs.iter().map(|s| s.text.as_str()).collect()
}

type Row = (&'static str, Vec<SubCommand>);

fn split_rows() -> Vec<Row> {
    vec![
        (
            r#"git commit -m "fix: a && b""#,
            vec![sub(
                r#"git commit -m "fix: a && b""#,
                true,
                vec![git("commit", Some("/w"))],
            )],
        ),
        (
            r#"cd x && git commit -m "...""#,
            vec![
                plain("cd x"),
                sub(
                    r#"git commit -m "...""#,
                    true,
                    vec![git("commit", Some("/w/x"))],
                ),
            ],
        ),
        (
            "git add -A; git commit -m wip",
            vec![
                sub("git add -A", true, vec![]),
                sub("git commit -m wip", true, vec![git("commit", Some("/w"))]),
            ],
        ),
        (
            "a && b || c; d | e",
            vec![plain("a"), plain("b"), plain("c"), plain("d"), plain("e")],
        ),
        (
            "cd x\ngit commit -m y",
            vec![
                plain("cd x"),
                sub("git commit -m y", true, vec![git("commit", Some("/w/x"))]),
            ],
        ),
    ]
}

fn git_rows() -> Vec<Row> {
    vec![
        (
            "git -C ../other commit -m x",
            vec![sub(
                "git -C ../other commit -m x",
                true,
                vec![git("commit", Some("/other"))],
            )],
        ),
        (
            "git --git-dir=.git commit -m x",
            vec![sub(
                "git --git-dir=.git commit -m x",
                true,
                vec![git("commit", None)],
            )],
        ),
        (
            "GIT_DIR=/x git commit -m y",
            vec![sub(
                "GIT_DIR=/x git commit -m y",
                true,
                vec![git("commit", None)],
            )],
        ),
        (
            "git push",
            vec![sub("git push", true, vec![git("push", Some("/w"))])],
        ),
        (
            "git push --dry-run",
            vec![sub("git push --dry-run", true, vec![])],
        ),
        (
            "git switch main",
            vec![sub(
                "git switch main",
                true,
                vec![git("switch", Some("/w"))],
            )],
        ),
        (
            "git checkout -b f",
            vec![sub(
                "git checkout -b f",
                true,
                vec![git("checkout", Some("/w"))],
            )],
        ),
        ("git status", vec![sub("git status", true, vec![])]),
        (
            "gh pr create --fill",
            vec![sub(
                "gh pr create --fill",
                true,
                vec![git("pr create", Some("/w"))],
            )],
        ),
        (
            "gh pr merge 12 --squash",
            vec![sub(
                "gh pr merge 12 --squash",
                true,
                vec![git("pr merge", Some("/w"))],
            )],
        ),
        ("gh pr view", vec![sub("gh pr view", true, vec![])]),
    ]
}

fn write_rows() -> Vec<Row> {
    use WriteKind::{Created, Deleted, Moved};
    vec![
        (
            "rm -rf build a.txt",
            vec![sub(
                "rm -rf build a.txt",
                false,
                vec![
                    write(Some(Deleted), &["/w/build"]),
                    write(Some(Deleted), &["/w/a.txt"]),
                ],
            )],
        ),
        (
            "rm a # b",
            vec![sub(
                "rm a # b",
                false,
                vec![write(Some(Deleted), &["/w/a"])],
            )],
        ),
        (
            "mkdir -p src/new",
            vec![sub(
                "mkdir -p src/new",
                false,
                vec![write(Some(Created), &["/w/src/new"])],
            )],
        ),
        (
            "touch notes.md",
            vec![sub(
                "touch notes.md",
                false,
                vec![write(None, &["/w/notes.md"])],
            )],
        ),
        (
            "mv a.txt docs/",
            vec![sub(
                "mv a.txt docs/",
                false,
                vec![write(Some(Moved), &["/w/a.txt", "/w/docs/a.txt"])],
            )],
        ),
        (
            "mv -T a b",
            vec![sub(
                "mv -T a b",
                false,
                vec![write(Some(Moved), &["/w/a", "/w/b"])],
            )],
        ),
        (
            "mv a b dir",
            vec![sub(
                "mv a b dir",
                false,
                vec![
                    write(Some(Moved), &["/w/a", "/w/dir/a"]),
                    write(Some(Moved), &["/w/b", "/w/dir/b"]),
                ],
            )],
        ),
    ]
}

fn redirect_rows() -> Vec<Row> {
    use WriteKind::Deleted;
    vec![
        (
            "cp a.txt b/",
            vec![sub(
                "cp a.txt b/",
                false,
                vec![write(None, &["/w/b/a.txt"])],
            )],
        ),
        (
            "echo hi > out.txt",
            vec![sub(
                "echo hi > out.txt",
                false,
                vec![write(None, &["/w/out.txt"])],
            )],
        ),
        (
            "echo hi>out.txt",
            vec![sub(
                "echo hi>out.txt",
                false,
                vec![write(None, &["/w/out.txt"])],
            )],
        ),
        (
            "echo hi >> log.txt 2>/dev/null",
            vec![sub(
                "echo hi >> log.txt 2>/dev/null",
                false,
                vec![write(None, &["/w/log.txt"])],
            )],
        ),
        (
            "make 2>&1 | tee x",
            vec![plain("make 2>&1"), plain("tee x")],
        ),
        (
            "cd /abs && rm a",
            vec![
                plain("cd /abs"),
                sub("rm a", false, vec![write(Some(Deleted), &["/abs/a"])]),
            ],
        ),
        (
            "cd sub/.. && rm a",
            vec![
                plain("cd sub/.."),
                sub("rm a", false, vec![write(Some(Deleted), &["/w/a"])]),
            ],
        ),
    ]
}

#[test]
fn splits_and_classifies_each_form() {
    let rows = [split_rows(), git_rows(), write_rows(), redirect_rows()];
    for (command, expected) in rows.into_iter().flatten() {
        assert_eq!(run(command), expected, "{command}");
    }
}

/// A command, the texts it splits into when they matter, and every effect it yields.
type StopRow = (&'static str, Option<Vec<&'static str>>, Vec<Effect>);

#[test]
fn stops_at_what_it_cannot_follow() {
    let commit_none = || vec![git("commit", None)];
    let heredoc = "git commit -m \"$(cat <<'EOF'\nmsg; rm -rf x\nEOF\n)\" && git push";
    let rows: Vec<StopRow> = vec![
        ("rm $FILE", None, vec![]),
        ("rm *.log", None, vec![]),
        ("rm ~/x", None, vec![]),
        (r#"rm "$X""#, None, vec![]),
        ("cd $DIR && rm a", None, vec![]),
        (
            "cd $DIR && rm /abs/a",
            None,
            vec![write(Some(WriteKind::Deleted), &["/abs/a"])],
        ),
        ("mv a.txt b.txt", None, vec![]),
        ("cp -r src dst", None, vec![]),
        ("mkdir -m 755 x", None, vec![]),
        ("touch -d now x", None, vec![]),
        (
            heredoc,
            Some(vec![heredoc]),
            vec![git("commit", Some("/w"))],
        ),
        (r#"for f in *.txt; do rm "$f"; done"#, None, vec![]),
        ("(cd x && rm a)", None, vec![]),
        ("{ cd x; rm a; }", None, vec![]),
        ("if true; then rm a; fi", None, vec![]),
        ("rm `cat list`", None, vec![]),
        (r#"echo "unbalanced && rm a"#, None, vec![]),
        ("sleep 1 & rm a", None, vec![]),
        ("cat <<EOF > f", None, vec![]),
        ("cd x | cat; git commit -m y", None, commit_none()),
        ("pushd x; git commit -m y", None, commit_none()),
    ];
    for (command, expected_texts, expected) in rows {
        let subs = run(command);
        assert_eq!(effects(&subs), expected, "{command}");
        if let Some(t) = expected_texts {
            assert_eq!(texts(&subs), t, "{command}");
        }
    }
}

#[test]
fn reads_commit_shas_in_order() {
    let rows: [(&str, Vec<&str>); 4] = [
        (
            "[main abc1234] one\n 1 file changed\n[main (root-commit) 0123456789abcdef] two\n[detached HEAD 1a2b3c4] three",
            vec!["abc1234", "0123456789abcdef", "1a2b3c4"],
        ),
        ("[main xyz] no", vec![]),
        ("abc1234 msg", vec![]),
        ("(no output, exit code 0)", vec![]),
    ];
    for (output, expected) in rows {
        assert_eq!(commit_shas(output), expected, "{output}");
    }
}

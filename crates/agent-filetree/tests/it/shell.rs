use std::path::{Component, Path, PathBuf};

use agent_filetree::shell::{
    Access, Effect, Names, Prints, SubCommand, commit_message, commit_sha, parse, written_words,
};
use agent_filetree_core::{GitAction, WriteKind};
use proptest::prelude::*;

use named::{answering, codegraph, edit, find, grep, grep_in, list, other, read};

/// What `command` splits into and does; `names_what_each_program_takes` covers its names.
fn run(command: &str) -> Vec<SubCommand> {
    let mut subs = parse(command, Path::new("/w"));
    for sub in &mut subs {
        sub.names = None;
    }

    subs
}

fn git(action: GitAction, dir: Option<&str>) -> Effect {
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

fn unsettled_move(from: &str, to: &str) -> Effect {
    Effect::Move {
        from: from.into(),
        to: to.into(),
    }
}

fn sub(text: &str, runs_git: bool, effects: Vec<Effect>) -> SubCommand {
    SubCommand {
        text: text.to_owned(),
        runs_git,
        proven_by_exit: true,
        effects,
        names: None,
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
    use GitAction::Commit;
    vec![
        (
            r#"git commit -m "fix: a && b""#,
            vec![sub(
                r#"git commit -m "fix: a && b""#,
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            r#"cd x && git commit -m "...""#,
            vec![
                plain("cd x"),
                sub(
                    r#"git commit -m "...""#,
                    true,
                    vec![git(Commit, Some("/w/x"))],
                ),
            ],
        ),
        (
            "cd x\ngit commit -m y",
            vec![
                SubCommand {
                    proven_by_exit: false,
                    ..plain("cd x")
                },
                sub("git commit -m y", true, vec![git(Commit, Some("/w/x"))]),
            ],
        ),
    ]
}

fn git_rows() -> Vec<Row> {
    use GitAction::{Checkout, Commit, PrCreate, PrMerge, Push, Switch};
    vec![
        (
            "git -C ../other commit -m x",
            vec![sub(
                "git -C ../other commit -m x",
                true,
                vec![git(Commit, Some("/other"))],
            )],
        ),
        (
            "git --git-dir=.git commit -m x",
            vec![sub(
                "git --git-dir=.git commit -m x",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "GIT_DIR=/x git commit -m y",
            vec![sub(
                "GIT_DIR=/x git commit -m y",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "GIT_DIR=/x git -C /abs commit",
            vec![sub(
                "GIT_DIR=/x git -C /abs commit",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "git --git-dir=x -C /abs commit",
            vec![sub(
                "git --git-dir=x -C /abs commit",
                true,
                vec![git(Commit, None)],
            )],
        ),
        (
            "git -c k=v commit",
            vec![sub(
                "git -c k=v commit",
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            "git --no-pager commit",
            vec![sub(
                "git --no-pager commit",
                true,
                vec![git(Commit, Some("/w"))],
            )],
        ),
        (
            "git push",
            vec![sub("git push", true, vec![git(Push, Some("/w"))])],
        ),
        (
            "git push --dry-run",
            vec![sub("git push --dry-run", true, vec![])],
        ),
        (
            "git switch main",
            vec![sub("git switch main", true, vec![git(Switch, Some("/w"))])],
        ),
        (
            "git checkout -b f",
            vec![sub(
                "git checkout -b f",
                true,
                vec![git(Checkout, Some("/w"))],
            )],
        ),
        ("git status", vec![sub("git status", true, vec![])]),
        (
            "gh pr create --fill",
            vec![sub(
                "gh pr create --fill",
                true,
                vec![git(PrCreate, Some("/w"))],
            )],
        ),
        (
            "gh pr merge 12 --squash",
            vec![sub(
                "gh pr merge 12 --squash",
                true,
                vec![git(PrMerge, Some("/w"))],
            )],
        ),
        ("gh pr view", vec![sub("gh pr view", true, vec![])]),
    ]
}

fn write_rows() -> Vec<Row> {
    use WriteKind::{Created, Deleted};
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
            vec![sub("rm a", false, vec![write(Some(Deleted), &["/w/a"])])],
        ),
        (
            r"rm a\ b",
            vec![sub(
                r"rm a\ b",
                false,
                vec![write(Some(Deleted), &["/w/a b"])],
            )],
        ),
        (
            r#"rm "\$x""#,
            vec![sub(
                r#"rm "\$x""#,
                false,
                vec![write(Some(Deleted), &["/w/$x"])],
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
            "mkdir --verbose a b",
            vec![sub(
                "mkdir --verbose a b",
                false,
                vec![
                    write(Some(Created), &["/w/a"]),
                    write(Some(Created), &["/w/b"]),
                ],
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
            "cp a.txt b/",
            vec![sub(
                "cp a.txt b/",
                false,
                vec![write(None, &["/w/b/a.txt"])],
            )],
        ),
        ("cp -r src dst/", vec![plain("cp -r src dst/")]),
        ("cp -a x y z", vec![plain("cp -a x y z")]),
    ]
}

fn move_rows() -> Vec<Row> {
    vec![
        (
            "mv a.txt docs/",
            vec![sub(
                "mv a.txt docs/",
                false,
                vec![unsettled_move("/w/a.txt", "/w/docs")],
            )],
        ),
        (
            "git -C sub mv -f a b",
            vec![sub(
                "git -C sub mv -f a b",
                true,
                vec![unsettled_move("/w/sub/a", "/w/sub/b")],
            )],
        ),
        (
            "git mv a b dir",
            vec![sub(
                "git mv a b dir",
                true,
                vec![
                    unsettled_move("/w/a", "/w/dir"),
                    unsettled_move("/w/b", "/w/dir"),
                ],
            )],
        ),
        (
            "mv -T a b",
            vec![sub(
                "mv -T a b",
                false,
                vec![unsettled_move("/w/a", "/w/b")],
            )],
        ),
        (
            "mv a b dir",
            vec![sub(
                "mv a b dir",
                false,
                vec![
                    unsettled_move("/w/a", "/w/dir"),
                    unsettled_move("/w/b", "/w/dir"),
                ],
            )],
        ),
    ]
}

fn redirect_rows() -> Vec<Row> {
    let out = |text| sub(text, false, vec![write(None, &["/w/out.txt"])]);
    vec![
        ("echo hi > out.txt", vec![out("echo hi > out.txt")]),
        ("echo hi>out.txt", vec![out("echo hi>out.txt")]),
        (
            "echo hi >> out.txt 2>/dev/null",
            vec![out("echo hi >> out.txt 2>/dev/null")],
        ),
        (
            "sort < in.txt > out.txt",
            vec![out("sort < in.txt > out.txt")],
        ),
        ("cat <&3 > out.txt", vec![out("cat <&3 > out.txt")]),
        ("cat <<< hi > out.txt", vec![out("cat <<< hi > out.txt")]),
        ("echo hi >| out.txt", vec![out("echo hi >| out.txt")]),
        ("make &> out.txt", vec![out("make &> out.txt")]),
        ("make &>> out.txt", vec![out("make &>> out.txt")]),
        ("make 2>> out.txt", vec![out("make 2>> out.txt")]),
        ("> out.txt", vec![out("> out.txt")]),
        (
            "cat > out.txt <<'EOF'\n$x; rm y\nEOF",
            vec![out("cat > out.txt <<'EOF'\n$x; rm y\nEOF")],
        ),
        (
            "{ a && b; } > out.txt",
            vec![plain("a"), plain("b"), out("> out.txt")],
        ),
        (
            "make 2>&1 | tee x",
            vec![
                SubCommand {
                    proven_by_exit: false,
                    ..plain("make 2>&1")
                },
                plain("tee x"),
            ],
        ),
    ]
}

fn directory_rows() -> Vec<Row> {
    use WriteKind::Deleted;
    let rm = |dir: &str| sub("rm a", false, vec![write(Some(Deleted), &[dir])]);
    vec![
        ("cd /abs && rm a", vec![plain("cd /abs"), rm("/abs/a")]),
        ("cd sub/.. && rm a", vec![plain("cd sub/.."), rm("/w/a")]),
        ("cd -P x && rm a", vec![plain("cd -P x"), rm("/w/x/a")]),
        (
            "cd $X && git -C /abs commit",
            vec![
                plain("cd $X"),
                sub(
                    "git -C /abs commit",
                    true,
                    vec![git(GitAction::Commit, Some("/abs"))],
                ),
            ],
        ),
        (
            "[ -d build ] && rm -rf build",
            vec![
                plain("[ -d build ]"),
                sub(
                    "rm -rf build",
                    false,
                    vec![write(Some(Deleted), &["/w/build"])],
                ),
            ],
        ),
    ]
}

#[test]
fn splits_and_classifies_each_form() {
    let rows = [
        split_rows(),
        git_rows(),
        write_rows(),
        move_rows(),
        redirect_rows(),
        directory_rows(),
    ];
    for (command, expected) in rows.into_iter().flatten() {
        assert_eq!(run(command), expected, "{command}");
    }
}

#[test]
fn starts_a_command_at_its_leading_redirect() {
    let rows = [
        ("x&<a", ["x", "<a"]),
        ("x&&<a cat", ["x", "<a cat"]),
        ("x|<<<a cat", ["x", "<<<a cat"]),
        ("x&&2>>a cat", ["x", "2>>a cat"]),
        ("x&<<-E cat\na\nE", ["x", "<<-E cat\na\nE"]),
    ];
    for (command, expected) in rows {
        assert_eq!(texts(&run(command)), expected, "{command}");
    }
}

#[test]
fn a_text_ends_before_a_line_continuation_but_keeps_an_escaped_backslash() {
    let rows = [
        ("x 2>&1 \\\n && ls", ["x 2>&1", "ls"]),
        ("x 2>&1 \\\n \\\n && ls", ["x 2>&1", "ls"]),
        ("x 2>&1\\\n && ls", ["x 2>&1", "ls"]),
        ("[[ -f a ]] \\\n && ls", ["[[ -f a ]]", "ls"]),
        ("echo a\\\\\nls", ["echo a\\\\", "ls"]),
        ("x > a\\\\\nls", ["x > a\\\\", "ls"]),
        ("x > a\\\\\\\n && ls", ["x > a\\\\", "ls"]),
        ("x a\\\n\\\n && ls", ["x a", "ls"]),
    ];
    for (command, expected) in rows {
        assert_eq!(texts(&run(command)), expected, "{command}");
    }
}

/// The words and the commit message that a sub-command's text gives.
type Reading<'a> = (&'a str, Option<&'a str>);

#[test]
fn a_sub_commands_text_reads_as_a_command_again() {
    let rows: [(&str, &[Reading]); 7] = [
        (
            "git commit -F - <<-'EOF'\n\tfix: z\n\tEOF",
            &[("git commit -F -", Some("fix: z\n"))],
        ),
        (
            "git commit -F - <<\"EOF\"\nfix: $z\nEOF",
            &[("git commit -F -", Some("fix: $z\n"))],
        ),
        (
            "git commit -F - <<A 3<<B\nfix: z\nA\nb\nB",
            &[("git commit -F -", Some("fix: z\n"))],
        ),
        (
            "git commit -F - <<EOF && git push\nfix: z\nEOF",
            &[("git commit -F -", Some("fix: z\n")), ("git push", None)],
        ),
        (
            "git commit -F - <<EOF | tail -1\nfix: z\nEOF",
            &[("git commit -F -", Some("fix: z\n")), ("tail -1", None)],
        ),
        ("cat <<EOF\nfix: z\nEOF", &[("cat", None)]),
        (
            "cargo test 2>&1 \\\n && ls",
            &[("cargo test", None), ("ls", None)],
        ),
    ];
    for (line, expected) in rows {
        let readings: Vec<(String, Option<String>)> = run(line)
            .iter()
            .map(|sub| {
                (
                    written_words(&sub.text).join(" "),
                    commit_message(&sub.text),
                )
            })
            .collect();
        let readings: Vec<Reading> = readings
            .iter()
            .map(|(words, message)| (words.as_str(), message.as_deref()))
            .collect();

        assert_eq!(readings, expected, "{line}");
    }
}

#[test]
fn proves_by_exit_only_what_the_exit_status_covers() {
    let rows: [(&str, &[&str]); 28] = [
        ("a && b && c", &["a", "b", "c"]),
        ("a; b", &["b"]),
        ("a | b", &["b"]),
        ("a | b && c", &["b", "c"]),
        ("a && b | c", &["a", "c"]),
        ("a || b", &[]),
        ("x || a && b", &["b"]),
        ("a && b || c", &[]),
        (r#"a && b "$(c)""#, &["a", r#"b "$(c)""#]),
        ("a & b", &["b"]),
        ("a && b &", &[]),
        ("! a", &[]),
        ("(a; b)", &["b"]),
        ("{ a && b; }", &["a", "b"]),
        ("a && { b || c; }", &["a"]),
        ("if a; then b; fi", &[]),
        ("while a; do b; done", &[]),
        ("case a in a) b;; esac", &[]),
        ("test a && exit; b", &[]),
        ("if a; then exit 0; fi; b", &[]),
        ("a || exit 1; b", &["b"]),
        ("(exit); b", &["b"]),
        ("f() { exit; }; f; b", &[]),
        ("rm() { :; }; rm a", &[]),
        ("exec ls; rm a", &[]),
        (
            "git add -A && git commit -m x && git push",
            &["git add -A", "git commit -m x", "git push"],
        ),
        ("git push 2>&1 | tail -3", &["tail -3"]),
        ("mv a docs/; ls", &["ls"]),
    ];
    for (command, expected) in rows {
        let subs = run(command);
        let proven: Vec<&str> = subs
            .iter()
            .filter(|s| s.proven_by_exit)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(proven, expected, "{command}");
    }
}

/// A command, the texts it splits into when they matter, and every effect it yields.
type EffectRow = (&'static str, Option<Vec<&'static str>>, Vec<Effect>);

#[test]
fn claims_only_what_it_can_follow() {
    let commit_none = || vec![git(GitAction::Commit, None)];
    let rows: Vec<EffectRow> = vec![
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
        ("mv $FILE b.txt", None, vec![]),
        ("git mv -n a.txt b.txt", None, vec![]),
        ("cp -r src dst", None, vec![]),
        ("mkdir -m 755 x", None, vec![]),
        ("touch -d now x", None, vec![]),
        (
            "cd ${REPO} && git commit -m x",
            Some(vec!["cd ${REPO}", "git commit -m x"]),
            commit_none(),
        ),
        (
            "cd ${X:-y} && git commit -m x",
            Some(vec!["cd ${X:-y}", "git commit -m x"]),
            commit_none(),
        ),
        (r#"for f in *.txt; do rm "$f"; done"#, None, vec![]),
        ("rm `cat list`", None, vec![]),
        (r#"echo "unbalanced && rm a"#, None, vec![]),
        ("cat <<EOF > f", None, vec![]),
        ("cd x | cat; git commit -m y", None, commit_none()),
        ("cat | cd x; git commit -m y", None, commit_none()),
        ("pushd x; git commit -m y", None, commit_none()),
        ("cd -; git commit -m y", None, commit_none()),
        ("cd; git commit -m y", None, commit_none()),
        ("cd a b; git commit -m y", None, commit_none()),
        ("source env; git commit -m y", None, commit_none()),
        (". env; git commit -m y", None, commit_none()),
        ("exec x; git commit -m y", None, commit_none()),
        ("eval x; git commit -m y", None, commit_none()),
        ("builtin cd x; git commit -m y", None, commit_none()),
        ("command cd x; git commit -m y", None, commit_none()),
        ("a || cd x; rm b", None, vec![]),
        ("if a; then cd x; fi; rm b", None, vec![]),
        ("case a in a) cd x;; esac; rm b", None, vec![]),
        ("while a; do rm b; cd ..; done; rm c", None, vec![]),
        ("f() { cd x; }; f; rm a", None, vec![]),
        ("{ cd x; } > out.txt", None, vec![]),
        ("rm {a,b}", None, vec![]),
        ("rm a{1..3}", None, vec![]),
        ("rm $'a'", None, vec![]),
        ("rm !(keep)", None, vec![]),
        ("rm @(a|b).rs", None, vec![]),
        ("rm +(x)y", None, vec![]),
        ("until cd /x; do rm a; done; rm b", None, vec![]),
    ];
    check_effects(rows);
}

#[test]
fn follows_the_parts_of_a_compound_command() {
    use GitAction::{Commit, Push};
    let deleted = |path| write(Some(WriteKind::Deleted), &[path]);
    let commit = "git commit -m \"$(cat <<'EOF'\nmsg; rm -rf x\nEOF\n)\"";
    let rows: Vec<EffectRow> = vec![
        (
            "git commit -m \"$(cat <<'EOF'\nmsg; rm -rf x\nEOF\n)\" && git push",
            Some(vec![commit, "git push"]),
            vec![git(Commit, Some("/w")), git(Push, Some("/w"))],
        ),
        (
            "git commit -F - <<EOF && git push\n\nfix: z\nEOF",
            Some(vec!["git commit -F - <<EOF\n\nfix: z\nEOF", "git push"]),
            vec![git(Commit, Some("/w")), git(Push, Some("/w"))],
        ),
        (
            "(cd x && rm a); rm b",
            Some(vec!["cd x", "rm a", "rm b"]),
            vec![deleted("/w/x/a"), deleted("/w/b")],
        ),
        (
            "{ cd x; rm a; }; rm b",
            Some(vec!["cd x", "rm a", "rm b"]),
            vec![deleted("/w/x/a"), deleted("/w/x/b")],
        ),
        (
            "cd x & rm a",
            Some(vec!["cd x", "rm a"]),
            vec![deleted("/w/a")],
        ),
        (
            "if cd x; then rm a; else rm /b; fi; rm c",
            Some(vec!["cd x", "rm a", "rm /b", "rm c"]),
            vec![deleted("/b")],
        ),
        (
            "until a; do rm b; done; rm c",
            Some(vec!["a", "rm b", "rm c"]),
            vec![deleted("/w/b"), deleted("/w/c")],
        ),
        (
            "for i in 1 2; do rm $i; done; rm é a@{1}",
            Some(vec!["rm $i", "rm é a@{1}"]),
            vec![deleted("/w/é"), deleted("/w/a@{1}")],
        ),
        (
            "case $x in a|b) rm a;; *) rm b;; esac",
            Some(vec!["rm a", "rm b"]),
            vec![deleted("/w/a"), deleted("/w/b")],
        ),
        (
            "f() { rm a; }; rm b",
            Some(vec!["f() { rm a; }", "rm b"]),
            vec![deleted("/w/b")],
        ),
        ("# why\nrm a", Some(vec!["rm a"]), vec![deleted("/w/a")]),
    ];
    check_effects(rows);
}

fn check_effects(rows: Vec<EffectRow>) {
    for (command, expected_texts, expected) in rows {
        let subs = run(command);
        assert_eq!(effects(&subs), expected, "{command}");
        if let Some(t) = expected_texts {
            assert_eq!(texts(&subs), t, "{command}");
        }
    }
}

/// A command and what each of its sub-commands names.
type NamesRow = (&'static str, Vec<Option<Names>>);

#[expect(
    clippy::unnecessary_wraps,
    reason = "a row mixes these with the `None` of a sub-command that names nothing"
)]
mod named {
    use super::{Access, Names, PathBuf, Prints};

    fn names(access: Access, paths: &[&str], prints: Prints) -> Option<Names> {
        Some(Names {
            access,
            paths: paths.iter().map(PathBuf::from).collect(),
            prints,
            answers_with_exit_1: false,
        })
    }

    pub fn read(paths: &[&str]) -> Option<Names> {
        names(Access::Read, paths, Prints::Nothing)
    }

    pub fn edit(paths: &[&str]) -> Option<Names> {
        names(Access::Edit, paths, Prints::Nothing)
    }

    pub fn other(paths: &[&str]) -> Option<Names> {
        names(Access::Run, paths, Prints::Nothing)
    }

    pub fn codegraph(paths: &[&str]) -> Option<Names> {
        names(Access::Run, paths, Prints::Text)
    }

    pub fn list(paths: &[&str]) -> Option<Names> {
        names(Access::Search, paths, Prints::Nothing)
    }

    pub fn find_in(dir: &str, paths: &[&str]) -> Option<Names> {
        names(Access::Search, paths, Prints::Files { dir: dir.into() })
    }

    pub fn find(paths: &[&str]) -> Option<Names> {
        find_in("/w", paths)
    }

    pub fn grep_in(dir: &str, paths: &[&str]) -> Option<Names> {
        answering(find_in(dir, paths))
    }

    pub fn grep(paths: &[&str]) -> Option<Names> {
        grep_in("/w", paths)
    }

    pub fn answering(names: Option<Names>) -> Option<Names> {
        names.map(|names| Names {
            answers_with_exit_1: true,
            ..names
        })
    }
}

fn read_and_edit_rows() -> Vec<NamesRow> {
    vec![
        ("sed -n 1,80p src/app.rs", vec![read(&["/w/src/app.rs"])]),
        (
            "cat notes.md /etc/hosts",
            vec![read(&["/w/notes.md", "/etc/hosts"])],
        ),
        ("head -5 a.rs", vec![read(&["/w/a.rs"])]),
        ("tail -n 5 a.rs", vec![read(&["/w/a.rs"])]),
        ("head --lines 5 a.rs", vec![read(&["/w/a.rs"])]),
        ("sort -t , -k 2 a.csv", vec![read(&["/w/a.csv"])]),
        ("sort -o out a.csv", vec![read(&["/w/a.csv"])]),
        ("cut -d , -f 1 a.csv", vec![read(&["/w/a.csv"])]),
        ("uniq -f 1 a.txt", vec![read(&["/w/a.txt"])]),
        ("bat -r 1:20 --style plain a.rs", vec![read(&["/w/a.rs"])]),
        ("wc -l a.rs", vec![read(&["/w/a.rs"])]),
        ("awk -F , '{print $1}' a.csv", vec![read(&["/w/a.csv"])]),
        ("gawk -f sum.awk a.csv", vec![read(&["/w/a.csv"])]),
        ("jq . a.json", vec![read(&["/w/a.json"])]),
        ("jq '' a.json", vec![read(&["/w/a.json"])]),
        ("jq --indent 2 .a a.json", vec![read(&["/w/a.json"])]),
        ("jq -f filter.jq a.json", vec![read(&["/w/a.json"])]),
        ("yq a.yml", vec![read(&["/w/a.yml"])]),
        ("yq -o json .a a.yml", vec![read(&["/w/a.yml"])]),
        ("yq .a < a.yml", vec![read(&["/w/a.yml"])]),
        ("cat a.yml | yq .a", vec![read(&["/w/a.yml"]), read(&[])]),
        ("yq -i .a=1 a.yml", vec![edit(&["/w/a.yml"])]),
        ("yq --inplace .a=1 a.yml", vec![edit(&["/w/a.yml"])]),
        ("sed '' a.rs", vec![read(&["/w/a.rs"])]),
        ("sed -e p a.rs", vec![read(&["/w/a.rs"])]),
        ("sed --expression p a.rs", vec![read(&["/w/a.rs"])]),
        ("cat -- -x", vec![read(&["/w/-x"])]),
        ("cat -", vec![read(&[])]),
        ("cat - a.rs", vec![read(&["/w/a.rs"])]),
        ("/bin/cat a.rs", vec![read(&["/w/a.rs"])]),
        ("diff a b", vec![answering(read(&["/w/a", "/w/b"]))]),
        ("cmp a b", vec![answering(read(&["/w/a", "/w/b"]))]),
        ("sed -i s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -i '' s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -i '' -e s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -i.bak s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -i.before s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -ni p a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed -Ei p a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed --in-place=.bak p a.rs", vec![edit(&["/w/a.rs"])]),
        ("sed p a.rs -i", vec![edit(&["/w/a.rs"])]),
        ("sed -es/i/x/ a.rs", vec![read(&["/w/a.rs"])]),
        ("perl -pi -e s/a/b/ a.rs", vec![edit(&["/w/a.rs"])]),
        ("perl -i fix.pl a.rs", vec![edit(&["/w/a.rs"])]),
        ("perl -e s/a/b/ -pi a.rs", vec![edit(&["/w/a.rs"])]),
        (
            "perl check.sh -list a.rs",
            vec![other(&["/w/check.sh", "/w/a.rs"])],
        ),
        ("perl -Mstrict a.pl", vec![other(&["/w/a.pl"])]),
    ]
}

fn search_rows() -> Vec<NamesRow> {
    vec![
        ("grep -rn needle src/", vec![grep(&["/w/src"])]),
        ("grep -rne needle src", vec![grep(&["/w/src"])]),
        ("grep -rnA 3 needle src", vec![grep(&["/w/src"])]),
        ("grep -A3 needle src", vec![grep(&["/w/src"])]),
        (
            "grep --include '*.rs' -r needle src",
            vec![grep(&["/w/src"])],
        ),
        (
            "grep --include='*.rs' -r needle src",
            vec![grep(&["/w/src"])],
        ),
        ("grep -f patterns src", vec![grep(&["/w/src"])]),
        ("grep -r needle", vec![grep(&["/w"])]),
        ("grep needle", vec![grep(&[])]),
        ("grep - a.rs", vec![grep(&["/w/a.rs"])]),
        ("/usr/bin/grep needle a.rs", vec![grep(&["/w/a.rs"])]),
        ("egrep needle a.rs", vec![grep(&["/w/a.rs"])]),
        ("fgrep needle a.rs", vec![grep(&["/w/a.rs"])]),
        ("git grep needle", vec![grep(&["/w"])]),
        ("git grep needle -- src", vec![grep(&["/w/src"])]),
        (
            "git -C sub grep needle a.rs",
            vec![grep_in("/w/sub", &["/w/sub/a.rs"])],
        ),
        ("rg needle", vec![grep(&["/w"])]),
        ("rg -t rust needle", vec![grep(&["/w"])]),
        ("rg -e needle src", vec![grep(&["/w/src"])]),
        ("rg --regexp=needle src", vec![grep(&["/w/src"])]),
        ("rg --glob '*.rs' needle src", vec![grep(&["/w/src"])]),
        ("rg --files src", vec![grep(&["/w/src"])]),
        ("rg needle $DIR", vec![grep(&[])]),
        ("cat a | rg needle", vec![read(&["/w/a"]), grep(&[])]),
        ("cat a |\nrg needle", vec![read(&["/w/a"]), grep(&[])]),
        ("fd needle", vec![find(&["/w"])]),
        ("fd -e rs needle src", vec![find(&["/w/src"])]),
        ("fdfind needle src -x wc -l", vec![find(&["/w/src"])]),
        ("fd needle --exec-batch cat a.rs", vec![find(&["/w"])]),
        ("find src -name '*.rs'", vec![find(&["/w/src"])]),
        ("find -L a b ! -name c", vec![find(&["/w/a", "/w/b"])]),
        (r"find a \( -name c \)", vec![find(&["/w/a"])]),
        ("find -name c", vec![find(&["/w"])]),
        ("find src -exec grep -l foo {} +", vec![find(&["/w/src"])]),
        ("ls src", vec![list(&["/w/src"])]),
        ("ls -la", vec![list(&["/w"])]),
        ("tree -L 2 src", vec![list(&["/w/src"])]),
        ("grep foo src/*.rs", vec![grep(&["/w/src"])]),
        ("ls *.rs", vec![list(&["/w"])]),
        ("ls src/a[bc]/d", vec![list(&["/w/src"])]),
        ("ls ~/x $Y/*.rs ''", vec![list(&[])]),
    ]
}

fn other_program_rows() -> Vec<NamesRow> {
    vec![
        ("sh check.sh", vec![other(&["/w/check.sh"])]),
        ("./check.sh a", vec![other(&["/w/a", "/w/check.sh"])]),
        ("/opt/check a", vec![other(&["/w/a"])]),
        (
            "tool --config=x.toml --out=$Y a",
            vec![other(&["/w/a", "/w/x.toml"])],
        ),
        ("git add a.rs", vec![other(&["/w/a.rs"])]),
        ("git -C sub add a.rs", vec![other(&["/w/sub/a.rs"])]),
        (
            "codegraph explore needle",
            vec![codegraph(&["/w/explore", "/w/needle"])],
        ),
        ("rm a", vec![None]),
        ("mkdir a", vec![None]),
        ("touch a", vec![None]),
        ("mv a b", vec![None]),
        ("git mv a b", vec![None]),
        ("cp a b", vec![None]),
        ("cd a", vec![None]),
        ("pushd a", vec![None]),
        ("popd", vec![None]),
    ]
}

fn line_rows() -> Vec<NamesRow> {
    vec![
        (
            "cd crates && sed -n 1,20p a.rs; rg foo",
            vec![
                None,
                read(&["/w/crates/a.rs"]),
                grep_in("/w/crates", &["/w/crates"]),
            ],
        ),
        (
            "cat crates/a.rs | grep needle | head -5",
            vec![read(&["/w/crates/a.rs"]), grep(&[]), read(&[])],
        ),
        ("cd $DIR && rg foo", vec![None, answering(list(&[]))]),
        ("cd $DIR && cat a /abs/b", vec![None, read(&["/abs/b"])]),
        ("sort < a.txt", vec![read(&["/w/a.txt"])]),
        ("rg foo < a.txt", vec![grep(&["/w/a.txt"])]),
        ("cat <<< a", vec![read(&[])]),
        ("cat <&3 >&4", vec![read(&[])]),
        ("cat a > b", vec![read(&["/w/a"])]),
        ("cat *.rs", vec![read(&[])]),
        (r#"cat ~/a "$B""#, vec![read(&[])]),
        ("cat a || cat b", vec![read(&["/w/a"]), None]),
        ("cat a ||\ncat b", vec![read(&["/w/a"]), None]),
        ("cat a `cat b`", vec![read(&["/w/a"])]),
        (r#"cat "$(pwd)/a" b"#, vec![read(&["/w/b"])]),
        ("cat {a,b}.rs c", vec![read(&["/w/c"])]),
        (
            "cat > a <<'EOF'\nx\nEOF\ncat b",
            vec![read(&[]), read(&["/w/b"])],
        ),
        (
            "python3 - <<'EOF' && cat a\nopen('b')\nEOF",
            vec![other(&[]), read(&["/w/a"])],
        ),
        ("rg needle <<< a", vec![grep(&[])]),
        (
            "(cd x && cat a); cat b",
            vec![None, read(&["/w/x/a"]), read(&["/w/b"])],
        ),
        (
            "if grep -q needle a; then cat b; fi; cat c",
            vec![grep(&["/w/a"]), None, read(&["/w/c"])],
        ),
        (
            "while true; do cat b; done < a",
            vec![other(&[]), None, read(&["/w/a"])],
        ),
        (
            "for i in 1 2; do cat a; done; cat b",
            vec![None, read(&["/w/b"])],
        ),
        ("cat a | { rg needle; }", vec![read(&["/w/a"]), grep(&[])]),
        ("{ rg needle; } < a", vec![grep(&[]), read(&["/w/a"])]),
        ("diff <(cat a) b", vec![answering(read(&["/w/b"]))]),
        (
            "[[ -f a && ! $b == c ]] && cat d",
            vec![other(&["/w/a", "/w/c"]), read(&["/w/d"])],
        ),
        ("time cat a", vec![read(&["/w/a"])]),
        ("! cat a", vec![read(&["/w/a"])]),
        (
            "cat a && exit; cat b",
            vec![read(&["/w/a"]), other(&[]), None],
        ),
        ("$TOOL a", vec![None]),
        ("cat() { :; }; cat a", vec![None, None]),
        ("exec > log; cat a", vec![other(&[]), read(&["/w/a"])]),
        ("FOO=1 cat a", vec![read(&["/w/a"])]),
        ("x+=1 cat b", vec![read(&["/w/b"])]),
        ("arr[0]=x; cat b", vec![None, read(&["/w/b"])]),
        (
            "test -f gone || echo hi | cat - src/feed.rs",
            vec![other(&["/w/gone"]), None, None],
        ),
        (
            "git --no-optional-locks grep needle a.rs",
            vec![grep(&["/w/a.rs"])],
        ),
        (
            "git --work-tree=/other grep needle a.rs",
            vec![answering(list(&[]))],
        ),
    ]
}

#[test]
fn names_what_each_program_takes() {
    let rows = [
        read_and_edit_rows(),
        search_rows(),
        other_program_rows(),
        line_rows(),
    ];
    for (command, expected) in rows.into_iter().flatten() {
        let named: Vec<Option<Names>> = parse(command, Path::new("/w"))
            .into_iter()
            .map(|sub| sub.names)
            .collect();
        assert_eq!(named, expected, "{command}");
    }
}

#[test]
fn reads_commit_shas() {
    let rows = [
        ("[main abc1234] one", Some("abc1234")),
        (
            "[main (root-commit) 0123456789abcdef] two",
            Some("0123456789abcdef"),
        ),
        ("[detached HEAD 1a2b3c4] three", Some("1a2b3c4")),
        (" 1 file changed", None),
        ("[main xyz] no", None),
        ("abc1234 msg", None),
        ("(no output, exit code 0)", None),
    ];
    for (line, expected) in rows {
        assert_eq!(commit_sha(line), expected, "{line}");
    }
}

#[test]
fn leaves_a_line_it_cannot_parse_unread() {
    let nested = |open: &str, inner: &str, close: &str| {
        format!("{}{inner}{}", open.repeat(2_500), close.repeat(2_500))
    };
    let rows = [
        "rm a; fi".to_owned(),
        "(".repeat(100),
        "(".repeat(16) + &"\n".repeat(4_000),
        format!("{}rm a{}", "( ".repeat(16), " )".repeat(16)),
        nested("( ", "rm a", " )"),
        nested("{ ", "rm a;", " }"),
        nested("if a; then ", "rm a", "; fi"),
        nested("while ", "rm a", "; do b; done"),
        nested("rm $(", "a", ")"),
        nested("coproc ", "rm a", ""),
        nested("{ echo }; ", "rm a; ", "}; "),
        nested("if a; then echo fi; ", "rm a; ", "fi; "),
        nested("while echo done; do ", "", ""),
        nested("( case x in a) ", "", ""),
        nested("case x in a) ", "", ""),
        "( case x in a) ".repeat(24),
        format!(
            "{}b=1 a[{}]",
            "case x in x) ".repeat(7),
            r#""a""#.repeat(2_000)
        ),
        format!("[[ {}a ]]", "! ".repeat(5_000)),
        format!("[[ {}a ]]", "a && ".repeat(10_000)),
        format!("rm {}", nested("a[", "a", "]")),
        format!("rm {}", r"a[\\".repeat(24)),
        format!("cat <<'<<' x {}\nb\n<<", nested("a[", "a", "]")),
        format!("rm {}", "a".repeat(48 * 1024)),
    ];
    for command in rows {
        let unread = SubCommand {
            proven_by_exit: false,
            ..plain(command.trim())
        };
        assert_eq!(run(&command), [unread]);
    }
}

#[test]
fn reads_a_line_with_many_brackets() {
    let rows = [
        (
            format!("{}rm a{}", "( ".repeat(12), " )".repeat(12)),
            "/w/a",
        ),
        (
            "rm a <<'EOF'\n".to_owned() + &"( ".repeat(5_000) + "\nEOF",
            "/w/a",
        ),
        (
            "rm /".to_owned() + &"{a,".repeat(16_000),
            &("/".to_owned() + &"{a,".repeat(16_000)),
        ),
    ];
    for (command, path) in rows {
        let subs = run(&command);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].effects, [write(Some(WriteKind::Deleted), &[path])]);
    }
}

#[test]
fn claims_nothing_of_an_argument_that_nests_expansions() {
    let words = [
        format!("{}1{}", r#""x$(("#.repeat(32), r#"))""#.repeat(32)),
        format!("$({}1{})", "(".repeat(5_000), ")".repeat(5_000)),
        format!("$(({}a{}))", "a[".repeat(5_000), "]".repeat(5_000)),
        format!(r#""${{a[{}]}}""#, r"a[\\".repeat(24)),
        format!("${{x:{}1{}}}", "a[(".repeat(40), ")".repeat(40)),
    ];
    for word in words {
        let subs = run(&format!("rm a {word}"));
        assert_eq!(effects(&subs), [write(Some(WriteKind::Deleted), &["/w/a"])]);
    }
}

#[test]
fn reads_a_line_that_names_array_elements() {
    let commands = [
        r#"rm "${files[0]}" a[1] b"#,
        "files[0]=$(ls); rm b",
        r#"m["key"]=v; rm b"#,
    ];
    for command in commands {
        let deleted = write(Some(WriteKind::Deleted), &["/w/b"]);
        assert_eq!(effects(&run(command)), [deleted], "{command}");
    }
}

#[test]
fn reads_a_line_whose_heredoc_starts_with_an_array_element() {
    let command = "cat b.txt; cat > x.py <<'EOF'\nr[0] = a[1] + b[2] + c[3] + d[4]\nEOF";
    let subs = parse(command, Path::new("/w"));

    assert_eq!(effects(&subs), [write(None, &["/w/x.py"])]);
    let named: Vec<Option<Names>> = subs.into_iter().map(|sub| sub.names).collect();
    assert_eq!(named, [read(&["/w/b.txt"]), read(&[])]);
}

#[test]
fn unquotes_a_word_as_the_shell_does() {
    let rows = [
        (r#"'a "$x" \b'"#, Some(r#"/w/a "$x" \b"#)),
        (r#""it's a""#, Some("/w/it's a")),
        (r#"a'b'"c"d"#, Some("/w/abcd")),
        (r"\$x", Some("/w/$x")),
        (r#""a\"b""#, Some(r#"/w/a"b"#)),
        (r#""a\d""#, Some(r"/w/a\d")),
        ("a\\\nb", Some("/w/ab")),
        ("\"a\\\nb\"", Some("/w/ab")),
        (r#""a$""#, Some("/w/a$")),
        ("a$", Some("/w/a$")),
        (r#"'*'"?"\["#, Some("/w/*?[")),
        ("'{a,b}'", Some("/w/{a,b}")),
        (r#"$"a""#, None),
        (r#""`a`""#, None),
    ];
    for (word, path) in rows {
        let deleted = path.map(|path| write(Some(WriteKind::Deleted), &[path]));
        let subs = run(&format!("rm {word}"));
        assert_eq!(effects(&subs), Vec::from_iter(deleted), "{word}");
    }
}

#[test]
fn keeps_a_heredoc_out_of_the_log() {
    let log = tempfile::NamedTempFile::new().expect("a log file should open");
    let writer = log.reopen().expect("the log file should reopen");
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(std::sync::Mutex::new(writer))
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        parse("cat > a <<'EOF'\nhunter2\nEOF", Path::new("/w"))
    });

    let logged = std::fs::read_to_string(log.path()).expect("the log should be text");
    assert!(!logged.contains("hunter2"), "{logged}");
}

fn check_invariants(command: &str) {
    let mut rest = command;
    for sub in parse(command, Path::new("/w")) {
        // A heredoc's body follows the whole line it starts on, not its own command.
        let line = sub.text.lines().next().unwrap_or_default();
        let at = rest
            .find(line)
            .expect("text should follow the previous one");
        rest = &rest[at + line.len()..];
        let effect_paths = sub.effects.into_iter().flat_map(|effect| match effect {
            Effect::Write { paths, .. } => paths,
            Effect::Move { from, to } => vec![from, to],
            Effect::Git { dir, .. } => dir.into_iter().collect(),
        });
        let named_paths = sub.names.into_iter().flat_map(|names| names.paths);
        for path in effect_paths.chain(named_paths) {
            let shown = path.display();
            assert!(path.is_absolute(), "{command}: {shown}");
            assert!(
                path.components()
                    .all(|c| !matches!(c, Component::CurDir | Component::ParentDir)),
                "{command}: {shown}"
            );
        }
    }
}

proptest! {
    #[test]
    fn any_string_keeps_the_invariants(command in any::<String>()) {
        check_invariants(&command);
    }

    #[test]
    fn shell_like_strings_keep_the_invariants(
        command in r#"[a-z ./;&|<>$'"\\(){}#*~\n-]{0,40}"#
    ) {
        check_invariants(&command);
    }
}

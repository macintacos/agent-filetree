//! Naming a shell command in few cells.

use std::ffi::OsStr;

use agent_filetree::shell::{commit_message, written_words};

use super::{cells, printable};

/// What names a shell command: its program's file name and its arguments, without the variables
/// set before it and the redirects after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommandName(Vec<String>);

impl CommandName {
    /// The names of one call's sub-commands, leaving out the `cd` that led to another.
    pub fn all(commands: &[String]) -> Vec<Self> {
        let names: Vec<Self> = commands
            .iter()
            .filter_map(|command| Self::of(command))
            .collect();
        let without_cd: Vec<Self> = names
            .iter()
            .filter(|name| name.0[0] != "cd")
            .cloned()
            .collect();

        if without_cd.is_empty() {
            names
        } else {
            without_cd
        }
    }

    /// `None` for a command that is blank or starts with a redirect.
    fn of(command: &str) -> Option<Self> {
        let mut name: Vec<String> = written_words(command)
            .iter()
            .map(|word| printable(OsStr::new(word.lines().next().unwrap_or_default())))
            .collect();

        let program = name.first_mut()?;
        if let Some((_, file)) = program.rsplit_once('/')
            && !file.is_empty()
        {
            *program = file.to_owned();
        }

        Some(Self(name))
    }

    pub fn whole(&self) -> String {
        self.0.join(" ")
    }

    /// Those that fit `room` cells of the whole name and ever shorter ones, down to the program
    /// alone. Each drops whole words from the end, and a flag goes with the value it lost.
    pub fn forms(&self, room: usize) -> Vec<String> {
        let words = &self.0;
        let is_whole = |end: usize| {
            let kept = words[end - 1].as_str();
            end == 1
                || words.get(end).is_none_or(|dropped| {
                    !kept.starts_with('-') || (kept != "--" && dropped.starts_with('-'))
                })
        };

        let mut forms = Vec::new();
        let mut form = String::new();
        // From the program on, so a command of many words costs no more than those that fit.
        for (end, word) in (1..).zip(words) {
            if end > 1 {
                form.push(' ');
            }
            form.push_str(word);
            if cells(&form) > room {
                break;
            }
            if is_whole(end) {
                forms.push(form.clone());
            }
        }
        forms.reverse();

        forms
    }
}

/// The first line of the message of the first `git commit` among `commands` that holds one; `None`
/// when none does, as when an editor asks for it.
pub(super) fn commit_subject(commands: &[String]) -> Option<String> {
    commands
        .iter()
        .find_map(|command| commit_message(command))?
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| printable(OsStr::new(line)))
}

#[cfg(test)]
mod tests {
    use super::{CommandName, commit_subject};

    fn names(commands: &[&str]) -> Vec<String> {
        let commands: Vec<String> = commands.iter().map(|&c| c.to_owned()).collect();
        CommandName::all(&commands)
            .iter()
            .map(CommandName::whole)
            .collect()
    }

    #[test]
    fn a_name_starts_at_its_program_and_ends_before_a_redirect() {
        let oversized_body = "x".repeat(48 * 1024);
        for (command, name) in [
            ("cargo test -p orbit", "cargo test -p orbit"),
            ("RUST_LOG=debug CI=1 cargo test", "cargo test"),
            ("/usr/local/bin/cargo test", "cargo test"),
            ("./target/debug/orbit --help", "orbit --help"),
            ("cargo test 2>&1", "cargo test"),
            ("sort < in.txt > out.txt", "sort"),
            ("echo hi>out.txt", "echo hi"),
            ("echo 2 > out.txt", "echo 2"),
            ("cat > out.txt <<'EOF'\nbody\nEOF", "cat"),
            ("cat > out.txt <<'EOF'\nbody", "cat"),
            ("python3 - <<'PY' > out.txt\nprint(1)", "python3 -"),
            (
                &format!("cat > big.txt <<'EOF'\n{oversized_body}\nEOF"),
                "cat",
            ),
            ("# just a comment", "# just a comment"),
            ("[[ -f a && -f b ]]", "[[ -f a && -f b ]]"),
            ("[[ $a<$b ]]", "[[ $a<$b ]]"),
            ("((i<10))", "((i<10))"),
            ("(cd a && ls) > out.txt", "(cd a && ls)"),
            ("greet() { ls; }", "greet() { ls; }"),
            ("greet() {\nls\n}", "greet() { ls }"),
            ("cargo test \\\n  -p orbit", "cargo test -p orbit"),
            ("echo \"never closed", "echo \"never closed"),
            ("head -n 5 notes.md", "head -n 5 notes.md"),
            ("git commit -m \"fix: a  b\"", "git commit -m \"fix: a  b\""),
            ("printf '\u{1b}[2J'", "printf '[2J'"),
            (
                "git commit -m \"first line\n\nsecond\"",
                "git commit -m \"first line",
            ),
            ("A=1", "A=1"),
        ] {
            assert_eq!(names(&[command]), [name], "{command}");
        }
    }

    #[test]
    fn the_cd_before_a_command_is_left_out_but_a_lone_one_stays() {
        assert_eq!(names(&["cd crates/api", "cargo test"]), ["cargo test"]);
        assert_eq!(
            names(&["cargo fmt", "cargo test"]),
            ["cargo fmt", "cargo test"]
        );
        assert_eq!(names(&["cd crates/api"]), ["cd crates/api"]);
        assert_eq!(names(&["", "  ", "> out.txt"]), Vec::<String>::new());
    }

    #[test]
    fn shorter_forms_drop_whole_words_and_a_flag_goes_with_its_value() {
        for (command, forms) in [
            (
                "cargo nextest run --workspace --all-features",
                vec![
                    "cargo nextest run --workspace --all-features",
                    "cargo nextest run --workspace",
                    "cargo nextest run",
                    "cargo nextest",
                    "cargo",
                ],
            ),
            (
                "cargo test -p orbit -- --nocapture",
                vec![
                    "cargo test -p orbit -- --nocapture",
                    "cargo test -p orbit",
                    "cargo test",
                    "cargo",
                ],
            ),
            ("echo $(git log -1)", vec!["echo $(git log -1)", "echo"]),
            ("make", vec!["make"]),
        ] {
            let name = &CommandName::all(&[command.to_owned()])[0];

            assert_eq!(name.forms(usize::MAX), forms);
        }
    }

    #[test]
    fn only_the_forms_that_fit_the_room_are_made() {
        let name = &CommandName::all(&["cargo test -p orbit".to_owned()])[0];

        for (room, forms) in [
            (19, vec!["cargo test -p orbit", "cargo test", "cargo"]),
            (18, vec!["cargo test", "cargo"]),
            (5, vec!["cargo"]),
            (4, vec![]),
        ] {
            assert_eq!(name.forms(room), forms, "{room}");
        }
    }

    #[test]
    fn a_commits_subject_is_its_messages_first_line() {
        let oversized_body = "x".repeat(48 * 1024);
        for (command, subject) in [
            ("git commit -m wip", Some("wip")),
            (
                r#"git commit -m "fix: hold a  lock""#,
                Some("fix: hold a  lock"),
            ),
            ("git commit -am 'one\n\ntwo'", Some("one")),
            ("git -C /work commit --message='one' -m two", Some("one")),
            (
                r#"git commit -m "say \"a b\" twice""#,
                Some(r#"say "a b" twice"#),
            ),
            (r#"git commit -m "match \d+""#, Some(r"match \d+")),
            (
                "git commit -m \"$(cat <<'EOF'\nfeat: \"x\" && y\n\nbody\nEOF\n)\"",
                Some(r#"feat: "x" && y"#),
            ),
            (
                "git commit -m \"feat: $(cat <<'EOF'\nx\nEOF\n)\"",
                Some("x"),
            ),
            (
                "git commit -m \"bump $(cat VERSION)\"",
                Some("bump $(cat VERSION)"),
            ),
            ("git commit -F - <<EOF\n\nfix: z\nEOF", Some("fix: z")),
            (
                "git commit -F - <<'EOF'\nfix: hold the lock\n\nbody",
                Some("fix: hold the lock"),
            ),
            (
                &format!("git commit -F - <<'EOF'\nfix: z\n\n{oversized_body}\nEOF"),
                Some("fix: z"),
            ),
            ("cat > commit <<'EOF'\nnever closed", None),
            ("git commit -m \"a << b\"", Some("a << b")),
            ("git commit -m \"fix: a <<b\nbody\"", Some("fix: a <<b")),
            ("git commit", None),
            ("git commit --amend --no-edit", None),
            ("git commit -F message.txt", None),
            ("git commit -m", None),
            ("echo commit -m no", None),
        ] {
            let commands = ["cd crates".to_owned(), command.to_owned()];

            assert_eq!(commit_subject(&commands).as_deref(), subject, "{command:?}");
        }
    }

    #[test]
    fn the_subject_is_that_of_the_first_commit_that_holds_a_message() {
        let commands = [
            "git commit --amend --no-edit",
            "git commit -m one",
            "git commit -m two",
        ]
        .map(str::to_owned);

        assert_eq!(commit_subject(&commands).as_deref(), Some("one"));
    }
}

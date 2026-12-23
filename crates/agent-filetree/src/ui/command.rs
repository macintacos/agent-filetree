//! Naming a shell command in few cells.

use std::ffi::OsStr;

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

    /// `None` for a blank command.
    fn of(command: &str) -> Option<Self> {
        let words = words(command);
        let program = words
            .iter()
            .position(|word| !is_assignment(word))
            .unwrap_or(0);
        let mut name: Vec<String> = words[program..]
            .iter()
            .take_while(|word| !is_redirect(word))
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

/// The first line of the message that the first `git commit` among `commands` gives; `None` when
/// the command does not hold it, as when an editor asks for it.
pub(super) fn commit_subject(commands: &[String]) -> Option<String> {
    let commit = commands.iter().find(|command| {
        CommandName::of(command).is_some_and(|CommandName(words)| {
            words[0] == "git" && words.iter().any(|word| word == "commit")
        })
    })?;

    let message =
        heredoc(commit).map_or_else(|| message_option(commit), |body| Some(body.into()))?;

    message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| printable(OsStr::new(line)))
}

/// What follows the first heredoc's opening line in `command`.
fn heredoc(command: &str) -> Option<&str> {
    let (_, opening) = command.split_once("<<")?;
    let (delimiter, body) = opening.split_once('\n')?;
    let delimiter = delimiter.trim_start_matches('-');

    delimiter
        .starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '\'' | '"' | '_'))
        .then_some(body)
}

/// The value of `command`'s first `-m`, which may end a cluster such as `-am`, or `--message`.
fn message_option(command: &str) -> Option<String> {
    let words = words(command);
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        if let Some(message) = word.strip_prefix("--message=") {
            return Some(unquoted(message));
        }
        let is_short = word.starts_with('-') && !word.starts_with("--") && word.ends_with('m');
        if is_short || word == "--message" {
            return rest.next().map(|message| unquoted(message));
        }
    }

    None
}

/// `word` without its quotes and the backslashes that escape a character.
fn unquoted(word: &str) -> String {
    let mut text = String::new();
    let mut quote = None;
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(open) if c == open => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            Some('"') | None if c == '\\' => text.extend(chars.next()),
            _ => text.push(c),
        }
    }

    text
}

/// `command` split at the blanks outside its quotes, which stay.
fn words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quote = None;
    let mut escaped = false;
    for c in command.chars() {
        let was_escaped = escaped;
        escaped = c == '\\' && !was_escaped && quote != Some('\'');
        match quote {
            _ if was_escaped => {}
            None if c.is_whitespace() => {
                words.push(String::new());
                continue;
            }
            None if matches!(c, '"' | '\'') => quote = Some(c),
            Some(open) if c == open => quote = None,
            _ => {}
        }
        if let Some(word) = words.last_mut() {
            word.push(c);
        }
    }
    words.retain(|word| !word.is_empty());

    words
}

/// Whether `word` sets a variable for the program after it.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Whether `word` starts a redirect, such as `>`, `2>&1` or `<<'EOF'`.
fn is_redirect(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
        .starts_with(['<', '>'])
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
        for (command, name) in [
            ("cargo test -p orbit", "cargo test -p orbit"),
            ("RUST_LOG=debug CI=1 cargo test", "cargo test"),
            ("/usr/local/bin/cargo test", "cargo test"),
            ("./target/debug/orbit --help", "orbit --help"),
            ("cargo test 2>&1", "cargo test"),
            ("sort < in.txt > out.txt", "sort"),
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
        assert_eq!(names(&["", "  "]), Vec::<String>::new());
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
            (
                "git commit -m \"$(cat <<'EOF'\nfeat: \"x\" && y\n\nbody\nEOF\n)\"",
                Some(r#"feat: "x" && y"#),
            ),
            ("git commit -F - <<EOF\n\nfix: z\nEOF", Some("fix: z")),
            ("git commit -m \"a << b\"", Some("a << b")),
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
}

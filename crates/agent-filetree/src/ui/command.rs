//! Naming a shell command in few cells.

use std::ffi::OsStr;

use super::printable;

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

    /// The whole name, then ever shorter ones, down to the program alone. Each drops whole words
    /// from the end, and a flag goes with the value it lost.
    pub fn forms(&self) -> Vec<String> {
        let words = &self.0;
        let is_whole = |&end: &usize| {
            let kept = words[end - 1].as_str();
            end == 1
                || words.get(end).is_none_or(|dropped| {
                    !kept.starts_with('-') || (kept != "--" && dropped.starts_with('-'))
                })
        };

        (1..=words.len())
            .rev()
            .filter(is_whole)
            .map(|end| words[..end].join(" "))
            .collect()
    }
}

/// `command` split at the blanks outside its quotes, which stay.
fn words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quote = None;
    for c in command.chars() {
        match quote {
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
    use super::CommandName;

    fn names(commands: &[&str]) -> Vec<String> {
        let commands: Vec<String> = commands.iter().map(|&c| c.to_owned()).collect();
        CommandName::all(&commands)
            .iter()
            .map(|name| name.forms().swap_remove(0))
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

            assert_eq!(name.forms(), forms);
        }
    }
}

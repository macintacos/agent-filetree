//! The files a prompt names with `@`. Text alone can't say where a path ends, as in
//! `(see @app/[slug]).`, so each function here asks its caller which spellings name a file.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::shell::join_normalized;

/// The most spellings looked up for one text, since each can cost a file-system call.
const MAX_LOOKUPS: usize = 100;

/// What can follow a path in prose.
const TRAILING: [char; 11] = ['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'];

/// The paths `prompt` names with `@`, in order, each as `find` locates it. A path holding
/// whitespace must be in double quotes.
pub fn prompt_paths(prompt: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    static MENTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:^|[\s(])@(?:"(?<quoted>[^"]+)"|(?<bare>[^\s"]\S*))"#)
            .expect("the mention regex should compile")
    });
    let mut lookups_left = MAX_LOOKUPS;
    let mut paths = Vec::new();

    for mention in MENTION.captures_iter(prompt) {
        if lookups_left == 0 {
            break;
        }
        let found = if let Some(quoted) = mention.name("quoted") {
            lookups_left -= 1;
            find(quoted.as_str())
        } else {
            first_found(&mention["bare"], &find, &mut lookups_left)
        };
        paths.extend(found.filter(|path| !paths.contains(path)));
    }

    paths
}

/// The path one unquoted mention names, given its text without the `@`.
pub fn mentioned(text: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    first_found(text, find, &mut { MAX_LOOKUPS })
}

/// `path` under the first of `bases` where `exists` accepts it, normalized. An absolute `path`
/// ignores the bases.
pub fn locate(path: &str, bases: &[&Path], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let bases = if Path::new(path).is_absolute() {
        &[Path::new("/")]
    } else {
        bases
    };

    bases
        .iter()
        .map(|base| join_normalized(base, path))
        .find(|path| exists(path))
}

/// What `find` returns for the first of `text`'s spellings it accepts, taking each one tried
/// off `lookups_left`.
fn first_found(
    text: &str,
    find: impl Fn(&str) -> Option<PathBuf>,
    lookups_left: &mut usize,
) -> Option<PathBuf> {
    spellings(text).take(*lookups_left).find_map(|spelling| {
        *lookups_left -= 1;
        find(spelling)
    })
}

/// The paths `text` could name, longest first: as written, then without a line range, then the
/// same with each trailing punctuation mark dropped.
fn spellings(text: &str) -> impl Iterator<Item = &str> {
    static LINE_RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"#L?\d+(?:-\d*)?$").expect("the line-range regex should compile")
    });

    std::iter::successors(Some(text), |text| text.strip_suffix(TRAILING))
        .flat_map(|text| {
            let without_range = LINE_RANGE.find(text).map(|range| &text[..range.start()]);
            [Some(text), without_range]
        })
        .flatten()
        .filter(|spelling| !spelling.is_empty())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::pane_paste::paste_text;

    /// Accepts exactly the spellings in `files`, each as itself.
    fn among(files: &[&str]) -> impl Fn(&str) -> Option<PathBuf> {
        move |path| files.contains(&path).then(|| PathBuf::from(path))
    }

    #[test]
    fn a_prompt_names_the_files_that_exist_after_an_at_sign() {
        let find = among(&[
            "a.rs",
            "b.rs",
            "my notes.md",
            "app/[slug]",
            "app/(group)",
            "notes#12",
            "example.com",
            "my",
            "/abs/c.rs",
        ]);

        for (prompt, paths) in [
            ("@a.rs", &["a.rs"] as &[&str]),
            ("fix @a.rs and\n@b.rs", &["a.rs", "b.rs"]),
            ("@b.rs @a.rs @b.rs", &["b.rs", "a.rs"]),
            ("see @/abs/c.rs", &["/abs/c.rs"]),
            ("see @\"my notes.md\", please", &["my notes.md"]),
            ("(see @app/[slug]).", &["app/[slug]"]),
            ("(@app/(group))", &["app/(group)"]),
            ("is it @a.rs?!", &["a.rs"]),
            ("@a.rs#12", &["a.rs"]),
            ("@a.rs#12-20", &["a.rs"]),
            ("@a.rs#12-", &["a.rs"]),
            ("@a.rs#L12", &["a.rs"]),
            ("@a.rs#L12-20,", &["a.rs"]),
            ("@notes#12", &["notes#12"]),
            ("write to me@example.com", &[]),
            ("a.rs without a sign", &[]),
            ("@missing.rs", &[]),
            ("a bare @ sign", &[]),
            ("@", &[]),
            ("@#12", &[]),
            ("an unclosed @\"my notes.md", &[]),
            ("an unclosed @\"my notes.md then @a.rs", &["a.rs"]),
        ] {
            assert_eq!(
                prompt_paths(prompt, &find),
                paths.iter().map(PathBuf::from).collect::<Vec<_>>(),
                "{prompt:?}"
            );
        }
    }

    #[test]
    fn an_empty_path_is_never_looked_up() {
        for prompt in ["@", "@\"\"", "@#12", "@)"] {
            prompt_paths(prompt, |path| {
                assert_ne!(path, "", "{prompt:?}");
                None
            });
        }
    }

    #[test]
    fn a_text_is_looked_up_at_most_100_times() {
        for prompt in [
            "@a ".repeat(500),
            format!("@a{}", ")".repeat(500)),
            format!("@a#1{}", ")".repeat(500)),
        ] {
            let calls = Cell::new(0);
            prompt_paths(&prompt, |_| {
                calls.set(calls.get() + 1);
                None
            });
            assert_eq!(calls.get(), 100);
        }
    }

    #[test]
    fn a_mention_may_hold_spaces_and_end_in_a_line_range() {
        let find = among(&["my notes.md"]);

        for text in ["my notes.md", "my notes.md#3-4"] {
            assert_eq!(
                mentioned(text, &find),
                Some(PathBuf::from("my notes.md")),
                "{text}"
            );
        }
        assert_eq!(mentioned("notes.md", &find), None);
    }

    #[test]
    fn locates_a_path_under_the_first_base_that_has_it() {
        let files = ["/one/a.rs", "/two/a.rs", "/two/b.rs"].map(Path::new);
        let bases = ["/one", "/two"].map(Path::new);

        for (path, found) in [
            ("a.rs", Some("/one/a.rs")),
            ("b.rs", Some("/two/b.rs")),
            ("./x/../b.rs", Some("/two/b.rs")),
            ("/two/x/../a.rs", Some("/two/a.rs")),
            ("c.rs", None),
            ("/one/b.rs", None),
        ] {
            assert_eq!(
                locate(path, &bases, |path| files.contains(&path)),
                found.map(PathBuf::from),
                "{path}"
            );
        }
        assert_eq!(
            locate("/one/a.rs", &[], |path| files.contains(&path)),
            Some(PathBuf::from("/one/a.rs"))
        );
    }

    #[test]
    fn finds_every_path_the_insert_key_writes() {
        let directory = Path::new("/w");

        for path in [
            "/w/src/a.rs",
            "/w/my notes.md",
            "/other/b.rs",
            "/w/app/[slug]",
            "/w/app/(group)",
            "/w/notes#12",
        ] {
            let path = PathBuf::from(path);
            let pasted = paste_text(std::slice::from_ref(&path), Some(directory)).unwrap();
            let prompt = pasted.replace("\x1b[200~", "").replace("\x1b[201~", "");

            let paths = prompt_paths(&prompt, |text| {
                locate(text, &[directory], |found| found == path)
            });

            assert_eq!(paths, [path]);
        }
    }
}

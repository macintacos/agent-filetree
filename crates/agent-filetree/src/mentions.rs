//! The files a prompt names with `@`, and the lines a reply names as `file:line`. Text alone
//! can't say where a path starts or ends, as in `(see @app/[slug]).`, so each function here asks
//! its caller which spellings name a file.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use agent_filetree_core::Reference;
use regex::Regex;

use crate::shell::join_normalized;

/// The most spellings looked up for one text, since each can cost a file-system call.
const MAX_LOOKUPS: usize = 100;

/// What can follow a path in prose.
const TRAILING: [char; 11] = ['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'];

/// What can stand before a path in prose, or between two of them.
const LEADING: [char; 9] = ['(', '[', '{', ')', ']', '}', '*', ',', ';'];

/// Text the user or the agent wrote, or a tool printed. Its `Debug` hides it, so it can't reach a
/// log.
#[derive(Clone, PartialEq, Eq)]
pub struct Unlogged(String);

impl Unlogged {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for Unlogged {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl fmt::Debug for Unlogged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<unlogged>")
    }
}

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
            first_found(
                mention_spellings(&mention["bare"]),
                &find,
                &mut lookups_left,
            )
        };
        paths.extend(found.filter(|path| !paths.contains(path)));
    }

    paths
}

/// The path one unquoted mention names, given its text without the `@`.
pub fn mentioned(text: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    first_found(mention_spellings(text), find, &mut { MAX_LOOKUPS })
}

/// The path `word` names once the punctuation around it is dropped.
pub(crate) fn path_in(word: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    first_found(
        reference_spellings(word).flat_map(mention_spellings),
        find,
        &mut { MAX_LOOKUPS },
    )
}

/// The lines `reply` names as `file:line`, in order, each file as `find` locates it.
pub fn references(reply: &str, find: impl Fn(&str) -> Option<PathBuf>) -> Vec<Reference> {
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?<path>[^\s`"'<>|:]+):(?<line>[1-9]\d*)"#)
            .expect("the reference regex should compile")
    });
    let mut lookups_left = MAX_LOOKUPS;
    let mut references = Vec::new();

    for named in REFERENCE.captures_iter(reply) {
        if lookups_left == 0 {
            break;
        }
        let Ok(line) = named["line"].parse() else {
            continue;
        };
        let found = first_found(
            reference_spellings(&named["path"]),
            &find,
            &mut lookups_left,
        );
        let reference = found.map(|path| Reference { path, line });
        references.extend(reference.filter(|reference| !references.contains(reference)));
    }

    references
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

/// What `find` returns for the first of `spellings` it accepts, taking each one tried off
/// `lookups_left`.
fn first_found<'a>(
    spellings: impl Iterator<Item = &'a str>,
    find: impl Fn(&str) -> Option<PathBuf>,
    lookups_left: &mut usize,
) -> Option<PathBuf> {
    spellings.take(*lookups_left).find_map(|spelling| {
        *lookups_left -= 1;
        find(spelling)
    })
}

/// The paths the text before a reference's line could name: as written, then with each leading
/// punctuation mark dropped, then a Markdown link's target alone.
fn reference_spellings(text: &str) -> impl Iterator<Item = &str> {
    let link_target = text.rsplit_once("](").map(|(_, target)| target);

    std::iter::successors(Some(text), |text| text.strip_prefix(LEADING))
        .chain(link_target)
        .filter(|spelling| !spelling.is_empty())
}

/// The paths a mention's `text` could name, longest first: as written, then without a line
/// range, then the same with each trailing punctuation mark dropped.
fn mention_spellings(text: &str) -> impl Iterator<Item = &str> {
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
    use crate::pane_paste::paste_paths;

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
    fn a_reply_references_lines_of_the_files_that_exist() {
        let find = among(&["src/a.rs", "b.rs", "app/[id]/page.tsx", "/abs/c.rs"]);

        let cases: &[(&str, &[(&str, usize)])] = &[
            ("src/a.rs:12", &[("src/a.rs", 12)]),
            ("See `src/a.rs:12`.", &[("src/a.rs", 12)]),
            ("the bug (src/a.rs:12), again", &[("src/a.rs", 12)]),
            ("**src/a.rs:12**", &[("src/a.rs", 12)]),
            (
                "\"src/a.rs:12\" and '/abs/c.rs:3'",
                &[("src/a.rs", 12), ("/abs/c.rs", 3)],
            ),
            ("[src/a.rs:12](src/a.rs:12)", &[("src/a.rs", 12)]),
            ("[the parser](src/a.rs:12)", &[("src/a.rs", 12)]),
            ("app/[id]/page.tsx:12", &[("app/[id]/page.tsx", 12)]),
            ("([app/[id]/page.tsx:12])", &[("app/[id]/page.tsx", 12)]),
            ("src/a.rs:12:5", &[("src/a.rs", 12)]),
            ("src/a.rs:10-20", &[("src/a.rs", 10)]),
            ("b.rs:2,src/a.rs:1", &[("b.rs", 2), ("src/a.rs", 1)]),
            (
                "b.rs:2 src/a.rs:1 b.rs:2 b.rs:3",
                &[("b.rs", 2), ("src/a.rs", 1), ("b.rs", 3)],
            ),
            ("http://localhost:8080/b.rs", &[]),
            ("at 12:30", &[]),
            ("src/a.rs:0", &[]),
            ("src/a.rs:99999999999999999999999", &[]),
            ("src/a.rs", &[]),
            ("src/a.rs: 12", &[]),
            ("missing.rs:12", &[]),
        ];
        for (reply, found) in cases {
            let references = references(reply, &find);
            let named: Vec<(&str, usize)> = references
                .iter()
                .map(|reference| (reference.path.to_str().unwrap(), reference.line.get()))
                .collect();
            assert_eq!(named, *found, "{reply:?}");
        }
    }

    #[test]
    fn a_reply_is_looked_up_at_most_100_times() {
        for reply in ["a:1 ".repeat(500), format!("{}a:1", "(".repeat(500))] {
            let calls = Cell::new(0);
            references(&reply, |path| {
                assert_ne!(path, "");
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
    fn a_word_names_a_path_inside_punctuation_on_both_sides() {
        let find = among(&["src/a.rs", "app/[id]"]);

        for (word, path) in [
            ("src/a.rs", Some("src/a.rs")),
            ("(src/a.rs),", Some("src/a.rs")),
            ("**src/a.rs#L3-9:", Some("src/a.rs")),
            ("[parser](src/a.rs).", Some("src/a.rs")),
            ("(app/[id])", Some("app/[id]")),
            ("missing.rs", None),
        ] {
            assert_eq!(path_in(word, &find), path.map(PathBuf::from), "{word}");
        }
    }

    #[test]
    fn a_word_is_looked_up_at_most_100_times() {
        let calls = Cell::new(0);
        let word = format!("{}a{}", "(".repeat(50), ")".repeat(50));

        path_in(&word, |path| {
            assert_ne!(path, "");
            calls.set(calls.get() + 1);
            None
        });

        assert_eq!(calls.get(), 100);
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
            let pasted = paste_paths(std::slice::from_ref(&path), Some(directory)).unwrap();
            let prompt = pasted
                .text
                .replace("\x1b[200~", "")
                .replace("\x1b[201~", "");

            let paths = prompt_paths(&prompt, |text| {
                locate(text, &[directory], |found| found == path)
            });

            assert_eq!(paths, [path]);
        }
    }
}

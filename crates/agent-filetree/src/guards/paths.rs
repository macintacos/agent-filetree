//! Path rules the guard decision shares with the guards plugin: the worktree root, the
//! volume's case rule, deep realpaths, guard coverage and shell words.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::git_status::GitRunner;

/// Whether a volume tells paths apart by letter case; twin of `PathCase` in `paths.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathCase {
    Sensitive,
    Insensitive,
}

/// Resolves every symlink in an existing path.
pub type Realpath = fn(&Path) -> io::Result<PathBuf>;

/// The realpath of the git worktree holding `dir`, or of `dir` itself outside git; twin of
/// `worktreeRoot`.
///
/// # Errors
///
/// When the realpath fails.
// keep in sync with worktreeRoot in plugins/opencode/guards/paths.ts
pub fn worktree_root(dir: &Path, git: GitRunner, realpath: Realpath) -> io::Result<PathBuf> {
    match git(dir, &["rev-parse", "--show-toplevel"]) {
        Ok(output) => {
            let toplevel = output.strip_suffix(b"\n").unwrap_or(&output);
            realpath(Path::new(OsStr::from_bytes(toplevel)))
        }
        Err(error) => {
            tracing::debug!(%error, "no git worktree; guarding the folder itself");
            realpath(dir)
        }
    }
}

/// Whether the volume holding `root` ignores case: `root` with its deepest lettered
/// component case-swapped stats to the same file; twin of `volumeCase`.
// keep in sync with volumeCase in plugins/opencode/guards/paths.ts
#[must_use]
pub fn volume_case(root: &Path) -> PathCase {
    let root_str = root.to_string_lossy();
    let swapped = case_swapped(&root_str);
    if swapped == root_str {
        return PathCase::Sensitive;
    }

    match (std::fs::metadata(root), std::fs::metadata(&swapped)) {
        (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino() => PathCase::Insensitive,
        _ => PathCase::Sensitive,
    }
}

/// `path` with the case of its deepest component that has letters swapped; twin of
/// `caseSwapped`.
// keep in sync with caseSwapped in plugins/opencode/guards/paths.ts
#[must_use]
pub fn case_swapped(path: &str) -> String {
    let mut parts: Vec<String> = path.split('/').map(str::to_owned).collect();
    if let Some(deepest) = parts
        .iter_mut()
        .rev()
        .find(|part| swap_case(part) != **part)
    {
        *deepest = swap_case(deepest);
    }
    parts.join("/")
}

fn swap_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            let lower: String = c.to_lowercase().collect();
            if lower == c.to_string() {
                c.to_uppercase().collect()
            } else {
                lower
            }
        })
        .collect()
}

/// The realpath of `path`'s deepest existing ancestor, with the missing rest rejoined; twin
/// of `realpathDeep`.
// keep in sync with realpathDeep in plugins/opencode/guards/paths.ts
#[must_use]
pub fn realpath_deep(path: &Path, realpath: Realpath) -> PathBuf {
    if let Ok(real) = realpath(path) {
        return real;
    }
    // ponytail: a dangling symlink is not followed; resolve its target via readlink if that matters.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => realpath_deep(parent, realpath).join(name),
        _ => path.to_path_buf(),
    }
}

/// Whether `base`'s segments prefix `path`'s, after lowercasing (when `case` is
/// insensitive), then NFC normalization; twin of `covers`.
// keep in sync with covers in plugins/opencode/guards/paths.ts
#[must_use]
pub fn covers(base: &Path, path: &Path, case: PathCase) -> bool {
    let want = segments(base, case);
    let have = segments(path, case);
    want.len() <= have.len() && want.iter().zip(&have).all(|(w, h)| w == h)
}

fn segments(path: &Path, case: PathCase) -> Vec<String> {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    path.to_string_lossy()
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| match case {
            PathCase::Insensitive => nfc.normalize(&s.to_lowercase()).into_owned(),
            PathCase::Sensitive => nfc.normalize(s).into_owned(),
        })
        .collect()
}

/// A sub-command's words, each split on `=`, with quotes and backslash escapes dropped as
/// the shell would; twin of `shellWords`.
// keep in sync with shellWords in plugins/opencode/guards/paths.ts
// ponytail: no variable expansion, globs or `cd` tracking, so words resolve against the
// session's directory; parse with a real shell grammar if that matters.
#[must_use]
pub fn shell_words(subcommand: &str) -> Vec<String> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:"[^"]*"|'[^']*'|\\.|[^\s;&|<>()"'\\])+"#).expect("a valid regex")
    });
    static QUOTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""([^"]*)"|'([^']*)'|\\(.)"#).expect("a valid regex"));

    WORD.find_iter(subcommand)
        .flat_map(|word| {
            QUOTE
                .replace_all(word.as_str(), "${1}${2}${3}")
                .split('=')
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    fn p(path: &str) -> &Path {
        Path::new(path)
    }

    #[test]
    fn covers_the_path_itself_and_everything_under_it() {
        assert!(covers(p("/r/src/a"), p("/r/src/a"), PathCase::Sensitive));
        assert!(covers(
            p("/r/src/a"),
            p("/r/src/a/b.txt"),
            PathCase::Sensitive
        ));
    }

    #[test]
    fn covers_whole_segments_not_prefixes_or_parents() {
        assert!(!covers(p("/r/src/a"), p("/r/src/ab"), PathCase::Sensitive));
        assert!(!covers(p("/r/src/a"), p("/r/src"), PathCase::Sensitive));
    }

    #[test]
    fn covers_folds_case_only_when_insensitive() {
        assert!(covers(
            p("/r/src/secret"),
            p("/r/SRC/Secret/x"),
            PathCase::Insensitive
        ));
        assert!(!covers(
            p("/r/src/secret"),
            p("/r/SRC/Secret/x"),
            PathCase::Sensitive
        ));
    }

    #[test]
    fn covers_compares_nfc_and_nfd_spellings_as_equal() {
        let nfc = "/r/caf\u{e9}";
        let nfd = "/r/cafe\u{301}";
        for case in [PathCase::Sensitive, PathCase::Insensitive] {
            assert!(covers(p(nfc), p(&format!("{nfd}/menu.txt")), case));
            assert!(covers(p(nfd), p(&format!("{nfc}/menu.txt")), case));
        }
    }

    fn tempdir() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(temp.path()).unwrap();
        (temp, dir)
    }

    #[test]
    fn realpath_deep_gives_an_existing_paths_realpath() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src"), |path| fs::canonicalize(path)),
            dir.join("src")
        );
    }

    #[test]
    fn realpath_deep_keeps_a_new_file_under_its_real_parent() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src/new.txt"), |path| fs::canonicalize(path)),
            dir.join("src/new.txt")
        );
    }

    #[test]
    fn realpath_deep_keeps_new_nested_directories() {
        let (_temp, dir) = tempdir();
        fs::create_dir(dir.join("src")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("src/a/b/c.txt"), |path| fs::canonicalize(path)),
            dir.join("src/a/b/c.txt")
        );
    }

    #[test]
    fn realpath_deep_follows_a_symlinked_ancestor_of_a_new_file() {
        let (_temp, dir) = tempdir();
        fs::create_dir_all(dir.join("src/secret")).unwrap();
        symlink(dir.join("src/secret"), dir.join("alias")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("alias/new.txt"), |path| fs::canonicalize(path)),
            dir.join("src/secret/new.txt")
        );
    }

    #[test]
    fn realpath_deep_resolves_a_symlinked_parent_of_the_root() {
        let (_temp, dir) = tempdir();
        fs::create_dir_all(dir.join("real/root")).unwrap();
        symlink(dir.join("real"), dir.join("link")).unwrap();
        assert_eq!(
            realpath_deep(&dir.join("link/root/new.txt"), |path| fs::canonicalize(
                path
            )),
            dir.join("real/root/new.txt")
        );
    }

    #[test]
    fn volume_case_agrees_with_what_the_volume_does() {
        let (_temp, dir) = tempdir();
        fs::write(dir.join("probe-x"), "").unwrap();
        let expected = if dir.join("PROBE-X").exists() {
            PathCase::Insensitive
        } else {
            PathCase::Sensitive
        };
        assert_eq!(volume_case(&dir), expected);
    }

    #[test]
    fn volume_case_treats_a_root_with_no_letters_as_sensitive() {
        assert_eq!(volume_case(p("/")), PathCase::Sensitive);
    }

    #[test]
    fn case_swapped_swaps_only_the_deepest_lettered_component() {
        assert_eq!(case_swapped("/Volumes/Media/2024"), "/Volumes/mEDIA/2024");
    }

    #[test]
    fn case_swapped_leaves_a_path_with_no_letters_as_it_is() {
        assert_eq!(case_swapped("/1/2"), "/1/2");
    }

    #[test]
    fn worktree_root_realpaths_the_toplevel_git_prints() {
        assert_eq!(
            worktree_root(
                p("/repo/sub"),
                |_, _| Ok(b"/repo\n".to_vec()),
                |path| Ok(Path::new("/real").join(path.strip_prefix("/").unwrap()))
            )
            .unwrap(),
            PathBuf::from("/real/repo")
        );
    }

    #[test]
    fn worktree_root_falls_back_to_the_dir_outside_git() {
        fn git(_: &Path, _: &[&str]) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("not a git repository")
        }
        assert_eq!(
            worktree_root(p("/"), git, |path| fs::canonicalize(path)).unwrap(),
            fs::canonicalize("/").unwrap()
        );
    }

    #[test]
    fn shell_words_splits_a_command_into_words() {
        assert_eq!(
            shell_words("cat src/secret/plan.txt"),
            ["cat", "src/secret/plan.txt"]
        );
    }

    #[test]
    fn shell_words_keeps_a_quoted_path_whole() {
        assert!(
            shell_words(r#"printf 'x' > "docs/my notes.md""#)
                .contains(&"docs/my notes.md".to_owned())
        );
    }

    #[test]
    fn shell_words_splits_an_options_value_off_at_equals() {
        assert!(shell_words("cmd --out=src/secret/x").contains(&"src/secret/x".to_owned()));
    }

    #[test]
    fn shell_words_drops_quotes_and_escapes_inside_a_word() {
        let cases: [(&str, &[&str]); 4] = [
            (r#"F="a/b""#, &["F", "a/b"]),
            (
                r#"cat src/"secret"/plan.txt"#,
                &["cat", "src/secret/plan.txt"],
            ),
            (r"cat src/sec\ret/plan.txt", &["cat", "src/secret/plan.txt"]),
            (r#"cat "docs/it's.md""#, &["cat", "docs/it's.md"]),
        ];
        for (command, words) in cases {
            assert_eq!(shell_words(command), words, "{command}");
        }
    }

    #[test]
    fn shell_words_splits_on_shell_operators() {
        assert_eq!(shell_words("a&&b|c;d"), ["a", "b", "c", "d"]);
    }
}

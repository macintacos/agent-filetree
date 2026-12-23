//! The guard decision for one tool call; twin of `decide.ts` in the guards plugin.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use agent_filetree_core::GuardPath;
use regex::Regex;

use super::GUARD_SUBDIR;
use super::paths::{PathCase, Realpath, covers, realpath_deep, shell_words};
use crate::shell::normalize;

/// The kind of tool call a decision covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Edit,
    Shell,
}

/// A worktree's guard setting, and the directory this call's relative resources resolve
/// against.
#[derive(Debug, Clone)]
pub struct Scope {
    pub directory: PathBuf,
    /// The worktree root's realpath.
    pub root: PathBuf,
    /// `root`'s volume's case rule.
    pub case: PathCase,
    /// The guard directory's realpath.
    pub guard_dir: PathBuf,
    /// What a leading `~/` expands to; left as written when `None`.
    pub home: Option<PathBuf>,
    /// Resolves every symlink in an existing path; `fs::canonicalize` outside tests.
    pub realpath: Realpath,
}

/// The worktree's guard file: its entries, or why it does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardList {
    Paths(Vec<GuardPath>),
    Invalid(String),
}

/// What a decision does to the call: refuse it, or have the user confirm it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Deny,
    Ask,
}

/// The effect to apply and the message the model sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub effect: Effect,
    pub message: String,
}

const GUARD_DIR_SHELL: &str = "agent-filetree: this command names agent-filetree's guard directory or the directory holding it";

/// Denies edits under a guard or the guard directory and asks before shell commands naming
/// one; while the guard file is invalid, edits in the worktree ask instead. The first
/// resource with a decision wins.
// keep in sync with decide in plugins/opencode/guards/decide.ts
#[must_use]
pub fn decide(
    action: Action,
    resources: &[&str],
    scope: &Scope,
    guards: &GuardList,
) -> Option<Decision> {
    resources.iter().find_map(|resource| match action {
        Action::Edit => decide_edit(resource, scope, guards),
        Action::Shell => decide_shell(resource, scope, guards),
    })
}

fn decide_edit(resource: &str, scope: &Scope, guards: &GuardList) -> Option<Decision> {
    let real = realpath_deep(&resolve(scope, resource), scope.realpath);
    if in_guard_dir(&real, scope) {
        return Some(Decision {
            effect: Effect::Deny,
            message: format!(
                "agent-filetree: {} is in agent-filetree's guard directory; only the user may change it",
                real.display()
            ),
        });
    }

    let paths = match guards {
        GuardList::Invalid(invalid) => {
            return covers(&scope.root, &real, scope.case).then(|| Decision {
                effect: Effect::Ask,
                message: format!(
                    "agent-filetree: the guard file is invalid ({invalid}); ask the user before changing {}",
                    shown(&real, scope)
                ),
            });
        }
        GuardList::Paths(paths) => paths,
    };

    guarded_by(&real, scope, paths).then(|| Decision {
        effect: Effect::Deny,
        message: denial(&shown(&real, scope)),
    })
}

fn decide_shell(subcommand: &str, scope: &Scope, guards: &GuardList) -> Option<Decision> {
    static QUOTES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"["'\\]"#).expect("a valid regex"));
    static SLASHES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/(?:\.?/)+").expect("a valid regex"));

    // Catches `$XDG_STATE_HOME/…` and `"$HOME"/…` spellings that word resolution cannot expand.
    let unquoted = QUOTES.replace_all(subcommand, "");
    let unquoted = SLASHES.replace_all(&unquoted, "/");
    if unquoted.to_lowercase().contains(GUARD_SUBDIR) {
        return Some(guard_dir_shell());
    }

    shell_words(subcommand)
        .iter()
        .find_map(|word| decide_shell_word(word, scope, guards))
}

fn decide_shell_word(word: &str, scope: &Scope, guards: &GuardList) -> Option<Decision> {
    let path = match (word.strip_prefix("~/"), &scope.home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(word),
    };
    let real = realpath_deep(&normalize(&scope.directory.join(path)), scope.realpath);
    if in_guard_state(&real, scope) {
        return Some(guard_dir_shell());
    }

    // ponytail: a directory holding a guard is not a hit, since `.` holds every guard; ask on ancestors too if that matters.
    let GuardList::Paths(paths) = guards else {
        return None;
    };
    guarded_by(&real, scope, paths).then(|| Decision {
        effect: Effect::Ask,
        message: format!(
            "{SPEAKER}{}{IS_GUARDED}, and this command names it",
            shown(&real, scope)
        ),
    })
}

fn guard_dir_shell() -> Decision {
    Decision {
        effect: Effect::Ask,
        message: GUARD_DIR_SHELL.to_owned(),
    }
}

fn resolve(scope: &Scope, resource: &str) -> PathBuf {
    normalize(&scope.directory.join(resource))
}

/// Always folds case: the guard directory can sit on another volume than the root, and
/// over-folding only over-protects.
fn in_guard_dir(real: &Path, scope: &Scope) -> bool {
    covers(&scope.guard_dir, real, PathCase::Insensitive)
}

/// Whether `real` is in the directory holding the guard directory, whose removal takes every
/// guard file with it; folds case as [`in_guard_dir`] does.
fn in_guard_state(real: &Path, scope: &Scope) -> bool {
    let state_dir = scope.guard_dir.parent().unwrap_or(&scope.guard_dir);
    covers(state_dir, real, PathCase::Insensitive)
}

fn guarded_by(real: &Path, scope: &Scope, paths: &[GuardPath]) -> bool {
    paths.iter().any(|guard| {
        let guard = realpath_deep(&scope.root.join(guard.as_str()), scope.realpath);
        covers(&guard, real, scope.case)
    })
}

/// `real` relative to the worktree when inside it, else absolute.
fn shown(real: &Path, scope: &Scope) -> String {
    if !covers(&scope.root, real, scope.case) {
        return real.display().to_string();
    }

    let relative: PathBuf = real
        .components()
        .skip(scope.root.components().count())
        .collect();
    relative.display().to_string()
}

const SPEAKER: &str = "agent-filetree: ";
const IS_GUARDED: &str = " is guarded";

/// What an edit of the guarded `path` is refused with, which [`guarded_path`] reads back.
fn denial(path: &str) -> String {
    format!("{SPEAKER}{path}{IS_GUARDED}; ask the user before changing it")
}

/// The path a guard kept an edit from, when `reason` is a denied call's and says so. The user's
/// refusal of a command that names a guarded path is not the guard's.
///
/// Reads the message because it is all an agent passes on of the decision.
#[must_use]
pub fn guarded_path(reason: &str) -> Option<&str> {
    let (path, rest) = reason.split_once(IS_GUARDED)?;
    if rest.starts_with(',') {
        return None;
    }

    Some(path.strip_prefix(SPEAKER).unwrap_or(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_guards_own_denial_names_the_path_it_kept() {
        let scope = Scope {
            directory: "/w".into(),
            root: "/w".into(),
            case: PathCase::Sensitive,
            guard_dir: "/state/agent-filetree/guards".into(),
            home: None,
            realpath: |path| Ok(path.to_path_buf()),
        };
        let guard = GuardPath::try_from("src/a.rs".to_owned()).unwrap();
        let guards = GuardList::Paths(vec![guard]);

        for (action, resource, path) in [
            (Action::Edit, "src/a.rs", Some("src/a.rs")),
            (Action::Edit, "/state/agent-filetree/guards/w.json", None),
            (Action::Shell, "rm src/a.rs", None),
        ] {
            let decision = decide(action, &[resource], &scope, &guards).unwrap();
            assert_eq!(guarded_path(&decision.message), path, "{resource}");
        }
        assert_eq!(guarded_path("The user doesn't want to proceed"), None);
    }
}

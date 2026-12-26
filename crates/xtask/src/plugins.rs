//! The Bun packages under `plugins/`.

use std::path::{Path, PathBuf};

use anyhow::Context;

/// `plugins/claude`, then the directories under `plugins/opencode/`, sorted, skipping names that
/// start with `.` as a shell glob does. Each must hold a `package.json`: git leaves a removed
/// plugin's ignored `node_modules` behind.
///
/// # Errors
///
/// Fails when `plugins/opencode/` cannot be listed.
pub fn dirs(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let parent = root.join("plugins/opencode");
    let claude = root.join("plugins/claude");
    let mut dirs = Vec::new();
    if is_package(&claude) {
        dirs.push(claude);
    }
    for entry in
        std::fs::read_dir(&parent).with_context(|| format!("listing {}", parent.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_name().as_encoded_bytes().starts_with(b".") && is_package(&path) {
            dirs.push(path);
        }
    }
    dirs.sort();

    Ok(dirs)
}

fn is_package(dir: &Path) -> bool {
    dir.join("package.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::dirs;

    #[test]
    fn dirs_lists_the_claude_plugin_and_each_opencode_plugin() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("plugins/claude");
        let parent = root.path().join("plugins/opencode");
        for dir in [
            &claude,
            &parent.join("b"),
            &parent.join("a"),
            &parent.join(".hidden"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("package.json"), "{}").unwrap();
        }
        std::fs::write(parent.join("file"), "").unwrap();

        let got = dirs(root.path()).unwrap();

        assert_eq!(got, [claude, parent.join("a"), parent.join("b")]);
    }

    #[test]
    fn dirs_skips_a_removed_plugins_leftover_node_modules() {
        let root = tempfile::tempdir().unwrap();
        for plugin in ["plugins/claude", "plugins/opencode/guards"] {
            std::fs::create_dir_all(root.path().join(plugin).join("node_modules")).unwrap();
        }

        let got = dirs(root.path()).unwrap();

        assert!(got.is_empty(), "{got:?}");
    }
}

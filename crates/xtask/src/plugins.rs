//! The Bun packages under `plugins/`.

use std::path::{Path, PathBuf};

use anyhow::Context;

/// `plugins/claude` when it is a directory, then the directories under `plugins/opencode/`,
/// sorted, skipping names that start with `.` as a shell glob does.
///
/// # Errors
///
/// Fails when `plugins/opencode/` cannot be listed.
pub fn dirs(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let parent = root.join("plugins/opencode");
    let claude = root.join("plugins/claude");
    let mut dirs = Vec::new();
    if claude.is_dir() {
        dirs.push(claude);
    }
    for entry in
        std::fs::read_dir(&parent).with_context(|| format!("listing {}", parent.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_name().as_encoded_bytes().starts_with(b".") && path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();

    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::dirs;

    #[test]
    fn dirs_lists_the_claude_plugin_and_each_opencode_plugin() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("plugins/claude");
        std::fs::create_dir_all(&claude).unwrap();
        let parent = root.path().join("plugins/opencode");
        for name in ["b", "a", ".hidden"] {
            std::fs::create_dir_all(parent.join(name)).unwrap();
        }
        std::fs::write(parent.join("file"), "").unwrap();

        let got = dirs(root.path()).unwrap();

        assert_eq!(got, [claude, parent.join("a"), parent.join("b")]);
    }
}

//! The `OpenCode` plugins under `plugins/opencode`.

use std::path::{Path, PathBuf};

use anyhow::Context;

/// The directories under `plugins/opencode/`, sorted, skipping names that start with `.` as
/// a shell glob does.
///
/// # Errors
///
/// Fails when `plugins/opencode/` cannot be listed.
pub fn dirs(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let parent = root.join("plugins/opencode");
    let mut dirs = Vec::new();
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
    fn dirs_lists_visible_directories_sorted() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("plugins/opencode");
        for name in ["b", "a", ".hidden"] {
            std::fs::create_dir_all(parent.join(name)).unwrap();
        }
        std::fs::write(parent.join("file"), "").unwrap();

        let got = dirs(root.path()).unwrap();

        assert_eq!(got, [parent.join("a"), parent.join("b")]);
    }
}

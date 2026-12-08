//! `xtask install`: install the companion with cargo and print the plugin directories.

use std::path::Path;
use std::process::ExitCode;

use crate::step::{self, Step};

/// Each plugin's directory under `root` and the config it belongs in.
#[must_use]
pub fn plugin_directories(root: &Path) -> String {
    let root = root.display();
    format!(
        "\nPlugin directories:\n\n\
         {root}/plugins/opencode/reporter\n  \
         TUI plugin: add it to \"plugins\" in your global cli.json or OPENCODE_CLI_CONFIG_CONTENT\n\n\
         {root}/plugins/opencode/guards\n  \
         server plugin: add it to \"plugins\" in your global opencode.jsonc\n"
    )
}

/// Installs the companion with cargo and, when that succeeds, prints
/// [`plugin_directories`].
///
/// # Errors
///
/// Fails when cargo cannot start.
pub fn run(root: &Path) -> anyhow::Result<ExitCode> {
    let code = step::run(&[Step::new(
        "cargo",
        &["install", "--locked", "--path", "crates/agent-filetree"],
        root,
    )])?;
    if code == ExitCode::SUCCESS {
        print!("{}", plugin_directories(root));
    }

    Ok(code)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::plugin_directories;

    #[test]
    fn plugin_directories_names_each_plugin_and_its_config() {
        assert_eq!(
            plugin_directories(Path::new("/repo")),
            "\nPlugin directories:\n\n/repo/plugins/opencode/reporter\n  TUI plugin: add it to \"plugins\" in your global cli.json or OPENCODE_CLI_CONFIG_CONTENT\n\n/repo/plugins/opencode/guards\n  server plugin: add it to \"plugins\" in your global opencode.jsonc\n"
        );
    }
}

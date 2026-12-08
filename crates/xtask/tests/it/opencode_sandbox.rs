//! `Layout::create` in a temp base.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use xtask::opencode_sandbox::{Layout, guards_config};

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_layout_is_private_to_the_user() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path(), Path::new("/repo")).unwrap();

    for dir in [
        &layout.root,
        &layout.config_home.join("opencode"),
        &layout.state_home.join("opencode"),
        &layout.project_dir,
    ] {
        assert_eq!(mode(dir), 0o700, "{}", dir.display());
    }
    assert_eq!(mode(&layout.config_file), 0o600);
    assert!(
        layout
            .root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("opencode-sandbox.")
    );
}

#[test]
fn the_config_loads_the_guards_and_denies_skills() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path(), Path::new("/repo")).unwrap();

    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&layout.config_file).unwrap()).unwrap();
    assert_eq!(
        config,
        serde_json::json!({
            "plugins": ["/repo/plugins/opencode/guards"],
            "permission": {"skill": "deny"},
        })
    );
    assert_eq!(
        fs::read_to_string(&layout.config_file).unwrap(),
        guards_config(Path::new("/repo"))
    );
}

#[test]
fn the_project_dir_is_canonical() {
    let base = tempfile::tempdir().unwrap();

    let (_root, layout) = Layout::create(base.path(), Path::new("/repo")).unwrap();

    assert_eq!(
        layout.project_dir.canonicalize().unwrap(),
        layout.project_dir
    );
    assert!(layout.project_dir.ends_with("project"));
}

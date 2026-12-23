use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::{Value, json};

use super::Machine;

const REPORTER: &str = "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/reporter";
const GUARDS: &str = "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/guards";

fn machine() -> Machine {
    Machine::with(&["rex", "opencode"])
}

fn parsed(machine: &Machine, name: &str) -> Value {
    serde_json::from_str(&machine.read_config(name)).unwrap()
}

#[test]
fn a_fresh_setup_registers_both_plugins_at_the_tag() {
    let machine = machine();

    let ran = machine.setup("\n\n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(
        parsed(&machine, "cli.json"),
        json!({ "plugins": [REPORTER] })
    );
    assert_eq!(
        parsed(&machine, "opencode.json"),
        json!({ "plugins": [GUARDS] })
    );
    assert!(
        ran.commands
            .iter()
            .all(|command| !command.starts_with("opencode")),
        "{:?}",
        ran.commands
    );
}

#[test]
fn the_reporter_opens_the_tree_with_the_agent_when_asked_to() {
    let machine = machine();

    machine.setup("y\ny\ny\n").result.unwrap();

    assert_eq!(
        parsed(&machine, "cli.json"),
        json!({ "plugins": [{ "package": REPORTER, "options": { "autoOpen": true } }] })
    );
    assert_eq!(
        parsed(&machine, "opencode.json"),
        json!({ "plugins": [GUARDS] })
    );
}

#[test]
fn guards_go_in_an_existing_jsonc_file() {
    let machine = machine();
    machine.write_config("opencode.jsonc", "{\n  // mine\n  \"model\": \"m\"\n}\n");

    machine.setup("\n\n\n").result.unwrap();

    let text = machine.read_config("opencode.jsonc");
    assert!(text.contains("// mine") && text.contains(GUARDS), "{text}");
    assert!(!machine.config("opencode.json").exists());
}

#[test]
fn guards_are_replaced_in_the_file_that_lists_them() {
    let machine = machine();
    machine.write_config("opencode.json", "{}\n");
    machine.write_config(
        "opencode.jsonc",
        r#"{ "plugins": ["/srv/clone/plugins/opencode/guards"] }"#,
    );

    machine.setup("\n\n\n").result.unwrap();

    assert_eq!(machine.read_config("opencode.json"), "{}\n");
    assert_eq!(
        parsed(&machine, "opencode.jsonc"),
        json!({ "plugins": [GUARDS] })
    );
}

#[test]
fn guards_listed_in_both_files_are_left_for_the_user() {
    let machine = machine();
    let listed = r#"{ "plugins": ["/srv/clone/plugins/opencode/guards"] }"#;
    machine.write_config("opencode.json", listed);
    machine.write_config("opencode.jsonc", listed);

    let error = machine.setup("\n\n\n").error();

    for name in ["opencode.json", "opencode.jsonc"] {
        assert_eq!(machine.read_config(name), listed);
    }
    assert!(error.contains("opencode.json and "), "{error}");
    assert!(error.contains("opencode.jsonc"), "{error}");
}

#[test]
fn a_clones_entry_moves_to_the_tag_and_keeps_its_options_and_comments() {
    let machine = machine();
    let clone = "/srv/clone/plugins/opencode/reporter";
    let text = format!(
        "{{\n  // my plugins\n  \"plugins\": [\n    {{ \"package\": \"{clone}\", \"options\": {{ \"side\": \"left\" }} }}, // tree\n  ],\n}}\n"
    );
    machine.write_config("cli.json", &text);

    let ran = machine.setup("\n\n");

    ran.result.as_ref().unwrap();
    assert!(ran.screen.contains(clone), "{}", ran.screen);
    assert_eq!(ran.questions(), 2, "{}", ran.screen);
    assert_eq!(
        machine.read_config("cli.json"),
        text.replace(clone, REPORTER)
    );
}

#[test]
fn a_second_run_asks_nothing_and_changes_nothing() {
    let machine = machine();
    machine.setup("\n\ny\n").result.unwrap();
    let before = ["cli.json", "opencode.json"].map(|name| machine.read_config(name));

    let ran = machine.setup("");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 0, "{}", ran.screen);
    assert_eq!(ran.screen.matches("already at v0.1.0").count(), 2);
    assert_eq!(
        ["cli.json", "opencode.json"].map(|name| machine.read_config(name)),
        before
    );
}

#[test]
fn guards_are_not_offered_without_the_reporter() {
    let machine = machine();

    let ran = machine.setup("n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 1, "{}", ran.screen);
    assert!(!machine.path("config").exists());
}

#[test]
fn guards_are_offered_when_an_older_reporter_is_kept() {
    let machine = machine();
    let listed = r#"{ "plugins": ["/srv/clone/plugins/opencode/reporter"] }"#;
    machine.write_config("cli.json", listed);

    machine.setup("n\ny\n").result.unwrap();

    assert_eq!(machine.read_config("cli.json"), listed);
    assert_eq!(
        parsed(&machine, "opencode.json"),
        json!({ "plugins": [GUARDS] })
    );
}

#[test]
fn next_steps_name_only_what_changed() {
    let machine = machine();

    let screen = machine.setup("y\nn\nn\n").screen;

    assert!(screen.contains("Start a new OpenCode TUI"), "{screen}");
    assert!(!screen.contains("Restart the OpenCode service"), "{screen}");
}

#[test]
fn a_symlinked_config_stays_a_symlink() {
    let machine = machine();
    let target = machine.path("dotfiles.json");
    fs::write(&target, "{}").unwrap();
    fs::create_dir_all(machine.path("config")).unwrap();
    symlink(&target, machine.config("cli.json")).unwrap();

    machine.setup("\n\n\n").result.unwrap();

    assert!(machine.config("cli.json").is_symlink());
    assert!(fs::read_to_string(&target).unwrap().contains(REPORTER));
}

#[test]
fn a_symlink_to_a_missing_file_is_left_alone() {
    let machine = machine();
    fs::create_dir_all(machine.path("config")).unwrap();
    symlink(machine.path("gone.json"), machine.config("cli.json")).unwrap();

    let error = machine.setup("\n\n\n").error();

    assert!(error.contains("cli.json"), "{error}");
    assert!(machine.config("cli.json").is_symlink());
}

#[test]
fn a_config_keeps_its_mode() {
    for expected in [0o600, 0o664] {
        let machine = machine();
        machine.write_config("cli.json", "{}");
        fs::set_permissions(
            machine.config("cli.json"),
            fs::Permissions::from_mode(expected),
        )
        .unwrap();

        machine.setup("\n\n\n").result.unwrap();

        let mode = fs::metadata(machine.config("cli.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, expected, "{mode:o}, not {expected:o}");
    }
}

#[test]
fn guards_are_registered_when_the_reporters_file_cannot_be_written() {
    let machine = machine();
    let folder = machine.path("read-only");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("cli.json"), "{}").unwrap();
    fs::create_dir_all(machine.path("config")).unwrap();
    symlink(folder.join("cli.json"), machine.config("cli.json")).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

    let ran = machine.setup("\n\n\n");
    // The temp folder can't be deleted while this one is read-only.
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    let error = ran.error();
    assert!(error.contains("cli.json"), "{error}");
    assert_eq!(
        parsed(&machine, "opencode.json"),
        json!({ "plugins": [GUARDS] })
    );
    let screen = &ran.screen;
    assert!(screen.contains("Restart the OpenCode service"), "{screen}");
    assert!(!screen.contains("Start a new OpenCode TUI"), "{screen}");
}

#[test]
fn a_config_that_does_not_parse_is_named_and_left_alone() {
    let machine = machine();
    machine.write_config("cli.json", "{ \"plugins\": [");

    let error = machine.setup("\n\n\n").error();

    assert!(error.contains("cli.json"), "{error}");
    assert_eq!(machine.read_config("cli.json"), "{ \"plugins\": [");
    assert!(!machine.config("opencode.json").exists());
}

#[test]
fn asks_for_home_when_the_config_folder_is_unknown() {
    let machine = machine();
    let mut env = machine.env();
    env.opencode_config = None;

    let error = machine.setup_in(&env, "\n\n\n").error();

    assert!(error.contains("HOME"), "{error}");
}

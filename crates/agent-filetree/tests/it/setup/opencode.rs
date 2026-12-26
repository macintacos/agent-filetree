use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::{Value, json};

use super::Machine;

const REPORTER: &str = "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/reporter";
/// A config whose only plugin is the guards plugin, at an older tag.
const LISTS_GUARDS: &str =
    r#"{ "plugins": ["github:macintacos/agent-filetree#v0.0.2::path:plugins/opencode/guards"] }"#;
const REMOVE_GUARDS: &str = "Remove the guards plugin";

fn machine() -> Machine {
    Machine::with(&["rex", "opencode"])
}

fn parsed(machine: &Machine, name: &str) -> Value {
    serde_json::from_str(&machine.read_config(name)).unwrap()
}

#[test]
fn a_fresh_setup_registers_the_reporter_at_the_tag() {
    let machine = machine();

    let ran = machine.setup("\n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(
        parsed(&machine, "cli.json"),
        json!({ "plugins": [REPORTER] })
    );
    assert!(!machine.config("opencode.json").exists());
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

    machine.setup("y\ny\n").result.unwrap();

    assert_eq!(
        parsed(&machine, "cli.json"),
        json!({ "plugins": [{ "package": REPORTER, "options": { "autoOpen": true } }] })
    );
}

#[test]
fn an_older_guards_entry_is_removed() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);

    let ran = machine.setup("\n\n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(parsed(&machine, "opencode.json"), json!({ "plugins": [] }));
    assert!(
        ran.screen.contains("Restart the OpenCode service"),
        "{}",
        ran.screen
    );
}

#[test]
fn removing_a_guards_entry_keeps_the_other_plugins_and_comments() {
    let machine = machine();
    let text = r#"{
  // mine
  "model": "m",
  "plugins": [
    "first", // one
    { "package": "/srv/clone/plugins/opencode/guards", "options": { "a": 1 } },
    // two
    { "package": "last", "options": {} },
  ],
}
"#;
    machine.write_config("opencode.jsonc", text);

    machine.setup("\n\n\n").result.unwrap();

    assert_eq!(
        machine.read_config("opencode.jsonc"),
        r#"{
  // mine
  "model": "m",
  "plugins": [
    "first", // one
    // two
    { "package": "last", "options": {} },
  ],
}
"#
    );
    assert!(!machine.config("opencode.json").exists());
}

#[test]
fn guards_listed_in_both_files_are_removed_from_each() {
    let machine = machine();
    for name in ["opencode.json", "opencode.jsonc"] {
        machine.write_config(name, LISTS_GUARDS);
    }

    let ran = machine.setup("\n\n\n\n");

    ran.result.as_ref().unwrap();
    for name in ["opencode.json", "opencode.jsonc"] {
        assert_eq!(parsed(&machine, name), json!({ "plugins": [] }), "{name}");
    }
    assert_eq!(ran.screen.matches(REMOVE_GUARDS).count(), 2);
    assert_eq!(
        ran.screen.matches("Restart the OpenCode service").count(),
        1,
        "{}",
        ran.screen
    );
}

#[test]
fn a_removal_that_finds_the_guards_entry_gone_says_so() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);
    symlink("opencode.json", machine.config("opencode.jsonc")).unwrap();

    let ran = machine.setup("n\ny\ny\n");

    ran.result.as_ref().unwrap();
    assert_eq!(parsed(&machine, "opencode.json"), json!({ "plugins": [] }));
    let screen = &ran.screen;
    assert_eq!(
        screen.matches("Removed the guards plugin").count(),
        1,
        "{screen}"
    );
    assert_eq!(screen.matches("already gone").count(), 1, "{screen}");
    assert!(screen.contains("Restart the OpenCode service"), "{screen}");
}

#[test]
fn guards_listed_twice_in_one_file_are_both_removed() {
    let machine = machine();
    machine.write_config(
        "opencode.json",
        r#"{ "plugins": ["/a/plugins/opencode/guards", "other", "/b/plugins/opencode/guards"] }"#,
    );

    let ran = machine.setup("\n\n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(
        parsed(&machine, "opencode.json"),
        json!({ "plugins": ["other"] })
    );
    assert_eq!(ran.screen.matches(REMOVE_GUARDS).count(), 1);
}

#[test]
fn guards_can_be_removed_with_the_reporter_declined() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);

    let ran = machine.setup("n\ny\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 2, "{}", ran.screen);
    assert_eq!(parsed(&machine, "opencode.json"), json!({ "plugins": [] }));
    assert!(!machine.config("cli.json").exists());
    assert!(!ran.screen.contains("/filetree"), "{}", ran.screen);
}

#[test]
fn declining_the_removal_keeps_the_guards_entry() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);

    let ran = machine.setup("n\nn\n");

    ran.result.as_ref().unwrap();
    assert!(ran.screen.contains(REMOVE_GUARDS), "{}", ran.screen);
    assert!(ran.screen.contains("Nothing changed."), "{}", ran.screen);
    assert_eq!(machine.read_config("opencode.json"), LISTS_GUARDS);
}

#[test]
fn a_config_without_guards_keeps_its_bytes() {
    let machine = machine();
    let text = "{\n  // mine\n  \"model\" : \"m\"\n}\n";
    machine.write_config("opencode.json", text);

    machine.setup("\n\n").result.unwrap();

    assert_eq!(machine.read_config("opencode.json"), text);
}

#[test]
fn a_clones_entry_moves_to_the_tag_and_keeps_its_options_and_comments() {
    let machine = machine();
    let clone = "/srv/clone/plugins/opencode/reporter";
    let text = format!(
        "{{\n  // my plugins\n  \"plugins\": [\n    {{ \"package\": \"{clone}\", \"options\": {{ \"side\": \"left\" }} }}, // tree\n  ],\n}}\n"
    );
    machine.write_config("cli.json", &text);

    let ran = machine.setup("\n");

    ran.result.as_ref().unwrap();
    assert!(ran.screen.contains(clone), "{}", ran.screen);
    assert_eq!(ran.questions(), 1, "{}", ran.screen);
    assert_eq!(
        machine.read_config("cli.json"),
        text.replace(clone, REPORTER)
    );
}

#[test]
fn a_second_run_asks_nothing_and_changes_nothing() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);
    machine.setup("\n\ny\n").result.unwrap();
    let before = ["cli.json", "opencode.json"].map(|name| machine.read_config(name));

    let ran = machine.setup("");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 0, "{}", ran.screen);
    assert_eq!(ran.screen.matches("already at v0.1.0").count(), 1);
    assert_eq!(
        ["cli.json", "opencode.json"].map(|name| machine.read_config(name)),
        before
    );
}

#[test]
fn next_steps_name_only_what_changed() {
    let machine = machine();
    machine.write_config("opencode.json", LISTS_GUARDS);

    let screen = machine.setup("y\nn\nn\n").screen;

    assert!(screen.contains("Start a new OpenCode TUI"), "{screen}");
    assert!(screen.contains("Type /filetree"), "{screen}");
    assert!(!screen.contains("Restart the OpenCode service"), "{screen}");
}

#[test]
fn a_symlinked_config_stays_a_symlink() {
    let machine = machine();
    let target = machine.path("dotfiles.json");
    fs::write(&target, "{}").unwrap();
    fs::create_dir_all(machine.path("config")).unwrap();
    symlink(&target, machine.config("cli.json")).unwrap();

    machine.setup("\n\n").result.unwrap();

    assert!(machine.config("cli.json").is_symlink());
    assert!(fs::read_to_string(&target).unwrap().contains(REPORTER));
}

#[test]
fn a_symlink_to_a_missing_file_is_left_alone() {
    let machine = machine();
    fs::create_dir_all(machine.path("config")).unwrap();
    symlink(machine.path("gone.json"), machine.config("cli.json")).unwrap();

    let error = machine.setup("\n\n").error();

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

        machine.setup("\n\n").result.unwrap();

        let mode = fs::metadata(machine.config("cli.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, expected, "{mode:o}, not {expected:o}");
    }
}

#[test]
fn guards_are_removed_when_the_reporters_file_cannot_be_written() {
    let machine = machine();
    let folder = machine.path("read-only");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("cli.json"), "{}").unwrap();
    machine.write_config("opencode.json", LISTS_GUARDS);
    symlink(folder.join("cli.json"), machine.config("cli.json")).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

    let ran = machine.setup("\n\n\n");
    // The temp folder can't be deleted while this one is read-only.
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    let error = ran.error();
    assert!(error.contains("cli.json"), "{error}");
    assert_eq!(parsed(&machine, "opencode.json"), json!({ "plugins": [] }));
    let screen = &ran.screen;
    assert!(screen.contains("Restart the OpenCode service"), "{screen}");
    assert!(!screen.contains("Start a new OpenCode TUI"), "{screen}");
}

#[test]
fn a_config_that_does_not_parse_is_named_and_left_alone() {
    for name in ["cli.json", "opencode.json", "opencode.jsonc"] {
        let machine = machine();
        machine.write_config(name, "{ \"plugins\": [");

        let error = machine.setup("\n\n").error();

        let file = machine.config(name);
        assert!(
            error.contains(&format!("{}:", file.display())),
            "{name}: {error}"
        );
        assert_eq!(machine.read_config(name), "{ \"plugins\": [");
        assert_eq!(fs::read_dir(machine.path("config")).unwrap().count(), 1);
    }
}

#[test]
fn asks_for_home_when_the_config_folder_is_unknown() {
    let machine = machine();
    let mut env = machine.env();
    env.opencode_config = None;

    let error = machine.setup_in(&env, "\n\n").error();

    assert!(error.contains("HOME"), "{error}");
}

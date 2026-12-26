use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::{Map, Value, json};

use super::{Machine, output};

const READS: [&str; 2] = [
    "claude plugin marketplace list --json",
    "claude plugin list --json",
];
const REMOVE: &str = "claude plugin marketplace remove agent-filetree";
const ADD: &str = "claude plugin marketplace add macintacos/agent-filetree#v0.1.0";
const INSTALL: &str = "claude plugin install agent-filetree@agent-filetree";
const DISABLE: &str = "claude plugin disable agent-filetree@agent-filetree";

/// [`ADD`] as a shell takes it.
const ADD_BY_HAND: &str = "claude plugin marketplace add 'macintacos/agent-filetree#v0.1.0'";

/// A stand-in for Claude Code's `plugin` commands, holding what they have registered.
#[derive(Default)]
pub struct Claude {
    marketplace: Option<Value>,
    plugin: Option<Value>,
    /// The subcommand that exits 1, such as `marketplace add`.
    failing: Option<&'static str>,
    /// Installs this version instead of the marketplace's.
    installs: Option<&'static str>,
    /// Installs the plugin but stores none of its options.
    rejects_options: bool,
}

impl Claude {
    /// Runs `claude` with `args`, storing options in the settings under `config`.
    pub fn run(&mut self, args: &[&str], config: &Path) -> Output {
        if self
            .failing
            .is_some_and(|failing| args[1..].join(" ").starts_with(failing))
        {
            return output(1, "", "✘ Claude Code's own reason\n");
        }

        match args {
            ["plugin", "marketplace", "list", "--json"] => {
                listing(&other_marketplace(), self.marketplace.as_ref())
            }
            ["plugin", "list", "--json"] => listing(&built_in_plugin(), self.plugin.as_ref()),
            ["plugin", "marketplace", "remove", "agent-filetree"] => {
                assert!(self.marketplace.take().is_some());
                self.plugin = None;
                store(config, None);
                output(0, "✔ Successfully removed marketplace\n", "")
            }
            ["plugin", "marketplace", "add", source] => {
                assert!(self.marketplace.is_none());
                let (repo, tag) = source.split_once('#').unwrap();
                self.marketplace = Some(github(repo, tag));
                output(0, "✔ Successfully added marketplace\n", "")
            }
            [
                "plugin",
                "install",
                "agent-filetree@agent-filetree",
                options @ ..,
            ] => self.install(options, config),
            ["plugin", "disable", "agent-filetree@agent-filetree"] => {
                self.plugin.as_mut().unwrap()["enabled"] = false.into();
                output(0, "✔ Successfully disabled plugin\n", "")
            }
            _ => panic!("unexpected claude command: {args:?}"),
        }
    }

    fn install(&mut self, options: &[&str], config: &Path) -> Output {
        let tag = self.marketplace.as_ref().unwrap()["ref"].as_str().unwrap();
        let version = self.installs.unwrap_or(&tag[1..]);
        if self.plugin.is_none() {
            self.plugin = Some(plugin(version));
        }
        if self.rejects_options {
            return output(0, "⚠ Installed, but --config not applied\n", "");
        }

        let options: Map<_, _> = options
            .chunks(2)
            .map(|pair| {
                assert_eq!(pair[0], "--config");
                let (key, value) = pair[1].split_once('=').unwrap();
                let value = match key {
                    "command" => value.into(),
                    _ => serde_json::from_str(value).unwrap(),
                };
                (key.to_owned(), value)
            })
            .collect();
        if !options.is_empty() {
            store(config, Some(options.into()));
        }
        output(0, "✔ Successfully installed plugin\n", "")
    }
}

fn listing(other: &Value, ours: Option<&Value>) -> Output {
    let entries: Vec<_> = [Some(other), ours].into_iter().flatten().collect();
    output(0, &serde_json::to_string(&entries).unwrap(), "")
}

fn other_marketplace() -> Value {
    json!({ "name": "other", "source": "git", "url": "https://example.com/other.git" })
}

fn built_in_plugin() -> Value {
    json!({ "id": "agents-md@builtin", "version": "unknown", "scope": "user", "enabled": true })
}

fn github(repo: &str, tag: &str) -> Value {
    json!({ "name": "agent-filetree", "source": "github", "repo": repo, "ref": tag })
}

fn plugin(version: &str) -> Value {
    json!({
        "id": "agent-filetree@agent-filetree",
        "version": version,
        "scope": "user",
        "enabled": true,
    })
}

fn store(config: &Path, options: Option<Value>) {
    let configs = options.map_or(
        json!({}),
        |options| json!({ "agent-filetree@agent-filetree": { "options": options } }),
    );
    fs::create_dir_all(config).unwrap();
    fs::write(
        config.join("settings.json"),
        json!({ "model": "m", "pluginConfigs": configs }).to_string(),
    )
    .unwrap();
}

fn stored(machine: &Machine) -> Value {
    let text = fs::read_to_string(machine.path("claude/settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&text).unwrap();
    settings["pluginConfigs"]["agent-filetree@agent-filetree"]["options"].clone()
}

/// Claude Code alone, with nothing of ours registered.
fn machine() -> Machine {
    Machine::with(&["rex", "claude"])
}

/// Claude Code with the plugin at `version`, from a marketplace at `tag`.
fn installed(tag: &str, version: &str) -> Machine {
    let machine = machine();
    {
        let mut claude = machine.claude.borrow_mut();
        claude.marketplace = Some(github("macintacos/agent-filetree", tag));
        claude.plugin = Some(plugin(version));
    }
    machine
}

fn all_options() -> Value {
    json!({ "autoOpen": true, "command": "/opt/my tree --root=/w", "ratio": 40 })
}

const ALL_OPTIONS: &str =
    "--config autoOpen=true --config command=/opt/my tree --root=/w --config ratio=40";
const ALL_OPTIONS_BY_HAND: &str = "claude plugin install agent-filetree@agent-filetree \
     --config autoOpen=true --config 'command=/opt/my tree --root=/w' --config ratio=40";

/// The `claude` commands of one run that finished, checking it read the lists first and last.
#[track_caller]
fn changes(commands: &[String]) -> Vec<&str> {
    let commands: Vec<_> = commands
        .iter()
        .map(String::as_str)
        .filter(|command| command.starts_with("claude"))
        .collect();
    let changes = commands
        .strip_prefix(&READS)
        .and_then(|commands| commands.strip_suffix(&READS));

    changes.unwrap_or_else(|| panic!("{commands:?}")).to_vec()
}

#[track_caller]
fn assert_only_read(commands: &[String]) {
    let commands: Vec<_> = commands
        .iter()
        .filter(|command| command.starts_with("claude"))
        .collect();
    assert_eq!(commands, READS);
}

#[test]
fn a_first_install_adds_the_marketplace_and_installs() {
    let machine = machine();

    let ran = machine.setup("\n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 2, "{}", ran.screen);
    assert_eq!(changes(&ran.commands), [ADD, INSTALL]);
    assert!(ran.screen.contains("Restart Claude Code"), "{}", ran.screen);
    assert!(ran.screen.contains("Type /filetree"), "{}", ran.screen);
}

#[test]
fn a_first_install_opens_the_tree_with_the_agent_when_asked_to() {
    let machine = machine();

    let ran = machine.setup("y\ny\n");

    ran.result.as_ref().unwrap();
    assert_eq!(
        changes(&ran.commands),
        [ADD, &format!("{INSTALL} --config autoOpen=true")]
    );
}

#[test]
fn moving_from_another_tag_keeps_every_option() {
    let machine = installed("v0.0.9", "0.0.9");
    store(&machine.path("claude"), Some(all_options()));

    let ran = machine.setup("\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 1, "{}", ran.screen);
    assert_eq!(
        changes(&ran.commands),
        [REMOVE, ADD, &format!("{INSTALL} {ALL_OPTIONS}")]
    );
    assert_eq!(stored(&machine), all_options());
}

#[test]
fn moving_from_a_clone_keeps_every_option() {
    let machine = installed("v0.1.0", "0.1.0");
    machine.claude.borrow_mut().marketplace = Some(json!({
        "name": "agent-filetree",
        "source": "directory",
        "path": "/srv/clone",
    }));
    store(&machine.path("claude"), Some(all_options()));

    let ran = machine.setup("\n");

    ran.result.as_ref().unwrap();
    assert!(ran.screen.contains("/srv/clone"), "{}", ran.screen);
    assert_eq!(
        changes(&ran.commands),
        [REMOVE, ADD, &format!("{INSTALL} {ALL_OPTIONS}")]
    );
    assert_eq!(stored(&machine), all_options());
}

#[test]
fn an_older_plugin_under_a_current_marketplace_is_reinstalled() {
    let machine = installed("v0.1.0", "0.0.9");

    let ran = machine.setup("\n");

    ran.result.as_ref().unwrap();
    assert_eq!(changes(&ran.commands), [REMOVE, ADD, INSTALL]);
}

#[test]
fn a_disabled_plugin_stays_disabled() {
    let machine = installed("v0.0.9", "0.0.9");
    machine.claude.borrow_mut().plugin.as_mut().unwrap()["enabled"] = false.into();

    let ran = machine.setup("\n");

    ran.result.as_ref().unwrap();
    assert_eq!(changes(&ran.commands), [REMOVE, ADD, INSTALL, DISABLE]);
    assert!(ran.screen.contains("still disabled"), "{}", ran.screen);
}

#[test]
fn a_plugin_at_project_scope_is_left_for_the_user() {
    let machine = installed("v0.0.9", "0.0.9");
    {
        let mut claude = machine.claude.borrow_mut();
        let plugin = claude.plugin.as_mut().unwrap();
        plugin["scope"] = "project".into();
        plugin["projectPath"] = "/srv/project".into();
    }

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("project scope"), "{error}");
    assert!(error.contains("/srv/project"), "{error}");
    assert_eq!(ran.questions(), 0, "{}", ran.screen);
    assert_only_read(&ran.commands);
}

#[test]
fn an_up_to_date_plugin_is_left_alone() {
    let machine = installed("v0.1.0", "0.1.0");

    let ran = machine.setup("");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 0, "{}", ran.screen);
    assert!(ran.screen.contains("already at v0.1.0"), "{}", ran.screen);
    assert_only_read(&ran.commands);
}

#[test]
fn declining_changes_nothing() {
    let machine = machine();

    let ran = machine.setup("n\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 1, "{}", ran.screen);
    assert_only_read(&ran.commands);
}

#[test]
fn options_that_cannot_be_read_stop_the_removal() {
    let list_option = json!({
        "pluginConfigs": { "agent-filetree@agent-filetree": { "options": { "command": ["a"] } } },
    })
    .to_string();

    for settings in ["{ \"pluginConfigs\": ", &list_option] {
        let machine = installed("v0.0.9", "0.0.9");
        let file = machine.path("claude/settings.json");
        fs::create_dir_all(machine.path("claude")).unwrap();
        fs::write(&file, settings).unwrap();

        let ran = machine.setup("\n");

        let error = ran.error();
        assert!(error.contains(file.to_str().unwrap()), "{error}");
        assert_only_read(&ran.commands);
    }
}

#[test]
fn a_failed_add_after_a_removal_gives_the_commands_to_finish_with() {
    let machine = installed("v0.0.9", "0.0.9");
    machine.claude.borrow_mut().failing = Some("marketplace add");
    store(&machine.path("claude"), Some(all_options()));

    let ran = machine.setup("\n");

    let error = ran.error();
    assert!(error.contains("Claude Code's own reason"), "{error}");
    assert!(error.contains(ADD_BY_HAND), "{error}");
    assert!(error.contains(ALL_OPTIONS_BY_HAND), "{error}");
    assert!(!ran.screen.contains("Nothing changed"), "{}", ran.screen);
}

#[test]
fn a_failed_removal_gives_the_commands_to_finish_with() {
    let machine = installed("v0.0.9", "0.0.9");
    machine.claude.borrow_mut().failing = Some("marketplace remove");
    store(&machine.path("claude"), Some(all_options()));

    let error = machine.setup("\n").error();

    assert!(error.contains("Claude Code's own reason"), "{error}");
    for command in [REMOVE, ADD_BY_HAND, ALL_OPTIONS_BY_HAND] {
        assert!(error.contains(&format!("\n  {command}")), "{error}");
    }
}

/// The removal fails here, so all that is on screen was printed before anything changed.
#[test]
fn a_move_shows_the_commands_to_finish_with_before_the_first_change() {
    let with_options = installed("v0.0.9", "0.0.9");
    store(&with_options.path("claude"), Some(all_options()));
    let disabled = installed("v0.0.9", "0.0.9");
    disabled.claude.borrow_mut().plugin.as_mut().unwrap()["enabled"] = false.into();

    for (machine, last) in [(with_options, ALL_OPTIONS_BY_HAND), (disabled, DISABLE)] {
        machine.claude.borrow_mut().failing = Some("marketplace remove");

        let screen = machine.setup("\n").screen;

        for command in [REMOVE, ADD_BY_HAND, last] {
            assert!(screen.contains(&format!("\n  {command}\n")), "{screen}");
        }
    }
}

#[test]
fn a_first_install_shows_no_commands_to_finish_with() {
    let ran = machine().setup("\ny\n");

    ran.result.as_ref().unwrap();
    assert!(!ran.screen.contains(ADD_BY_HAND), "{}", ran.screen);
}

#[test]
fn a_no_to_opening_the_tree_replaces_a_saved_yes() {
    let machine = machine();
    store(&machine.path("claude"), Some(json!({ "autoOpen": true })));

    let ran = machine.setup("y\nn\n");

    ran.result.as_ref().unwrap();
    assert_eq!(stored(&machine), json!({ "autoOpen": false }));
}

#[test]
fn a_listing_that_does_not_say_if_the_plugin_is_enabled_changes_nothing() {
    let machine = installed("v0.0.9", "0.0.9");
    machine
        .claude
        .borrow_mut()
        .plugin
        .as_mut()
        .and_then(Value::as_object_mut)
        .unwrap()
        .remove("enabled");

    let ran = machine.setup("\n");

    let error = ran.error();
    assert!(error.contains("claude plugin list --json"), "{error}");
    assert!(error.contains("enabled"), "{error}");
    assert_only_read(&ran.commands);
}

#[test]
fn a_plugin_that_was_disabled_is_disabled_again_by_hand_too() {
    let machine = installed("v0.0.9", "0.0.9");
    {
        let mut claude = machine.claude.borrow_mut();
        claude.plugin.as_mut().unwrap()["enabled"] = false.into();
        claude.failing = Some("install");
    }

    let error = machine.setup("\n").error();

    assert!(error.contains(ADD_BY_HAND), "{error}");
    assert!(error.contains(DISABLE), "{error}");
}

#[test]
fn an_install_that_leaves_the_old_version_is_a_failure() {
    let machine = installed("v0.0.9", "0.0.9");
    machine.claude.borrow_mut().installs = Some("0.0.9");

    let error = machine.setup("\n").error();

    assert!(error.contains(ADD_BY_HAND), "{error}");
    assert!(error.contains(INSTALL), "{error}");
}

#[test]
fn an_install_that_stores_no_options_is_a_failure() {
    let machine = installed("v0.0.9", "0.0.9");
    machine.claude.borrow_mut().rejects_options = true;
    store(&machine.path("claude"), Some(all_options()));

    let error = machine.setup("\n").error();

    assert!(error.contains("--config not applied"), "{error}");
    assert!(error.contains(ADD_BY_HAND), "{error}");
    assert!(error.contains(ALL_OPTIONS_BY_HAND), "{error}");
}

#[test]
fn claude_is_not_run_when_path_finds_another_agent_filetree() {
    let mut machine = machine();
    machine.version_output = "agent-filetree 0.0.9\n".into();

    let ran = machine.setup("\n\n");

    assert!(ran.result.is_err());
    assert!(
        ran.commands
            .iter()
            .all(|command| !command.starts_with("claude")),
        "{:?}",
        ran.commands
    );
}

#[test]
fn opencode_failing_does_not_stop_claude_code() {
    let machine = Machine::with(&["rex", "opencode", "claude"]);
    machine.write_config("cli.json", "{ \"plugins\": [");

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("OpenCode: "), "{error}");
    assert_eq!(changes(&ran.commands), [ADD, INSTALL]);
}

#[test]
fn a_skipped_agent_is_named_before_the_first_question() {
    let machine = Machine::with(&["rex", "opencode", "claude"]);
    machine.write_config("cli.json", "{ \"plugins\": [");

    let ran = machine.setup("");

    assert!(ran.error().contains("nothing changed"));
    let (before, _) = ran.screen.split_once("[Y/n]").unwrap();
    let file = machine.config("cli.json");
    assert!(before.contains("OpenCode: "), "{before}");
    assert!(before.contains(file.to_str().unwrap()), "{before}");
}

#[test]
fn claude_code_failing_does_not_stop_opencode() {
    let machine = Machine::with(&["rex", "opencode", "claude"]);
    machine.claude.borrow_mut().failing = Some("list");

    let ran = machine.setup("\n\n");

    let error = ran.error();
    assert!(error.contains("Claude Code: "), "{error}");
    assert!(error.contains("Claude Code's own reason"), "{error}");
    assert!(machine.config("cli.json").exists());
}

#[test]
fn one_auto_open_answer_covers_both_agents() {
    let machine = Machine::with(&["rex", "opencode", "claude"]);

    let ran = machine.setup("y\ny\ny\n");

    ran.result.as_ref().unwrap();
    assert_eq!(ran.questions(), 3, "{}", ran.screen);
    assert!(machine.read_config("cli.json").contains("autoOpen"));
    assert_eq!(stored(&machine), json!({ "autoOpen": true }));
}

#[test]
fn input_that_ends_at_the_last_question_changes_neither_agent() {
    let machine = Machine::with(&["rex", "opencode", "claude"]);

    let ran = machine.setup("y\ny\n");

    assert!(ran.error().contains("nothing changed"));
    assert_only_read(&ran.commands);
    assert!(!machine.path("config").exists());
}

#[test]
fn asks_for_home_when_the_config_folder_is_unknown() {
    let machine = machine();
    let mut env = machine.env();
    env.claude_config = None;

    let ran = machine.setup_in(&env, "\n\n");

    let error = ran.error();
    assert!(error.contains("HOME"), "{error}");
    assert_eq!(ran.questions(), 0, "{}", ran.screen);
}

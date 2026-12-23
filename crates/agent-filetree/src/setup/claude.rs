//! Installs the Claude Code plugin through Claude Code's own `claude plugin` commands.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use super::{DefaultAnswer, REPO, RunCommand, Terminal};

const MARKETPLACE: &str = "agent-filetree";
const PLUGIN: &str = "agent-filetree@agent-filetree";
const NEXT_STEP: &str = "Restart Claude Code to load its plugin";

/// The plugin's options, each value as `--config` takes it.
type Options = BTreeMap<String, String>;

/// What Claude Code lists under this plugin's names.
#[derive(Debug)]
struct Registered {
    marketplace: Option<Value>,
    plugin: Option<Value>,
}

impl Registered {
    fn read(command: RunCommand) -> anyhow::Result<Self> {
        Ok(Self {
            marketplace: list(command, &["plugin", "marketplace", "list", "--json"])?
                .into_iter()
                .find(|entry| entry["name"] == MARKETPLACE),
            plugin: list_plugin(command)?,
        })
    }

    /// Whether both are at `version`. The marketplace can move while the plugin stays old.
    fn is_at(&self, version: &str) -> bool {
        let is_current = self.marketplace.as_ref().is_some_and(|entry| {
            entry["source"] == "github" && entry["repo"] == REPO && entry["ref"] == tag(version)
        });

        is_current
            && self
                .plugin
                .as_ref()
                .is_some_and(|entry| entry["version"] == version)
    }
}

/// The Claude Code plugin, and what is registered of it now.
#[derive(Debug)]
pub struct Plugin {
    settings: PathBuf,
    now: Registered,
}

/// Reads what Claude Code has registered, with `config` as its config folder.
pub fn read(config: Option<&Path>, command: RunCommand) -> anyhow::Result<Plugin> {
    let config = config.context("set HOME, so setup can find Claude Code's config folder")?;

    Ok(Plugin {
        settings: config.join("settings.json"),
        now: Registered::read(command)?,
    })
}

impl Plugin {
    /// Whether this is a first install, which `autoOpen` is asked for.
    pub fn takes_auto_open(&self) -> bool {
        self.now.plugin.is_none()
    }

    /// Whether the user wants the plugin installed; asks nothing when it already is.
    pub fn ask(&self, version: &str, terminal: &mut Terminal) -> anyhow::Result<bool> {
        if self.now.is_at(version) {
            writeln!(
                terminal.output,
                "Claude Code: the plugin is already at v{version}"
            )?;
            return Ok(false);
        }

        let source = self.now.marketplace.as_ref().map(source);
        let question = match (&self.now.plugin, source) {
            (Some(plugin), source) => {
                let from = source.map_or(String::new(), |source| format!(" from {source}"));
                format!(
                    "Move the Claude Code plugin to v{version}, replacing {}{from}, and keep its options?",
                    text(&plugin["version"])
                )
            }
            (None, source) => {
                let replacing = source.map_or(String::new(), |source| {
                    format!(", replacing the marketplace from {source}")
                });
                format!(
                    "Install the Claude Code plugin, which opens the file tree from Claude Code{replacing}?"
                )
            }
        };

        terminal.ask(&question, DefaultAnswer::Yes)
    }

    /// Installs the plugin at `version`, adding to `next` what the user does to load it.
    pub fn apply(
        &self,
        Install { version, auto_open }: Install,
        command: RunCommand,
        next: &mut Vec<&'static str>,
        output: &mut dyn Write,
    ) -> anyhow::Result<()> {
        let mut options = saved_options(&self.settings)?;
        if auto_open {
            options.insert("autoOpen".into(), "true".into());
        }
        let is_disabled = self
            .now
            .plugin
            .as_ref()
            .is_some_and(|plugin| plugin["enabled"] == false);
        let steps = Steps::new(version, &options, is_disabled);

        // `install` leaves an installed plugin at its version, and `add` refuses a new source.
        if self.now.marketplace.is_some() {
            claude(command, &["plugin", "marketplace", "remove", MARKETPLACE])?;
        }

        writeln!(
            output,
            "Downloading the Claude Code plugin from GitHub, which can take a while"
        )?;
        steps
            .run(command)
            .and_then(|said| {
                self.check(version, &options, command)
                    .map_err(|e| anyhow::anyhow!("{e:#}. Claude Code said:{said}"))
            })
            .map_err(|e| anyhow::anyhow!("{e:#}\nTo finish by hand, run:\n{}", steps.by_hand()))?;
        next.push(NEXT_STEP);

        if self.now.plugin.is_some() {
            writeln!(output, "Moved the Claude Code plugin to v{version}")?;
        } else {
            writeln!(output, "Installed the Claude Code plugin at v{version}")?;
        }
        if is_disabled {
            writeln!(
                output,
                "It is still disabled. To turn it on, run:\n  claude plugin enable {PLUGIN}"
            )?;
        }

        Ok(())
    }

    /// Checks what the install left, because `install` exits 0 when it rejects an option, and
    /// then stores none of them.
    fn check(&self, version: &str, options: &Options, command: RunCommand) -> anyhow::Result<()> {
        anyhow::ensure!(
            Registered::read(command)?.is_at(version),
            "the plugin still isn't at v{version}"
        );

        let stored = saved_options(&self.settings)?;
        let lost: Vec<_> = options
            .iter()
            .filter(|(key, value)| stored.get(*key) != Some(*value))
            .map(|(key, _)| key.as_str())
            .collect();
        anyhow::ensure!(
            lost.is_empty(),
            "Claude Code didn't store these options: {}",
            lost.join(", ")
        );

        Ok(())
    }
}

/// What the user agreed to install.
#[derive(Debug, Clone, Copy)]
pub struct Install<'a> {
    pub version: &'a str,
    pub auto_open: bool,
}

/// The `claude` commands that install the plugin once nothing of it is registered.
struct Steps(Vec<Vec<String>>);

impl Steps {
    fn new(version: &str, options: &Options, is_disabled: bool) -> Self {
        let source = format!("{REPO}#{}", tag(version));
        let mut install = vec!["plugin".into(), "install".into(), PLUGIN.into()];
        for (key, value) in options {
            install.extend(["--config".into(), format!("{key}={value}")]);
        }

        let mut steps = vec![
            ["plugin", "marketplace", "add", &source]
                .map(String::from)
                .to_vec(),
            install,
        ];
        // Installing enables the plugin.
        if is_disabled {
            steps.push(["plugin", "disable", PLUGIN].map(String::from).to_vec());
        }

        Self(steps)
    }

    /// Runs every step, and returns what Claude Code printed, each step's on a new line.
    fn run(&self, command: RunCommand) -> anyhow::Result<String> {
        let mut said = String::new();
        for step in &self.0 {
            let args: Vec<_> = step.iter().map(String::as_str).collect();
            write!(said, "\n{}", claude(command, &args)?.trim())?;
        }

        Ok(said)
    }

    /// The steps as lines to paste into a shell.
    fn by_hand(&self) -> String {
        let lines: Vec<_> = self
            .0
            .iter()
            .map(|step| {
                let words: Vec<_> = step.iter().map(|word| shell_quoted(word)).collect();
                format!("  claude {}", words.join(" "))
            })
            .collect();

        lines.join("\n")
    }
}

fn tag(version: &str) -> String {
    format!("v{version}")
}

/// Where a listed marketplace comes from, for a person to read.
fn source(marketplace: &Value) -> String {
    match (&marketplace["repo"], &marketplace["ref"]) {
        (Value::String(repo), Value::String(tag)) => format!("{repo}#{tag}"),
        (Value::String(repo), _) => repo.clone(),
        _ => ["path", "url", "source"]
            .into_iter()
            .find_map(|key| marketplace[key].as_str())
            .unwrap_or("an unknown source")
            .to_owned(),
    }
}

/// The user's copy of the plugin. A copy at another scope is an error, because `setup` can
/// neither move it nor install beside it.
fn list_plugin(command: RunCommand) -> anyhow::Result<Option<Value>> {
    let entries: Vec<_> = list(command, &["plugin", "list", "--json"])?
        .into_iter()
        .filter(|entry| entry["id"] == PLUGIN)
        .collect();

    if let Some(entry) = entries.iter().find(|entry| entry["scope"] != "user") {
        let place = entry["projectPath"]
            .as_str()
            .map_or(String::new(), |path| format!(" in {path}"));
        anyhow::bail!(
            "the plugin is installed at {} scope{place}, and setup installs only at user scope.\n\
             Uninstall that copy, then run setup again",
            text(&entry["scope"])
        );
    }

    Ok(entries.into_iter().next())
}

fn list(command: RunCommand, args: &[&str]) -> anyhow::Result<Vec<Value>> {
    let printed = claude(command, args)?;
    serde_json::from_str(&printed)
        .with_context(|| format!("reading what claude {} printed", args.join(" ")))
}

/// Runs `claude` and returns its stdout, or an error holding all it printed.
fn claude(command: RunCommand, args: &[&str]) -> anyhow::Result<String> {
    let shown = || format!("claude {}", args.join(" "));
    let output = command("claude", args).with_context(|| format!("running {}", shown()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);

    anyhow::ensure!(
        output.status.success(),
        "{} failed. Claude Code said:\n{}",
        shown(),
        format!(
            "{}\n{}",
            stdout.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .trim()
    );

    Ok(stdout.into_owned())
}

/// The plugin's options in the settings `file`, none when there is no file.
fn saved_options(file: &Path) -> anyhow::Result<Options> {
    let json = match fs::read_to_string(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Options::new()),
        json => json,
    };

    json.map_err(anyhow::Error::from)
        .and_then(|json| parse_options(&json))
        .with_context(|| format!("reading the plugin's options in {}", file.display()))
}

fn parse_options(settings: &str) -> anyhow::Result<Options> {
    let settings: Value = serde_json::from_str(settings)?;
    let options = match &settings["pluginConfigs"][PLUGIN]["options"] {
        Value::Null => return Ok(Options::new()),
        options => options.as_object().context("`options` isn't an object")?,
    };

    options
        .iter()
        .map(|(key, value)| {
            anyhow::ensure!(
                value.is_string() || value.is_number() || value.is_boolean(),
                "`{key}` isn't a string, number or boolean"
            );
            Ok((key.clone(), text(value)))
        })
        .collect()
}

/// A string's own text, and any other value as JSON.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        // Claude Code writes 40.0 back as 40.
        Value::Number(number) => number
            .as_f64()
            .map_or_else(|| number.to_string(), |number| number.to_string()),
        value => value.to_string(),
    }
}

/// `word` as one word of a shell command.
fn shell_quoted(word: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_=./:@,+".contains(c);
    if !word.is_empty() && word.chars().all(is_plain) {
        return word.to_owned();
    }

    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_what_a_shell_would_split_or_expand() {
        for (word, quoted) in [
            ("ratio=40", "ratio=40"),
            ("command=/opt/my tree", "'command=/opt/my tree'"),
            ("command=$HOME/tree", "'command=$HOME/tree'"),
            ("command=it's", r"'command=it'\''s'"),
            ("a#b", "'a#b'"),
            ("", "''"),
        ] {
            assert_eq!(shell_quoted(word), quoted);
        }
    }

    #[test]
    fn options_are_the_text_config_takes() {
        let settings = r#"{ "pluginConfigs": { "agent-filetree@agent-filetree": {
            "options": { "autoOpen": false, "command": "a b", "ratio": 40.0 } } } }"#;

        let options = parse_options(settings).unwrap();

        let expected = [("autoOpen", "false"), ("command", "a b"), ("ratio", "40")];
        assert_eq!(options, expected.map(|(k, v)| (k.into(), v.into())).into());
    }

    #[test]
    fn settings_without_plugin_configs_have_no_options() {
        let options = parse_options("{}");

        assert!(options.as_ref().is_ok_and(Options::is_empty), "{options:?}");
    }
}

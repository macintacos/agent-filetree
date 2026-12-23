//! Installs the Claude Code plugin through Claude Code's own `claude plugin` commands.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{AutoOpen, DefaultAnswer, REPO, RunCommand, Terminal, tag};

const MARKETPLACE: &str = "agent-filetree";
const PLUGIN: &str = "agent-filetree@agent-filetree";
const AUTO_OPEN: &str = "autoOpen";
const NEXT_STEP: &str = "Restart Claude Code to load its plugin";

/// The plugin's options, each value as `--config` takes it.
type Options = BTreeMap<String, String>;

/// An entry of `claude plugin marketplace list --json`.
#[derive(Debug, Deserialize)]
struct Marketplace {
    source: String,
    repo: Option<String>,
    #[serde(rename = "ref")]
    tag: Option<String>,
    path: Option<String>,
    url: Option<String>,
}

impl Marketplace {
    fn is_at(&self, version: &str) -> bool {
        self.source == "github"
            && self.repo.as_deref() == Some(REPO)
            && self.tag == Some(tag(version))
    }

    /// Where it comes from, for a person to read.
    fn origin(&self) -> String {
        match (&self.repo, &self.tag) {
            (Some(repo), Some(tag)) => format!("{repo}#{tag}"),
            (Some(repo), None) => repo.clone(),
            (None, _) => self
                .path
                .as_ref()
                .or(self.url.as_ref())
                .unwrap_or(&self.source)
                .clone(),
        }
    }
}

/// An entry of `claude plugin list --json`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Installed {
    version: String,
    scope: String,
    enabled: bool,
    project_path: Option<String>,
}

/// What Claude Code lists under this plugin's names.
#[derive(Debug)]
struct Registered {
    marketplace: Option<Marketplace>,
    plugin: Option<Installed>,
}

impl Registered {
    fn read(command: RunCommand) -> anyhow::Result<Self> {
        let marketplaces = list(
            command,
            &["plugin", "marketplace", "list", "--json"],
            ("name", MARKETPLACE),
        )?;

        Ok(Self {
            marketplace: marketplaces.into_iter().next(),
            plugin: list_plugin(command)?,
        })
    }

    /// Whether both are at `version`. The marketplace can move while the plugin stays old.
    fn is_at(&self, version: &str) -> bool {
        self.marketplace
            .as_ref()
            .is_some_and(|marketplace| marketplace.is_at(version))
            && self
                .plugin
                .as_ref()
                .is_some_and(|plugin| plugin.version == version)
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
    /// Whether this is a first install, the only time `autoOpen` is offered.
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

        let source = self.now.marketplace.as_ref().map(Marketplace::origin);
        let question = match (&self.now.plugin, source) {
            (Some(plugin), source) => {
                let from = source.map_or(String::new(), |source| format!(" from {source}"));
                format!(
                    "Move the Claude Code plugin to v{version}, replacing {}{from}, and keep its options?",
                    plugin.version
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

    /// Installs the plugin at `version`, and returns what the user does to load it.
    pub fn apply(
        &self,
        Install { version, auto_open }: Install,
        command: RunCommand,
        output: &mut dyn Write,
    ) -> anyhow::Result<&'static str> {
        let mut options = saved_options(&self.settings)?;
        let is_disabled = self
            .now
            .plugin
            .as_ref()
            .is_some_and(|plugin| !plugin.enabled);
        let loses_state = self.now.marketplace.is_some() && (!options.is_empty() || is_disabled);

        if self.takes_auto_open() {
            match auto_open {
                AutoOpen::On => {
                    options.insert(AUTO_OPEN.into(), "true".into());
                }
                AutoOpen::Off => {
                    if let Some(saved) = options.get_mut(AUTO_OPEN) {
                        *saved = "false".into();
                    }
                }
            }
        }

        // `install` leaves an installed plugin at its version, and `add` refuses a new source.
        // Removing the marketplace also deletes the plugin's options, so they are read first.
        let mut steps = Steps::new(version, &options, is_disabled);
        if self.now.marketplace.is_some() {
            steps.remove_marketplace_first();
        }

        if loses_state {
            writeln!(
                output,
                "Moving the Claude Code plugin. If this is interrupted, finish by hand with:\n{}\n",
                steps.by_hand()
            )?;
        }
        writeln!(
            output,
            "Downloading the Claude Code plugin from GitHub, which can take a while"
        )?;
        steps
            .run(command)
            .and_then(|said| {
                self.check(version, &options, command)
                    .map_err(|e| anyhow::anyhow!("{e:#}. Claude Code said:\n{said}"))
            })
            .map_err(|e| anyhow::anyhow!("{e:#}\nTo finish by hand, run:\n{}", steps.by_hand()))?;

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

        Ok(NEXT_STEP)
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
    pub auto_open: AutoOpen,
}

/// The `claude` commands that install the plugin.
#[derive(Debug)]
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

    fn remove_marketplace_first(&mut self) {
        let remove = ["plugin", "marketplace", "remove", MARKETPLACE];
        self.0.insert(0, remove.map(String::from).to_vec());
    }

    /// Runs the steps until one fails, and returns what Claude Code printed, a line for each.
    fn run(&self, command: RunCommand) -> anyhow::Result<String> {
        let said: Vec<_> = self
            .0
            .iter()
            .map(|step| {
                let args: Vec<_> = step.iter().map(String::as_str).collect();
                Ok(claude(command, &args)?.trim().to_owned())
            })
            .collect::<anyhow::Result<_>>()?;

        Ok(said.join("\n"))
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

/// The user's copy of the plugin. A copy at another scope is an error, because `setup` can
/// neither move it nor install beside it.
fn list_plugin(command: RunCommand) -> anyhow::Result<Option<Installed>> {
    let copies: Vec<Installed> = list(command, &["plugin", "list", "--json"], ("id", PLUGIN))?;

    if let Some(copy) = copies.iter().find(|copy| copy.scope != "user") {
        let place = copy
            .project_path
            .as_ref()
            .map_or(String::new(), |path| format!(" in {path}"));
        anyhow::bail!(
            "the plugin is installed at {} scope{place}, and setup installs only at user scope.\n\
             Uninstall that copy, then run setup again",
            copy.scope
        );
    }

    Ok(copies.into_iter().next())
}

/// The listed entries whose `key` is `name`, decoded; nobody else's entry has to fit `T`.
fn list<T: DeserializeOwned>(
    command: RunCommand,
    args: &[&str],
    (key, name): (&str, &str),
) -> anyhow::Result<Vec<T>> {
    let printed = claude(command, args)?;

    serde_json::from_str::<Vec<Value>>(&printed)
        .and_then(|entries| {
            entries
                .into_iter()
                .filter(|entry| entry[key] == name)
                .map(serde_json::from_value)
                .collect()
        })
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

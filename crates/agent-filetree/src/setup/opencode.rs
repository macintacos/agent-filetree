//! Registers the reporter and the guards plugin in `OpenCode`'s config files.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::Context;
use jsonc_parser::cst::{CstArray, CstInputValue, CstNode, CstRootNode};
use jsonc_parser::{ParseOptions, json};

use super::{Default, Terminal};

const REPO: &str = "macintacos/agent-filetree";

/// What sets one `OpenCode` plugin apart from the other.
#[derive(Debug)]
struct Kind {
    /// Its folder in this repo.
    dir: &'static str,
    name: &'static str,
    purpose: &'static str,
    next_step: &'static str,
    has_auto_open: bool,
}

const REPORTER: Kind = Kind {
    dir: "plugins/opencode/reporter",
    name: "the reporter",
    purpose: "which opens the file tree from OpenCode",
    next_step: "Start a new OpenCode TUI to load the reporter",
    has_auto_open: true,
};
const GUARDS: Kind = Kind {
    dir: "plugins/opencode/guards",
    name: "the guards plugin",
    purpose: "which denies the agent's edits to paths you guard with x",
    next_step: "Restart the OpenCode service to load the guards plugin",
    has_auto_open: false,
};

/// An `OpenCode` plugin, and where it is or would be registered.
#[derive(Debug)]
pub struct Plugin {
    kind: Kind,
    /// The package specifier for this version.
    spec: String,
    file: PathBuf,
    /// The package `file` lists now.
    package: Option<String>,
}

impl Plugin {
    fn at_tag(kind: Kind, version: &str, (file, package): (PathBuf, Option<String>)) -> Self {
        Self {
            spec: format!("github:{REPO}#v{version}::path:{}", kind.dir),
            kind,
            file,
            package,
        }
    }

    /// Whether registering this adds an entry that can hold the `autoOpen` option.
    pub fn takes_auto_open(&self) -> bool {
        self.kind.has_auto_open && self.package.is_none()
    }

    /// Whether the user wants this plugin registered; asks nothing when it already is.
    fn ask(&self, version: &str, terminal: &mut Terminal) -> anyhow::Result<bool> {
        let Kind { name, purpose, .. } = self.kind;
        let file = self.file.display();
        let question = match &self.package {
            Some(package) if *package == self.spec => {
                writeln!(
                    terminal.output,
                    "OpenCode: {name} is already at v{version} in {file}"
                )?;
                return Ok(false);
            }
            Some(package) => {
                format!("Move {name}, {purpose}, to v{version} in {file}, replacing {package}?")
            }
            None => format!("Add {name}, {purpose}, to {file}?"),
        };

        terminal.ask(&question, Default::Yes)
    }

    fn register(&self, auto_open: bool) -> anyhow::Result<()> {
        // Read again, so an edit made while setup was asking isn't lost.
        read_text(&self.file)
            .and_then(|text| register(&text, self.kind.dir, &self.spec, auto_open))
            .and_then(|text| Ok(replace(&self.file, &text)?))
            .with_context(|| format!("changing {}", self.file.display()))
    }
}

/// The plugins as `OpenCode`'s config files list them now.
#[derive(Debug)]
pub struct Plugins {
    reporter: Plugin,
    guards: Plugin,
}

/// Finds where each plugin is registered under `config`, or would be.
pub fn read(config: Option<&Path>, version: &str) -> anyhow::Result<Plugins> {
    let config = config.context("set HOME, so setup can find OpenCode's config folder")?;

    let cli = config.join("cli.json");
    let reporter = listed(&cli, REPORTER.dir)?;

    Ok(Plugins {
        reporter: Plugin::at_tag(REPORTER, version, (cli, reporter)),
        guards: Plugin::at_tag(GUARDS, version, find_guards(config)?),
    })
}

impl Plugins {
    /// The plugins the user wants registered.
    pub fn ask(self, version: &str, terminal: &mut Terminal) -> anyhow::Result<Vec<Plugin>> {
        let mut accepted = Vec::new();

        // The companion the reporter opens is what writes the guards the other plugin enforces.
        let had_reporter = self.reporter.package.is_some();
        if self.reporter.ask(version, terminal)? {
            accepted.push(self.reporter);
        }
        if (had_reporter || !accepted.is_empty()) && self.guards.ask(version, terminal)? {
            accepted.push(self.guards);
        }

        Ok(accepted)
    }
}

/// Registers each of `plugins`, adding to `next` what the user does to load it.
pub fn apply(
    plugins: &[Plugin],
    auto_open: bool,
    next: &mut Vec<&'static str>,
    output: &mut dyn Write,
) -> anyhow::Result<()> {
    for plugin in plugins {
        plugin.register(auto_open && plugin.takes_auto_open())?;
        next.push(plugin.kind.next_step);

        let (name, file) = (plugin.kind.name, plugin.file.display());
        if plugin.package.is_some() {
            writeln!(output, "Moved {name} to {} in {file}", plugin.spec)?;
        } else {
            writeln!(output, "Added {name} to {file}")?;
        }
    }

    Ok(())
}

/// The file that lists the guards plugin and the package it names, or the file to add it to.
fn find_guards(config: &Path) -> anyhow::Result<(PathBuf, Option<String>)> {
    let [json, jsonc] = ["opencode.json", "opencode.jsonc"].map(|name| config.join(name));

    match (listed(&json, GUARDS.dir)?, listed(&jsonc, GUARDS.dir)?) {
        (Some(_), Some(_)) => anyhow::bail!(
            "{} and {} both list the guards plugin, and OpenCode ignores the second; \
             remove one entry",
            json.display(),
            jsonc.display()
        ),
        (Some(package), None) => Ok((json, Some(package))),
        (None, Some(package)) => Ok((jsonc, Some(package))),
        (None, None) if !json.exists() && jsonc.exists() => Ok((jsonc, None)),
        (None, None) => Ok((json, None)),
    }
}

fn listed(file: &Path, dir: &str) -> anyhow::Result<Option<String>> {
    read_text(file)
        .and_then(|text| registered(&text, dir))
        .with_context(|| format!("reading {}", file.display()))
}

/// `file`'s text, empty when there is no file. A symlink to a missing file is an error, because
/// writing would replace the link.
fn read_text(file: &Path) -> anyhow::Result<String> {
    match fs::read_to_string(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && !file.is_symlink() => Ok(String::new()),
        text => Ok(text?),
    }
}

/// Writes `text` to `file`, keeping an existing file's symlink and mode.
fn replace(file: &Path, text: &str) -> io::Result<()> {
    if !file.exists() {
        return crate::write_atomic(file, text.as_bytes());
    }

    let target = fs::canonicalize(file)?;
    let mode = fs::metadata(&target)?.permissions().mode() & 0o777;

    crate::write_atomic_mode(&target, text.as_bytes(), mode)
}

/// The package that `text`'s `plugins` loads the plugin at `dir` from, or `None` when it isn't
/// listed.
pub fn registered(text: &str, dir: &str) -> anyhow::Result<Option<String>> {
    let root = CstRootNode::parse(text, &ParseOptions::default())?;
    Ok(find(&plugins(&root)?, dir)?.map(|(_, package)| package))
}

/// `text` with the plugin at `dir` loaded from `spec`: its entry's package replaced, keeping
/// the entry's options, or a new entry appended.
pub fn register(text: &str, dir: &str, spec: &str, auto_open: bool) -> anyhow::Result<String> {
    let root = CstRootNode::parse(text, &ParseOptions::default())?;
    let plugins = plugins(&root)?;
    let spec_value = CstInputValue::from(spec);

    match find(&plugins, dir)? {
        Some((entry, _)) => match entry.as_object().and_then(|object| object.get("package")) {
            Some(package) => package.set_value(spec_value),
            None => {
                if let Some(string) = entry.as_string_lit() {
                    string.replace_with(spec_value);
                }
            }
        },
        None if auto_open => {
            plugins.append(json!({ "package": spec, "options": { "autoOpen": true } }));
        }
        None => {
            plugins.append(spec_value);
        }
    }

    Ok(root.to_string())
}

fn plugins(root: &CstRootNode) -> anyhow::Result<CstArray> {
    root.object_value_or_create()
        .context("the file isn't a JSON object")?
        .array_value_or_create("plugins")
        .context("`plugins` isn't a list")
}

/// The one entry that loads the plugin at `dir`, with the package it names.
fn find(plugins: &CstArray, dir: &str) -> anyhow::Result<Option<(CstNode, String)>> {
    let mut found = plugins.elements().into_iter().filter_map(|entry| {
        let package = package(&entry)?;
        loads(&package, dir).then_some((entry, package))
    });
    let first = found.next();
    anyhow::ensure!(
        found.next().is_none(),
        "`plugins` lists {dir} twice; remove one entry"
    );

    Ok(first)
}

/// The package an entry of `plugins` names, whether it is a string or an object.
fn package(entry: &CstNode) -> Option<String> {
    let name = match entry.as_object() {
        Some(object) => object.get("package")?.value()?,
        None => entry.clone(),
    };
    name.as_string_lit()?.decoded_value().ok()
}

/// Whether `package` loads this repo's plugin at `dir`, from Git at any ref or from a clone.
fn loads(package: &str, dir: &str) -> bool {
    match package.split_once("::path:") {
        Some((repo, path)) => {
            let repo = repo.split('#').next().unwrap_or(repo);
            repo.trim_end_matches(".git").ends_with(REPO) && path.trim_matches('/') == dir
        }
        None => Path::new(package).ends_with(dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORTER: &str = "plugins/opencode/reporter";
    const TAGGED: &str = "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/reporter";

    fn listing(package: &str) -> String {
        format!(r#"{{ "plugins": ["{package}"] }}"#)
    }

    #[test]
    fn finds_the_plugin_from_git_at_any_ref_and_from_a_clone() {
        for package in [
            TAGGED,
            "github:macintacos/agent-filetree#main::path:plugins/opencode/reporter",
            "github:macintacos/agent-filetree::path:plugins/opencode/reporter",
            "git+https://github.com/macintacos/agent-filetree.git#main::path:/plugins/opencode/reporter/",
            "/srv/clone/plugins/opencode/reporter",
            "/srv/clone/plugins/opencode/reporter/",
        ] {
            assert_eq!(
                registered(&listing(package), REPORTER).unwrap().as_deref(),
                Some(package)
            );
        }
    }

    #[test]
    fn passes_over_other_repos_and_the_other_plugin() {
        for package in [
            "github:someone/else#v0.1.0::path:plugins/opencode/reporter",
            "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/guards",
            "/srv/clone/plugins/opencode/guards",
            "some-npm-package",
        ] {
            assert_eq!(registered(&listing(package), REPORTER).unwrap(), None);
        }
    }

    #[test]
    fn an_entry_with_options_is_found_by_its_package() {
        let text = format!(r#"{{ "plugins": [{{ "package": "{TAGGED}", "options": {{}} }}] }}"#);

        assert_eq!(
            registered(&text, REPORTER).unwrap().as_deref(),
            Some(TAGGED)
        );
    }

    #[test]
    fn refuses_a_file_it_cannot_edit_safely() {
        let twice = format!(r#"{{ "plugins": ["{TAGGED}", "/srv/plugins/opencode/reporter"] }}"#);

        for text in ["{ \"plugins\": [", "[]", r#"{ "plugins": {} }"#, &twice] {
            assert!(registered(text, REPORTER).is_err(), "{text}");
            assert!(register(text, REPORTER, TAGGED, false).is_err(), "{text}");
        }
    }

    #[test]
    fn a_new_entry_joins_the_ones_already_there() {
        let text = register(&listing("some-npm-package"), REPORTER, TAGGED, false).unwrap();

        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "plugins": ["some-npm-package", TAGGED] })
        );
    }
}

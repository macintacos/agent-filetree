//! Registers the reporter in `OpenCode`'s config, and removes the discontinued guards plugin.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::Context;
use jsonc_parser::cst::{CstArray, CstInputValue, CstNode, CstRootNode, CstStringLit};
use jsonc_parser::{ParseOptions, json};

use super::{AutoOpen, DefaultAnswer, REPO, Terminal, tag};

/// The reporter's folder in this repo.
const REPORTER_DIR: &str = "plugins/opencode/reporter";
/// The folder the guards plugin had in this repo.
const GUARDS_DIR: &str = "plugins/opencode/guards";

/// The reporter, and where it is or would be registered.
#[derive(Debug)]
pub struct Reporter {
    /// The package specifier for this version.
    spec: String,
    file: PathBuf,
    /// The package `file` lists now.
    package: Option<String>,
}

impl Reporter {
    /// Whether registering it adds an entry that can hold the `autoOpen` option.
    fn takes_auto_open(&self) -> bool {
        self.package.is_none()
    }

    /// Whether the user wants the reporter registered; asks nothing when it already is.
    fn ask(&self, version: &str, terminal: &mut Terminal) -> anyhow::Result<bool> {
        let file = self.file.display();
        let question = match &self.package {
            Some(package) if *package == self.spec => {
                writeln!(
                    terminal.output,
                    "OpenCode: the reporter is already at v{version} in {file}"
                )?;
                return Ok(false);
            }
            Some(package) => format!(
                "Move the reporter, which opens the file tree from OpenCode, to v{version} in \
                 {file}, replacing {package}?"
            ),
            None => {
                format!("Add the reporter, which opens the file tree from OpenCode, to {file}?")
            }
        };

        terminal.ask(&question, DefaultAnswer::Yes)
    }

    /// Registers the reporter, and returns what the user does to load it.
    fn apply(&self, auto_open: AutoOpen, output: &mut dyn Write) -> anyhow::Result<&'static str> {
        let auto_open = if self.takes_auto_open() {
            auto_open
        } else {
            AutoOpen::Off
        };
        let file = self.file.display();

        rewrite(&self.file, |text| {
            register(text, &self.spec, auto_open).map(Some)
        })
        .with_context(|| format!("changing {file}"))?;

        if self.package.is_some() {
            writeln!(output, "Moved the reporter to {} in {file}", self.spec)?;
        } else {
            writeln!(output, "Added the reporter to {file}")?;
        }

        Ok("Start a new OpenCode TUI to load the reporter")
    }
}

/// A change to `OpenCode`'s config that the user agreed to.
#[derive(Debug)]
pub enum Change {
    Register(Reporter),
    /// Removes the guards plugin from this file.
    Unregister(PathBuf),
}

impl Change {
    /// Whether this adds an entry that can hold the `autoOpen` option.
    pub fn takes_auto_open(&self) -> bool {
        match self {
            Self::Register(reporter) => reporter.takes_auto_open(),
            Self::Unregister(_) => false,
        }
    }

    /// Makes the change, and returns what the user does for it to take effect.
    pub fn apply(
        &self,
        auto_open: AutoOpen,
        output: &mut dyn Write,
    ) -> anyhow::Result<&'static str> {
        match self {
            Self::Register(reporter) => reporter.apply(auto_open, output),
            Self::Unregister(file) => remove_guards(file, output),
        }
    }
}

fn remove_guards(file: &Path, output: &mut dyn Write) -> anyhow::Result<&'static str> {
    let shown = file.display();

    let removed = rewrite(file, |text| unregister(text, GUARDS_DIR))
        .with_context(|| format!("changing {shown}"))?;
    if removed {
        writeln!(output, "Removed the guards plugin from {shown}")?;
    } else {
        writeln!(output, "The guards plugin is already gone from {shown}")?;
    }

    // Needed even when the entry was already gone: the running service may still have it loaded.
    Ok("Restart the OpenCode service to unload the guards plugin")
}

/// This repo's plugins as `OpenCode`'s config files list them now.
#[derive(Debug)]
pub struct Plugins {
    reporter: Reporter,
    /// The files that list the guards plugin.
    files_listing_guards: Vec<PathBuf>,
}

/// Finds where the reporter is registered under `config`, or would be, and which files list the
/// guards plugin.
pub fn read(config: Option<&Path>, version: &str) -> anyhow::Result<Plugins> {
    let config = config.context("set HOME, so setup can find OpenCode's config folder")?;

    let cli = config.join("cli.json");
    let package = read_text(&cli)
        .and_then(|text| registered(&text))
        .with_context(|| format!("reading {}", cli.display()))?;

    let mut files_listing_guards = Vec::new();
    for file in ["opencode.json", "opencode.jsonc"].map(|name| config.join(name)) {
        let without_guards = read_text(&file)
            .and_then(|text| unregister(&text, GUARDS_DIR))
            .with_context(|| format!("reading {}", file.display()))?;
        if without_guards.is_some() {
            files_listing_guards.push(file);
        }
    }

    Ok(Plugins {
        reporter: Reporter {
            spec: format!("github:{REPO}#{}::path:{REPORTER_DIR}", tag(version)),
            file: cli,
            package,
        },
        files_listing_guards,
    })
}

impl Plugins {
    /// The changes the user wants.
    pub fn ask(self, version: &str, terminal: &mut Terminal) -> anyhow::Result<Vec<Change>> {
        let mut accepted = Vec::new();

        if self.reporter.ask(version, terminal)? {
            accepted.push(Change::Register(self.reporter));
        }
        for file in self.files_listing_guards {
            let question = format!(
                "Remove the guards plugin, which agent-filetree no longer has, from {}?",
                file.display()
            );
            if terminal.ask(&question, DefaultAnswer::Yes)? {
                accepted.push(Change::Unregister(file));
            }
        }

        Ok(accepted)
    }
}

/// `file`'s text, empty when there is no file. A symlink to a missing file is an error, because
/// writing would replace the link.
fn read_text(file: &Path) -> anyhow::Result<String> {
    match fs::read_to_string(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && !file.is_symlink() => Ok(String::new()),
        text => Ok(text?),
    }
}

/// Writes what `edit` makes of `file`'s text, and returns whether it made a change. Reads the
/// file again, so an edit made while setup was asking isn't lost.
fn rewrite(
    file: &Path,
    edit: impl FnOnce(&str) -> anyhow::Result<Option<String>>,
) -> anyhow::Result<bool> {
    let Some(text) = edit(&read_text(file)?)? else {
        return Ok(false);
    };
    replace(file, &text)?;

    Ok(true)
}

/// Writes `text` to `file`, keeping an existing file's symlink and mode.
fn replace(file: &Path, text: &str) -> io::Result<()> {
    if !file.exists() {
        return crate::write_atomic(file, text.as_bytes());
    }

    let target = fs::canonicalize(file)?;
    let permissions = fs::metadata(&target)?.permissions();
    crate::write_atomic_mode(&target, text.as_bytes(), permissions.mode() & 0o777)?;

    // The umask can take bits off the mode a file is created with.
    fs::set_permissions(&target, permissions)
}

/// The package that `text`'s `plugins` loads the reporter from, or `None` when it isn't listed.
fn registered(text: &str) -> anyhow::Result<Option<String>> {
    let root = CstRootNode::parse(text, &ParseOptions::default())?;
    Ok(find(&plugins(&root)?)?.map(|(_, package)| package))
}

/// `text` with the reporter loaded from `spec`: its entry's package replaced, keeping the entry's
/// options, or a new entry appended.
fn register(text: &str, spec: &str, auto_open: AutoOpen) -> anyhow::Result<String> {
    let root = CstRootNode::parse(text, &ParseOptions::default())?;
    let plugins = plugins(&root)?;
    let spec_value = CstInputValue::from(spec);

    match find(&plugins)? {
        Some((package_literal, _)) => {
            package_literal.replace_with(spec_value);
        }
        None if auto_open == AutoOpen::On => {
            plugins.append(json!({ "package": spec, "options": { "autoOpen": true } }));
        }
        None => {
            plugins.append(spec_value);
        }
    }

    Ok(root.to_string())
}

/// `text` without the entries that load the plugin at `dir`, or `None` when it lists none.
fn unregister(text: &str, dir: &str) -> anyhow::Result<Option<String>> {
    let root = CstRootNode::parse(text, &ParseOptions::default())?;
    let Some(plugins) = root
        .object_value()
        .and_then(|config| config.array_value("plugins"))
    else {
        return Ok(None);
    };

    let entries: Vec<CstNode> = plugins
        .elements()
        .into_iter()
        .filter(|entry| package(entry.clone()).is_some_and(|(_, package)| loads(&package, dir)))
        .collect();
    if entries.is_empty() {
        return Ok(None);
    }
    for entry in entries {
        entry.remove();
    }

    Ok(Some(root.to_string()))
}

fn plugins(root: &CstRootNode) -> anyhow::Result<CstArray> {
    root.object_value_or_create()
        .context("the file isn't a JSON object")?
        .array_value_or_create("plugins")
        .context("`plugins` isn't a list")
}

/// The [`package`] of the one entry that loads the reporter.
fn find(plugins: &CstArray) -> anyhow::Result<Option<(CstStringLit, String)>> {
    let mut found = plugins
        .elements()
        .into_iter()
        .filter_map(package)
        .filter(|(_, package)| loads(package, REPORTER_DIR));
    let first = found.next();
    anyhow::ensure!(
        found.next().is_none(),
        "`plugins` lists {REPORTER_DIR} twice; remove one entry"
    );

    Ok(first)
}

/// The package an entry of `plugins` names, as the file holds it and decoded. The entry is a
/// string or an object.
fn package(entry: CstNode) -> Option<(CstStringLit, String)> {
    let package_literal = match entry.as_object() {
        Some(object) => object.get("package")?.value()?,
        None => entry,
    }
    .as_string_lit()?;
    let decoded = package_literal.decoded_value().ok()?;

    Some((package_literal, decoded))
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
                registered(&listing(package)).unwrap().as_deref(),
                Some(package)
            );
        }
    }

    #[test]
    fn passes_over_other_repos_and_the_guards_plugin() {
        for package in [
            "github:someone/else#v0.1.0::path:plugins/opencode/reporter",
            "github:macintacos/agent-filetree#v0.1.0::path:plugins/opencode/guards",
            "/srv/clone/plugins/opencode/guards",
            "some-npm-package",
        ] {
            assert_eq!(registered(&listing(package)).unwrap(), None);
        }
    }

    #[test]
    fn an_entry_with_options_is_found_by_its_package() {
        let text = format!(r#"{{ "plugins": [{{ "package": "{TAGGED}", "options": {{}} }}] }}"#);

        assert_eq!(registered(&text).unwrap().as_deref(), Some(TAGGED));
    }

    #[test]
    fn refuses_a_file_it_cannot_edit_safely() {
        let twice = format!(r#"{{ "plugins": ["{TAGGED}", "/srv/plugins/opencode/reporter"] }}"#);

        for text in ["{ \"plugins\": [", "[]", r#"{ "plugins": {} }"#, &twice] {
            assert!(registered(text).is_err(), "{text}");
            assert!(register(text, TAGGED, AutoOpen::Off).is_err(), "{text}");
        }
    }

    #[test]
    fn a_new_entry_joins_the_ones_already_there() {
        let text = register(&listing("some-npm-package"), TAGGED, AutoOpen::Off).unwrap();

        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "plugins": ["some-npm-package", TAGGED] })
        );
    }
}

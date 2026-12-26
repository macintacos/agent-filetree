//! `agent-filetree setup`: registers the plugins with the agents, at the tag of the binary that
//! runs it, and removes one that agent-filetree no longer ships.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use anyhow::Context;

mod claude;
mod opencode;

const REPO: &str = "macintacos/agent-filetree";

/// The Git tag of `version`'s release, which every plugin installs from.
fn tag(version: &str) -> String {
    format!("v{version}")
}

/// What `setup` reads from its surroundings.
#[derive(Debug)]
pub struct Env {
    pub version: String,
    /// The running binary, from `std::env::current_exe`.
    pub exe: PathBuf,
    pub path: Option<OsString>,
    /// `$OPENCODE_CONFIG_DIR`, else `opencode` under `$XDG_CONFIG_HOME` or `~/.config`.
    pub opencode_config: Option<PathBuf>,
    /// `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude_config: Option<PathBuf>,
    /// Whether `__MISE_SHIM` is set, which mise does for a program it starts through a shim.
    pub started_by_shim: bool,
}

impl Env {
    /// Reads the variables `setup` needs through `var`.
    pub fn new(var: impl Fn(&str) -> Option<OsString>, version: &str, exe: PathBuf) -> Self {
        let config_home = crate::base_dir(var("XDG_CONFIG_HOME"), var("HOME"), ".config");

        Self {
            version: version.to_owned(),
            exe,
            path: var("PATH"),
            opencode_config: crate::base_dir(
                var("OPENCODE_CONFIG_DIR"),
                config_home.map(PathBuf::into_os_string),
                "opencode",
            ),
            claude_config: crate::base_dir(var("CLAUDE_CONFIG_DIR"), var("HOME"), ".claude"),
            started_by_shim: var("__MISE_SHIM").is_some(),
        }
    }

    /// The first executable file named `program` on `PATH`.
    fn find(&self, program: &str) -> Option<PathBuf> {
        self.find_all(program).next()
    }

    /// Every executable file named `program` on `PATH`, in its order.
    fn find_all(&self, program: &str) -> impl Iterator<Item = PathBuf> {
        self.path
            .iter()
            .flat_map(env::split_paths)
            .map(move |folder| folder.join(program))
            .filter(|file| {
                fs::metadata(file).is_ok_and(|metadata| {
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                })
            })
    }
}

/// Whether `file` is a mise shim: a symlink to mise itself.
fn is_shim(file: &Path) -> bool {
    fs::canonicalize(file).is_ok_and(|real| real.file_name() == Some(OsStr::new("mise")))
}

/// Runs a program found on `PATH` with no stdin, and captures its output.
pub type RunCommand<'a> = &'a dyn Fn(&str, &[&str]) -> io::Result<Output>;

/// Where `setup` asks its questions and prints what it does.
pub struct Terminal<'a> {
    pub input: &'a mut dyn BufRead,
    pub output: &'a mut dyn Write,
}

impl fmt::Debug for Terminal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Terminal").finish_non_exhaustive()
    }
}

/// The answer Enter gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefaultAnswer {
    Yes,
    No,
}

/// Whether the file tree opens when an agent starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoOpen {
    On,
    Off,
}

impl Terminal<'_> {
    /// Asks `question` until the answer is yes or no.
    fn ask(&mut self, question: &str, default: DefaultAnswer) -> anyhow::Result<bool> {
        let hint = match default {
            DefaultAnswer::Yes => "[Y/n]",
            DefaultAnswer::No => "[y/N]",
        };

        loop {
            write!(self.output, "{question} {hint} ")?;
            self.output.flush()?;

            let mut answer = String::new();
            let bytes_read = self.input.read_line(&mut answer)?;
            anyhow::ensure!(bytes_read > 0, "the input ended early, so nothing changed");

            match answer.trim().to_lowercase().as_str() {
                "" => return Ok(default == DefaultAnswer::Yes),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => writeln!(self.output, "Answer y or n.")?,
            }
        }
    }
}

/// Checks the installed binary, then registers the plugins and removes the one agent-filetree no
/// longer ships, asking before each change.
///
/// # Errors
///
/// When a check fails, no agent is on `PATH`, the input ends early, or an agent couldn't be set
/// up. Only the last can leave changes behind, because the other agent is still set up.
pub fn run(env: &Env, command: RunCommand, terminal: &mut Terminal) -> anyhow::Result<()> {
    let version = &env.version;
    writeln!(terminal.output, "agent-filetree {version}\n")?;

    check_path(env, command)?;
    writeln!(
        terminal.output,
        "Checking GitHub for the v{version} release"
    )?;
    check_release(version, command)?;
    let agents = report_programs(env, terminal.output)?;

    let mut failures = Failures::default();
    let mut opencode = None;
    if agents.opencode {
        let read = opencode::read(env.opencode_config.as_deref(), version);
        opencode = failures.keep_skipped(OPENCODE, read, terminal.output)?;
    }
    let mut claude = None;
    if agents.claude {
        let read = claude::read(env.claude_config.as_deref(), command);
        claude = failures.keep_skipped(CLAUDE_CODE, read, terminal.output)?;
    }

    let opencode = match opencode {
        Some(plugins) => plugins.ask(version, terminal)?,
        None => Vec::new(),
    };
    let claude = match claude {
        Some(plugin) if plugin.ask(version, terminal)? => Some(plugin),
        _ => None,
    };
    let takes_auto_open = opencode.iter().any(opencode::Change::takes_auto_open)
        || claude.as_ref().is_some_and(claude::Plugin::takes_auto_open);
    let auto_open = if takes_auto_open
        && terminal.ask(
            "Open the file tree when an agent starts?",
            DefaultAnswer::No,
        )? {
        AutoOpen::On
    } else {
        AutoOpen::Off
    };

    writeln!(terminal.output)?;
    let mut next_steps = Vec::new();
    let mut registered = false;
    for change in &opencode {
        let step = failures.keep(OPENCODE, change.apply(auto_open, terminal.output));
        registered |= step.is_some() && matches!(change, opencode::Change::Register(_));
        next_steps.extend(step);
    }
    if let Some(plugin) = claude {
        let install = claude::Install { version, auto_open };
        let step = failures.keep(CLAUDE_CODE, plugin.apply(install, command, terminal.output));
        registered |= step.is_some();
        next_steps.extend(step);
    }
    // Each config file the discontinued plugin leaves needs the same restart.
    next_steps.dedup();
    if registered {
        next_steps.push("Type /filetree to open the file tree");
    }

    // A failed half may have changed something, so only its error can say what.
    if failures.0.is_empty() || !next_steps.is_empty() {
        report_next(&next_steps, terminal.output)?;
    }
    anyhow::ensure!(failures.0.is_empty(), failures.0.join("\n"));

    Ok(())
}

const OPENCODE: &str = "OpenCode";
const CLAUDE_CODE: &str = "Claude Code";

/// What went wrong for each agent, since one agent failing doesn't stop the other.
#[derive(Debug, Default)]
struct Failures(Vec<String>);

impl Failures {
    /// `result`'s value, or `None` with its error kept under `agent`'s name.
    fn keep<T>(&mut self, agent: &'static str, result: anyhow::Result<T>) -> Option<T> {
        result
            .map_err(|e| self.0.push(format!("{:#}", e.context(agent))))
            .ok()
    }

    /// [`Self::keep`] for an agent that can't be set up at all, which `output` says at once,
    /// because a question left unanswered ends `setup` before it reports what it kept.
    fn keep_skipped<T>(
        &mut self,
        agent: &'static str,
        read: anyhow::Result<T>,
        output: &mut dyn Write,
    ) -> io::Result<Option<T>> {
        if let Err(e) = &read {
            writeln!(output, "Skipping {agent}: {e:#}\n")?;
        }

        Ok(self.keep(agent, read))
    }
}

/// Checks that agents will run this version of `agent-filetree`: the first one on `PATH`.
fn check_path(env: &Env, command: RunCommand) -> anyhow::Result<()> {
    let advice = format!(
        "The Claude Code plugin runs agent-filetree at every tool call. When it can't,\n\
         the tree misses the call.\n\
         Put this folder first on your PATH, then run setup again:\n  {}",
        folder_for_path(&env.exe).display()
    );

    let Some(found) = env.find("agent-filetree") else {
        anyhow::bail!("agent-filetree isn't on your PATH.\n{advice}");
    };
    let shown = found.display();

    anyhow::ensure!(
        !is_shim(&found),
        "the agent-filetree on your PATH is a mise shim:\n  {shown}\n\
         A shim fails in any folder whose mise config isn't trusted.\n{advice}"
    );

    // mise puts the real folders first on the PATH a shim passes on, so `found` is the real binary
    // even where an agent would find the shim.
    if env.started_by_shim
        && let Some(shim) = env.find_all("agent-filetree").find(|file| is_shim(file))
    {
        anyhow::bail!(
            "setup was started through a mise shim:\n  {}\n\
             A shim fails in any folder whose mise config isn't trusted.\n{advice}\n\
             If that folder is already first on your PATH, run this instead:\n  \
             env -u __MISE_SHIM agent-filetree setup",
            shim.display()
        );
    }

    let expected = format!("agent-filetree {}", env.version);
    let printed = match command("agent-filetree", &["--version"]) {
        Ok(output) => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        Err(e) => format!("an error: {e}"),
    };
    anyhow::ensure!(
        printed == expected,
        "the agent-filetree on your PATH isn't this one:\n  {shown}\n\
         Its --version gives \"{printed}\", not \"{expected}\".\n\
         An older `cargo install` may have left it there.\n{advice}"
    );

    Ok(())
}

/// The folder to put on `PATH` for `exe`: its own, or the `latest` symlink mise keeps beside
/// it, which still works after an upgrade.
fn folder_for_path(exe: &Path) -> PathBuf {
    let folder = exe.parent().unwrap_or(exe);
    let latest = folder.with_file_name("latest");

    let latest_holds_exe = fs::canonicalize(latest.join("agent-filetree"))
        .is_ok_and(|real| fs::canonicalize(exe).is_ok_and(|exe| exe == real));
    if latest_holds_exe {
        latest
    } else {
        folder.to_owned()
    }
}

/// Checks that GitHub has the tag the plugins install from.
fn check_release(version: &str, command: RunCommand) -> anyhow::Result<()> {
    let output = command(
        "git",
        &[
            "ls-remote",
            "--exit-code",
            &format!("https://github.com/{REPO}.git"),
            &format!("refs/tags/{}", tag(version)),
        ],
    )
    .context("running git to look for the release")?;

    // With --exit-code, git exits 2 when the remote answered and has no such ref.
    match output.status.code() {
        Some(0) => Ok(()),
        Some(2) => anyhow::bail!(
            "v{version} isn't released, so there is no tag to install the plugins from.\n\
             To register them from a clone instead, see\n  \
             https://github.com/{REPO}/blob/main/docs/install.md#from-a-clone"
        ),
        _ => anyhow::bail!(
            "couldn't reach GitHub to look for v{version}. git said:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

/// Which agents are on `PATH`.
#[derive(Debug)]
struct Agents {
    opencode: bool,
    claude: bool,
}

/// Prints which of the programs `setup` cares about are on `PATH`, and returns the agents.
fn report_programs(env: &Env, output: &mut dyn Write) -> anyhow::Result<Agents> {
    let [rex, opencode, claude] = ["rex", "opencode", "claude"].map(|name| (name, env.find(name)));

    writeln!(output, "\nOn your PATH:")?;
    for (name, found) in [&rex, &opencode, &claude] {
        match found {
            Some(file) => writeln!(output, "  {name:<8}  {}", file.display())?,
            None => writeln!(output, "  {name:<8}  not found")?,
        }
    }
    if rex.1.is_none() {
        writeln!(
            output,
            "\nWarning: the file tree opens only inside Rex, which isn't on your PATH."
        )?;
    }
    writeln!(output)?;
    anyhow::ensure!(
        opencode.1.is_some() || claude.1.is_some(),
        "neither opencode nor claude is on your PATH, so there is no agent to set up"
    );

    Ok(Agents {
        opencode: opencode.1.is_some(),
        claude: claude.1.is_some(),
    })
}

/// Prints what the user does next.
fn report_next(steps: &[&str], output: &mut dyn Write) -> io::Result<()> {
    if steps.is_empty() {
        return writeln!(output, "Nothing changed.");
    }

    writeln!(output, "\nNext:")?;
    for step in steps {
        writeln!(output, "  {step}")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        Env::new(
            |key| {
                vars.iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| value.into())
            },
            "0.1.0",
            "/bin/agent-filetree".into(),
        )
    }

    #[test]
    fn config_folders_default_to_the_ones_under_home() {
        let env = env(&[("HOME", "/home/me"), ("PATH", "/bin")]);

        assert_eq!(env.path.as_deref(), Some("/bin".as_ref()));
        assert_eq!(
            env.opencode_config.as_deref(),
            Some(Path::new("/home/me/.config/opencode"))
        );
        assert_eq!(
            env.claude_config.as_deref(),
            Some(Path::new("/home/me/.claude"))
        );
    }

    #[test]
    fn xdg_config_home_moves_opencodes_folder_only() {
        let env = env(&[("HOME", "/home/me"), ("XDG_CONFIG_HOME", "/xdg")]);

        assert_eq!(
            env.opencode_config.as_deref(),
            Some(Path::new("/xdg/opencode"))
        );
        assert_eq!(
            env.claude_config.as_deref(),
            Some(Path::new("/home/me/.claude"))
        );
    }

    #[test]
    fn each_agents_own_variable_names_its_folder() {
        let env = env(&[
            ("XDG_CONFIG_HOME", "/xdg"),
            ("OPENCODE_CONFIG_DIR", "/oc"),
            ("CLAUDE_CONFIG_DIR", "/cc"),
        ]);

        assert_eq!(env.opencode_config.as_deref(), Some(Path::new("/oc")));
        assert_eq!(env.claude_config.as_deref(), Some(Path::new("/cc")));
    }

    #[test]
    fn mises_variable_marks_a_start_through_a_shim() {
        assert!(env(&[("__MISE_SHIM", "1")]).started_by_shim);
        assert!(!env(&[]).started_by_shim);
    }
}

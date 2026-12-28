//! Which tool a call runs, and the sign it shows for it.

use std::path::Path;

use agent_filetree::shell::written_words;
use agent_filetree::theme::signs::{Sign, Signs};
use agent_filetree_core::FeedLine;

use super::App;

/// Programs that run the one named after them, whose sign they take when they have none.
const RUNNERS: &[&str] = &["env", "mise", "nohup", "sudo", "time", "timeout", "xargs"];

/// How many words after a runner can name the program it runs.
const RUNNER_WORDS: usize = 8;

impl App {
    /// The signs of `[theme.tools]`, then those of the glyph set.
    pub fn signs(&self) -> Signs<'_> {
        Signs::new(&self.sections.theme.tools, self.glyphs())
    }
}

/// The sign of the tool `line`'s call runs: the first of its commands that has one. `None` when
/// none has.
pub fn of_call<'a>(line: &FeedLine, signs: Signs<'a>) -> Option<Sign<'a>> {
    if line.commands.is_empty() {
        return of_tool(&line.tool, signs);
    }

    line.commands
        .iter()
        .find_map(|command| of_command(command, signs))
}

// shortcut: a file that no command spells out, such as one a search found, takes the sign of the
// whole call; keep each command's paths in its record if calls that mix tools read wrong.
/// The sign of the tool that `line`'s call runs on the file at `path`: that of the command which
/// names the file, else the call's.
pub fn on_file<'a>(line: &FeedLine, path: &Path, signs: Signs<'a>) -> Option<Sign<'a>> {
    let name = path.file_name()?.to_str()?;
    let naming = line.commands.iter().find(|command| names(command, name));

    match naming {
        Some(command) => of_command(command, signs),
        None => of_call(line, signs),
    }
}

/// Whether `command` holds `name` as the whole last part of a path. Searches the text rather than
/// `written_words`, which stop at a redirect and so miss the file that `> main.rs` writes.
fn names(command: &str, name: &str) -> bool {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');

    command.match_indices(name).any(|(at, _)| {
        let (before, after) = (&command[..at], &command[at + name.len()..]);
        let goes_on = after.strip_prefix('/').unwrap_or(after);
        !before.ends_with(in_name) && !goes_on.starts_with(in_name)
    })
}

fn of_command<'a>(command: &str, signs: Signs<'a>) -> Option<Sign<'a>> {
    let words = written_words(command);
    let mut names = words.iter().map(|word| {
        word.rsplit_once('/')
            .map_or(word.as_str(), |(_, file)| file)
    });
    let program = names.next()?;

    signs.of(program).or_else(|| {
        RUNNERS
            .contains(&program)
            .then(|| names.take(RUNNER_WORDS).find_map(|name| signs.of(name)))?
    })
}

/// The sign of `tool`, else of the MCP server it belongs to.
fn of_tool<'a>(tool: &str, signs: Signs<'a>) -> Option<Sign<'a>> {
    signs
        .of(tool)
        .or_else(|| signs.of(server_and_tool(tool)?.0))
}

/// The MCP server that `tool` belongs to, and its name there. Claude Code calls one
/// `mcp__<server>__<tool>`, and `OpenCode` `<server>_<tool>`.
pub fn server_and_tool(tool: &str) -> Option<(&str, &str)> {
    match tool.strip_prefix("mcp__") {
        Some(rest) => rest.split_once("__"),
        None => tool.split_once('_'),
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::theme::signs::ToolSigns;
    use agent_filetree_core::{Activity, Kind, Phase, Store};
    use ratatui::style::Color;

    use super::*;
    use crate::app::tests::app_with_config;
    use crate::test_fs;

    fn line_of(tool: &str, commands: &[&str]) -> FeedLine {
        let mut store = Store::default();
        store.apply(&Activity {
            tool: tool.into(),
            commands: commands.iter().map(|&command| command.into()).collect(),
            ..test_fs::activity("1", Kind::Shell, Phase::Started)
        });
        store.family("ses_a").unwrap().feed[0].clone()
    }

    /// The program of [`GlyphSet::Nerd`] whose sign `commands` take.
    #[track_caller]
    fn assert_takes(commands: &[&str], program: Option<&str>) {
        let app = app_with_config("[theme]\nglyphs = \"nerd\"\n");
        let signs = Signs::new(&app.sections.theme.tools, GlyphSet::Nerd.glyphs());
        let expected = program.map(|program| signs.of(program).unwrap());

        assert_eq!(
            of_call(&line_of("Bash", commands), signs),
            expected,
            "{commands:?}"
        );
    }

    #[test]
    fn a_command_shows_the_sign_of_its_program() {
        for (commands, program) in [
            (&["rg -n foo src"][..], Some("rg")),
            (&["/usr/bin/sed -n 1,80p a.rs"], Some("sed")),
            (&["RUST_LOG=debug LC_ALL=C cargo test"], Some("cargo")),
            (&["FOO=\"a b\" cargo test"], Some("cargo")),
            (&["cd crates", "echo ==", "git status"], Some("git")),
            (&["mise x -- cargo nextest run"], Some("cargo")),
            (&["timeout 60 rg foo"], Some("rg")),
            (&["cat git"], None),
            (&["mise run test"], None),
            (&["./check.sh"], None),
            (&[""], None),
        ] {
            assert_takes(commands, program);
        }
    }

    #[test]
    fn a_tool_without_a_command_shows_its_own_sign_or_its_servers() {
        let own = ToolSigns::default();
        let signs = Signs::new(&own, GlyphSet::Nerd.glyphs());
        let of = |tool: &str| of_call(&line_of(tool, &[]), signs);

        assert!(signs.of("codegraph").is_some());
        for tool in [
            "mcp__codegraph__codegraph_explore",
            "codegraph_codegraph_explore",
        ] {
            assert_eq!(of(tool), signs.of("codegraph"), "{tool}");
        }
        assert_eq!(of("WebFetch"), signs.of("WebFetch"));
        assert_eq!(of("mcp__probe__text_tool"), None);
    }

    #[test]
    fn a_file_takes_the_sign_of_the_command_that_names_it() {
        let own = ToolSigns::default();
        let signs = Signs::new(&own, GlyphSet::Nerd.glyphs());
        let on = |commands: &[&str], path: &str| {
            on_file(&line_of("Bash", commands), Path::new(path), signs)
        };

        for (naming, path) in [
            ("sed -i s/a/b/ src/main.rs", "/w/src/main.rs"),
            ("sed -i s/a/b/ 'my notes.md'", "/w/my notes.md"),
            ("sed s/a/b/ in.txt >src/main.rs", "/w/src/main.rs"),
        ] {
            let commands = ["rg -l foo src/domain.rs src/main.rs.bak", naming];
            assert_eq!(on(&commands, path), signs.of("sed"), "{naming}");
        }

        let unnamed = ["rg -l foo src", "sed -i s/a/b/ src/main.rs"];
        for path in ["/w/src/found.rs", "/w/src/a", "/w/src/in.rs"] {
            assert_eq!(on(&unnamed, path), signs.of("rg"), "{path}");
        }
    }

    #[test]
    fn a_tool_the_config_names_shows_what_it_says_in_every_glyph_set() {
        let app = app_with_config(
            "[theme.tools]\nwrk = { icon = \"W\", colour = \"magenta\" }\ngit = { icon = \"G\" }\n",
        );

        for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            let signs = Signs::new(&app.sections.theme.tools, set.glyphs());
            let of = |command: &str| of_call(&line_of("Bash", &[command]), signs);
            let own = |icon, colour| Some(Sign { icon, colour });

            assert_eq!(of("wrk focus x"), own("W", Some(Color::Magenta)), "{set:?}");
            assert_eq!(of("git status"), own("G", None), "{set:?}");
        }
    }
}

//! `xtask release-notes`: checks that a release's versions agree and prints its changelog
//! section.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, bail, ensure};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use serde_json::Value;

/// The workspace's version, which every crate inherits.
const VERSION: &str = env!("CARGO_PKG_VERSION");

const PLUGIN: &str = "plugins/claude/.claude-plugin/plugin.json";
const CHANGELOG: &str = "CHANGELOG.md";

/// Prints the changelog section of the workspace's version.
///
/// # Errors
///
/// Fails when a file can't be read, `tag` or the Claude Code plugin names another version, or
/// the changelog has nothing for this one.
pub fn run(root: &Path, tag: Option<&str>) -> anyhow::Result<ExitCode> {
    let read =
        |path: &str| fs::read_to_string(root.join(path)).with_context(|| format!("reading {path}"));

    check_tag(VERSION, tag)?;
    check_plugin(VERSION, &read(PLUGIN)?)?;

    let changelog = read(CHANGELOG)?;
    println!("{}", section(&changelog, VERSION)?);

    Ok(ExitCode::SUCCESS)
}

/// Checks that `tag`, when given, is `v<version>`.
fn check_tag(version: &str, tag: Option<&str>) -> anyhow::Result<()> {
    if let Some(tag) = tag {
        ensure!(
            tag.strip_prefix('v') == Some(version),
            "the tag is `{tag}`, but Cargo.toml's version is {version}, whose tag is `v{version}`"
        );
    }

    Ok(())
}

/// Checks that the plugin manifest `manifest` has `version`.
fn check_plugin(version: &str, manifest: &str) -> anyhow::Result<()> {
    let manifest: Value =
        serde_json::from_str(manifest).with_context(|| format!("parsing {PLUGIN}"))?;

    match manifest["version"].as_str() {
        Some(found) if found == version => Ok(()),
        Some(found) => bail!("{PLUGIN} has version {found}, but Cargo.toml has {version}"),
        None => bail!("{PLUGIN} has no version, but Cargo.toml has {version}"),
    }
}

/// The Markdown under `changelog`'s `## <version>` heading, up to the next `#` or `##` heading.
fn section<'a>(changelog: &'a str, version: &str) -> anyhow::Result<&'a str> {
    let mut heading = String::new();
    let mut in_heading = false;
    let mut start = None;
    let mut end = changelog.len();

    for (event, range) in Parser::new(changelog).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                if start.is_some() && level <= HeadingLevel::H2 {
                    end = range.start;
                    break;
                }
                heading.clear();
                in_heading = true;
            }
            Event::Text(text) if in_heading => heading.push_str(&text),
            Event::End(TagEnd::Heading(level)) => {
                in_heading = false;
                if start.is_none() && level == HeadingLevel::H2 && heading == version {
                    start = Some(range.end);
                }
            }
            _ => {}
        }
    }

    let start =
        start.with_context(|| format!("{CHANGELOG} has no `## {version}` section; add one"))?;
    let notes = changelog[start..end].trim();
    ensure!(
        !notes.is_empty(),
        "{CHANGELOG}'s `## {version}` section is blank"
    );

    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_RELEASES: &str =
        "# Changelog\n\nIntro.\n\n## 0.2.0\n\n- Two\n\n### Fixed\n\n- Bug\n\n## 0.1.0\n\n- One\n";

    #[test]
    fn a_tag_must_be_the_version_with_a_v() {
        assert!(check_tag("0.1.0", None).is_ok());
        assert!(check_tag("0.1.0", Some("v0.1.0")).is_ok());

        for tag in ["v9.9.9", "0.1.0", ""] {
            let err = check_tag("0.1.0", Some(tag)).unwrap_err().to_string();
            assert!(err.contains(&format!("`{tag}`")), "{err}");
            assert!(err.contains("0.1.0"), "{err}");
        }
    }

    #[test]
    fn a_plugin_with_the_same_version_passes() {
        assert!(check_plugin("0.1.0", r#"{ "version": "0.1.0" }"#).is_ok());
    }

    #[test]
    fn a_plugin_with_another_version_fails_naming_both() {
        let err = check_plugin("0.1.0", r#"{ "version": "0.2.0" }"#)
            .unwrap_err()
            .to_string();

        assert!(err.contains("0.1.0") && err.contains("0.2.0"), "{err}");
    }

    #[test]
    fn a_plugin_with_no_version_fails_naming_the_one_it_needs() {
        let err = check_plugin("0.1.0", r#"{ "name": "x" }"#)
            .unwrap_err()
            .to_string();

        assert!(err.contains("0.1.0"), "{err}");
    }

    #[test]
    fn a_section_keeps_its_subheadings_and_ends_at_the_next_version() {
        assert_eq!(
            section(TWO_RELEASES, "0.2.0").unwrap(),
            "- Two\n\n### Fixed\n\n- Bug"
        );
    }

    #[test]
    fn the_last_section_runs_to_the_end_of_the_file() {
        assert_eq!(section(TWO_RELEASES, "0.1.0").unwrap(), "- One");
    }

    #[test]
    fn a_heading_line_in_a_code_block_does_not_end_the_section() {
        let changelog = "## 0.1.0\n\n```bash\n## a comment\nrun\n```\n\nAfter\n\n## 0.0.9\n";

        assert_eq!(
            section(changelog, "0.1.0").unwrap(),
            "```bash\n## a comment\nrun\n```\n\nAfter"
        );
    }

    #[test]
    fn a_missing_section_fails_naming_its_version() {
        for version in ["9.9.9", "0.1"] {
            let err = section(TWO_RELEASES, version).unwrap_err().to_string();
            assert!(err.contains(&format!("## {version}")), "{err}");
        }
    }

    #[test]
    fn a_blank_section_fails_naming_its_version() {
        for changelog in ["## 0.1.0\n\n \n## 0.0.9\n\n- Old\n", "## 0.1.0"] {
            let err = section(changelog, "0.1.0").unwrap_err().to_string();
            assert!(err.contains("## 0.1.0"), "{err}");
        }
    }
}

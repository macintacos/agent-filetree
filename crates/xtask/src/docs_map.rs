//! The docs-map check: every doc, pointer file, crate and plugin is on the doc landscape.
//!
//! A doc is every tracked or untracked `*.md` outside `docs/agents/references/`. Each needs a
//! landscape bullet keyed by its path in a code span, or by a directory key ending in `/`
//! above it, and a directory key may not sit above a file key. Each bullet's pointer link
//! must resolve, every pointer file must be linked, and every crate and plugin must be named
//! in `docs/ARCHITECTURE.md`.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context;
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

use crate::git::git;

const RULES: &str = "docs/agents/documentation-rules.md";
const REFS: &str = "docs/agents/references";
const ARCHITECTURE: &str = "docs/ARCHITECTURE.md";

/// One way the doc landscape and the repository disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gap {
    /// `docs/agents/documentation-rules.md` does not exist.
    RulesMissing,
    /// The rules file has no bullets under `## The doc landscape`.
    LandscapeEmpty,
    /// A bullet has no code-span key; holds its link (`references/<x>.md`, relative to
    /// `docs/agents/`), if any.
    KeylessBullet { pointer: Option<String> },
    /// git lists no docs at all.
    NoDocs,
    /// A doc no key covers; holds its repo-relative path.
    MissingDoc(String),
    /// A key whose link is absent or names no file; holds the key and its link
    /// (`references/<x>.md`, relative to `docs/agents/`).
    NoPointerFile {
        key: String,
        pointer: Option<String>,
    },
    /// A key naming no file or directory; holds the key.
    KeyNamesNothing(String),
    /// A file key under a directory key; holds both keys.
    FileUnderDirectoryKey { key: String, directory: String },
    /// A pointer file no bullet links; holds its repo-relative path
    /// (`docs/agents/references/<x>.md`).
    UnlinkedPointer(String),
    /// A crate or plugin `docs/ARCHITECTURE.md` does not name; holds its repo-relative directory.
    ModuleNotInArchitecture(String),
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RulesMissing => write!(f, "{RULES} does not exist"),
            Self::LandscapeEmpty => {
                write!(f, "{RULES} has no bullets under ## The doc landscape")
            }
            Self::KeylessBullet { pointer: None } => {
                f.write_str("a landscape bullet has no backticked path key")
            }
            Self::KeylessBullet {
                pointer: Some(pointer),
            } => write!(
                f,
                "a landscape bullet has no backticked path key (it links {pointer})"
            ),
            Self::NoDocs => f.write_str("git ls-files found no docs"),
            Self::MissingDoc(doc) => write!(f, "{doc} is missing from the landscape in {RULES}"),
            Self::NoPointerFile { key, pointer } => {
                let pointer = pointer.as_deref().unwrap_or("references/<name>.md");
                write!(f, "{key} has no pointer file (docs/agents/{pointer})")
            }
            Self::KeyNamesNothing(key) => {
                write!(f, "the landscape names {key}, which does not exist")
            }
            Self::FileUnderDirectoryKey { key, directory } => write!(
                f,
                "{key} sits under directory key {directory}, which claims every doc under it"
            ),
            Self::UnlinkedPointer(pointer) => write!(f, "{pointer} has no doc in the landscape"),
            Self::ModuleNotInArchitecture(module) => {
                write!(f, "{module} is not named in {ARCHITECTURE}")
            }
        }
    }
}

/// One bullet under `## The doc landscape`: its first code span and its first
/// `(references/….md)` link.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bullet {
    key: Option<String>,
    pointer: Option<String>,
}

/// A keyed landscape bullet.
#[derive(Debug)]
struct Entry {
    key: String,
    pointer: Option<String>,
}

/// Every gap between the doc landscape and the repository at `root`, in a stable order:
/// keyless bullets, docs, keys, pointer files, then modules.
///
/// # Errors
///
/// Fails when git fails or a file cannot be read.
pub fn check(root: &Path) -> anyhow::Result<Vec<Gap>> {
    let rules_path = root.join(RULES);
    if !rules_path.is_file() {
        return Ok(vec![Gap::RulesMissing]);
    }
    let rules = fs::read_to_string(&rules_path).with_context(|| format!("reading {RULES}"))?;

    let bullets = landscape(&rules);
    if bullets.is_empty() {
        return Ok(vec![Gap::LandscapeEmpty]);
    }

    let mut gaps = Vec::new();
    let mut entries = Vec::new();
    for Bullet { key, pointer } in bullets {
        match key {
            Some(key) => entries.push(Entry { key, pointer }),
            None => gaps.push(Gap::KeylessBullet { pointer }),
        }
    }

    gaps.extend(doc_gaps(root, &entries)?);
    gaps.extend(key_gaps(root, &entries));
    gaps.extend(pointer_gaps(root, &entries)?);
    gaps.extend(module_gaps(root)?);

    Ok(gaps)
}

/// The top-level list items under `## The doc landscape`, ending at the next heading of
/// level 2 or above.
fn landscape(rules: &str) -> Vec<Bullet> {
    let mut bullets = Vec::new();
    let mut in_landscape = false;
    let mut heading: Option<(HeadingLevel, String)> = None;
    let mut depth = 0_usize;

    for event in Parser::new(rules) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => heading = Some((level, String::new())),
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, text)) = heading.take()
                    && level <= HeadingLevel::H2
                {
                    in_landscape = level == HeadingLevel::H2 && text == "The doc landscape";
                }
            }
            Event::Text(text) if heading.is_some() => {
                if let Some((_, heading_text)) = heading.as_mut() {
                    heading_text.push_str(&text);
                }
            }
            Event::Start(Tag::Item) => {
                depth += 1;
                if in_landscape && depth == 1 {
                    bullets.push(Bullet {
                        key: None,
                        pointer: None,
                    });
                }
            }
            Event::End(TagEnd::Item) => depth -= 1,
            Event::Code(code) if in_landscape && depth == 1 && !code.is_empty() => {
                if let Some(bullet) = bullets.last_mut() {
                    bullet.key.get_or_insert_with(|| code.into_string());
                }
            }
            Event::Start(Tag::Link { dest_url, .. })
                if in_landscape && depth == 1 && is_pointer(&dest_url) =>
            {
                if let Some(bullet) = bullets.last_mut() {
                    bullet.pointer.get_or_insert_with(|| dest_url.into_string());
                }
            }
            _ => {}
        }
    }

    bullets
}

/// Whether `link` is `references/<name>.md` with a non-empty name.
fn is_pointer(link: &str) -> bool {
    link.strip_prefix("references/")
        .and_then(|name| name.strip_suffix(".md"))
        .is_some_and(|stem| !stem.is_empty())
}

fn doc_gaps(root: &Path, entries: &[Entry]) -> anyhow::Result<Vec<Gap>> {
    let listing = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            "*.md",
            ":!docs/agents/references/",
        ],
    )?;

    let mut gaps = Vec::new();
    if listing.is_empty() {
        gaps.push(Gap::NoDocs);
    }
    // A doc deleted but not yet staged is still listed.
    let docs = listing.lines().filter(|doc| root.join(doc).is_file());
    gaps.extend(
        docs.filter(|doc| !covered(doc, entries))
            .map(|doc| Gap::MissingDoc(doc.to_owned())),
    );

    Ok(gaps)
}

fn covered(doc: &str, entries: &[Entry]) -> bool {
    entries.iter().any(|Entry { key, .. }| {
        doc == key || (key.ends_with('/') && doc.starts_with(key.as_str()))
    })
}

fn key_gaps(root: &Path, entries: &[Entry]) -> Vec<Gap> {
    let mut gaps = Vec::new();
    for Entry { key, pointer } in entries {
        let has_pointer_file = pointer
            .as_ref()
            .is_some_and(|pointer| root.join("docs/agents").join(pointer).is_file());
        if !has_pointer_file {
            gaps.push(Gap::NoPointerFile {
                key: key.clone(),
                pointer: pointer.clone(),
            });
        }

        if !root.join(key).exists() {
            gaps.push(Gap::KeyNamesNothing(key.clone()));
        }

        if key.ends_with('/') {
            gaps.extend(
                entries
                    .iter()
                    .filter(|other| {
                        !other.key.ends_with('/') && other.key.starts_with(key.as_str())
                    })
                    .map(|other| Gap::FileUnderDirectoryKey {
                        key: other.key.clone(),
                        directory: key.clone(),
                    }),
            );
        }
    }

    gaps
}

fn pointer_gaps(root: &Path, entries: &[Entry]) -> anyhow::Result<Vec<Gap>> {
    let pointers = files_in(root, REFS, |name| {
        let pointer = format!("{REFS}/{name}");
        let is_md = Path::new(name).extension().is_some_and(|ext| ext == "md");
        (is_md && root.join(&pointer).is_file()).then_some(pointer)
    })?;

    Ok(pointers
        .into_iter()
        .filter(|pointer| {
            !entries.iter().any(|Entry { pointer: link, .. }| {
                link.as_ref()
                    .is_some_and(|link| *pointer == format!("docs/agents/{link}"))
            })
        })
        .map(Gap::UnlinkedPointer)
        .collect())
}

fn module_gaps(root: &Path) -> anyhow::Result<Vec<Gap>> {
    let architecture = match fs::read_to_string(root.join(ARCHITECTURE)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        read => read.with_context(|| format!("reading {ARCHITECTURE}"))?,
    };

    let mut modules = modules_in(root, "crates", "Cargo.toml")?;
    modules.extend(modules_in(root, "plugins/opencode", "package.json")?);

    Ok(modules
        .into_iter()
        .filter(|module| !architecture.contains(module.as_str()))
        .map(Gap::ModuleNotInArchitecture)
        .collect())
}

/// Each `<parent>/<name>` directory holding a `manifest` file, sorted.
fn modules_in(root: &Path, parent: &str, manifest: &str) -> anyhow::Result<Vec<String>> {
    files_in(root, parent, |name| {
        let module = format!("{parent}/{name}");
        root.join(&module)
            .join(manifest)
            .is_file()
            .then_some(module)
    })
}

/// The sorted entries of `root/dir` that `pick` maps to a value, skipping names that start
/// with `.` as a shell glob does; none when `dir` does not exist.
fn files_in(
    root: &Path,
    dir: &str,
    pick: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Vec<String>> {
    let entries = match fs::read_dir(root.join(dir)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.with_context(|| format!("listing {dir}"))?,
    };

    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("listing {dir}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort();

    Ok(names.iter().filter_map(|name| pick(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Vec<Bullet> {
        landscape(&format!("## The doc landscape\n{body}"))
    }

    fn keyed_bullet(key: &str, pointer: Option<&str>) -> Bullet {
        Bullet {
            key: Some(key.into()),
            pointer: pointer.map(Into::into),
        }
    }

    #[test]
    fn an_empty_code_span_is_not_the_key() {
        assert_eq!(parse("- ``x`` `a.md`\n"), [keyed_bullet("x", None)]);
    }

    #[test]
    fn a_link_with_an_empty_name_is_not_the_pointer() {
        assert_eq!(
            parse("- `a.md` [x](references/.md) [y](references/a.md)\n"),
            [keyed_bullet("a.md", Some("references/a.md"))]
        );
    }

    #[test]
    fn a_bullet_open_at_a_heading_is_kept() {
        assert_eq!(
            parse("- `a.md`\n## Other\n  [x](references/a.md)\n"),
            [keyed_bullet("a.md", None)]
        );
    }

    #[test]
    fn an_indented_line_with_no_bullet_open_is_ignored() {
        assert_eq!(
            parse("  `x.md` [x](references/x.md)\n- `a.md`\n"),
            [keyed_bullet("a.md", None)]
        );
    }

    #[test]
    fn a_heading_line_in_a_fenced_code_block_does_not_end_the_landscape() {
        assert_eq!(
            parse("- `a.md`\n\n```\n## Other\n```\n\n- `b.md`\n"),
            [keyed_bullet("a.md", None), keyed_bullet("b.md", None)]
        );
    }

    #[test]
    fn a_double_backtick_key_is_read_whole() {
        assert_eq!(parse("- `` a`b ``\n"), [keyed_bullet("a`b", None)]);
    }

    #[test]
    fn a_pointer_link_with_a_title_is_found() {
        assert_eq!(
            parse("- `a.md` [x](references/x.md \"t\")\n"),
            [keyed_bullet("a.md", Some("references/x.md"))]
        );
    }

    #[test]
    fn a_nested_bullet_is_neither_a_bullet_nor_its_parents_key() {
        assert_eq!(
            parse("- [x](references/a.md)\n  - `b.md` [y](references/b.md)\n"),
            [Bullet {
                key: None,
                pointer: Some("references/a.md".into())
            }]
        );
    }
}

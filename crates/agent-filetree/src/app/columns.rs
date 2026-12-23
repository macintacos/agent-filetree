//! The tree columns the config allows, and which of them the tree may show now. Also the line
//! count over which a file is long, and the names the tree starts out hiding.

use std::num::NonZeroU64;

use agent_filetree::config::Section;
use agent_filetree::tree::NameFilter;
use serde::de::Error;
use serde::{Deserialize, Deserializer};

use super::App;

/// `[tree]`: which columns the tree may show, before `toggle_details` or a narrow pane hides
/// some, which files count as long, and which names the tree hides.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TreeSection {
    pub columns: Vec<ColumnChoice>,
    /// A file with more lines than this is long; `None` flags no file.
    #[serde(deserialize_with = "count_or_off")]
    pub long_file_lines: Option<NonZeroU64>,
    /// Whether dotfiles start shown, before `toggle_dotfiles` flips it.
    pub show_dotfiles: bool,
    /// The exact file and folder names the tree hides, at any depth.
    #[serde(deserialize_with = "entry_names")]
    pub ignore: Vec<String>,
}

impl Default for TreeSection {
    fn default() -> Self {
        Self {
            columns: vec![
                ColumnChoice::Size,
                ColumnChoice::Lines,
                ColumnChoice::Modified,
                ColumnChoice::Git,
            ],
            long_file_lines: NonZeroU64::new(500),
            show_dotfiles: true,
            ignore: vec![".git".to_owned()],
        }
    }
}

impl Section for TreeSection {
    const NAME: &'static str = "tree";
}

impl TreeSection {
    /// The filter the first tree starts with.
    pub(super) fn name_filter(&self) -> NameFilter {
        NameFilter {
            hides_dotfiles: !self.show_dotfiles,
            hidden_names: self.ignore.clone(),
        }
    }
}

/// A count above 0, or `None` for `"off"`.
fn count_or_off<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<NonZeroU64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a whole number above 0, or \"off\"")]
    enum CountOrOff {
        Count(NonZeroU64),
        Off(Off),
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Off {
        Off,
    }

    Ok(match CountOrOff::deserialize(deserializer)? {
        CountOrOff::Count(count) => Some(count),
        CountOrOff::Off(Off::Off) => None,
    })
}

/// Names an entry can have; an empty one or a path could never match.
fn entry_names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;

    match names
        .iter()
        .find(|name| name.is_empty() || name.contains('/'))
    {
        Some(name) => Err(D::Error::custom(format!(
            "expected a file or folder name, not {name:?}"
        ))),
        None => Ok(names),
    }
}

/// A tree column the config can show or hide.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ColumnChoice {
    Size,
    Lines,
    Modified,
    /// The git status and the `+added -deleted` counts.
    Git,
}

impl ColumnChoice {
    /// Whether `toggle_details` shows and hides the column.
    fn is_detail(self) -> bool {
        match self {
            Self::Size | Self::Lines | Self::Modified => true,
            Self::Git => false,
        }
    }
}

impl App {
    /// Whether `[tree] columns` lets the tree show `column`.
    pub fn allows(&self, column: ColumnChoice) -> bool {
        self.sections.tree.columns.contains(&column)
    }

    /// The columns the tree may show now: those `[tree] columns` allows, less the details while
    /// `I` hides them.
    pub fn columns(&self) -> Vec<ColumnChoice> {
        self.sections
            .tree
            .columns
            .iter()
            .copied()
            .filter(|column| self.details_shown || !column.is_detail())
            .collect()
    }

    /// The line count over which a file is long; `None` when `[tree] long_file_lines` is off.
    pub fn long_file_lines(&self) -> Option<NonZeroU64> {
        self.sections.tree.long_file_lines
    }

    /// Whether the tree offers any of its details.
    pub fn are_details_shown(&self) -> bool {
        self.columns().into_iter().any(ColumnChoice::is_detail)
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::config::Config;

    use super::*;

    #[test]
    fn reads_the_tree_section() {
        for (text, expected) in [
            (
                "[tree]\ncolumns = [\"git\", \"size\"]\n",
                vec![ColumnChoice::Git, ColumnChoice::Size],
            ),
            ("[tree]\ncolumns = []\n", vec![]),
        ] {
            let mut config = Config::new(text);

            assert_eq!(
                config.section::<TreeSection>().unwrap(),
                TreeSection {
                    columns: expected,
                    ..TreeSection::default()
                },
                "{text:?}"
            );
            config.finish().unwrap();
        }
    }

    #[test]
    fn reads_the_long_file_limit() {
        for (text, expected) in [
            ("[tree]\nlong_file_lines = 1\n", NonZeroU64::new(1)),
            ("[tree]\nlong_file_lines = \"off\"\n", None),
            ("[tree]\ncolumns = []\n", NonZeroU64::new(500)),
            ("", NonZeroU64::new(500)),
        ] {
            let section = Config::new(text).section::<TreeSection>().unwrap();

            assert_eq!(section.long_file_lines, expected, "{text:?}");
        }
    }

    #[test]
    fn reads_which_names_to_hide() {
        for (text, show_dotfiles, ignore) in [
            ("", true, vec![".git"]),
            ("[tree]\nshow_dotfiles = false\n", false, vec![".git"]),
            ("[tree]\nignore = []\n", true, vec![]),
            (
                "[tree]\nignore = [\"node_modules\", \".DS_Store\"]\n",
                true,
                vec!["node_modules", ".DS_Store"],
            ),
        ] {
            let section = Config::new(text).section::<TreeSection>().unwrap();

            assert_eq!(section.show_dotfiles, show_dotfiles, "{text:?}");
            assert_eq!(section.ignore, ignore, "{text:?}");
        }
    }

    #[test]
    fn a_bad_value_names_its_line() {
        for (text, value) in [
            ("[tree]\ncolumns = [\"date\"]\n", "date"),
            ("[tree]\nignore = [\"src/gen\"]\n", "\"src/gen\""),
            ("[tree]\nignore = [\"\"]\n", "\"\""),
        ] {
            let error = Config::new(text)
                .section::<TreeSection>()
                .expect_err(text)
                .to_string();

            assert!(error.contains("line 2"), "{text:?}: {error}");
            assert!(error.contains(value), "{text:?}: {error}");
        }
    }
}

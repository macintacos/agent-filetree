//! The tree columns the config allows, and which of them the tree may show now. Also the line
//! count over which a file is long.

use std::num::NonZeroU64;

use agent_filetree::config::Section;
use serde::{Deserialize, Deserializer};

use super::App;

/// `[tree]`: which columns the tree may show, before `toggle_details` or a narrow pane hides
/// some, and which files count as long.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TreeSection {
    pub columns: Vec<ColumnChoice>,
    /// A file with more lines than this is long; `None` flags no file.
    #[serde(deserialize_with = "count_or_off")]
    pub long_file_lines: Option<NonZeroU64>,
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
        }
    }
}

impl Section for TreeSection {
    const NAME: &'static str = "tree";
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
    fn a_bad_column_names_its_line() {
        let error = Config::new("[tree]\ncolumns = [\"date\"]\n")
            .section::<TreeSection>()
            .unwrap_err()
            .to_string();

        assert!(error.contains("line 2"), "{error}");
    }
}

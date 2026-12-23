//! The tree columns the config allows, and which of them the tree may show now.

use agent_filetree::config::Section;
use serde::Deserialize;

use super::App;

/// `[tree]`: which columns the tree may show, before `toggle_details` or a narrow pane hides
/// some.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TreeSection {
    pub columns: Vec<ColumnChoice>,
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
        }
    }
}

impl Section for TreeSection {
    const NAME: &'static str = "tree";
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
                TreeSection { columns: expected },
                "{text:?}"
            );
            config.finish().unwrap();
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

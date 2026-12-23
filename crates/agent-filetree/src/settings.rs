//! The config sections of features the companion doesn't have yet. A section moves into its
//! feature's module when that feature lands.

use serde::Deserialize;

use crate::config::Section;

/// `[tree]`: which columns the tree may show, before `toggle_details` or a narrow pane hides
/// some. Accepted and checked, but nothing reads it yet (EXC-2517).
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Tree {
    pub columns: Vec<Column>,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            columns: vec![Column::Size, Column::Lines, Column::Modified, Column::Git],
        }
    }
}

impl Section for Tree {
    const NAME: &'static str = "tree";
}

/// A tree column the config can show or hide.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Column {
    Size,
    Lines,
    Modified,
    Git,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn reads_the_tree_section() {
        let mut config = Config::new("[tree]\ncolumns = [\"git\", \"size\"]\n");

        assert_eq!(
            config.section::<Tree>().unwrap(),
            Tree {
                columns: vec![Column::Git, Column::Size]
            }
        );
        config.finish().unwrap();
    }

    #[test]
    fn a_bad_column_names_its_line() {
        let error = Config::new("[tree]\ncolumns = [\"date\"]\n")
            .section::<Tree>()
            .unwrap_err()
            .to_string();

        assert!(error.contains("line 2"), "{error}");
    }
}

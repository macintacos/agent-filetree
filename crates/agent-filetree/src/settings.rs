//! The config sections of features the companion doesn't have yet. A section moves into its
//! feature's module when that feature lands.

use serde::Deserialize;

use crate::config::Section;

/// `[theme]`: the glyph set views draw with. Accepted and checked, but nothing reads it yet;
/// glyphs are auto-detected (EXC-2517).
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub glyphs: Glyphs,
}

impl Section for Theme {
    const NAME: &'static str = "theme";
}

/// The glyph set views draw with.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Glyphs {
    #[default]
    Auto,
    Nerd,
    Plain,
    Text,
}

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

    fn error<T: Section + std::fmt::Debug>(text: &str) -> String {
        Config::new(text).section::<T>().unwrap_err().to_string()
    }

    #[test]
    fn reads_every_section() {
        let text = "\
[theme]
glyphs = \"plain\"
[tree]
columns = [\"git\", \"size\"]
";
        let mut config = Config::new(text);

        assert_eq!(
            config.section::<Theme>().unwrap(),
            Theme {
                glyphs: Glyphs::Plain
            }
        );
        assert_eq!(
            config.section::<Tree>().unwrap(),
            Tree {
                columns: vec![Column::Git, Column::Size]
            }
        );
        config.finish().unwrap();
    }

    #[test]
    fn rejects_bad_values() {
        let errors = [
            error::<Theme>("[theme]\nglyphs = \"bogus\"\n"),
            error::<Tree>("[tree]\ncolumns = [\"date\"]\n"),
        ];

        for error in errors {
            assert!(error.contains("line 2"), "{error}");
        }
    }
}

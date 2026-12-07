//! The config sections of features the companion doesn't have yet. A section moves into its
//! feature's module when that feature lands.

use std::num::NonZeroU64;

use serde::Deserialize;

use crate::config::Section;

/// `[theme]`: the glyph set every view draws with. Read by EXC-2473's glyph sets.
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

/// `[tree]`: which columns the tree may show, before narrow panes drop some. Read by EXC-2473.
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

/// `[shimmer]`: whether rows the agent touches shimmer. Read by EXC-2479.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Shimmer {
    pub enabled: bool,
}

impl Default for Shimmer {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Section for Shimmer {
    const NAME: &'static str = "shimmer";
}

/// `[auto_collapse]`: whether folders that activity opened close again, and after how long. Read by
/// EXC-2479.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AutoCollapse {
    pub enabled: bool,
    pub delay_seconds: NonZeroU64,
}

impl Default for AutoCollapse {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_seconds: const { NonZeroU64::new(10).expect("10 is nonzero") },
        }
    }
}

impl Section for AutoCollapse {
    const NAME: &'static str = "auto_collapse";
}

/// `[preview]`: where the preview pane opens. Read by EXC-2487.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Preview {
    pub position: PreviewPosition,
}

impl Section for Preview {
    const NAME: &'static str = "preview";
}

/// Where the preview opens; `Auto` picks by pane width.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PreviewPosition {
    #[default]
    Auto,
    Below,
    Beside,
}

/// `[editor]`: the program the editor key runs. Read by EXC-2493.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    pub command: String,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            command: "nvim".to_owned(),
        }
    }
}

impl Section for Editor {
    const NAME: &'static str = "editor";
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
[shimmer]
enabled = false
[auto_collapse]
enabled = true
delay_seconds = 3
[preview]
position = \"beside\"
[editor]
command = \"hx\"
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
        assert_eq!(
            config.section::<Shimmer>().unwrap(),
            Shimmer { enabled: false }
        );
        assert_eq!(
            config.section::<AutoCollapse>().unwrap(),
            AutoCollapse {
                enabled: true,
                delay_seconds: NonZeroU64::new(3).unwrap()
            }
        );
        assert_eq!(
            config.section::<Preview>().unwrap(),
            Preview {
                position: PreviewPosition::Beside
            }
        );
        assert_eq!(
            config.section::<Editor>().unwrap(),
            Editor {
                command: "hx".to_owned()
            }
        );
        config.finish().unwrap();
    }

    #[test]
    fn rejects_bad_values() {
        let errors = [
            error::<Theme>("[theme]\nglyphs = \"bogus\"\n"),
            error::<Tree>("[tree]\ncolumns = [\"date\"]\n"),
            error::<AutoCollapse>("[auto_collapse]\ndelay_seconds = 0\n"),
            error::<Preview>("[preview]\nposition = \"left\"\n"),
            error::<Shimmer>("[shimmer]\nenabled = \"yes\"\n"),
            error::<Editor>("[editor]\ncommand = 3\n"),
        ];

        for error in errors {
            assert!(error.contains("line 2"), "{error}");
        }
    }
}

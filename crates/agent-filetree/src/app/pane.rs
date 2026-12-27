//! The title of the companion's own pane, and the `[pane]` section.

use std::ffi::OsStr;

use agent_filetree::config::Section;
use serde::{Deserialize, Deserializer};

use super::App;
use crate::ui::{printable, root_name};

/// `[pane]`: the icon in front of the root's name in the pane's title.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct PaneSection {
    /// Trimmed and free of control characters; `None` when that leaves nothing.
    #[serde(deserialize_with = "icon_or_none")]
    pub title_icon: Option<String>,
}

impl Section for PaneSection {
    const NAME: &'static str = "pane";
}

fn icon_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let icon = printable(OsStr::new(&String::deserialize(deserializer)?));
    let icon = icon.trim();

    Ok((!icon.is_empty()).then(|| icon.to_owned()))
}

impl App {
    /// The root's name, after `[pane] title_icon` and a space when there is an icon.
    pub fn pane_title(&self) -> String {
        let name = root_name(self.root());

        match &self.sections.pane.title_icon {
            Some(icon) => format!("{icon} {name}"),
            None => name,
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;

    use super::*;
    use crate::app::tests::app_with_config;
    use crate::test_fs;

    #[test]
    fn the_title_starts_with_the_icon_the_config_names() {
        for (config, expected) in [
            ("", "agent-filetree"),
            ("[pane]\n", "agent-filetree"),
            ("[pane]\ntitle_icon = \"\"\n", "agent-filetree"),
            ("[pane]\ntitle_icon = \" \\t \"\n", "agent-filetree"),
            ("[pane]\ntitle_icon = \"🌲\"\n", "🌲 agent-filetree"),
            ("[pane]\ntitle_icon = \"  🌲 \"\n", "🌲 agent-filetree"),
        ] {
            assert_eq!(app_with_config(config).pane_title(), expected, "{config:?}");
        }
    }

    #[test]
    fn an_icon_cannot_write_escape_sequences() {
        for (icon, expected) in [
            (r"🌲\u001b]0;x\u0007\u009c", "🌲]0;x agent-filetree"),
            (r"\u001b \u0007", "agent-filetree"),
        ] {
            let config = format!("[pane]\ntitle_icon = \"{icon}\"\n");

            assert_eq!(app_with_config(&config).pane_title(), expected, "{icon}");
        }
    }

    #[test]
    fn the_icon_shows_with_every_glyph_set() {
        for glyphs in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            let sections = test_fs::sections("[pane]\ntitle_icon = \"🌲\"\n");
            let app = App::new(test_fs::fixture(), glyphs, sections);

            assert_eq!(app.pane_title(), "🌲 agent-filetree", "{glyphs:?}");
        }
    }
}

//! The title of the companion's own pane, and the `[pane]` section.

use std::ffi::OsStr;

use agent_filetree::config::Section;
use serde::Deserialize;

use super::App;
use crate::ui::{printable, root_name};

/// `[pane]`: the icon in front of the root's name in the pane's title, none when blank.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct PaneSection {
    pub title_icon: String,
}

impl Section for PaneSection {
    const NAME: &'static str = "pane";
}

impl App {
    /// The root's name, after `[pane] title_icon` and a space when there is an icon.
    pub fn pane_title(&self) -> String {
        let name = root_name(self.root());
        let icon = printable(OsStr::new(&self.sections.pane.title_icon));

        match icon.trim() {
            "" => name,
            icon => format!("{icon} {name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::theme::GlyphSet;

    use super::App;
    use crate::test_fs;
    use crate::ui::root_name;

    /// The title's text before the root's name.
    fn before_the_name(config: &str, glyphs: GlyphSet) -> String {
        let app = App::new(test_fs::fixture(), glyphs, test_fs::sections(config));
        let name = root_name(app.root());

        app.pane_title()
            .strip_suffix(&name)
            .expect("a title that ends in the root's name")
            .to_owned()
    }

    #[test]
    fn the_title_starts_with_the_icon_the_config_names() {
        for (config, expected) in [
            ("", ""),
            ("[pane]\n", ""),
            ("[pane]\ntitle_icon = \"\"\n", ""),
            ("[pane]\ntitle_icon = \" \\t \"\n", ""),
            ("[pane]\ntitle_icon = \"🌲\"\n", "🌲 "),
            ("[pane]\ntitle_icon = \"  🌲 \"\n", "🌲 "),
        ] {
            let before = before_the_name(config, GlyphSet::Text);

            assert_eq!(before, expected, "{config:?}");
        }
    }

    #[test]
    fn an_icon_cannot_write_escape_sequences() {
        for (icon, expected) in [
            (r"🌲\u001b]0;x\u0007\u009c", "🌲]0;x "),
            (r"\u001b \u0007", ""),
        ] {
            let config = format!("[pane]\ntitle_icon = \"{icon}\"\n");

            assert_eq!(before_the_name(&config, GlyphSet::Text), expected, "{icon}");
        }
    }

    #[test]
    fn the_icon_shows_with_every_glyph_set() {
        for glyphs in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
            let before = before_the_name("[pane]\ntitle_icon = \"🌲\"\n", glyphs);

            assert_eq!(before, "🌲 ", "{glyphs:?}");
        }
    }
}

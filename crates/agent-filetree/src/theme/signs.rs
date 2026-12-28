//! The sign of a tool: the icon that stands for it, and its own colour when it has one.

use std::collections::BTreeMap;

use ratatui::style::Color;
use ratatui::text::Span;
use serde::Deserialize;

use super::{Glyphs, Slot, palette};

/// What stands for a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sign<'a> {
    /// One cell wide.
    pub icon: &'a str,
    /// The tool's own colour, which its calls take when they leave no badge.
    pub colour: Option<Color>,
}

/// `[theme.tools]`: signs by the name of a program, a tool or an MCP server, which come before the
/// glyph set's own.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct ToolSigns(BTreeMap<String, ToolSign>);

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ToolSign {
    icon: Icon,
    colour: Option<Slot>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String")]
struct Icon(String);

impl TryFrom<String> for Icon {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        if text.chars().any(char::is_control) || Span::raw(text.trim()).width() != 1 {
            return Err(format!("`{}` is not one cell wide", text.escape_debug()));
        }

        Ok(Self(text.trim().to_owned()))
    }
}

/// Every tool's sign.
#[derive(Debug, Clone, Copy)]
pub struct Signs<'a> {
    own: &'a ToolSigns,
    glyphs: &'static Glyphs,
}

impl<'a> Signs<'a> {
    #[must_use]
    pub fn new(own: &'a ToolSigns, glyphs: &'static Glyphs) -> Self {
        Self { own, glyphs }
    }

    /// The sign of the program, tool or MCP server called `name`.
    #[must_use]
    pub fn of(self, name: &str) -> Option<Sign<'a>> {
        if let Some(own) = self.own.0.get(name) {
            return Some(Sign {
                icon: &own.icon.0,
                colour: own.colour.map(|slot| palette(slot as u8)),
            });
        }

        self.glyphs
            .tools
            .iter()
            .find(|(names, _)| names.contains(&name))
            .map(|&(_, sign)| sign)
    }

    #[must_use]
    pub fn glyphs(self) -> &'static Glyphs {
        self.glyphs
    }
}

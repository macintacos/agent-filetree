//! Every colour, style, glyph and animation timing a view draws comes from here.

use std::collections::BTreeMap;
use std::time::Duration;

use agent_filetree_core::{Badge, Kind, RIPPLE_CAP};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;
use serde::Deserialize;

use crate::config::Section;
use crate::tree::GitStatus;

/// `[theme]`: the glyph set views draw with, and the colours that replace the terminal's.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub glyphs: GlyphChoice,
    pub palette: SlotOverrides,
}

impl Section for Theme {
    const NAME: &'static str = "theme";
}

/// `[theme.palette]`: colours drawn in place of the terminal's own in ANSI slots 0–15.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(from = "BTreeMap<Slot, Hex>")]
pub struct SlotOverrides([Option<Rgb>; 16]);

impl From<BTreeMap<Slot, Hex>> for SlotOverrides {
    fn from(overrides: BTreeMap<Slot, Hex>) -> Self {
        let mut slots = [None; 16];
        for (slot, Hex(rgb)) in overrides {
            slots[slot as usize] = Some(rgb);
        }

        Self(slots)
    }
}

impl SlotOverrides {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    /// `colour`, or its slot's override.
    #[must_use]
    pub fn colour(&self, colour: Color) -> Color {
        slot(colour)
            .and_then(|slot| self.0[slot])
            .map_or(colour, Color::from)
    }

    /// `terminal` with every overridden slot replaced.
    #[must_use]
    pub fn over(&self, terminal: &TerminalColours) -> TerminalColours {
        TerminalColours {
            slots: std::array::from_fn(|slot| self.0[slot].unwrap_or(terminal.slots[slot])),
            ..*terminal
        }
    }
}

/// A slot by the name terminal themes give it, in slot order. Ratatui names two differently:
/// its `Gray` is `White` here, and its `White` is `BrightWhite`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Slot {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct Hex(Rgb);

impl TryFrom<String> for Hex {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .map(|rgb| {
                let [_, red, green, blue] = rgb.to_be_bytes();
                Self([red, green, blue])
            })
            .ok_or_else(|| format!("`{text}` is not a `#rrggbb` colour"))
    }
}

/// The glyph set the config asks for.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GlyphChoice {
    #[default]
    Nerd,
    Plain,
    Text,
    /// [`GlyphSet::detect`]'s pick.
    Auto,
}

impl GlyphChoice {
    /// The set to draw with. Only `Auto` reads `env`.
    #[must_use]
    pub fn resolve(self, env: impl Fn(&str) -> Option<String>) -> GlyphSet {
        match self {
            GlyphChoice::Nerd => GlyphSet::Nerd,
            GlyphChoice::Plain => GlyphSet::Plain,
            GlyphChoice::Text => GlyphSet::Text,
            GlyphChoice::Auto => GlyphSet::detect(env),
        }
    }
}

/// A set of glyphs views draw with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphSet {
    /// Nerd Font icons.
    Nerd,
    /// Unicode symbols, no Nerd Font.
    Plain,
    /// ASCII only.
    Text,
}

impl GlyphSet {
    /// `auto`: Text on a `dumb` or `linux` TERM or a non-UTF-8 locale, otherwise Nerd.
    // ponytail: no probe can tell whether a Nerd Font is installed, so a UTF-8 terminal is
    // assumed to have one; `glyphs = "plain"` is the way out.
    #[must_use]
    pub fn detect(env: impl Fn(&str) -> Option<String>) -> GlyphSet {
        if matches!(env("TERM").as_deref(), Some("dumb" | "linux")) {
            return GlyphSet::Text;
        }

        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(|key| env(key).filter(|value| !value.is_empty()));
        match locale {
            Some(locale) if !names_utf8(&locale) => GlyphSet::Text,
            _ => GlyphSet::Nerd,
        }
    }

    #[must_use]
    pub fn glyphs(self) -> &'static Glyphs {
        match self {
            GlyphSet::Nerd => &NERD,
            GlyphSet::Plain => &PLAIN,
            GlyphSet::Text => &TEXT,
        }
    }
}

fn names_utf8(locale: &str) -> bool {
    let locale = locale.to_ascii_lowercase();
    locale.contains("utf-8") || locale.contains("utf8")
}

/// One glyph set's tokens.
#[derive(Debug)]
pub struct Glyphs {
    /// A folder in a list of folders.
    pub folder_closed: &'static str,
    /// A closed folder in the tree.
    pub chevron_closed: &'static str,
    /// An open folder in the tree.
    pub chevron_open: &'static str,
    /// Goes back from a page.
    pub back: &'static str,
    /// The ends of a menu's picked item, half a cell of its ground each; blank where the set has no
    /// half blocks.
    pub pill: [&'static str; 2],
    /// Opens a row's menu. Upright, because a cut name has the dots that lie down.
    pub menu: &'static str,
    /// Shows an open file across the window.
    pub expand: &'static str,
    /// Puts the panes back after `expand`.
    pub restore: &'static str,
    /// The generic file icon, and the fallback for unknown file types.
    pub file: &'static str,
    pub symlink: &'static str,
    /// Sits between a symlink's name and its link text, and between two sort orders in a tip.
    pub link_arrow: &'static str,
    /// Marks an instruction file the agent loads.
    pub instruction: &'static str,
    /// Marks a path guarded from agent edits.
    pub lock: &'static str,
    /// A row the user marked.
    pub check: &'static str,
    /// Leads a count of deleted lines.
    pub minus: &'static str,
    /// Ends a git-ignored row; empty where its slant sets the row apart.
    pub ignored: &'static str,
    /// Marks an edit outside the session's project in the feed.
    pub outside: &'static str,
    /// An agent that waits for the user.
    pub asks: &'static str,
    /// Runs down beside the children of the cursor's folder.
    pub guide: &'static str,
    /// Runs down beside the children of every other open folder; empty where it could not be
    /// fainter than `guide`.
    pub line: &'static str,
    /// A subagent's first line, on its rail in the feed's gutter.
    pub rail_start: &'static str,
    /// Each later line of the subagent's.
    pub rail_call: &'static str,
    /// A line that is not the subagent's, where its rail runs past.
    pub rail_through: &'static str,
    /// The subagent's last line, once it is done.
    pub rail_end: &'static str,
    /// A scan still running.
    pub pending: &'static str,
    /// A truncated name.
    pub ellipsis: &'static str,
    /// Joins related words in a label.
    pub separator: &'static str,
    /// Points at something above what shows.
    pub above: &'static str,
    /// Points at something below what shows.
    pub below: &'static str,
    /// The enter key.
    pub enter: &'static str,
    /// Offers to limit a search to one folder.
    pub one_folder: &'static str,
    /// Every frame's edges and corners, and the rules.
    pub border: border::Set<'static>,
    /// Leads the header's branch name.
    pub branch: &'static str,
    /// Leads the header's commit when HEAD is detached.
    pub detached: &'static str,
    /// Commits ahead of the upstream.
    pub ahead: &'static str,
    /// Commits behind the upstream.
    pub behind: &'static str,
    /// Entries the repo has changed.
    pub changed: &'static str,
    /// A call that was denied.
    pub denied: &'static str,
    /// A call that failed.
    pub failed: &'static str,
    pub toggles: Toggles,
    pub corner: Corner,
    badges: Badges,
    kinds: Kinds,
    /// File name or extension, then its icon.
    file_types: &'static [(&'static str, &'static str)],
}

/// The icons of the footer's corner, beside `Glyphs::denied` and `Glyphs::failed`.
#[derive(Debug)]
pub struct Corner {
    /// The activity is open.
    pub open: &'static str,
    /// The activity is closed and the agent idle.
    pub closed: &'static str,
    pub working: &'static str,
    /// No agent can be heard.
    pub away: &'static str,
}

/// The header's toggle glyphs, one per state.
#[derive(Debug)]
pub struct Toggles {
    pub sort_name: &'static str,
    pub sort_git: &'static str,
    pub sort_modified: &'static str,
    /// Some folder is open, so a click collapses all.
    pub collapse_all: &'static str,
    /// No folder is open, so a click expands all.
    pub expand_all: &'static str,
    pub auto_collapse: Switch,
    pub preview: Switch,
    pub details: Switch,
}

/// An on/off toggle's glyphs.
#[derive(Debug)]
pub struct Switch {
    pub on: &'static str,
    pub off: &'static str,
}

#[derive(Debug)]
struct Badges {
    read: &'static str,
    edited: &'static str,
    created: &'static str,
    deleted: &'static str,
    committed: &'static str,
    pushed: &'static str,
}

#[derive(Debug)]
struct Kinds {
    search: &'static str,
    shell: &'static str,
    git: &'static str,
    other: &'static str,
}

impl Glyphs {
    /// What a call of `kind` draws while nothing more is known of it.
    #[must_use]
    pub fn kind(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::Read => self.badges.read,
            Kind::Write => self.badges.edited,
            Kind::Search => self.kinds.search,
            Kind::Shell => self.kinds.shell,
            Kind::Git => self.kinds.git,
            Kind::Other => self.kinds.other,
        }
    }

    #[must_use]
    pub fn badge(&self, badge: Badge) -> &'static str {
        match badge {
            Badge::Read => self.badges.read,
            Badge::Edited => self.badges.edited,
            Badge::Created => self.badges.created,
            Badge::Deleted => self.badges.deleted,
            Badge::Committed => self.badges.committed,
            Badge::Pushed => self.badges.pushed,
        }
    }

    /// The icon for a file name: exact name first, then extension, then `file`.
    #[must_use]
    pub fn file_icon(&self, name: &str) -> &'static str {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);

        self.lookup(name)
            .or_else(|| extension.and_then(|extension| self.lookup(extension)))
            .unwrap_or(self.file)
    }

    fn lookup(&self, key: &str) -> Option<&'static str> {
        self.file_types
            .iter()
            .find(|(candidate, _)| *candidate == key)
            .map(|(_, icon)| *icon)
    }
}

/// The right and the left half of a cell.
const HALF_BLOCKS: [&str; 2] = ["\u{2590}", "\u{258c}"];

static NERD: Glyphs = Glyphs {
    folder_closed: "\u{e5ff}",  // nf-custom-folder
    chevron_closed: "\u{eab6}", // nf-cod-chevron_right
    chevron_open: "\u{eab4}",   // nf-cod-chevron_down
    back: "\u{eab5}",           // nf-cod-chevron_left
    menu: "\u{f142}",           // nf-fa-ellipsis_v
    expand: "\u{eb4c}",         // nf-cod-screen_full
    restore: "\u{eb4d}",        // nf-cod-screen_normal
    file: "\u{f016}",           // nf-fa-file_o
    symlink: "\u{eaee}",        // nf-cod-file_symlink_file
    link_arrow: "\u{2192}",     // rightwards arrow
    instruction: "\u{f09d1}",   // nf-md-brain
    lock: "\u{f023}",           // nf-fa-lock
    check: "\u{f00c}",          // nf-fa-check
    minus: "\u{2212}",          // minus sign
    ignored: "",
    outside: "\u{f08e}",      // nf-fa-external_link
    asks: "\u{f0f3}",         // nf-fa-bell
    guide: "\u{2502}",        // box drawings light vertical
    line: "\u{2502}",         // box drawings light vertical
    rail_start: "\u{256d}",   // box drawings light arc down and right
    rail_call: "\u{251c}",    // box drawings light vertical and right
    rail_through: "\u{2502}", // box drawings light vertical
    rail_end: "\u{2570}",     // box drawings light arc up and right
    pending: "\u{2026}",      // horizontal ellipsis
    ellipsis: "\u{2026}",     // horizontal ellipsis
    separator: "\u{b7}",      // middle dot
    above: "\u{2191}",        // upwards arrow
    below: "\u{2193}",        // downwards arrow
    enter: "\u{21b5}",        // downwards arrow with corner leftwards
    one_folder: "\u{e5ff}",   // nf-custom-folder
    border: border::ROUNDED,
    pill: HALF_BLOCKS,
    branch: "\u{e0a0}",   // powerline branch
    detached: "\u{f417}", // nf-oct-git_commit
    ahead: "\u{21e1}",    // upwards dashed arrow
    behind: "\u{21e3}",   // downwards dashed arrow
    changed: "\u{b1}",    // plus-minus sign
    denied: "\u{f05e}",   // nf-fa-ban
    failed: "\u{ea87}",   // nf-cod-error
    toggles: Toggles {
        sort_name: "\u{f15d}",     // nf-fa-sort_alpha_asc
        sort_git: "\u{e725}",      // nf-dev-git_branch
        sort_modified: "\u{f017}", // nf-fa-clock_o
        collapse_all: "\u{eac5}",  // nf-cod-collapse_all
        expand_all: "\u{eb95}",    // nf-cod-expand_all
        auto_collapse: Switch {
            on: "\u{f13ab}",  // nf-md-timer
            off: "\u{f13ac}", // nf-md-timer_off
        },
        preview: Switch {
            on: "\u{ebf4}",  // nf-cod-layout_sidebar_right
            off: "\u{ec00}", // nf-cod-layout_sidebar_right_off
        },
        details: Switch {
            on: "\u{f02fc}",  // nf-md-information
            off: "\u{f178c}", // nf-md-information_off
        },
    },
    corner: Corner {
        open: "\u{ebf2}",    // nf-cod-layout_panel
        closed: "\u{ec01}",  // nf-cod-layout_panel_off
        working: "\u{eb31}", // nf-cod-pulse
        away: "\u{ead0}",    // nf-cod-debug_disconnect
    },
    badges: Badges {
        read: "\u{f06e}",      // nf-fa-eye
        edited: "\u{f040}",    // nf-fa-pencil
        created: "\u{f067}",   // nf-fa-plus
        deleted: "\u{f1f8}",   // nf-fa-trash
        committed: "\u{f417}", // nf-oct-git_commit
        pushed: "\u{f062}",    // nf-fa-arrow_up
    },
    kinds: Kinds {
        search: "\u{f002}", // nf-fa-search
        shell: "\u{f489}",  // nf-oct-terminal
        git: "\u{e725}",    // nf-dev-git_branch
        other: "\u{f013}",  // nf-fa-cog
    },
    file_types: &[
        ("Cargo.toml", "\u{e7a8}"), // nf-dev-rust
        ("Cargo.lock", "\u{e7a8}"), // nf-dev-rust
        (".gitignore", "\u{e702}"), // nf-dev-git
        ("Dockerfile", "\u{f308}"), // nf-linux-docker
        ("Makefile", "\u{e779}"),   // nf-dev-gnu
        ("LICENSE", "\u{e60a}"),    // nf-seti-license
        ("rs", "\u{e7a8}"),         // nf-dev-rust
        ("toml", "\u{e6b2}"),       // nf-custom-toml
        ("md", "\u{e73e}"),         // nf-dev-markdown
        ("json", "\u{e60b}"),       // nf-seti-json
        ("js", "\u{e74e}"),         // nf-dev-javascript
        ("ts", "\u{e628}"),         // nf-seti-typescript
        ("tsx", "\u{e7ba}"),        // nf-dev-react
        ("py", "\u{e73c}"),         // nf-dev-python
        ("go", "\u{e627}"),         // nf-seti-go
        ("sh", "\u{f489}"),         // nf-oct-terminal
        ("yml", "\u{e6a8}"),        // nf-seti-yml
        ("yaml", "\u{e6a8}"),       // nf-seti-yml
        ("lock", "\u{f023}"),       // nf-fa-lock
        ("png", "\u{f1c5}"),        // nf-fa-file_image_o
        ("jpg", "\u{f1c5}"),        // nf-fa-file_image_o
        ("gif", "\u{f1c5}"),        // nf-fa-file_image_o
        ("svg", "\u{f0721}"),       // nf-md-svg
        ("txt", "\u{f15c}"),        // nf-fa-file_text
    ],
};

static PLAIN: Glyphs = Glyphs {
    folder_closed: "\u{25b8}",  // black right-pointing small triangle
    chevron_closed: "\u{25b8}", // black right-pointing small triangle
    chevron_open: "\u{25be}",   // black down-pointing small triangle
    back: "\u{25c2}",           // black left-pointing small triangle
    menu: "\u{22ee}",           // vertical ellipsis
    expand: "\u{2922}",         // north east and south west arrow
    restore: "\u{2921}",        // north west and south east arrow
    file: "\u{b7}",             // middle dot
    symlink: "\u{21aa}",        // rightwards arrow with hook
    link_arrow: "\u{2192}",     // rightwards arrow
    instruction: "\u{2726}",    // black four pointed star
    lock: "\u{26bf}",           // squared key
    check: "\u{2713}",          // check mark
    minus: "\u{2212}",          // minus sign
    ignored: "",
    outside: "\u{2197}",      // north east arrow
    asks: "!",                // exclamation mark
    guide: "\u{2502}",        // box drawings light vertical
    line: "\u{2502}",         // box drawings light vertical
    rail_start: "\u{256d}",   // box drawings light arc down and right
    rail_call: "\u{251c}",    // box drawings light vertical and right
    rail_through: "\u{2502}", // box drawings light vertical
    rail_end: "\u{2570}",     // box drawings light arc up and right
    pending: "\u{2026}",      // horizontal ellipsis
    ellipsis: "\u{2026}",     // horizontal ellipsis
    separator: "\u{b7}",      // middle dot
    above: "\u{2191}",        // upwards arrow
    below: "\u{2193}",        // downwards arrow
    enter: "\u{21b5}",        // downwards arrow with corner leftwards
    one_folder: "dir",
    border: border::ROUNDED,
    pill: HALF_BLOCKS,
    branch: "\u{2387}", // alternative key symbol
    detached: "@",      // commercial at
    ahead: "\u{2191}",  // upwards arrow
    behind: "\u{2193}", // downwards arrow
    changed: "\u{b1}",  // plus-minus sign
    denied: "\u{2298}", // circled division slash
    failed: "\u{2717}", // ballot x
    toggles: Toggles {
        sort_name: "\u{2261}",     // identical to
        sort_git: "\u{2387}",      // alternative key symbol, a branch
        sort_modified: "\u{25f7}", // white circle with upper right quadrant, a clock
        collapse_all: "\u{229f}",  // squared minus
        expand_all: "\u{229e}",    // squared plus
        auto_collapse: Switch {
            on: "\u{29d7}",  // black hourglass
            off: "\u{29d6}", // white hourglass
        },
        preview: Switch {
            on: "\u{25e8}",  // square with right half black
            off: "\u{25eb}", // white square with vertical bisecting line
        },
        details: Switch {
            on: "\u{25a5}",  // square with vertical fill
            off: "\u{25a1}", // white square
        },
    },
    corner: Corner {
        open: "\u{25be}",    // black down-pointing small triangle
        closed: "\u{25b4}",  // black up-pointing small triangle
        working: "\u{2022}", // bullet
        away: "\u{25cb}",    // white circle
    },
    badges: Badges {
        read: "\u{25cb}",      // white circle
        edited: "\u{270e}",    // lower right pencil
        created: "+",          // plus sign
        deleted: "\u{2715}",   // multiplication x
        committed: "\u{25cf}", // black circle
        pushed: "\u{2191}",    // upwards arrow
    },
    kinds: Kinds {
        search: "\u{2315}", // telephone recorder, a magnifier
        shell: "\u{276f}",  // heavy right-pointing angle quotation mark, a prompt
        git: "\u{2387}",    // alternative key symbol, a branch
        other: "\u{2022}",  // bullet
    },
    file_types: &[],
};

static TEXT: Glyphs = Glyphs {
    folder_closed: "+",
    chevron_closed: "+",
    chevron_open: "-",
    back: "<",
    menu: ":",
    expand: "<>",
    restore: "><",
    pill: [" ", " "],
    file: ".",
    symlink: "@",
    link_arrow: "->",
    instruction: "*",
    lock: "#",
    check: "*",
    minus: "-",
    ignored: "!",
    outside: "!",
    asks: "!",
    guide: "|",
    line: "",
    rail_start: ",",
    rail_call: "+",
    rail_through: "|",
    rail_end: "`",
    pending: ".",
    ellipsis: "~",
    separator: "-",
    above: "^",
    below: "v",
    enter: "enter",
    one_folder: "dir",
    border: border::Set {
        top_left: "+",
        top_right: "+",
        bottom_left: "+",
        bottom_right: "+",
        vertical_left: "|",
        vertical_right: "|",
        horizontal_top: "-",
        horizontal_bottom: "-",
    },
    branch: "git",
    detached: "HEAD",
    ahead: "^",
    behind: "v",
    changed: "*",
    denied: "!",
    failed: "x",
    toggles: Toggles {
        sort_name: "N",
        sort_git: "G",
        sort_modified: "M",
        collapse_all: "-",
        expand_all: "+",
        auto_collapse: Switch { on: "A", off: "a" },
        preview: Switch { on: "P", off: "p" },
        details: Switch { on: "I", off: "i" },
    },
    corner: Corner {
        open: "v",
        closed: "^",
        working: "*",
        away: "-",
    },
    badges: Badges {
        read: "R",
        edited: "E",
        created: "N",
        deleted: "D",
        committed: "C",
        pushed: "P",
    },
    kinds: Kinds {
        search: "?",
        shell: "$",
        git: "@",
        other: "*",
    },
    file_types: &[],
};

/// The one accent colour beside the terminal's named palette.
pub const ACCENT: Color = Color::Cyan;
/// A folder's icon and name: the terminal's default text colour.
pub const FOLDER: Style = Style::new().fg(Color::Reset);
/// Text to read only when looked for, while [`Shades`] knows no colours.
pub const MUTED: Style = Style::new().fg(Color::DarkGray);
/// The fallback for a cursor row and the hovered toggle while [`Shades`] knows no colours.
pub const CURSOR_ROW: Style = Style::new().add_modifier(Modifier::REVERSED);
/// The border of the region the Move keys act on.
pub const ACTIVE_BORDER: Style = Style::new().fg(ACCENT);
/// The part of a list's text that its query matches.
pub const LIST_MATCH: Style = Style::new().fg(ACCENT).add_modifier(Modifier::UNDERLINED);
/// A search option that is on.
pub const OPTION_ON: Style = Style::new().fg(ACCENT);
/// An action's keys on the keys sheet.
pub const HELP_KEY: Style = Style::new().fg(ACCENT);
/// Text that reports a mistake, such as a regex that does not compile, and a call that
/// failed or was denied.
pub const ERROR: Style = Style::new().fg(Color::Red);
/// Text that flags something that may not work, such as an untested `OpenCode` version.
pub const WARNING: Style = Style::new().fg(Color::Yellow);

/// A diff's added lines.
pub const DIFF_ADDED: Style = Style::new().fg(Color::Green);
/// A diff's deleted lines.
pub const DIFF_DELETED: Style = Style::new().fg(Color::Red);
/// A diff's file path, above its hunks.
pub const DIFF_FILE: Style = Style::new().add_modifier(Modifier::BOLD);

/// An ANSI palette index as a colour: 0–7 as the named colours, the rest `Color::Indexed`.
#[must_use]
pub fn palette(index: u8) -> Color {
    match index {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        7 => Color::Gray,
        _ => Color::Indexed(index),
    }
}

/// Red, green and blue, 8 bits each.
pub type Rgb = [u8; 3];

/// What the terminal draws default text, its background and ANSI slots 0–15 in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalColours {
    pub foreground: Rgb,
    pub background: Rgb,
    pub slots: [Rgb; 16],
}

impl TerminalColours {
    fn is_light_on_dark(&self) -> bool {
        luminance(self.foreground) > luminance(self.background)
    }
}

/// What a row lies on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// The terminal's own background.
    #[default]
    Plain,
    /// The row under the pointer, and the cursor's row while the pane is out of focus.
    Hover,
    /// The cursor's row while the pane has the focus.
    Band,
    /// A row with its menu open.
    Open,
    /// The items of an open menu, raised above its row, and that row's button while it is lit.
    Menu,
    /// The item under the cursor of an open menu.
    Picked,
    /// A line a diff adds.
    Added,
    /// A line a diff removes.
    Removed,
}

/// How far each step of [`Ground::layers`] lies from a dark background toward the text colour, in
/// percent.
const STEPS_ON_DARK: [u16; 6] = [0, 7, 7, 10, 14, 24];
/// As [`STEPS_ON_DARK`], from a light background, where the same steps make a menu a heavy block.
const STEPS_ON_LIGHT: [u16; 6] = [0, 5, 7, 10, 12, 21];

/// The slots that tint no line, an added one and a removed one.
const TINTS: [Option<usize>; 3] = [None, Some(2), Some(1)];

/// How far a tint stands off what it lies on, as a contrast ratio.
const TINT_CONTRAST: f64 = 1.35;

impl Ground {
    #[cfg(test)]
    const ALL: [Self; 8] = [
        Self::Plain,
        Self::Hover,
        Self::Band,
        Self::Open,
        Self::Menu,
        Self::Picked,
        Self::Added,
        Self::Removed,
    ];

    /// Its places in [`STEPS`] and in [`TINTS`].
    const fn layers(self) -> (usize, usize) {
        match self {
            Self::Plain => (0, 0),
            Self::Open => (1, 0),
            Self::Hover => (2, 0),
            Self::Band => (3, 0),
            Self::Menu => (4, 0),
            Self::Picked => (5, 0),
            Self::Added => (0, 1),
            Self::Removed => (0, 2),
        }
    }
}

/// A grey between the terminal's background and its text colour, named for what draws in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Names and marks that need no emphasis.
    Rest,
    /// Counts, ages and other facts to read only when looked for.
    Quiet,
    /// Shapes that carry no text, such as a type icon or the guide of the cursor's folder.
    Faint,
    /// The lines beside what the open folders hold. Under 3:1, because the indent says the same.
    Line,
}

impl Ink {
    const ALL: [Self; 4] = [Self::Rest, Self::Quiet, Self::Faint, Self::Line];

    /// The least contrast the ink keeps with the ground under it.
    const fn contrast(self) -> f64 {
        match self {
            Self::Rest => 8.0,
            Self::Quiet => MIN_CONTRAST,
            Self::Faint => 3.0,
            Self::Line => 1.8,
        }
    }
}

/// The colours the companion works out itself, from the terminal's own and any slot overrides:
/// each [`Ground`], a diff's tints on each step too, and what every [`Ink`] and slot draws in on
/// it. The default knows no colours, and falls back to the slots alone.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Shades(Option<[[Shade; STEPS_ON_DARK.len()]; TINTS.len()]>);

/// The WCAG 2 AA contrast ratio for body text.
const MIN_CONTRAST: f64 = 4.5;

impl Shades {
    #[must_use]
    pub fn new(terminal: &TerminalColours) -> Self {
        let steps = if terminal.is_light_on_dark() {
            STEPS_ON_DARK
        } else {
            STEPS_ON_LIGHT
        };

        Self(Some(TINTS.map(|tint| {
            steps.map(|percent| Shade::new(terminal, percent, tint))
        })))
    }

    /// What `ink` draws in on the terminal's own background.
    #[must_use]
    pub fn ink(&self, ink: Ink) -> Color {
        match (self.0, ink) {
            (Some([[plain, ..], ..]), _) => Color::from(plain.inks[ink as usize]),
            (None, Ink::Rest) => Color::Reset,
            (None, Ink::Quiet | Ink::Faint | Ink::Line) => Color::DarkGray,
        }
    }

    /// How text of `colour`, as drawn on the plain ground, draws on `ground`: an ink keeps its
    /// own contrast there, and any other colour reads at 4.5:1. Never dim, which would take it
    /// back under. `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn on(&self, ground: Ground, colour: Color) -> Option<Style> {
        self.over(Ground::Plain, ground, colour)
    }

    /// As [`Shades::on`], where a diff's tint and a step toward the text colour both show, laid
    /// in either order.
    #[must_use]
    pub fn over(&self, under: Ground, ground: Ground, colour: Color) -> Option<Style> {
        let shade = self.shade(under, ground)?;
        let plain = self.shade(Ground::Plain, Ground::Plain)?;

        Some(
            Style::new()
                .fg(shade.text(colour, plain))
                .bg(Color::from(shade.ground))
                .remove_modifier(Modifier::DIM),
        )
    }

    /// The diff's tint in `background`, whatever it lies on, else [`Ground::Plain`].
    #[must_use]
    pub fn tint_of(&self, background: Color) -> Ground {
        let has = |tint: &Ground| {
            [Ground::Plain, Ground::Hover, Ground::Band]
                .into_iter()
                .filter_map(|under| self.shade(under, *tint))
                .any(|shade| Color::from(shade.ground) == background)
        };

        [Ground::Added, Ground::Removed]
            .into_iter()
            .find(has)
            .unwrap_or_default()
    }

    fn shade(&self, under: Ground, ground: Ground) -> Option<&Shade> {
        let ((low_step, low_tint), (step, tint)) = (under.layers(), ground.layers());

        Some(&self.0.as_ref()?[low_tint.max(tint)][low_step.max(step)])
    }

    /// How text of `colour` draws where it matches the search, on a row that lies on `ground`.
    /// `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn matched(&self, ground: Ground, colour: Color) -> Option<Style> {
        let plain = self.shade(Ground::Plain, Ground::Plain)?;
        let patch = self.shade(Ground::Plain, ground)?.match_patch;
        let text = match plain.text(colour, plain) {
            Color::Rgb(red, green, blue) => {
                Color::from(readable([red, green, blue], plain.text, patch))
            }
            indexed => indexed,
        };

        Some(
            Style::new()
                .fg(text)
                .bg(Color::from(patch))
                .add_modifier(Modifier::UNDERLINED),
        )
    }
}

/// How far a search match lies above its row's ground, in percent of the way to the text colour.
const MATCH_PERCENT: u16 = 18;

/// One ground, and the colours that read on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shade {
    ground: Rgb,
    /// What a search match on it lies on.
    match_patch: Rgb,
    text: Rgb,
    inks: [Rgb; Ink::ALL.len()],
    slots: [Rgb; 16],
}

impl Shade {
    fn new(terminal: &TerminalColours, percent: u16, tint: Option<usize>) -> Self {
        let laid = |percent| {
            let step = mix(terminal.background, terminal.foreground, percent);
            tint.map_or(step, |slot| tinted(step, terminal.slots[slot]))
        };
        let ground = laid(percent);
        let text = text_on(ground, terminal);

        Self {
            ground,
            match_patch: laid(percent + MATCH_PERCENT),
            text,
            inks: Ink::ALL.map(|ink| {
                let steps = (percent..=100).map(|percent| mix(terminal.background, text, percent));
                first_readable(steps, ground, ink.contrast()).unwrap_or(text)
            }),
            slots: terminal.slots.map(|slot| readable(slot, text, ground)),
        }
    }

    /// What text of `colour` draws in here. Indexed colours past 15 come back unchanged,
    /// because the terminal can redefine them and was not asked for them.
    fn text(&self, colour: Color, plain: &Self) -> Color {
        match colour {
            Color::Reset => Color::from(self.text),
            Color::Rgb(red, green, blue) => {
                let colour = [red, green, blue];
                let ink = plain.inks.iter().position(|&ink| ink == colour);
                Color::from(ink.map_or_else(
                    || readable(colour, self.text, self.ground),
                    |ink| self.inks[ink],
                ))
            }
            _ => slot(colour).map_or(colour, |slot| Color::from(self.slots[slot])),
        }
    }
}

/// The terminal's text colour, taken past itself where it would read worse on `ground` than on the
/// terminal's background, up to [`MIN_CONTRAST`].
fn text_on(ground: Rgb, terminal: &TerminalColours) -> Rgb {
    let [text, background] = [terminal.foreground, terminal.background];
    let least = contrast(text, background).min(MIN_CONTRAST);
    let furthest = if terminal.is_light_on_dark() {
        [0xff; 3]
    } else {
        [0; 3]
    };
    let steps = (0..=100).map(|percent| mix(text, furthest, percent));

    first_readable(steps, ground, least).unwrap_or(furthest)
}

/// `under`, moved toward `slot` until it stands off where it was; `slot` when no step does.
fn tinted(under: Rgb, slot: Rgb) -> Rgb {
    let steps = (0..=100).map(|percent| mix(under, slot, percent));
    first_readable(steps, under, TINT_CONTRAST).unwrap_or(slot)
}

/// The ANSI slot, 0–15, that `colour` names, if it names one.
fn slot(colour: Color) -> Option<usize> {
    Some(match colour {
        Color::Reset | Color::Rgb(..) | Color::Indexed(16..) => return None,
        Color::Indexed(index) => usize::from(index),
        Color::Black => 0,
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Gray => 7,
        Color::DarkGray => 8,
        Color::LightRed => 9,
        Color::LightGreen => 10,
        Color::LightYellow => 11,
        Color::LightBlue => 12,
        Color::LightMagenta => 13,
        Color::LightCyan => 14,
        Color::White => 15,
    })
}

/// How far each step moves a colour toward the text colour, in percent.
const STEP_PERCENT: usize = 2;

/// `colour`, moved toward `foreground` in 2% steps until it reads at 4.5:1 on `ground`;
/// `foreground` itself when no step does.
fn readable(colour: Rgb, foreground: Rgb, ground: Rgb) -> Rgb {
    let steps = (0..=100)
        .step_by(STEP_PERCENT)
        .map(|percent| mix(colour, foreground, percent));
    first_readable(steps, ground, MIN_CONTRAST).unwrap_or(foreground)
}

fn first_readable(mut steps: impl Iterator<Item = Rgb>, ground: Rgb, least: f64) -> Option<Rgb> {
    steps.find(|&step| contrast(step, ground) >= least)
}

/// The colour `percent` of the way from `from` to `to`.
fn mix(from: Rgb, to: Rgb, percent: u16) -> Rgb {
    std::array::from_fn(|channel| {
        let total = (100 - percent) * u16::from(from[channel]) + percent * u16::from(to[channel]);
        let (whole, rest) = (total / 100, total % 100);
        // Half to even, to match the colours EXC-2623 lists.
        let round_up = rest > 50 || (rest == 50 && whole % 2 == 1);

        u8::try_from(whole + u16::from(round_up)).expect("a mix of two bytes should fit in a byte")
    })
}

/// The WCAG 2 contrast ratio of two colours, from 1 to 21.
fn contrast(one: Rgb, other: Rgb) -> f64 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// WCAG 2 relative luminance, from 0 to 1.
fn luminance(colour: Rgb) -> f64 {
    let [red, green, blue] = colour.map(|channel| {
        let channel = f64::from(channel) / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// The colour a badge draws in, and a badged row's icon and name rest in. Committed and
/// pushed take the terminal's default text colour, so their glyphs tell them apart.
#[must_use]
pub fn badge_color(badge: Badge) -> Color {
    match badge {
        Badge::Read => Color::Blue,
        Badge::Edited => Color::Yellow,
        Badge::Created => Color::Green,
        Badge::Deleted => Color::Red,
        Badge::Committed | Badge::Pushed => Color::Reset,
    }
}

/// How long a ripple's light takes to cross an icon and name once.
pub const RIPPLE_PASS: Duration = Duration::from_secs(1);

/// How long a menu takes to open out of its row.
pub const MENU_OPENS: Duration = Duration::from_millis(180);

/// How much of its way open a menu has come `age` after it began, in thousandths: fast, then slower,
/// as `cubic-bezier(0.33, 1, 0.68, 1)` has it. A steeper curve is past half in one frame, which
/// reads as a jump.
#[must_use]
pub fn menu_opened(age: Duration) -> u64 {
    let spent = age.as_millis() * 1000 / MENU_OPENS.as_millis();
    let left = 1000 - u64::try_from(spent).unwrap_or(1000).min(1000);

    1000 - left.pow(3) / 1000_u64.pow(2)
}

/// The agent is working here now.
pub const WORKING: Color = Color::Cyan;

/// How long after the row above it a row of one commit starts to ripple, at most.
const CASCADE_STEP: Duration = Duration::from_millis(120);

/// How long after the first row of one commit the last starts to ripple, at most.
const CASCADE_SPREAD: Duration = Duration::from_millis(1_200);

/// How long after the row above it each of `rows` rows starts to ripple when one commit lights
/// them all.
#[must_use]
pub fn cascade_step(rows: usize) -> Duration {
    let gaps = u32::try_from(rows.saturating_sub(1)).unwrap_or(u32::MAX);

    CASCADE_STEP.min(CASCADE_SPREAD / gaps.max(1))
}

/// The colour a call's ripple runs in: its badge's colour, and [`WORKING`] for a call that
/// leaves none, such as a search, a shell command, or an edit that failed or was denied.
#[must_use]
pub fn ripple_color(badge: Option<Badge>) -> Color {
    badge.map_or(WORKING, badge_color)
}

/// A touched row's ripple at one moment. A light crosses its icon and name once a
/// [`RIPPLE_PASS`] from the call's start through the pass in progress when the call ends,
/// then once more to hand the name back when it rests in another colour. Nothing ripples
/// [`RIPPLE_CAP`] after the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ripple {
    /// [`ripple_color`] of the badge the call leaves.
    pub colour: Color,
    /// How long since the call first touched the row.
    pub age: Duration,
    /// How long the call ran before it ended; [`RIPPLE_CAP`] while it has no end.
    pub ran: Duration,
    /// The colour the name rests in after the ripple. A last pass hands the name back to it
    /// unless it is `colour`; `None` counts that pass whatever the name rests in.
    pub rest: Option<Color>,
}

impl Ripple {
    /// The ripple on a row its light reaches `delay` after the call's touch; `None` until then.
    #[must_use]
    pub fn after(self, delay: Duration) -> Option<Self> {
        let age = self.age.checked_sub(delay)?;
        Some(Self { age, ..self })
    }

    /// Whether any cell still lights at this moment.
    #[must_use]
    pub fn is_lit(&self) -> bool {
        self.age < RIPPLE_CAP && self.pass() < self.passes()
    }

    /// The style of cell `cell` of an icon and name `width` cells wide whose name starts at
    /// cell `name_at`. The light's head is two cells: a block of the colour on the name's
    /// letters, white on the icon and the space after it. A bold cell in the colour's bright
    /// variant, then a bold cell in the colour, sits either side, and the rest is bold in the
    /// colour. `None` where the cell keeps the row's own style: ahead of the light on the
    /// first pass, behind it on the last, and everywhere once the ripple ends.
    #[must_use]
    pub fn cell(&self, cell: u16, width: u16, name_at: u16) -> Option<Style> {
        if !self.is_lit() {
            return None;
        }
        let half_head = 1.0;
        let reach = half_head + 2.0;
        let centre = -reach + 2.0f32.mul_add(reach, f32::from(width)) * self.progress();
        let ahead = f32::from(cell) + 0.5 - centre;
        let past_head = ahead.abs() - half_head;

        let glow = match past_head {
            s if s < 0.0 && cell >= name_at => Glow::Block,
            s if s < 0.0 => Glow::White,
            s if s < 1.0 => Glow::Light,
            s if s < 2.0 => Glow::Bold,
            _ if self.pass() == 0 && ahead > 0.0 => return None,
            _ if self.pass() + 1 == self.passes() && ahead < 0.0 => return None,
            _ => Glow::Bold,
        };
        Some(glow_style(self.colour, glow))
    }

    fn pass(&self) -> u128 {
        self.age.as_millis() / RIPPLE_PASS.as_millis()
    }

    /// One pass per started [`RIPPLE_PASS`] the call ran, at least one, plus the hand-back.
    fn passes(&self) -> u128 {
        let ran = self.ran.clamp(RIPPLE_PASS, RIPPLE_CAP).as_millis();
        ran.div_ceil(RIPPLE_PASS.as_millis()) + u128::from(self.rest != Some(self.colour))
    }

    /// How far through its pass the light is, from 0 to 1.
    fn progress(&self) -> f32 {
        (self.age.as_secs_f32() % RIPPLE_PASS.as_secs_f32()) / RIPPLE_PASS.as_secs_f32()
    }
}

/// How bright one cell of a ripple is.
#[derive(Debug, Clone, Copy)]
enum Glow {
    Bold,
    /// The colour's bright variant.
    Light,
    White,
    /// A block of the colour: the cell in reverse video.
    Block,
}

fn glow_style(colour: Color, glow: Glow) -> Style {
    let style = Style::new()
        .add_modifier(Modifier::BOLD)
        .remove_modifier(Modifier::DIM);
    match glow {
        Glow::Bold => style.fg(colour),
        Glow::Light => style.fg(bright(colour)),
        Glow::White => style.fg(Color::White),
        Glow::Block => style.fg(colour).add_modifier(Modifier::REVERSED),
    }
}

/// The bright variant of a ripple colour; white for any other colour, such as the default
/// text colour.
fn bright(colour: Color) -> Color {
    match colour {
        Color::Red => Color::LightRed,
        Color::Green => Color::LightGreen,
        Color::Yellow => Color::LightYellow,
        Color::Blue => Color::LightBlue,
        Color::Cyan => Color::LightCyan,
        _ => Color::White,
    }
}

/// The porcelain letter for a git status, and its style.
#[must_use]
pub fn git_status_glyph(status: GitStatus) -> (&'static str, Style) {
    let (glyph, color) = match status {
        GitStatus::Conflicted => ("U", Color::Red),
        GitStatus::Modified => ("M", Color::Yellow),
        GitStatus::Added => ("A", Color::Green),
        GitStatus::Renamed => ("R", Color::Yellow),
        GitStatus::Deleted => ("D", Color::Red),
        GitStatus::Untracked => ("?", Color::Green),
        GitStatus::Ignored => ("!", Color::DarkGray),
    };
    (glyph, Style::new().fg(color))
}

#[cfg(test)]
mod tests {
    use ratatui::text::Span;

    use super::*;
    use crate::config::Config;

    const SETS: [GlyphSet; 3] = [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text];
    const BADGES: [Badge; 6] = [
        Badge::Read,
        Badge::Edited,
        Badge::Created,
        Badge::Deleted,
        Badge::Committed,
        Badge::Pushed,
    ];

    const KINDS: [Kind; 6] = [
        Kind::Read,
        Kind::Write,
        Kind::Search,
        Kind::Shell,
        Kind::Git,
        Kind::Other,
    ];

    fn assert_distinct<T: PartialEq + std::fmt::Debug>(items: &[T], context: &str) {
        for (i, item) in items.iter().enumerate() {
            assert!(!items[i + 1..].contains(item), "{context} repeats {item:?}");
        }
    }

    #[test]
    fn every_glyph_set_defines_six_distinct_kinds() {
        for set in SETS {
            let glyphs = set.glyphs();
            let kinds: Vec<&str> = KINDS.iter().map(|&kind| glyphs.kind(kind)).collect();
            assert!(kinds.iter().all(|kind| !kind.is_empty()), "{set:?}");
            assert_distinct(&kinds, &format!("{set:?}"));
        }
    }

    #[test]
    fn each_badge_takes_its_slot() {
        assert_eq!(badge_color(Badge::Read), Color::Blue);
        assert_eq!(badge_color(Badge::Edited), Color::Yellow);
        assert_eq!(badge_color(Badge::Created), Color::Green);
        assert_eq!(badge_color(Badge::Deleted), Color::Red);
        assert_eq!(badge_color(Badge::Committed), Color::Reset);
        assert_eq!(badge_color(Badge::Pushed), Color::Reset);
    }

    #[test]
    fn folders_and_renames_leave_blue() {
        assert_eq!(FOLDER.fg, Some(Color::Reset));
        assert_eq!(
            git_status_glyph(GitStatus::Renamed).1.fg,
            Some(Color::Yellow)
        );
    }

    #[test]
    fn every_tree_mark_is_one_cell_wide() {
        for set in SETS {
            let glyphs = set.glyphs();
            assert_ne!(glyphs.chevron_closed, glyphs.chevron_open, "{set:?}");
            for glyph in [
                glyphs.chevron_closed,
                glyphs.chevron_open,
                glyphs.menu,
                glyphs.check,
                glyphs.lock,
                glyphs.minus,
                glyphs.guide,
                glyphs.ellipsis,
            ] {
                assert_eq!(Span::raw(glyph).width(), 1, "{set:?} {glyph:?}");
            }
        }
    }

    fn theme(text: &str) -> Theme {
        Config::new(text).section().unwrap()
    }

    #[test]
    fn the_config_names_each_glyph_choice() {
        for (value, choice) in [
            ("nerd", GlyphChoice::Nerd),
            ("plain", GlyphChoice::Plain),
            ("text", GlyphChoice::Text),
            ("auto", GlyphChoice::Auto),
        ] {
            let text = format!("[theme]\nglyphs = \"{value}\"\n");
            assert_eq!(theme(&text).glyphs, choice);
        }
    }

    #[test]
    fn a_missing_glyph_choice_is_nerd() {
        assert_eq!(theme("").glyphs, GlyphChoice::Nerd);
        assert_eq!(theme("[theme]\n").glyphs, GlyphChoice::Nerd);
    }

    #[test]
    fn a_bad_glyph_choice_names_its_line() {
        let error = Config::new("[theme]\nglyphs = \"bogus\"\n")
            .section::<Theme>()
            .unwrap_err()
            .to_string();

        assert!(error.contains("line 2"), "{error}");
    }

    /// `[theme.palette]` holding `entries`.
    fn overrides(entries: &str) -> SlotOverrides {
        theme(&format!("[theme.palette]\n{entries}\n")).palette
    }

    #[test]
    fn each_palette_name_overrides_its_own_slot() {
        let names = [
            "black",
            "red",
            "green",
            "yellow",
            "blue",
            "magenta",
            "cyan",
            "white",
            "bright_black",
            "bright_red",
            "bright_green",
            "bright_yellow",
            "bright_blue",
            "bright_magenta",
            "bright_cyan",
            "bright_white",
        ];

        for (slot, name) in (0..).zip(names) {
            let overrides = overrides(&format!("{name} = \"#8bE9Fd\""));

            assert!(!overrides.is_empty(), "{name}");
            for index in 0..=16 {
                let colour = Color::Indexed(index);
                let drawn = if index == slot {
                    Color::Rgb(0x8b, 0xe9, 0xfd)
                } else {
                    colour
                };
                assert_eq!(overrides.colour(colour), drawn, "{name} on slot {index}");
            }
        }
    }

    #[test]
    fn an_empty_palette_overrides_nothing() {
        assert!(theme("").palette.is_empty());
        assert!(overrides("").is_empty());
    }

    #[test]
    fn a_bad_palette_entry_names_its_line() {
        for entry in [
            "pink = \"#ff0000\"",
            "red = \"ff0000\"",
            "red = \"#fff\"",
            "red = \"#ff00zz\"",
            "red = 16711680",
        ] {
            let error = Config::new(&format!("[theme.palette]\n{entry}\n"))
                .section::<Theme>()
                .unwrap_err()
                .to_string();

            assert!(error.contains("line 2"), "{entry}: {error}");
        }
    }

    #[test]
    fn an_override_draws_for_every_form_of_its_slot_only() {
        let overrides = overrides("white = \"#010203\"\nbright_black = \"#040506\"");

        for colour in [Color::Gray, Color::Indexed(7)] {
            assert_eq!(overrides.colour(colour), Color::Rgb(1, 2, 3));
        }
        for colour in [Color::DarkGray, Color::Indexed(8)] {
            assert_eq!(overrides.colour(colour), Color::Rgb(4, 5, 6));
        }
        for colour in [
            Color::Reset,
            Color::Rgb(7, 8, 9),
            Color::Indexed(16),
            Color::Indexed(255),
            Color::White,
        ] {
            assert_eq!(overrides.colour(colour), colour);
        }
    }

    #[test]
    fn overrides_replace_only_their_slots_of_the_terminals() {
        let terminal = van_helsing();
        let mut expected = terminal;
        expected.slots[6] = [1, 2, 3];

        assert_eq!(overrides("cyan = \"#010203\"").over(&terminal), expected);
    }

    /// An environment that holds only `vars`.
    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        |key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn a_named_glyph_set_ignores_the_environment() {
        let ascii_terminal = [("TERM", "dumb"), ("LC_ALL", "C")];

        for (choice, set) in [
            (GlyphChoice::Nerd, GlyphSet::Nerd),
            (GlyphChoice::Plain, GlyphSet::Plain),
            (GlyphChoice::Text, GlyphSet::Text),
        ] {
            assert_eq!(choice.resolve(env(&ascii_terminal)), set);
        }
    }

    #[test]
    fn auto_glyphs_follow_the_environment() {
        let auto = |vars: &[(&str, &str)]| GlyphChoice::Auto.resolve(env(vars));

        assert_eq!(auto(&[("TERM", "dumb"), ("LC_ALL", "C")]), GlyphSet::Text);
        assert_eq!(auto(&[("LC_ALL", "en_US.UTF-8")]), GlyphSet::Nerd);
    }

    fn detect(vars: &[(&str, &str)]) -> GlyphSet {
        GlyphSet::detect(env(vars))
    }

    #[test]
    fn detects_text_on_dumb_terminals_and_non_utf8_locales() {
        assert_eq!(detect(&[("TERM", "dumb")]), GlyphSet::Text);
        assert_eq!(detect(&[("TERM", "linux")]), GlyphSet::Text);
        assert_eq!(detect(&[("LANG", "C")]), GlyphSet::Text);
        assert_eq!(
            detect(&[("LC_ALL", "POSIX"), ("LANG", "en_US.UTF-8")]),
            GlyphSet::Text
        );
    }

    #[test]
    fn detects_nerd_on_utf8_terminals() {
        assert_eq!(detect(&[]), GlyphSet::Nerd);
        assert_eq!(
            detect(&[("TERM", "xterm-256color"), ("LANG", "en_US.UTF-8")]),
            GlyphSet::Nerd
        );
        assert_eq!(
            detect(&[("LC_ALL", ""), ("LANG", "en_US.utf8")]),
            GlyphSet::Nerd
        );
    }

    #[test]
    fn every_glyph_set_defines_six_distinct_badges() {
        for set in SETS {
            let glyphs = set.glyphs();
            let badges: Vec<&str> = BADGES.iter().map(|&badge| glyphs.badge(badge)).collect();
            assert!(badges.iter().all(|badge| !badge.is_empty()), "{set:?}");
            for (i, badge) in badges.iter().enumerate() {
                assert!(!badges[i + 1..].contains(badge), "{set:?} repeats {badge}");
            }
        }
    }

    fn toggle_glyphs(glyphs: &Glyphs) -> [&'static str; 11] {
        let toggles = &glyphs.toggles;
        [
            toggles.sort_name,
            toggles.sort_git,
            toggles.sort_modified,
            toggles.collapse_all,
            toggles.expand_all,
            toggles.auto_collapse.on,
            toggles.auto_collapse.off,
            toggles.preview.on,
            toggles.preview.off,
            toggles.details.on,
            toggles.details.off,
        ]
    }

    #[test]
    fn every_toggle_state_has_its_own_one_cell_glyph() {
        for set in SETS {
            let glyphs = toggle_glyphs(set.glyphs());
            assert_distinct(&glyphs, &format!("{set:?}"));
            for glyph in glyphs {
                assert_eq!(Span::raw(glyph).width(), 1, "{set:?} {glyph:?}");
            }
        }
    }

    #[test]
    fn the_outside_mark_is_one_cell_wide() {
        for set in SETS {
            assert_eq!(Span::raw(set.glyphs().outside).width(), 1, "{set:?}");
        }
    }

    #[test]
    fn text_glyphs_are_ascii() {
        let glyphs = GlyphSet::Text.glyphs();
        let mut all = vec![
            glyphs.folder_closed,
            glyphs.chevron_closed,
            glyphs.chevron_open,
            glyphs.check,
            glyphs.minus,
            glyphs.ignored,
            glyphs.file,
            glyphs.symlink,
            glyphs.link_arrow,
            glyphs.instruction,
            glyphs.lock,
            glyphs.outside,
            glyphs.menu,
            glyphs.expand,
            glyphs.restore,
            glyphs.guide,
            glyphs.rail_start,
            glyphs.rail_call,
            glyphs.rail_through,
            glyphs.rail_end,
            glyphs.pending,
            glyphs.ellipsis,
            glyphs.branch,
            glyphs.detached,
            glyphs.ahead,
            glyphs.behind,
        ];
        all.extend(BADGES.iter().map(|&badge| glyphs.badge(badge)));
        all.extend(KINDS.iter().map(|&kind| glyphs.kind(kind)));
        all.extend(toggle_glyphs(glyphs));
        all.extend(glyphs.file_types.iter().map(|(_, icon)| *icon));
        for glyph in all {
            assert!(glyph.is_ascii(), "{glyph:?}");
        }
    }

    #[test]
    fn palette_names_the_basic_colours_and_indexes_the_rest() {
        assert_eq!(palette(1), Color::Red);
        assert_eq!(palette(7), Color::Gray);
        assert_eq!(palette(9), Color::Indexed(9));
    }

    fn rgb(hex: u32) -> Rgb {
        let [_, red, green, blue] = hex.to_be_bytes();
        [red, green, blue]
    }

    #[track_caller]
    fn channels(colour: Color) -> Rgb {
        let Color::Rgb(red, green, blue) = colour else {
            panic!("{colour:?} should be a true colour");
        };

        [red, green, blue]
    }

    fn van_helsing() -> TerminalColours {
        TerminalColours {
            foreground: rgb(0xf8_f8f2),
            background: rgb(0x0b_0d0f),
            slots: [
                0x22_212c, 0xff_9580, 0x8a_ff80, 0xff_ff80, 0x95_80ff, 0xff_80bf, 0x80_ffea,
                0xf8_f8f2, 0x70_8ca9, 0xff_aa99, 0xa2_ff99, 0xff_ff99, 0xaa_99ff, 0xff_99cc,
                0x99_ffee, 0xff_ffff,
            ]
            .map(rgb),
        }
    }

    fn alucard() -> TerminalColours {
        TerminalColours {
            foreground: rgb(0x1f_1f1f),
            background: rgb(0xf7_f5f2),
            slots: [
                0xf7_f5f2, 0xde_121d, 0x14_710a, 0xc0_25ba, 0x77_4cfb, 0xc7_0f6f, 0x0c_77a7,
                0x1f_1f1f, 0x63_5d97, 0xf8_1622, 0x19_8d0c, 0xdb_44d3, 0x86_6efc, 0xe4_1380,
                0x11_8dc5, 0x2c_2b31,
            ]
            .map(rgb),
        }
    }

    /// The foreground and background `colour` draws in on `ground`.
    fn on(shades: &Shades, ground: Ground, colour: Color) -> (Color, Color) {
        let style = shades.on(ground, colour).unwrap();
        (style.fg.unwrap(), style.bg.unwrap())
    }

    #[test]
    fn each_ground_and_ink_steps_from_the_background_to_the_text() {
        let van_helsing_steps = [
            (
                Ground::Plain,
                0x0b_0d0f,
                [0xa7_a8a5, 0x7a_7b7a, 0x5e_5f5e, 0x3d_3e3f],
            ),
            (
                Ground::Hover,
                0x1c_1d1f,
                [0xb3_b4b0, 0x84_8583, 0x67_6968, 0x46_4848],
            ),
            (
                Ground::Band,
                0x23_2426,
                [0xba_bbb7, 0x8b_8c8a, 0x6f_706e, 0x4b_4c4c],
            ),
            (
                Ground::Open,
                0x1c_1d1f,
                [0xb3_b4b0, 0x84_8583, 0x67_6968, 0x46_4848],
            ),
            (
                Ground::Menu,
                0x2c_2e2f,
                [0xc6_c7c2, 0x94_9593, 0x76_7775, 0x54_5655],
            ),
            (
                Ground::Picked,
                0x44_4545,
                [0xec_ece7, 0xb1_b2ae, 0x90_918e, 0x6c_6d6c],
            ),
        ];
        let alucard_steps = [
            (
                Ground::Plain,
                0xf7_f5f2,
                [0x4a_4a49, 0x71_706f, 0x8f_8e8d, 0xb8_b7b5],
            ),
            (
                Ground::Hover,
                0xe8_e6e3,
                [0x42_4141, 0x66_6665, 0x82_8180, 0xae_acaa],
            ),
            (
                Ground::Band,
                0xe1_e0dd,
                [0x3d_3d3d, 0x64_6363, 0x80_7f7e, 0xa7_a6a4],
            ),
            (
                Ground::Open,
                0xec_eae7,
                [0x44_4343, 0x68_6867, 0x87_8684, 0xb0_aeac],
            ),
            (
                Ground::Menu,
                0xdd_dbd9,
                [0x3b_3b3a, 0x60_5f5e, 0x7c_7b7a, 0xa5_a4a2],
            ),
            (
                Ground::Picked,
                0xca_c8c6,
                [0x2e_2e2e, 0x55_5454, 0x6f_6e6d, 0x94_9391],
            ),
        ];

        for (terminal, steps) in [
            (van_helsing(), van_helsing_steps),
            (alucard(), alucard_steps),
        ] {
            let shades = Shades::new(&terminal);
            for (ground, background, inks) in steps {
                for (ink, hex) in Ink::ALL.into_iter().zip(inks) {
                    assert_eq!(
                        on(&shades, ground, shades.ink(ink)),
                        (Color::from(rgb(hex)), Color::from(rgb(background))),
                        "{ink:?} on {ground:?}"
                    );
                }
            }
        }
    }

    /// The colour of `ground` laid over `under`.
    fn laid(shades: &Shades, under: Ground, ground: Ground) -> Rgb {
        channels(
            shades
                .over(under, ground, Color::Reset)
                .unwrap()
                .bg
                .unwrap(),
        )
    }

    #[test]
    fn a_changed_line_stands_off_whatever_it_lies_on_and_every_slot_reads_on_it() {
        for terminal in [van_helsing(), alucard()] {
            let shades = Shades::new(&terminal);
            for under in [Ground::Plain, Ground::Hover, Ground::Band] {
                for tint in [Ground::Added, Ground::Removed] {
                    let ground = laid(&shades, under, tint);
                    let stands_off = contrast(ground, laid(&shades, under, Ground::Plain));

                    assert!(
                        (1.35..1.39).contains(&stands_off),
                        "{tint:?} on {under:?}: {stands_off}"
                    );
                    for slot in 0..16 {
                        let style = shades.over(under, tint, Color::Indexed(slot)).unwrap();
                        assert!(
                            contrast(channels(style.fg.unwrap()), ground) >= MIN_CONTRAST,
                            "slot {slot} on {tint:?} on {under:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_band_steps_as_far_on_a_changed_line_as_on_any_other() {
        for terminal in [van_helsing(), alucard()] {
            let shades = Shades::new(&terminal);
            let step = |line| {
                contrast(
                    laid(&shades, line, Ground::Band),
                    laid(&shades, line, Ground::Plain),
                )
            };

            for tint in [Ground::Added, Ground::Removed] {
                let difference = step(tint) - step(Ground::Plain);
                assert!(difference.abs() < 0.03, "{tint:?}: {difference}");
            }
        }
    }

    #[test]
    fn a_row_its_menu_and_the_picked_item_each_stand_off_the_last() {
        for terminal in [van_helsing(), alucard()] {
            let shades = Shades::new(&terminal);
            let ground = |ground| laid(&shades, Ground::Plain, ground);
            let [row, menu, picked] = [Ground::Open, Ground::Menu, Ground::Picked].map(ground);

            assert!(contrast(row, terminal.background) >= 1.09);
            assert!(contrast(menu, row) >= 1.12);
            assert!(contrast(picked, menu) >= 1.2);
        }
    }

    #[test]
    fn text_reads_as_well_on_every_ground_as_on_the_background() {
        let solarized_dark = (rgb(0x83_9496), rgb(0x00_2b36));
        let solarized_light = (rgb(0x65_7b83), rgb(0xfd_f6e3));

        for (foreground, background) in [solarized_dark, solarized_light] {
            let shades = Shades::new(&TerminalColours {
                foreground,
                background,
                slots: [foreground; 16],
            });
            let least = contrast(foreground, background).min(MIN_CONTRAST);

            for ground in Ground::ALL {
                for colour in [Color::Reset, Color::Yellow, shades.ink(Ink::Rest)] {
                    let (text, under) = on(&shades, ground, colour);
                    let reads = contrast(channels(text), channels(under));
                    assert!(reads >= least, "{colour:?} on {ground:?}: {reads}");
                }
            }
        }
    }

    #[test]
    fn a_ground_is_known_by_its_tint_under_any_step() {
        let shades = Shades::new(&van_helsing());

        for tint in [Ground::Added, Ground::Removed, Ground::Plain] {
            for step in [Ground::Plain, Ground::Hover, Ground::Band] {
                let background = Color::from(laid(&shades, tint, step));
                assert_eq!(shades.tint_of(background), tint, "{step:?} on {tint:?}");
            }
        }
        assert_eq!(shades.tint_of(Color::Reset), Ground::Plain);
        assert_eq!(Shades::default().tint_of(Color::Reset), Ground::Plain);
    }

    #[test]
    fn a_match_reads_on_a_patch_that_stands_off_its_ground() {
        for terminal in [van_helsing(), alucard()] {
            let shades = Shades::new(&terminal);
            for ground in Ground::ALL {
                for colour in [Color::Reset, Color::Red, Color::Yellow, Color::Blue] {
                    let style = shades.matched(ground, colour).unwrap();
                    let patch = channels(style.bg.unwrap());
                    let (_, ground_colour) = on(&shades, ground, colour);

                    assert!(
                        contrast(channels(style.fg.unwrap()), patch) >= MIN_CONTRAST,
                        "{colour:?} on {ground:?}"
                    );
                    assert!(contrast(patch, channels(ground_colour)) > 1.3, "{ground:?}");
                }
            }
        }
    }

    #[test]
    fn unknown_colours_fall_back_to_the_slots() {
        let shades = Shades::default();

        assert_eq!(shades.ink(Ink::Rest), Color::Reset);
        assert_eq!(shades.ink(Ink::Quiet), Color::DarkGray);
        assert_eq!(shades.ink(Ink::Faint), Color::DarkGray);
        assert_eq!(shades.on(Ground::Band, Color::Red), None);
        assert_eq!(shades.matched(Ground::Band, Color::Red), None);
    }

    #[test]
    fn each_slot_steps_until_it_reads_on_the_band() {
        let on_van_helsing = [
            0x8d_8c8f, 0xff_9580, 0x8a_ff80, 0xff_ff80, 0x95_80ff, 0xff_80bf, 0x80_ffea, 0xf8_f8f2,
            0x73_8eaa, 0xff_aa99, 0xa2_ff99, 0xff_ff99, 0xaa_99ff, 0xff_99cc, 0x99_ffee, 0xff_ffff,
        ];
        let on_alucard = [
            0x64_6363, 0xc3_141d, 0x14_710a, 0xa9_24a4, 0x6b_46dc, 0xc0_106c, 0x0f_6991, 0x1f_1f1f,
            0x62_5c95, 0xc4_1821, 0x1a_7311, 0x9f_3899, 0x65_55b5, 0xbd_156d, 0x15_6a90, 0x2c_2b31,
        ];

        for (terminal, stepped) in [(van_helsing(), on_van_helsing), (alucard(), on_alucard)] {
            let shades = Shades::new(&terminal);
            for (slot, hex) in (0..).zip(stepped) {
                let (text, _) = on(&shades, Ground::Band, Color::Indexed(slot));
                assert_eq!(text, Color::from(rgb(hex)), "slot {slot}");
            }
        }
    }

    #[test]
    fn a_colour_that_never_reads_stops_at_the_foreground() {
        let shades = Shades::new(&TerminalColours {
            foreground: rgb(0x70_7070),
            background: rgb(0x20_2020),
            slots: [rgb(0x30_3030); 16],
        });

        let stopped = (Color::from(rgb(0x70_7070)), Color::from(rgb(0x20_2020)));
        assert_eq!(on(&shades, Ground::Plain, Color::Indexed(4)), stopped);
        assert_eq!(on(&shades, Ground::Plain, shades.ink(Ink::Rest)), stopped);
    }

    #[test]
    fn every_form_of_a_colour_maps_onto_a_ground() {
        let named = [
            Color::Black,
            Color::Red,
            Color::Green,
            Color::Yellow,
            Color::Blue,
            Color::Magenta,
            Color::Cyan,
            Color::Gray,
            Color::DarkGray,
            Color::LightRed,
            Color::LightGreen,
            Color::LightYellow,
            Color::LightBlue,
            Color::LightMagenta,
            Color::LightCyan,
            Color::White,
        ];
        let shades = Shades::new(&van_helsing());
        let text = |colour| on(&shades, Ground::Band, colour).0;

        for (slot, colour) in (0..).zip(named) {
            assert_eq!(text(colour), text(Color::Indexed(slot)), "{colour:?}");
        }
        assert_eq!(text(Color::Reset), Color::from(rgb(0xf8_f8f2)));
        assert_eq!(
            text(Color::Rgb(0x70, 0x8c, 0xa9)),
            Color::from(rgb(0x73_8eaa))
        );
        assert_ne!(text(Color::Rgb(0, 0, 0)), Color::Rgb(0, 0, 0));
        assert_eq!(text(Color::Indexed(208)), Color::Indexed(208));
    }

    #[test]
    fn unknown_file_types_fall_back_to_the_file_icon() {
        for set in SETS {
            let glyphs = set.glyphs();
            assert_eq!(glyphs.file_icon("x.unknownext"), glyphs.file);
            assert_eq!(glyphs.file_icon("noext"), glyphs.file);
        }
        let nerd = GlyphSet::Nerd.glyphs();
        assert_ne!(nerd.file_icon("main.rs"), nerd.file);
    }

    fn ripple(age_ms: u64, ran_ms: u64, rest: Option<Color>) -> Ripple {
        Ripple {
            colour: Color::Yellow,
            age: Duration::from_millis(age_ms),
            ran: Duration::from_millis(ran_ms),
            rest,
        }
    }

    /// The last moment a ripple lights, in milliseconds since its start.
    fn last_lit(ran_ms: u64, rest: Option<Color>) -> u64 {
        let ms = (0..=cap_ms())
            .rev()
            .find(|&ms| ripple(ms, ran_ms, rest).is_lit())
            .expect("a ripple should light at its start");
        assert!(!ripple(ms + 1, ran_ms, rest).is_lit());
        ms
    }

    const WIDTH: u16 = 11;
    const NAME_AT: u16 = 2;

    fn cells(ripple: &Ripple) -> Vec<Option<Style>> {
        (0..WIDTH)
            .map(|cell| ripple.cell(cell, WIDTH, NAME_AT))
            .collect()
    }

    fn bold(colour: Color) -> Style {
        Style::new()
            .fg(colour)
            .add_modifier(Modifier::BOLD)
            .remove_modifier(Modifier::DIM)
    }

    fn cap_ms() -> u64 {
        u64::try_from(RIPPLE_CAP.as_millis()).expect("the ripple cap should fit in u64 ms")
    }

    #[test]
    fn ripple_color_takes_the_badge_colour_or_working() {
        for badge in BADGES {
            assert_eq!(ripple_color(Some(badge)), badge_color(badge), "{badge:?}");
        }
        assert_eq!(ripple_color(None), WORKING);
    }

    #[test]
    fn a_four_second_call_ripples_to_the_end_of_its_pass() {
        let rest = Some(Color::Yellow);
        assert_eq!(last_lit(4_000, rest), 3_999);
        assert_eq!(last_lit(4_200, rest), 4_999);
    }

    #[test]
    fn a_tenth_of_a_second_call_ripples_one_pass() {
        assert_eq!(last_lit(100, Some(Color::Yellow)), 999);
    }

    #[test]
    fn a_ripple_hands_back_in_one_more_pass() {
        for rest in [Some(Color::Blue), None] {
            assert_eq!(last_lit(4_000, rest), 4_999, "{rest:?}");
            assert_eq!(last_lit(4_200, rest), 5_999, "{rest:?}");
            assert_eq!(last_lit(100, rest), 1_999, "{rest:?}");
        }
    }

    #[test]
    fn nothing_ripples_past_the_ripple_cap() {
        let cap = cap_ms();
        assert!(ripple(cap - 1, cap, None).is_lit());
        assert!(!ripple(cap, cap, None).is_lit());
    }

    #[test]
    fn the_head_is_a_block_on_the_name_and_white_on_the_icon() {
        let cap = cap_ms();
        let block = Some(bold(Color::Yellow).add_modifier(Modifier::REVERSED));
        let light = Some(bold(Color::LightYellow));
        let white = Some(bold(Color::White));
        let body = Some(bold(Color::Yellow));

        assert_eq!(
            cells(&ripple(550, cap, None)),
            [
                body, body, body, body, light, block, block, light, body, None, None
            ]
        );

        let early = cells(&ripple(235, cap, None));
        assert_eq!(early[..2], [white, white]);
    }

    #[test]
    fn the_last_pass_hands_each_letter_back() {
        let cap = cap_ms();
        let last = cells(&ripple(550, 100, Some(Color::Yellow)));
        assert_eq!(last[..3], [None, None, None]);

        let middle = cells(&ripple(1_550, cap, None));
        assert!(middle.iter().all(|style| style.is_some_and(|style| style
            .add_modifier
            .contains(Modifier::BOLD))));
    }

    #[test]
    fn no_cell_is_dimmed_while_it_ripples() {
        let cap = cap_ms();
        for age in (0..3_000).step_by(50) {
            for style in cells(&ripple(age, cap, None)).into_iter().flatten() {
                assert!(!style.add_modifier.contains(Modifier::DIM));
                assert!(style.sub_modifier.contains(Modifier::DIM));
            }
        }
    }
}

//! Every colour, style, glyph and animation timing a view draws comes from here.

pub mod flight;
pub mod shimmer;
pub mod signs;
pub use shimmer::Light;

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use agent_filetree_core::{Badge, Kind};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;
use serde::Deserialize;

use self::signs::{Sign, ToolSigns};
use crate::config::Section;
use crate::tree::GitStatus;

/// `[theme]`: the glyph set views draw with, the colours that replace the terminal's, and the signs
/// of the user's own tools.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub glyphs: GlyphChoice,
    pub palette: SlotOverrides,
    pub tools: ToolSigns,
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
    /// A closed folder in the tree, and any folder in a list.
    pub folder_closed: &'static str,
    /// An open folder in the tree.
    pub folder_open: &'static str,
    /// Goes back from a page.
    pub back: &'static str,
    /// Opens a row's menu. Upright, because a cut name has the dots that lie down.
    pub menu: &'static str,
    /// Shows an open file across the window.
    pub expand: &'static str,
    /// Puts the panes back after `expand`.
    pub restore: &'static str,
    /// The generic file icon, and the fallback for unknown file types.
    pub file: &'static str,
    pub symlink: &'static str,
    /// Sits between a symlink's name and its link text, and between two sort orders in a hint.
    pub link_arrow: &'static str,
    /// Marks an instruction file the agent loads.
    pub instruction: &'static str,
    /// A row the user marked, and a file they have reviewed.
    pub check: &'static str,
    /// A review's comment that goes to the agent when the user submits.
    pub comment: &'static str,
    /// A review's comment that waits to be saved.
    pub draft: &'static str,
    /// Leads a count of deleted lines.
    pub minus: &'static str,
    /// Ends a git-ignored row; empty where its slant sets the row apart.
    pub ignored: &'static str,
    /// Marks an edit outside the session's project in the feed.
    pub outside: &'static str,
    /// An agent that waits for the user.
    pub asks: &'static str,
    /// The part of a cell left blank where a row's ground starts, left of its text. Drawn in reverse
    /// video, because few fonts have the block that fills the rest. Empty where no glyph fills one.
    pub ground_start: &'static str,
    /// The part of a cell that ends a row's ground, right of its text; empty where no glyph fills
    /// one.
    pub ground_end: &'static str,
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
    /// Names of programs, tools and MCP servers, then the sign they share. A tool with none shows
    /// what its call does.
    tools: &'static [(&'static [&'static str], Sign<'static>)],
    /// File name or extension, then its icon and the colour that icon rests in. Never red, which
    /// says trouble. `docs/config.md` lists the types each slot colours; keep the two in step.
    file_types: &'static [(&'static str, &'static str, Color)],
}

/// The icons of the footer's corner, beside `Glyphs::failed`.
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

    /// The icon for a file name, and its colour: exact name first, then extension, then `file`.
    #[must_use]
    pub fn file_icon(&self, name: &str) -> (&'static str, Color) {
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);

        self.lookup(name)
            .or_else(|| extension.and_then(|extension| self.lookup(extension)))
            .unwrap_or((self.file, Color::Reset))
    }

    fn lookup(&self, key: &str) -> Option<(&'static str, Color)> {
        self.file_types
            .iter()
            .find(|(candidate, ..)| *candidate == key)
            .map(|&(_, icon, colour)| (icon, colour))
    }
}

/// The sign of a tool whose calls take the colour of what they do.
const fn sign(icon: &str) -> Sign<'_> {
    Sign { icon, colour: None }
}

/// The sign of a tool with a colour of its own.
const fn coloured(icon: &str, colour: Color) -> Sign<'_> {
    Sign {
        icon,
        colour: Some(colour),
    }
}

static NERD: Glyphs = Glyphs {
    folder_closed: "\u{f07b}", // nf-fa-folder
    folder_open: "\u{f07c}",   // nf-fa-folder_open
    back: "\u{eab5}",          // nf-cod-chevron_left
    menu: "\u{f142}",          // nf-fa-ellipsis_v
    expand: "\u{eb4c}",        // nf-cod-screen_full
    restore: "\u{eb4d}",       // nf-cod-screen_normal
    file: "\u{f016}",          // nf-fa-file_o
    symlink: "\u{eaee}",       // nf-cod-file_symlink_file
    link_arrow: "\u{2192}",    // rightwards arrow
    instruction: "\u{f09d1}",  // nf-md-brain
    check: "\u{f00c}",         // nf-fa-check
    comment: "\u{f0369}",      // nf-md-message_text
    draft: "\u{f036a}",        // nf-md-message_text_outline
    minus: "\u{2212}",         // minus sign
    ignored: "",
    outside: "\u{f08e}",      // nf-fa-external_link
    asks: "\u{f0f3}",         // nf-fa-bell
    ground_start: "\u{258e}", // left one quarter block
    ground_end: "\u{258a}",   // left three quarters block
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
    one_folder: "\u{f07b}",   // nf-fa-folder
    border: border::ROUNDED,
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
        git: "\u{e702}",    // nf-dev-git
        other: "\u{f013}",  // nf-fa-cog
    },
    tools: &[
        // nf-fa-search
        (
            &["rg", "grep", "egrep", "fgrep", "ag", "Grep"],
            sign("\u{f002}"),
        ),
        // nf-md-folder_search
        (
            &["ls", "find", "fd", "tree", "eza", "Glob", "glob"],
            sign("\u{f0968}"),
        ),
        // nf-md-regex
        (&["sed", "awk", "gawk", "perl"], sign("\u{f0451}")),
        // nf-md-code_json
        (&["jq", "yq"], sign("\u{f0626}")),
        // nf-md-graph_outline
        (&["codegraph"], sign("\u{f104a}")),
        // nf-dev-git
        (&["git"], coloured("\u{e702}", Color::Reset)),
        // nf-fa-github
        (&["gh"], coloured("\u{f09b}", Color::Reset)),
        // nf-cod-split_horizontal
        (&["rex"], coloured("\u{eb56}", Color::Magenta)),
        // nf-dev-rust
        (&["cargo", "rustc", "rustfmt", "rustup"], sign("\u{e7a8}")),
        // nf-dev-python
        (
            &["python", "python3", "uv", "uvx", "pytest", "ruff"],
            sign("\u{e73c}"),
        ),
        // nf-dev-nodejs_small
        (
            &["node", "npm", "npx", "pnpm", "yarn", "bun", "bunx", "deno"],
            sign("\u{e718}"),
        ),
        // nf-seti-go
        (&["go", "gofmt"], sign("\u{e627}")),
        // nf-fa-globe
        (
            &[
                "curl",
                "wget",
                "WebFetch",
                "WebSearch",
                "webfetch",
                "websearch",
            ],
            sign("\u{f0ac}"),
        ),
        // nf-md-robot
        (&["Agent", "Task", "task"], sign("\u{f06a9}")),
        // nf-fa-magic
        (&["Skill", "skill"], sign("\u{f0d0}")),
    ],
    file_types: &[
        ("Cargo.toml", "\u{e7a8}", Color::Magenta), // nf-dev-rust
        ("Cargo.lock", "\u{e7a8}", Color::Magenta), // nf-dev-rust
        (".gitignore", "\u{e702}", Color::Reset),   // nf-dev-git
        ("Dockerfile", "\u{f308}", Color::Blue),    // nf-linux-docker
        ("Makefile", "\u{e779}", Color::Reset),     // nf-dev-gnu
        ("LICENSE", "\u{e60a}", Color::Yellow),     // nf-seti-license
        ("rs", "\u{e7a8}", Color::Magenta),         // nf-dev-rust
        ("toml", "\u{e6b2}", Color::Cyan),          // nf-custom-toml
        ("md", "\u{e73e}", Color::Blue),            // nf-dev-markdown
        ("json", "\u{e60b}", Color::Yellow),        // nf-seti-json
        ("js", "\u{e74e}", Color::Yellow),          // nf-dev-javascript
        ("ts", "\u{e628}", Color::Blue),            // nf-seti-typescript
        ("tsx", "\u{e7ba}", Color::Cyan),           // nf-dev-react
        ("py", "\u{e73c}", Color::Blue),            // nf-dev-python
        ("go", "\u{e627}", Color::Cyan),            // nf-seti-go
        ("sh", "\u{f489}", Color::Green),           // nf-oct-terminal
        ("yml", "\u{e6a8}", Color::Cyan),           // nf-seti-yml
        ("yaml", "\u{e6a8}", Color::Cyan),          // nf-seti-yml
        ("lock", "\u{f023}", Color::Reset),         // nf-fa-lock
        ("png", "\u{f1c5}", Color::Magenta),        // nf-fa-file_image_o
        ("jpg", "\u{f1c5}", Color::Magenta),        // nf-fa-file_image_o
        ("gif", "\u{f1c5}", Color::Magenta),        // nf-fa-file_image_o
        ("svg", "\u{f0721}", Color::Magenta),       // nf-md-svg
        ("txt", "\u{f15c}", Color::Reset),          // nf-fa-file_text
    ],
};

static PLAIN: Glyphs = Glyphs {
    folder_closed: "\u{25b8}", // black right-pointing small triangle
    folder_open: "\u{25be}",   // black down-pointing small triangle
    back: "\u{25c2}",          // black left-pointing small triangle
    menu: "\u{22ee}",          // vertical ellipsis
    expand: "\u{2922}",        // north east and south west arrow
    restore: "\u{2921}",       // north west and south east arrow
    file: "\u{b7}",            // middle dot
    symlink: "\u{21aa}",       // rightwards arrow with hook
    link_arrow: "\u{2192}",    // rightwards arrow
    instruction: "\u{2726}",   // black four pointed star
    check: "\u{2713}",         // check mark
    comment: "\u{25a0}",       // black square
    draft: "\u{25a1}",         // white square
    minus: "\u{2212}",         // minus sign
    ignored: "",
    outside: "\u{2197}",      // north east arrow
    asks: "!",                // exclamation mark
    ground_start: "\u{258e}", // left one quarter block
    ground_end: "\u{258a}",   // left three quarters block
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
    tools: &[],
    file_types: &[],
};

static TEXT: Glyphs = Glyphs {
    folder_closed: "+",
    folder_open: "-",
    back: "<",
    menu: ":",
    expand: "<>",
    restore: "><",
    file: ".",
    symlink: "@",
    link_arrow: "->",
    instruction: "*",
    check: "*",
    comment: "#",
    draft: "~",
    minus: "-",
    ignored: "!",
    outside: "!",
    asks: "!",
    ground_start: "",
    ground_end: "",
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
    tools: &[],
    file_types: &[],
};

/// The cells an icon and the blank after it take.
pub const ICON_WIDTH: u16 = 2;

/// The one accent colour beside the terminal's named palette.
pub const ACCENT: Color = Color::Cyan;
/// A folder's icon.
pub const FOLDER: Color = Color::Blue;
/// A symlink's icon.
pub const SYMLINK: Color = Color::Cyan;
/// The icon of an instruction file the agent loads.
pub const INSTRUCTION: Color = Color::Magenta;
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
    /// The row under the pointer, a marked row, a peek, and the cursor's row while the keys go to
    /// another region or pane.
    Hover,
    /// The row of the cursor that has the keys.
    Band,
    /// A row with its menu open.
    Open,
    /// The items of an open menu, raised above its row, and that row's button while it is lit.
    Menu,
    /// The item under the cursor of an open menu, and a row of the tree that a finger has just
    /// tapped.
    Picked,
    /// A line a diff adds.
    Added,
    /// A line a diff removes.
    Removed,
}

/// How far each of [`Ground::STEPS`] lies from a dark background toward the text colour, in
/// percent. An open row and a hovered one are alike on purpose, so [`Shades::layers_of`] answers
/// `Open` for both.
const STEPS_ON_DARK: [u16; Ground::STEPS.len()] = [0, 7, 7, 10, 14, 24];
/// As [`STEPS_ON_DARK`], from a light background, where the same steps make a menu a heavy block.
const STEPS_ON_LIGHT: [u16; Ground::STEPS.len()] = [0, 5, 7, 10, 12, 21];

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

    /// The steps from the terminal's background toward its text colour, lowest first.
    const STEPS: [Self; 6] = [
        Self::Plain,
        Self::Open,
        Self::Hover,
        Self::Band,
        Self::Menu,
        Self::Picked,
    ];

    /// Its places in [`Ground::STEPS`] and in [`TINTS`], each 0 where it has none.
    #[must_use]
    pub fn layers(self) -> (usize, usize) {
        let step = Self::STEPS.iter().position(|&step| step == self);
        let tint = match self {
            Self::Added => 1,
            Self::Removed => 2,
            _ => 0,
        };

        (step.unwrap_or(0), tint)
    }
}

/// A grey between the terminal's background and its text colour, named for what draws in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Facts, labels and notices, such as a count, an age or a branch.
    Quiet,
    /// What recedes: the row of what git ignores, the old row of a file that moved, the name and
    /// facts of a file deleted in an earlier turn, a key that can't run and an option that is off.
    Dim,
    /// Shapes that carry no text, such as a page's frame or a toggle that is off.
    Faint,
}

impl Ink {
    const ALL: [Self; 3] = [Self::Quiet, Self::Dim, Self::Faint];

    /// The least contrast the ink keeps with the ground under it.
    const fn contrast(self) -> f64 {
        match self {
            Self::Quiet => 8.0,
            Self::Dim => MIN_CONTRAST,
            Self::Faint => 3.0,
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
        self.0.map_or(Color::DarkGray, |[[plain, ..], ..]| {
            Color::from(plain.inks[ink as usize])
        })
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

    /// The step toward the text colour and the diff's tint that `background` shows, or the ground a
    /// search match in it lies on, each [`Ground::Plain`] where it has none. `None` for any other
    /// colour, such as a light's.
    #[must_use]
    pub fn layers_of(&self, background: Color) -> Option<(Ground, Ground)> {
        if background == Color::Reset {
            return Some((Ground::Plain, Ground::Plain));
        }
        let shows = |&(step, tint): &(Ground, Ground)| {
            self.shade(step, tint).is_some_and(|shade| {
                [shade.ground, shade.match_patch]
                    .map(Color::from)
                    .contains(&background)
            })
        };

        Ground::STEPS
            .into_iter()
            .flat_map(|step| {
                [Ground::Plain, Ground::Added, Ground::Removed].map(|tint| (step, tint))
            })
            .find(shows)
    }

    /// What `ground` draws in over `under`. `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn colour(&self, under: Ground, ground: Ground) -> Option<Rgb> {
        Some(self.shade(under, ground)?.ground)
    }

    fn shade(&self, under: Ground, ground: Ground) -> Option<&Shade> {
        let ((low_step, low_tint), (step, tint)) = (under.layers(), ground.layers());

        Some(&self.0.as_ref()?[low_tint.max(tint)][low_step.max(step)])
    }

    /// `colour`, the text of a cell on `background`, `percent` of the way up out of that background.
    /// `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn risen(&self, colour: Color, background: Color, percent: u16) -> Option<Color> {
        let plain = self.shade(Ground::Plain, Ground::Plain)?;
        let background = shimmer::rgb(background, plain.ground);
        let colour = shimmer::rgb(plain.text(colour, plain), plain.text);

        Some(Color::from(mix(background, colour, percent)))
    }

    /// `colour` as it draws `percent` of the way from the colour `from`, or up from the background
    /// without one. `None` while the terminal's colours are unknown.
    #[must_use]
    pub fn turned(&self, from: Option<Color>, colour: Color, percent: u16) -> Option<Color> {
        if from == Some(colour) {
            return from;
        }
        let plain = self.shade(Ground::Plain, Ground::Plain)?;
        let full = |colour| shimmer::rgb(plain.text(colour, plain), plain.text);

        Some(Color::from(mix(
            from.map_or(plain.ground, full),
            full(colour),
            percent,
        )))
    }

    /// What the sign of the call `age` calls before the newest draws in: `colour`, closer to the
    /// background for each, but never under a shape's 3:1.
    #[must_use]
    pub fn receded(&self, colour: Color, age: usize) -> Color {
        let Some(plain) = self.shade(Ground::Plain, Ground::Plain).filter(|_| age > 0) else {
            return colour;
        };
        let full = shimmer::rgb(plain.text(colour, plain), plain.text);
        let strength = RECEDES[age.min(RECEDES.len() - 1)];
        let steps = (strength..=100).map(|percent| mix(plain.ground, full, percent));

        first_readable(steps, plain.ground, Ink::Faint.contrast()).map_or(colour, Color::from)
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

/// How strongly the sign of the newest call draws, then of each call before it, in percent of its
/// colour.
const RECEDES: [u16; 4] = [100, 80, 60, 45];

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

/// How long a menu takes to open out of its row.
pub const MENU_OPENS: Duration = Duration::from_millis(180);

/// How much of its way open a menu has come `age` after it began, in thousandths.
#[must_use]
pub fn menu_opened(age: Duration) -> u64 {
    ease_out(age, MENU_OPENS)
}

/// How much of its way a motion that takes `takes` has gone at `age`, in thousandths: fast, then
/// slower, as `cubic-bezier(0.33, 1, 0.68, 1)` has it. A steeper curve is past half in one frame,
/// which reads as a jump.
fn ease_out(age: Duration, takes: Duration) -> u64 {
    let spent = age.as_millis() * 1000 / takes.as_millis();
    let left = 1000 - u64::try_from(spent).unwrap_or(1000).min(1000);

    1000 - left.pow(3) / 1000_u64.pow(2)
}

/// How long the tree's scroll and its cursor take to reach where a jump sent them, and the corner to
/// change.
pub const GLIDES: Duration = Duration::from_millis(150);

/// How long the tree takes to scroll to the agent's work. Longer than a jump, because the user
/// didn't ask for it and has to follow it with their eyes.
pub const AGENT_SCROLLS: Duration = Duration::from_millis(240);

/// How much of its way a glide that takes `takes` has gone at `age`, in thousandths.
#[must_use]
pub fn glided(age: Duration, takes: Duration) -> u64 {
    ease_out(age, takes)
}

/// How long what a fast scroll has yet to show takes to shrink to about a third. The view rests
/// about twice that after the wheel does.
const COASTS: Duration = Duration::from_millis(90);

/// How many of `rows` still to go are left `age` later. The more there are, the more go, so a wheel
/// that keeps turning keeps the view at one speed.
#[must_use]
pub fn coasted(rows: f64, age: Duration) -> f64 {
    rows * (-age.div_duration_f64(COASTS)).exp()
}

/// How long, at most, after the first row of a tree on a new root the last starts to come up.
const ROWS_SPREAD: Duration = Duration::from_millis(200);

/// How long each row of it takes.
const ROW_ARRIVES: Duration = Duration::from_millis(160);

/// How long the whole tree takes.
pub const TREE_ARRIVES: Duration = ROWS_SPREAD.saturating_add(ROW_ARRIVES);

/// How far up text starts, in percent, so that none is missing from the first frame.
const ROW_ARRIVES_FROM: u16 = 25;

/// How far up row `row` has come `age` after a new tree of `rows` rows first drew, in percent. Each
/// starts a little after the row above it.
#[must_use]
pub fn row_arrived(age: Duration, row: u16, rows: u16) -> u16 {
    let delay = ROWS_SPREAD * u32::from(row) / u32::from(rows.max(1));

    risen_to(ease_out(age.saturating_sub(delay), ROW_ARRIVES))
}

/// How far up what is new in the corner has come `age` after it first drew, in percent.
#[must_use]
pub fn come_up(age: Duration) -> u16 {
    risen_to(glided(age, GLIDES))
}

/// How long the rows of a folder that opens take to unfold from under it.
pub const UNFOLDS: Duration = Duration::from_millis(280);

/// How many rows at the edge of those that have unfolded are still on their way up out of the
/// background.
const UNFOLDING: u64 = 4;

/// How far down `rows` new rows the edge is `age` after they began to unfold, in thousandths of a
/// row. It ends far enough past the last that all of them are up.
#[must_use]
pub fn unfolded(age: Duration, rows: usize) -> u64 {
    ease_out(age, UNFOLDS) * (rows as u64 + UNFOLDING)
}

/// How much of its way out the new row `index` has gone while the edge is at `edge`, in thousandths.
#[must_use]
pub fn row_unfolded(edge: u64, index: usize) -> u64 {
    let past = edge.saturating_sub(index as u64 * 1000);

    (past / UNFOLDING).min(1000)
}

/// How strongly a folder that the agent's call opened is lit `age` after it began to unfold, from 0
/// to 1: whole at first, and gone as its last row settles.
#[must_use]
pub fn folder_opening(age: Duration) -> f32 {
    let way = age.div_duration_f32(UNFOLDS).min(1.0);

    1.0 - way * way
}

/// How strong text is, in percent, once it has come `way` thousandths of its way up.
#[must_use]
pub fn risen_to(way: u64) -> u16 {
    let way_in_percent = u16::try_from(way / 10).unwrap_or(100);

    ROW_ARRIVES_FROM + (100 - ROW_ARRIVES_FROM) * way_in_percent / 100
}

/// The agent is working here now.
pub const WORKING: Color = Color::Cyan;

/// How long after the row above it a row of one commit starts to shimmer, at most.
const CASCADE_STEP: Duration = Duration::from_millis(120);

/// How long after the first row of one commit the last starts to shimmer, at most.
pub const CASCADE_SPREAD: Duration = Duration::from_millis(1_200);

/// How long after the row above it each of `rows` rows starts to shimmer when one commit lights
/// them all.
#[must_use]
pub fn cascade_step(rows: usize) -> Duration {
    step_down(rows, CASCADE_STEP, CASCADE_SPREAD)
}

/// `step`, or less where `rows` rows that far apart would take longer than `spread`.
fn step_down(rows: usize, step: Duration, spread: Duration) -> Duration {
    let gaps = u32::try_from(rows.saturating_sub(1)).unwrap_or(u32::MAX);

    step.min(spread / gaps.max(1))
}

/// How long after a light starts on a row the next call's starts there: about the time the first
/// takes to be clear of a letter, so that each call's light reads as one of its own.
const NEXT_LIGHT: Duration = Duration::from_millis(450);

/// The longest a call's light waits for those before it on its row, so that none falls behind what
/// the agent does. Calls that come quicker still have their lights run together.
pub const LIGHT_WAITS: Duration = Duration::from_millis(900);

/// When the light of a call that can show from `now` starts on a row whose last light started at
/// `last`.
#[must_use]
pub fn light_starts(last: Option<SystemTime>, now: SystemTime) -> SystemTime {
    last.map_or(now, |last| {
        (last + NEXT_LIGHT).clamp(now, now + LIGHT_WAITS)
    })
}

/// How long after the row above it a row starts to be written or struck, at most.
const STROKE_STEP: Duration = Duration::from_millis(60);

/// How long after the first row written or struck in one frame the last starts, at most.
const STROKE_SPREAD: Duration = Duration::from_millis(600);

/// How long after the row above it each of `rows` rows starts to be written or struck when they
/// change in one frame.
#[must_use]
pub fn stroke_step(rows: usize) -> Duration {
    step_down(rows, STROKE_STEP, STROKE_SPREAD)
}

/// The colour a call takes from its badge, and [`WORKING`] for a call that leaves none, such as
/// a search, a shell command that only runs the files it names, or an edit that failed or was
/// denied.
#[must_use]
pub fn call_color(badge: Option<Badge>) -> Color {
    badge.map_or(WORKING, badge_color)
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
    fn a_new_tree_comes_up_from_the_top_row_down() {
        let ms = Duration::from_millis;
        for rows in [1, 12, 60] {
            let at = |age| {
                (0..rows)
                    .map(|row| row_arrived(age, row, rows))
                    .collect::<Vec<_>>()
            };

            assert!(at(ms(0)).iter().all(|&percent| (1..100).contains(&percent)));
            for age in (0..=TREE_ARRIVES.as_millis()).step_by(33) {
                let now = at(ms(u64::try_from(age).unwrap()));
                assert!(now.is_sorted_by(|above, below| above >= below), "{now:?}");
            }
            assert!(at(TREE_ARRIVES).iter().all(|&percent| percent == 100));
        }
    }

    #[test]
    fn a_rename_is_yellow() {
        assert_eq!(
            git_status_glyph(GitStatus::Renamed).1.fg,
            Some(Color::Yellow)
        );
    }

    #[test]
    fn every_tree_mark_is_one_cell_wide() {
        for set in SETS {
            let glyphs = set.glyphs();
            assert_ne!(glyphs.folder_closed, glyphs.folder_open, "{set:?}");
            for glyph in [
                glyphs.folder_closed,
                glyphs.folder_open,
                glyphs.menu,
                glyphs.check,
                glyphs.minus,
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
    fn each_tool_has_one_sign_one_cell_wide_and_no_two_share_it() {
        for set in SETS {
            let tools = set.glyphs().tools;
            let names: Vec<&str> = tools
                .iter()
                .flat_map(|(names, _)| *names)
                .copied()
                .collect();
            let icons: Vec<&str> = tools.iter().map(|(_, sign)| sign.icon).collect();

            assert_distinct(&names, &format!("{set:?}"));
            assert_distinct(&icons, &format!("{set:?}"));
            for icon in icons {
                assert_eq!(Span::raw(icon).width(), 1, "{icon:?}");
            }
        }
    }

    #[test]
    fn a_tools_icon_that_is_not_one_cell_wide_names_its_line() {
        for icon in ["", " ", "🌲", "ab", r"\u001b"] {
            let config = format!("[theme.tools]\nwrk = {{ icon = \"{icon}\" }}\n");
            let error = Config::new(&config)
                .section::<Theme>()
                .unwrap_err()
                .to_string();

            assert!(error.contains("line 2"), "{error}");
        }
    }

    #[test]
    fn an_older_calls_sign_is_fainter_but_still_shows() {
        for terminal in [van_helsing(), alucard()] {
            let shades = Shades::new(&terminal);
            for colour in [Color::Reset, Color::Cyan, Color::Blue, Color::Magenta] {
                let ratios: Vec<f64> = (1..5)
                    .map(|age| channels(shades.receded(colour, age)))
                    .map(|sign| contrast(sign, terminal.background))
                    .collect();

                assert_eq!(shades.receded(colour, 0), colour);
                assert!(
                    ratios.is_sorted_by(|newer, older| newer >= older),
                    "{ratios:?}"
                );
                assert!(ratios.iter().all(|&ratio| ratio >= 3.0), "{ratios:?}");
            }
        }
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
            glyphs.folder_open,
            glyphs.check,
            glyphs.minus,
            glyphs.ignored,
            glyphs.file,
            glyphs.symlink,
            glyphs.link_arrow,
            glyphs.instruction,
            glyphs.outside,
            glyphs.menu,
            glyphs.expand,
            glyphs.restore,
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
        all.extend(glyphs.file_types.iter().map(|(_, icon, _)| *icon));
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

    pub(super) fn van_helsing() -> TerminalColours {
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
            (Ground::Plain, 0x0b_0d0f, [0xa7_a8a5, 0x7a_7b7a, 0x5e_5f5e]),
            (Ground::Hover, 0x1c_1d1f, [0xb3_b4b0, 0x84_8583, 0x67_6968]),
            (Ground::Band, 0x23_2426, [0xba_bbb7, 0x8b_8c8a, 0x6f_706e]),
            (Ground::Open, 0x1c_1d1f, [0xb3_b4b0, 0x84_8583, 0x67_6968]),
            (Ground::Menu, 0x2c_2e2f, [0xc6_c7c2, 0x94_9593, 0x76_7775]),
            (Ground::Picked, 0x44_4545, [0xec_ece7, 0xb1_b2ae, 0x90_918e]),
        ];
        let alucard_steps = [
            (Ground::Plain, 0xf7_f5f2, [0x4a_4a49, 0x71_706f, 0x8f_8e8d]),
            (Ground::Hover, 0xe8_e6e3, [0x42_4141, 0x66_6665, 0x82_8180]),
            (Ground::Band, 0xe1_e0dd, [0x3d_3d3d, 0x64_6363, 0x80_7f7e]),
            (Ground::Open, 0xec_eae7, [0x44_4343, 0x68_6867, 0x87_8684]),
            (Ground::Menu, 0xdd_dbd9, [0x3b_3b3a, 0x60_5f5e, 0x7c_7b7a]),
            (Ground::Picked, 0xca_c8c6, [0x2e_2e2e, 0x55_5454, 0x6f_6e6d]),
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
                for colour in [Color::Reset, Color::Yellow, shades.ink(Ink::Quiet)] {
                    let (text, under) = on(&shades, ground, colour);
                    let reads = contrast(channels(text), channels(under));
                    assert!(reads >= least, "{colour:?} on {ground:?}: {reads}");
                }
            }
        }
    }

    #[test]
    fn a_ground_is_known_by_its_step_and_its_tint() {
        let tints = [Ground::Plain, Ground::Added, Ground::Removed];
        let plain = Some((Ground::Plain, Ground::Plain));

        for shades in [van_helsing(), alucard()].map(|terminal| Shades::new(&terminal)) {
            for tint in tints {
                for step in Ground::ALL
                    .into_iter()
                    .filter(|step| !tints[1..].contains(step))
                {
                    let background = laid(&shades, tint, step);
                    let (known, on) = shades.layers_of(Color::from(background)).unwrap();
                    // Two steps draw alike on a dark background.
                    assert_eq!(
                        (laid(&shades, on, known), on),
                        (background, tint),
                        "{step:?}"
                    );
                }
            }
            assert_eq!(shades.layers_of(Color::Reset), plain);
        }
        assert_eq!(Shades::default().layers_of(Color::Reset), plain);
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

        for ink in Ink::ALL {
            assert_eq!(shades.ink(ink), Color::DarkGray, "{ink:?}");
        }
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
        assert_eq!(on(&shades, Ground::Plain, shades.ink(Ink::Quiet)), stopped);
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
            let generic = (glyphs.file, Color::Reset);
            assert_eq!(glyphs.file_icon("x.unknownext"), generic);
            assert_eq!(glyphs.file_icon("noext"), generic);
        }
    }

    #[test]
    fn a_type_icon_takes_its_types_colour_and_never_red() {
        let nerd = GlyphSet::Nerd.glyphs();

        assert_eq!(nerd.file_icon("main.rs"), ("\u{e7a8}", Color::Magenta));
        assert_eq!(nerd.file_icon("Cargo.toml"), nerd.file_icon("main.rs"));
        assert_eq!(nerd.file_icon("mise.toml").1, Color::Cyan);
        for (name, _, colour) in nerd.file_types {
            assert!(![Color::Red, Color::LightRed].contains(colour), "{name}");
        }
    }

    #[test]
    fn a_call_shimmers_in_its_badges_colour_or_the_working_one() {
        for badge in BADGES {
            assert_eq!(call_color(Some(badge)), badge_color(badge), "{badge:?}");
        }
        assert_eq!(call_color(None), WORKING);
    }
}

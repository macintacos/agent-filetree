//! Every colour, style, glyph and animation timing a view draws comes from here.

use std::time::Duration;

use agent_filetree_core::{Badge, Kind};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;

use crate::tree::{GitStatus, SymlinkTarget};

/// Which glyphs the terminal can show.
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
    // assumed to have one; the `glyphs` setting, once read, will be the override.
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
    pub folder_closed: &'static str,
    pub folder_open: &'static str,
    /// The generic file icon, and the fallback for unknown file types.
    pub file: &'static str,
    pub symlink: &'static str,
    /// Sits between a symlink's name and its link text.
    pub link_arrow: &'static str,
    /// Marks an instruction file the agent loads.
    pub instruction: &'static str,
    /// Marks a path guarded from agent edits.
    pub lock: &'static str,
    /// One indent level.
    pub guide: &'static str,
    /// A scan still running.
    pub pending: &'static str,
    /// A truncated name.
    pub ellipsis: &'static str,
    /// Joins related words in a label.
    pub separator: &'static str,
    /// The help overlay's frame.
    pub border: border::Set<'static>,
    /// Leads the branch row's branch name.
    pub branch: &'static str,
    /// Leads the branch row's commit when HEAD is detached.
    pub detached: &'static str,
    /// Commits ahead of the upstream.
    pub ahead: &'static str,
    /// Commits behind the upstream.
    pub behind: &'static str,
    /// A collapsed folder with a badge somewhere below it.
    pub touched: &'static str,
    badges: Badges,
    kinds: Kinds,
    /// File name or extension, then its icon.
    file_types: &'static [(&'static str, &'static str)],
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
    read: &'static str,
    write: &'static str,
    search: &'static str,
    shell: &'static str,
    git: &'static str,
    other: &'static str,
}

impl Glyphs {
    /// The glyph a feed line draws for its call's kind.
    #[must_use]
    pub fn kind(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::Read => self.kinds.read,
            Kind::Write => self.kinds.write,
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

static NERD: Glyphs = Glyphs {
    folder_closed: "\u{e5ff}", // nf-custom-folder
    folder_open: "\u{e5fe}",   // nf-custom-folder_open
    file: "\u{f016}",          // nf-fa-file_o
    symlink: "\u{eaee}",       // nf-cod-file_symlink_file
    link_arrow: "\u{2192}",    // rightwards arrow
    instruction: "\u{f09d1}",  // nf-md-brain
    lock: "\u{f023}",          // nf-fa-lock
    guide: "\u{2502}",         // box drawings light vertical
    pending: "\u{2026}",       // horizontal ellipsis
    ellipsis: "\u{2026}",      // horizontal ellipsis
    separator: "\u{b7}",       // middle dot
    border: border::ROUNDED,
    branch: "\u{e0a0}",   // powerline branch
    detached: "\u{f417}", // nf-oct-git_commit
    ahead: "\u{21e1}",    // upwards dashed arrow
    behind: "\u{21e3}",   // downwards dashed arrow
    touched: "\u{f444}",  // nf-oct-dot_fill
    badges: Badges {
        read: "\u{f06e}",      // nf-fa-eye
        edited: "\u{f040}",    // nf-fa-pencil
        created: "\u{f067}",   // nf-fa-plus
        deleted: "\u{f1f8}",   // nf-fa-trash
        committed: "\u{f417}", // nf-oct-git_commit
        pushed: "\u{f062}",    // nf-fa-arrow_up
    },
    kinds: Kinds {
        read: "\u{f06e}",   // nf-fa-eye
        write: "\u{f040}",  // nf-fa-pencil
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
    folder_closed: "\u{25b8}", // black right-pointing small triangle
    folder_open: "\u{25be}",   // black down-pointing small triangle
    file: "\u{b7}",            // middle dot
    symlink: "\u{21aa}",       // rightwards arrow with hook
    link_arrow: "\u{2192}",    // rightwards arrow
    instruction: "\u{2726}",   // black four pointed star
    lock: "\u{26bf}",          // squared key
    guide: "\u{2502}",         // box drawings light vertical
    pending: "\u{2026}",       // horizontal ellipsis
    ellipsis: "\u{2026}",      // horizontal ellipsis
    separator: "\u{b7}",       // middle dot
    border: border::ROUNDED,
    branch: "\u{2387}",  // alternative key symbol
    detached: "@",       // commercial at
    ahead: "\u{2191}",   // upwards arrow
    behind: "\u{2193}",  // downwards arrow
    touched: "\u{2022}", // bullet
    badges: Badges {
        read: "\u{25cb}",      // white circle
        edited: "\u{270e}",    // lower right pencil
        created: "+",          // plus sign
        deleted: "\u{2715}",   // multiplication x
        committed: "\u{25cf}", // black circle
        pushed: "\u{2191}",    // upwards arrow
    },
    kinds: Kinds {
        read: "\u{25cb}",   // white circle
        write: "\u{270e}",  // lower right pencil
        search: "\u{2315}", // telephone recorder, a magnifier
        shell: "\u{276f}",  // heavy right-pointing angle quotation mark, a prompt
        git: "\u{2387}",    // alternative key symbol, a branch
        other: "\u{2022}",  // bullet
    },
    file_types: &[],
};

static TEXT: Glyphs = Glyphs {
    folder_closed: "+",
    folder_open: "-",
    file: ".",
    symlink: "@",
    link_arrow: "->",
    instruction: "*",
    lock: "#",
    guide: "|",
    pending: ".",
    ellipsis: "~",
    separator: "-",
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
    touched: "*",
    badges: Badges {
        read: "R",
        edited: "E",
        created: "N",
        deleted: "D",
        committed: "C",
        pushed: "P",
    },
    kinds: Kinds {
        read: "<",
        write: ">",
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
pub const INSTRUCTION: Style = Style::new().fg(ACCENT);
/// Guides, column text and pending scans.
pub const MUTED: Style = Style::new().fg(Color::DarkGray);
/// Patched over a git-ignored row; over one whose name rests in a colour, only past its
/// name line.
pub const DIMMED: Style = Style::new().fg(Color::DarkGray).add_modifier(Modifier::DIM);
/// The touched glyph on a collapsed folder.
pub const TOUCHED: Style = Style::new().fg(Color::Gray);
/// A ghost row's icon, in a deleted file's red.
pub const GHOST_ICON: Style = Style::new().fg(Color::Red);
/// A ghost row's name: red and struck through, never dimmed.
pub const GHOST: Style = GHOST_ICON.add_modifier(Modifier::CROSSED_OUT);
/// Patched over a marked row, and the footer's mark count.
pub const MARKED: Style = Style::new().fg(Color::Black).bg(ACCENT);
pub const CURSOR_ROW: Style = Style::new().add_modifier(Modifier::REVERSED);
/// The border of the region the Move keys act on.
pub const ACTIVE_BORDER: Style = Style::new().fg(ACCENT);
/// The part of a name that matches the search.
pub const SEARCH_MATCH: Style = Style::new().fg(Color::Black).bg(Color::Yellow);
/// A group's heading in the help overlay.
pub const HELP_HEADING: Style = Style::new().add_modifier(Modifier::BOLD);
/// An action's keys in the help overlay.
pub const HELP_KEY: Style = Style::new().fg(ACCENT);
/// Text that reports a mistake, such as a regex that does not compile.
pub const ERROR: Style = Style::new().fg(Color::Red);
/// Text that flags something that may not work, such as an untested `OpenCode` version.
pub const WARNING: Style = Style::new().fg(Color::Yellow);

/// The Diff column's added count and a diff's added lines.
pub const DIFF_ADDED: Style = Style::new().fg(Color::Green);
/// The Diff column's deleted count and a diff's deleted lines.
pub const DIFF_DELETED: Style = Style::new().fg(Color::Red);
/// A diff's `@@` hunk header.
pub const DIFF_HUNK: Style = Style::new().fg(Color::Cyan);
/// A diff's file path, above its hunks.
pub const DIFF_FILE: Style = Style::new().add_modifier(Modifier::BOLD);
/// A guarded row's lock, the footer's guard count and guard notices.
pub const GUARDED: Style = Style::new().fg(Color::LightMagenta);
/// A row whose agent edit a guard just denied.
pub const GUARD_FLASH: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::Red)
    .add_modifier(Modifier::BOLD);
/// The branch row's branch glyph and name.
pub const BRANCH: Style = Style::new().fg(Color::Magenta);
/// The branch row's count of changed entries, coloured like a modified file.
pub const BRANCH_DIRTY: Style = Style::new().fg(Color::Yellow);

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

/// The colour of an activity kind: a row's shimmer and a feed line's kind glyph.
#[must_use]
pub fn activity_color(kind: Kind) -> Color {
    match kind {
        Kind::Read => Color::Blue,
        Kind::Write => Color::Yellow,
        Kind::Search => Color::Magenta,
        Kind::Shell => Color::Green,
        Kind::Git => Color::LightRed,
        Kind::Other => Color::DarkGray,
    }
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

/// How long a touch lights its row; it also bounds how long a touch is revealed and
/// followed and how long the frame tick runs.
pub const SHIMMER_FADE: Duration = Duration::from_secs(3);
/// How long the sheen keeps crossing a lit row.
pub const SHEEN_FOR: Duration = Duration::from_secs(2);
/// How long the sheen takes to cross a row once.
pub const SHEEN_SWEEP: Duration = Duration::from_secs(1);
/// The sheen's width in cells.
pub const SHEEN_WIDTH: u16 = 4;

/// A lit row's style `age` after its touch: its kind's colour, bold while the sheen
/// crosses, then dimmed until the fade ends; `None` once it has.
#[must_use]
pub fn shimmer_style(kind: Kind, age: Duration) -> Option<Style> {
    let style = Style::new().fg(activity_color(kind));
    if age < SHEEN_FOR {
        Some(
            style
                .add_modifier(Modifier::BOLD)
                .remove_modifier(Modifier::DIM),
        )
    } else if age < SHIMMER_FADE {
        Some(style.add_modifier(Modifier::DIM))
    } else {
        None
    }
}

/// The cells under the sheen: black on the kind's colour.
#[must_use]
pub fn sheen_style(kind: Kind) -> Style {
    Style::new().fg(Color::Black).bg(activity_color(kind))
}

/// A symlink's arrow and link text: muted in the root, yellow outside it, red when broken.
#[must_use]
pub fn symlink_style(target: SymlinkTarget) -> Style {
    match target {
        SymlinkTarget::InRoot => MUTED,
        SymlinkTarget::OutOfRoot => Style::new().fg(Color::Yellow),
        SymlinkTarget::Broken => Style::new().fg(Color::Red),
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
    use super::*;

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
    fn every_kind_has_a_distinct_activity_color() {
        let colors: Vec<Color> = KINDS.iter().map(|&kind| activity_color(kind)).collect();
        assert_distinct(&colors, "activity_color");
    }

    #[test]
    fn the_shimmer_fades_from_bold_to_dim_to_nothing() {
        let ms = Duration::from_millis(1);
        for kind in KINDS {
            for age in [Duration::ZERO, SHEEN_FOR.checked_sub(ms).unwrap()] {
                let style = shimmer_style(kind, age).expect("lit");
                assert_eq!(style.fg, Some(activity_color(kind)));
                assert!(
                    style.add_modifier.contains(Modifier::BOLD),
                    "{kind:?} {age:?}"
                );
            }
            for age in [SHEEN_FOR, SHIMMER_FADE.checked_sub(ms).unwrap()] {
                let style = shimmer_style(kind, age).expect("lit");
                assert_eq!(style.fg, Some(activity_color(kind)));
                assert!(
                    style.add_modifier.contains(Modifier::DIM),
                    "{kind:?} {age:?}"
                );
                assert!(
                    !style.add_modifier.contains(Modifier::BOLD),
                    "{kind:?} {age:?}"
                );
            }
            assert_eq!(shimmer_style(kind, SHIMMER_FADE), None);
        }
    }

    #[test]
    fn the_sheen_is_black_on_the_kinds_colour() {
        for kind in KINDS {
            let style = sheen_style(kind);
            assert_eq!(style.fg, Some(Color::Black));
            assert_eq!(style.bg, Some(activity_color(kind)));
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
    fn the_touched_glyph_differs_from_every_badge() {
        for set in SETS {
            let glyphs = set.glyphs();
            assert!(!glyphs.touched.is_empty(), "{set:?}");
            for badge in BADGES {
                assert_ne!(glyphs.touched, glyphs.badge(badge), "{set:?} {badge:?}");
            }
        }
    }

    fn detect(vars: &[(&str, &str)]) -> GlyphSet {
        GlyphSet::detect(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        })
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

    #[test]
    fn text_glyphs_are_ascii() {
        let glyphs = GlyphSet::Text.glyphs();
        let mut all = vec![
            glyphs.folder_closed,
            glyphs.folder_open,
            glyphs.file,
            glyphs.symlink,
            glyphs.link_arrow,
            glyphs.instruction,
            glyphs.lock,
            glyphs.guide,
            glyphs.pending,
            glyphs.ellipsis,
            glyphs.branch,
            glyphs.detached,
            glyphs.ahead,
            glyphs.behind,
            glyphs.touched,
        ];
        all.extend(BADGES.iter().map(|&badge| glyphs.badge(badge)));
        all.extend(KINDS.iter().map(|&kind| glyphs.kind(kind)));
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
}

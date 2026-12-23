//! The file tree: one row per visible node, with its icon, its name, and what there is to say
//! about it at the right end. In the tree a hue means the agent did it; everything else is grey.

mod light;
mod name;
mod right_end;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroU64;
use std::ops::{Bound, Range};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::git_status::LineCounts;
use agent_filetree::guards::{Coverage, Guards};
use agent_filetree::search::Matcher;
use agent_filetree::theme::{self, Glyphs, Ground, Ink, Shades};
use agent_filetree::tree::{
    GitStatus, Kind, Node, NodeId, Row, ScanState, SymlinkTarget, Totals, Tree,
};
use agent_filetree_core::{Badge, FileBadge, Touch};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::Widget;

use crate::app::{
    Cascades, ColumnChoice, LineAt, Marks, MenuButton, RepoView, RowLines, ShownTouches,
    epoch_millis, is_searched,
};
use crate::ui::feed::elapsed;
pub(super) use crate::ui::tree_view::name::ShownName;
use crate::ui::tree_view::name::width;
use crate::ui::tree_view::right_end::{Fact, RightEnd};
use crate::ui::{ground, printable, saturate};

/// The cell past which a wide pane draws nothing but a row's ground, so a row's right end stays
/// near its name.
const EDGE_MAX: u16 = 56;

pub use agent_filetree::theme::ICON_WIDTH;

/// The button for a row's menu, and the blank before it.
const MENU_BUTTON: u16 = 2;

/// How many of a row's last cells press its button: a fact's last one too, because a lone glyph is
/// hard to hit.
const MENU_BUTTON_TARGET: u16 = 3;

/// The least room, in cells, a symlink's arrow and link text are worth drawing in.
const LINK_MIN: u16 = 5;

/// Draws the rows from the line at `offset` that fit the area, highlighting `cursor`, and leaves the
/// peek's lines blank.
#[derive(Debug)]
pub struct TreeView<'a> {
    pub tree: &'a Tree,
    pub rows: &'a [Row],
    /// The first line on screen.
    pub offset: usize,
    /// The lines the rows take, with a file's peek under its own.
    pub lines: RowLines,
    /// The highlighted row.
    pub cursor: usize,
    /// The row under the pointer.
    pub hovered: Option<usize>,
    /// The row that ends with the button for its menu, and whether that is lit.
    pub menu_button: Option<(usize, MenuButton)>,
    pub glyphs: &'static Glyphs,
    pub now: SystemTime,
    /// Highlights the matching parts of names.
    pub matcher: Option<&'a Matcher>,
    /// The one folder whose names `matcher` highlights; `None` highlights every name.
    pub searched: Option<&'a Path>,
    /// Checks the marked rows.
    pub marks: &'a Marks,
    /// The last read of the root; `None` outside a repo.
    pub repo: Option<&'a RepoView>,
    /// The shown family's badges that `[activity] kinds` shows, by absolute path; `None` while no
    /// family shows.
    pub badges: Option<&'a BTreeMap<PathBuf, FileBadge>>,
    /// The files a guard denied an edit of in the shown family's newest turn, by absolute path.
    pub denied: BTreeSet<&'a Path>,
    /// When the shown family's newest turn began, in epoch milliseconds: a file changed since is
    /// lit. `None` counts the whole session as one turn.
    pub turn_start: Option<u64>,
    /// The columns to draw, in any order; `Git` stands for the counts and words git gives a row.
    pub columns: Vec<ColumnChoice>,
    /// Whether the row pointed at may say how old it is.
    pub says_age: bool,
    /// Flags the line count of a file with more lines; `None` flags none.
    pub long_file_lines: Option<NonZeroU64>,
    /// Locks the guarded rows; `None` draws no locks.
    pub guards: Option<&'a Guards>,
    /// Each row a denied edit flashes, and how long ago it was denied; a closed folder flashes
    /// for a path inside it.
    pub flash: Vec<(&'a Path, Duration)>,
    /// The shown family's touches by absolute path, less those of calls `[activity] kinds` hides;
    /// `None` while no family shows.
    pub touches: Option<ShownTouches<'a>>,
    /// Whether a touched row shimmers, and a flash dies away. Without it nothing moves.
    pub shimmers: bool,
    /// How long each row of a commit waits for its light.
    pub cascades: &'a Cascades,
    pub shades: Shades,
    /// What the cursor's row lies on: the band while the pane has the focus.
    pub cursor_ground: Ground,
}

/// How many cells each level of depth indents a row whose text has `width` cells.
pub const fn indent(width: u16) -> u16 {
    if width < 42 { 1 } else { 2 }
}

/// The cells of the row in `area` that press the button for its menu.
pub fn menu_button_target(area: Rect) -> Rect {
    row_end(area, MENU_BUTTON_TARGET)
}

/// The last `cells` of the row in `area`, where a wide pane's row ends too.
fn row_end(area: Rect, cells: u16) -> Rect {
    let end = area.width.min(EDGE_MAX);
    clamped(area, end.saturating_sub(cells)..end)
}

impl Widget for TreeView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let columns = Columns::new(area.width, &self.columns);
        let guide = self.guide(columns.indent);

        if self.rows.is_empty()
            && let Some(row_area) = area.rows().next()
        {
            let quiet = Style::new().fg(self.shades.ink(Ink::Quiet));
            let name = clamped(row_area, ICON_WIDTH..row_area.width);
            Span::styled(self.empty_text(), quiet).render(name, buf);
        }

        for (line, row_area) in (self.offset..).zip(area.rows()) {
            let index = match self.lines.at(line) {
                Some(LineAt::Row(index)) => index,
                Some(LineAt::Block(_)) => continue,
                None => break,
            };
            let subject = self.subject(index, &self.rows[index]);
            let guide = guide.as_ref().filter(|guide| guide.rows.contains(&index));

            self.draw_lines(&subject, guide, &columns, row_area, buf);
            self.draw_row(&subject, &columns, row_area, buf);
        }
    }
}

/// Where rows put their parts, in cells from the left of their text.
#[derive(Debug)]
struct Columns {
    indent: u16,
    /// Where a row's name and the facts at its right end stop.
    facts_end: u16,
    details: Vec<(ColumnChoice, Range<u16>)>,
}

impl Columns {
    fn new(width: u16, shown: &[ColumnChoice]) -> Self {
        let mut end = width.min(EDGE_MAX);
        let mut details = Vec::new();
        for (detail, detail_width, least_width) in [
            (ColumnChoice::Modified, 4, 18),
            (ColumnChoice::Lines, 5, 42),
            (ColumnChoice::Size, 5, 50),
        ] {
            if shown.contains(&detail) && width >= least_width {
                details.push((detail, end - detail_width..end));
                end -= detail_width + 1;
            }
        }

        Self {
            indent: indent(width),
            facts_end: end,
            details,
        }
    }

    /// These, `cells` further left at the right end.
    fn stepped_aside(&self, cells: u16) -> Self {
        let details = self.details.iter().map(|(detail, at)| {
            let start = at.start.saturating_sub(cells);
            (*detail, start..at.end.saturating_sub(cells))
        });

        Self {
            indent: self.indent,
            facts_end: self.facts_end.saturating_sub(cells),
            details: details.collect(),
        }
    }
}

/// The line down beside the children of the cursor's folder.
#[derive(Debug)]
struct Guide {
    rows: Range<usize>,
    x: u16,
}

/// A row and what is known of it, looked up once a frame.
#[derive(Debug)]
struct Subject<'a> {
    row: &'a Row,
    node: &'a Node,
    path: PathBuf,
    pointed: Pointed,
    menu_button: Option<MenuButton>,
    is_marked: bool,
    file: Option<FileBadge>,
    coverage: Coverage,
    denial: Option<Denial>,
}

/// Whether the user is on a row, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pointed {
    No,
    Hover,
    /// The cursor is on it, drawn on this ground.
    Cursor(Ground),
}

/// Where a denied edit stands on the row it named, or on the closed folder that hides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Denial {
    /// Denied this long ago, and still flashing.
    Flashing(Duration),
    /// A guard denied it earlier in this turn.
    ThisTurn,
}

impl Subject<'_> {
    /// What the agent did to it; a ghost stands for a file it deleted.
    fn badge(&self) -> Option<Badge> {
        self.file
            .map(|file| file.badge)
            .or(self.row.ghost.then_some(Badge::Deleted))
    }

    fn is_folder(&self) -> bool {
        matches!(self.node.kind(), Kind::Dir) && !self.row.ghost
    }

    fn is_closed_folder(&self) -> bool {
        self.is_folder() && !self.node.is_expanded()
    }

    /// Whether its uncoloured text comes forward to the terminal's text colour.
    fn stands_out(&self) -> bool {
        self.pointed == Pointed::Hover || self.has_keys()
    }

    /// Whether the cursor is on it and the keys act on it, or on its open menu.
    fn has_keys(&self) -> bool {
        matches!(self.pointed, Pointed::Cursor(Ground::Band | Ground::Open))
    }

    /// A mark lies on the pointer's ground, and on the band once it is pointed at, so the cursor
    /// still shows among marks.
    fn ground(&self) -> Ground {
        match (self.is_marked, self.pointed) {
            (_, Pointed::Cursor(Ground::Open)) => Ground::Open,
            (true, Pointed::No) => Ground::Hover,
            (true, Pointed::Hover | Pointed::Cursor(_)) => Ground::Band,
            (false, _) => self.unmarked_ground(),
        }
    }

    /// The ground of the cursor and the pointer alone. While the terminal's colours are unknown
    /// the band is a reversed row, so there a mark shows by its check.
    fn unmarked_ground(&self) -> Ground {
        match self.pointed {
            Pointed::No => Ground::Plain,
            Pointed::Hover => Ground::Hover,
            Pointed::Cursor(ground) => ground,
        }
    }
}

impl<'a> TreeView<'a> {
    /// The guide of the cursor's folder: the one it is on when that is open, else the one that
    /// holds it. `None` at the root, which has no row, and while keys go to another pane.
    fn guide(&self, indent: u16) -> Option<Guide> {
        if self.cursor_ground == Ground::Hover {
            return None;
        }
        let row = self.rows.get(self.cursor)?;
        let node = self.tree.node(row.id);
        let folder = if matches!(node.kind(), Kind::Dir) && node.is_expanded() {
            self.cursor
        } else {
            self.rows[..self.cursor]
                .iter()
                .rposition(|above| above.depth < row.depth)?
        };

        let depth = self.rows[folder].depth;
        let first = folder + 1;
        let inside = self.rows[first..]
            .iter()
            .take_while(|below| below.depth > depth)
            .count();

        Some(Guide {
            rows: first..first + inside,
            x: indent.saturating_mul(saturate(depth)),
        })
    }

    fn subject(&self, index: usize, row: &'a Row) -> Subject<'a> {
        let node = self.tree.node(row.id);
        let path = self.tree.path(row.id);
        let pointed = if index == self.cursor {
            Pointed::Cursor(self.cursor_ground)
        } else if Some(index) == self.hovered {
            Pointed::Hover
        } else {
            Pointed::No
        };
        let coverage = self
            .guards
            .map_or(Coverage::Unguarded, |guards| guards.coverage(&path));

        let mut subject = Subject {
            row,
            node,
            pointed,
            menu_button: self
                .menu_button
                .and_then(|(row, button)| (row == index).then_some(button)),
            is_marked: self.marks.contains(&path),
            file: self.badges.and_then(|badges| badges.get(&path)).copied(),
            coverage,
            denial: None,
            path,
        };
        subject.denial = self.denial(&subject);
        subject
    }

    /// Draws the lines down from the chevrons of the folders a row is in. `guide` is the line of the
    /// cursor's folder, the only one to show where the rest could not be fainter.
    fn draw_lines(
        &self,
        subject: &Subject<'_>,
        guide: Option<&Guide>,
        columns: &Columns,
        area: Rect,
        buf: &mut Buffer,
    ) {
        for folder in 0..subject.row.depth {
            let x = columns.indent.saturating_mul(saturate(folder));
            if x >= columns.facts_end {
                break;
            }
            let (glyph, colour) = if guide.is_some_and(|guide| guide.x == x) {
                (self.glyphs.guide, self.shades.ink(Ink::Faint))
            } else if self.has_lines() {
                (self.glyphs.line, self.shades.ink(Ink::Line))
            } else {
                continue;
            };
            buf[(area.x + x, area.y)].set_symbol(glyph).set_fg(colour);
        }
    }

    fn empty_text(&self) -> &'static str {
        if self.tree.is_empty() {
            "empty folder"
        } else {
            "only hidden files"
        }
    }

    /// Whether every open folder has a line, not only the cursor's.
    fn has_lines(&self) -> bool {
        self.knows_colours() && !self.glyphs.line.is_empty()
    }

    fn draw_row(&self, subject: &Subject<'_>, columns: &Columns, area: Rect, buf: &mut Buffer) {
        let icon_x = columns.indent.saturating_mul(saturate(subject.row.depth));
        let name_x = icon_x.saturating_add(ICON_WIDTH);
        let name = printable(subject.node.name());
        let beside_button = subject
            .menu_button
            .map(|_| columns.stepped_aside(MENU_BUTTON));
        let columns = beside_button.as_ref().unwrap_or(columns);
        let room = columns.facts_end.saturating_sub(name_x);
        let mut put = |x: u16, text: &str, style: Style| {
            if x < area.width {
                buf.set_stringn(area.x + x, area.y, text, usize::from(area.width - x), style);
            }
        };

        let mut end = RightEnd::fit(self.facts(subject), width(&name), room);
        // The button takes a fact's cells before the name's.
        if beside_button.is_some() && width(&name).saturating_add(end.width) > room {
            end = RightEnd::default();
        }
        let shown = ShownName::new(&name, room - end.width, self.glyphs.ellipsis);
        let lights = self.lights(subject, ICON_WIDTH + shown.width());
        let name_style = self.name_style(subject, lights.hue(self.hue(subject)));
        let (icon, icon_color) = self.icon(subject, lights.badge());
        if icon_x < columns.facts_end {
            put(icon_x, icon, Style::new().fg(icon_color));
        }
        put(name_x, &shown.text, name_style);

        let mut x = columns.facts_end;
        for fact in &end.facts {
            x -= width(&fact.content);
            put(x, &fact.content, fact.style);
            x = x.saturating_sub(1);
        }

        let name_end = name_x.saturating_add(shown.width());
        if let Some((link, style)) = self.link(subject.node) {
            let link_x = name_end.saturating_add(1);
            let link_room = columns.facts_end.saturating_sub(link_x + end.width);
            if link_room >= LINK_MIN {
                let link = ShownName::new(&link, link_room, self.glyphs.ellipsis);
                put(link_x, &link.text, style);
            }
        }

        for (detail, cells) in &columns.details {
            let (text, style) = self.detail(*detail, subject);
            put(cells.end.saturating_sub(width(&text)), &text, style);
        }

        let button = row_end(area, MENU_BUTTON);
        if subject.menu_button.is_some() {
            let text = format!(" {}", self.glyphs.menu);
            put(button.x - area.x, &text, self.quiet_style());
        }

        let matches: Vec<Rect> = self
            .matcher
            .filter(|_| is_searched(self.searched, &subject.path))
            .into_iter()
            .flat_map(|matcher| matcher.ranges(&name))
            .map(|range| shown.cells(&range))
            .map(|cells| clamped(area, name_x + cells.start..name_x + cells.end))
            .collect();
        self.lay_ground(subject, area, icon_x, &matches, buf);
        if subject.has_keys() && self.knows_colours() {
            buf.set_style(
                clamped(area, name_x..name_end),
                Style::new().add_modifier(Modifier::BOLD),
            );
        }

        self.draw_lights(&lights, subject, columns, area, buf);
        if subject.menu_button == Some(MenuButton::Lit) {
            ground::light_button(buf, button, &self.shades);
        }
    }

    /// Lays the ground of a row whose icon is at `icon_x` under what it holds, and a lighter one
    /// under each of `matches`.
    fn lay_ground(
        &self,
        subject: &Subject<'_>,
        area: Rect,
        icon_x: u16,
        matches: &[Rect],
        buf: &mut Buffer,
    ) {
        let greys = [Ink::Rest, Ink::Quiet].map(|ink| self.shades.ink(ink));
        let under_matches: Vec<(Position, Color)> = matches
            .iter()
            .flat_map(|cells| cells.positions())
            .map(|position| {
                let colour = buf[position].fg;
                let is_grey = greys.contains(&colour);
                (position, if is_grey { Color::Reset } else { colour })
            })
            .collect();

        if self.knows_colours() {
            ground::tint(buf, area, &self.shades, subject.ground());
        } else {
            // An underline starts at the icon, so it leaves the guide alone.
            let ground = subject.unmarked_ground();
            let from = if ground == Ground::Hover { icon_x } else { 0 };
            ground::lay(buf, clamped(area, from..area.width), &self.shades, ground);
        }

        for (position, colour) in under_matches {
            let cell = &mut buf[position];
            if let Some(style) = self.shades.matched(subject.ground(), colour) {
                cell.set_style(style);
            } else {
                // Toggled, so a match on the reversed cursor row reads as a gap in the bar.
                cell.modifier ^= Modifier::REVERSED;
                cell.modifier |= Modifier::UNDERLINED;
            }
        }
    }

    fn knows_colours(&self) -> bool {
        self.shades.on(Ground::Plain, Color::Reset).is_some()
    }

    /// Whether something at `at`, in epoch milliseconds, belongs to the newest turn.
    fn is_this_turn(&self, at: u64) -> bool {
        self.turn_start.is_none_or(|start| at > start)
    }

    fn denial(&self, subject: &Subject<'_>) -> Option<Denial> {
        let hides = |path: &Path| subject.is_closed_folder() && path.starts_with(&subject.path);
        let flashing = self
            .flash
            .iter()
            .filter(|(path, _)| *path == subject.path || hides(path))
            .map(|&(_, ago)| ago)
            .min();
        if let Some(ago) = flashing {
            return Some(Denial::Flashing(ago));
        }

        self.denied
            .contains(subject.path.as_path())
            .then_some(Denial::ThisTurn)
    }

    fn touches_on(&self, subject: &Subject<'_>) -> impl Iterator<Item = &Touch> {
        self.touches
            .iter()
            .flat_map(|touches| touches.on_row(subject.node, &subject.path))
    }

    /// The colour a change of this turn gives the name.
    fn hue(&self, subject: &Subject<'_>) -> Option<Color> {
        let changed_at = subject.file.and_then(|file| file.changed_at);
        subject
            .badge()
            .filter(|badge| matches!(badge, Badge::Edited | Badge::Created | Badge::Deleted))
            .filter(|_| changed_at.is_some_and(|at| self.is_this_turn(at)))
            .map(theme::badge_color)
    }

    /// The name in `hue`, else grey.
    fn name_style(&self, subject: &Subject<'_>, hue: Option<Color>) -> Style {
        let is_ignored = subject.row.dimmed && !subject.row.ghost;
        let grey = if subject.stands_out() {
            Color::Reset
        } else if is_ignored || subject.row.ghost {
            self.shades.ink(Ink::Quiet)
        } else {
            self.shades.ink(Ink::Rest)
        };

        let style = Style::new().fg(hue.unwrap_or(grey));
        if subject.row.ghost {
            style.add_modifier(Modifier::CROSSED_OUT)
        } else if is_ignored && hue.is_none() {
            style.add_modifier(Modifier::ITALIC)
        } else {
            style
        }
    }

    /// A folder's chevron; on a file, `lit`, the badge of the call whose light is on it, else its
    /// own, else its type.
    fn icon(&self, subject: &Subject<'_>, lit: Option<Badge>) -> (&'static str, Color) {
        if subject.is_folder() {
            let chevron = if subject.node.is_expanded() {
                self.glyphs.chevron_open
            } else {
                self.glyphs.chevron_closed
            };
            let badge = subject.badge();
            let colour = badge.map(|badge| self.badge_ink(badge));
            return (chevron, colour.unwrap_or(self.shades.ink(Ink::Quiet)));
        }
        if matches!(subject.denial, Some(Denial::Flashing(_))) {
            let glyph = if subject.coverage == Coverage::Unguarded {
                self.type_icon(subject)
            } else {
                self.glyphs.lock
            };
            return (glyph, self.shades.ink(Ink::Faint));
        }

        match lit.or(subject.badge()) {
            Some(badge) => (self.glyphs.badge(badge), self.badge_ink(badge)),
            None => (self.type_icon(subject), self.shades.ink(Ink::Faint)),
        }
    }

    fn type_icon(&self, subject: &Subject<'_>) -> &'static str {
        match subject.node.kind() {
            Kind::Symlink { .. } => self.glyphs.symlink,
            Kind::File if is_instruction_file(self.tree, subject.row.id) => self.glyphs.instruction,
            _ => self.glyphs.file_icon(&printable(subject.node.name())),
        }
    }

    /// The colour of `badge`'s glyph: a commit's and a push's are as grey as an untouched name.
    fn badge_ink(&self, badge: Badge) -> Color {
        match theme::badge_color(badge) {
            Color::Reset => self.shades.ink(Ink::Rest),
            colour => colour,
        }
    }

    /// What the row's right end has to say, most important first. A row pointed at that has
    /// nothing says one quiet fact.
    fn facts(&self, subject: &Subject<'_>) -> Vec<Fact> {
        let mut facts: Vec<Fact> = [
            subject
                .is_marked
                .then(|| Span::styled(self.glyphs.check, Color::Reset)),
            self.lock(subject),
            self.folder_badge(subject)
                .map(|badge| Span::styled(self.glyphs.badge(badge), self.badge_ink(badge))),
        ]
        .into_iter()
        .flatten()
        .map(Fact::from)
        .collect();
        facts.extend(self.word(subject));

        if facts.is_empty() && subject.pointed != Pointed::No {
            facts.extend(self.quiet_fact(subject));
        }
        if facts.is_empty() && self.is_ignored(subject) && !self.glyphs.ignored.is_empty() {
            facts.push(self.quiet(self.glyphs.ignored).into());
        }
        facts
    }

    fn quiet(&self, text: impl Into<Cow<'static, str>>) -> Span<'static> {
        Span::styled(text, self.quiet_style())
    }

    fn quiet_style(&self) -> Style {
        Style::new().fg(self.shades.ink(Ink::Quiet))
    }

    /// The lock of a row that carries a guard, of one a folder's guard covers while it is
    /// pointed at, and, in red, of one an edit was denied on this turn. A file's lock takes the
    /// place of its icon while that denial flashes.
    fn lock(&self, subject: &Subject<'_>) -> Option<Span<'static>> {
        let colour = match (subject.denial, subject.coverage) {
            (_, Coverage::Unguarded) => return None,
            (Some(Denial::Flashing(_)), _) if !subject.is_folder() => return None,
            (Some(Denial::ThisTurn), _) => Color::Red,
            (_, Coverage::Own) => self.shades.ink(Ink::Rest),
            (_, Coverage::Inherited) if subject.pointed == Pointed::No => return None,
            (_, Coverage::Inherited) => self.shades.ink(Ink::Quiet),
        };

        Some(Span::styled(self.glyphs.lock, colour))
    }

    /// A folder's own badge, else what the agent did inside it while it is closed.
    fn folder_badge(&self, subject: &Subject<'_>) -> Option<Badge> {
        if !subject.is_folder() {
            return None;
        }

        subject.badge().or_else(|| {
            let badges = self.badges.filter(|_| subject.is_closed_folder())?;
            badge_inside(badges, &subject.path)
        })
    }

    /// Why an edit did not land, what a merge left, or how many lines changed; on a file git
    /// counts no lines of, its status letter. An open folder leaves all of it to its rows.
    fn word(&self, subject: &Subject<'_>) -> Option<Fact> {
        if subject.denial == Some(Denial::ThisTurn) {
            return Some(Span::styled("denied", Color::Red).into());
        }
        let repo = self.repo.filter(|_| self.shows_git())?;
        if subject.is_folder() && !subject.is_closed_folder() {
            return None;
        }
        let status = subject.node.git_status();
        if status == Some(GitStatus::Conflicted) {
            let letter = theme::git_status_glyph(GitStatus::Conflicted).0;
            let conflict = Fact::from(Span::styled("conflict", Color::Red));
            return Some(conflict.or(Span::styled(letter, Color::Red)));
        }

        let counts = repo
            .line_counts
            .get(&self.tree.relative_path(subject.row.id))
            .map(|&counts| counts_text(counts, self.glyphs))
            .filter(|counts| !counts.is_empty());
        let letter = status
            .filter(|&status| status != GitStatus::Ignored && !subject.is_folder())
            .map(|status| theme::git_status_glyph(status).0.to_owned());

        counts.or(letter).map(|text| self.quiet(text).into())
    }

    /// Why git leaves the row out, else how old it is.
    fn quiet_fact(&self, subject: &Subject<'_>) -> Option<Fact> {
        if self.is_ignored(subject) {
            return Some(self.quiet("ignored").into());
        }
        if self.shows_git() && self.is_untracked(subject) {
            return Some(self.quiet("untracked").into());
        }

        let has_ages = self.columns.contains(&ColumnChoice::Modified);
        (self.says_age && !has_ages)
            .then(|| self.age(subject))
            .flatten()
            .map(|(age, style)| Span::styled(age, style).into())
    }

    fn shows_git(&self) -> bool {
        self.columns.contains(&ColumnChoice::Git)
    }

    fn is_ignored(&self, subject: &Subject<'_>) -> bool {
        self.shows_git() && subject.row.dimmed && !subject.row.ghost
    }

    /// Whether git tracks nothing in it. The status a folder rolls up from a file inside does
    /// not count.
    fn is_untracked(&self, subject: &Subject<'_>) -> bool {
        let id = subject.row.id;
        let holds_changes = || {
            let path = self.tree.relative_path(id);
            self.tree
                .git_statuses()
                .keys()
                .any(|changed| *changed != path && changed.starts_with(&path))
        };

        self.tree.in_untracked_folder(id)
            || (subject.node.git_status() == Some(GitStatus::Untracked) && !holds_changes())
    }

    /// How long the newest call still running on it has run, in the working colour, else how long
    /// since the agent touched it, else since it was last changed on disk.
    fn age(&self, subject: &Subject<'_>) -> Option<(String, Style)> {
        let now = epoch_millis(self.now);
        let running = self
            .touches_on(subject)
            .filter(|touch| touch.is_running(now))
            .map(|touch| touch.at)
            .max();
        if let Some(started_at) = running {
            let style = Style::new().fg(theme::WORKING);
            return Some((elapsed(started_at, self.now), style));
        }

        let touched = subject
            .file
            .map(|file| UNIX_EPOCH + Duration::from_millis(file.at));

        touched
            .or(subject.node.modified())
            .map(|at| (format_age(at, self.now), self.quiet_style()))
    }

    /// A symlink's arrow and the target it names.
    fn link(&self, node: &Node) -> Option<(String, Style)> {
        let Kind::Symlink { link, target } = node.kind() else {
            return None;
        };
        let colour = match target {
            SymlinkTarget::InRoot | SymlinkTarget::OutOfRoot => self.shades.ink(Ink::Quiet),
            SymlinkTarget::Broken => Color::Red,
        };
        let text = format!("{} {}", self.glyphs.link_arrow, printable(link.as_os_str()));

        Some((text, Style::new().fg(colour)))
    }

    fn detail(&self, detail: ColumnChoice, subject: &Subject<'_>) -> (String, Style) {
        if detail == ColumnChoice::Modified {
            return self.age(subject).unwrap_or_default();
        }

        let node = subject.node;
        let scanned = |format: fn(&Totals) -> String| match node.scan() {
            ScanState::Done(totals) => format(totals),
            ScanState::Scanning(_) => self.glyphs.pending.to_owned(),
            ScanState::Unscanned | ScanState::Blank => String::new(),
        };
        let text = match (detail, node.kind()) {
            (ColumnChoice::Git | ColumnChoice::Modified, _) | (_, Kind::Symlink { .. }) => {
                String::new()
            }
            (_, _) if subject.row.ghost => String::new(),
            (ColumnChoice::Lines, _) => scanned(|totals| format_lines(totals.lines)),
            (ColumnChoice::Size, Kind::File) => format_size(node.size()),
            (ColumnChoice::Size, Kind::Dir) => scanned(|totals| format_size(totals.bytes)),
        };

        let style = if detail == ColumnChoice::Lines && self.is_long_file(node) {
            self.quiet_style().add_modifier(Modifier::BOLD)
        } else {
            self.quiet_style()
        };
        (text, style)
    }

    /// Whether the node is a file whose finished scan counted more lines than the limit.
    fn is_long_file(&self, node: &Node) -> bool {
        match (self.long_file_lines, node.kind(), node.scan()) {
            (Some(limit), Kind::File, ScanState::Done(totals)) => totals.lines > limit.get(),
            _ => false,
        }
    }
}

/// What the agent did strictly below `folder`: the one way every changed file there changed, an
/// edit when they changed in several, else a commit, a push or a read.
fn badge_inside(badges: &BTreeMap<PathBuf, FileBadge>, folder: &Path) -> Option<Badge> {
    // A folder's descendants sort straight after it.
    let inside: HashSet<Badge> = badges
        .range::<Path, _>((Bound::Excluded(folder), Bound::Unbounded))
        .take_while(|(path, _)| path.starts_with(folder))
        .map(|(_, file)| file.badge)
        .collect();
    let mut changes = [Badge::Edited, Badge::Created, Badge::Deleted]
        .into_iter()
        .filter(|badge| inside.contains(badge));

    match (changes.next(), changes.next()) {
        (Some(only), None) => Some(only),
        (Some(_), Some(_)) => Some(Badge::Edited),
        (None, _) => [Badge::Committed, Badge::Pushed, Badge::Read]
            .into_iter()
            .find(|badge| inside.contains(badge)),
    }
}

/// `cells` of the row at `area`, those past its right edge left out.
fn clamped(area: Rect, cells: Range<u16>) -> Rect {
    let start = cells.start.min(area.width);
    let end = cells.end.min(area.width);
    Rect::new(area.x + start, area.y, end.saturating_sub(start), 1)
}

/// `+added −deleted`, each side left out when zero.
pub(super) fn counts_text(counts: LineCounts, glyphs: &Glyphs) -> String {
    let LineCounts { added, deleted } = counts;
    let sides = [("+", added), (glyphs.minus, deleted)];

    sides
        .into_iter()
        .filter(|&(_, lines)| lines > 0)
        .map(|(sign, lines)| format!("{sign}{}", format_lines(lines)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Bytes in binary units: `1023B`, `9.9K`, `12K`.
pub(super) fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes}B");
    }

    let units = ["K", "M", "G", "T"];
    let (unit, divisor) = units
        .iter()
        .zip((1..).map(|power| 1024_u128.pow(power)))
        .take_while(|&(_, divisor)| divisor <= u128::from(bytes))
        .last()
        .expect("1024 <= bytes, so K always fits");
    scaled(u128::from(bytes), divisor, unit)
}

/// Line counts: `999`, `3.0k`, `999k`, `1.2M`.
fn format_lines(lines: u64) -> String {
    match lines {
        0..1_000 => lines.to_string(),
        1_000..1_000_000 => scaled(u128::from(lines), 1_000, "k"),
        _ => scaled(u128::from(lines), 1_000_000, "M"),
    }
}

/// `value / divisor` with one truncated decimal below 10, whole above.
fn scaled(value: u128, divisor: u128, unit: &str) -> String {
    let tenths = value * 10 / divisor;
    if tenths < 100 {
        format!("{}.{}{unit}", tenths / 10, tenths % 10)
    } else {
        format!("{}{unit}", value / divisor)
    }
}

/// Time since `modified`: `now`, then minutes, hours, days, weeks, months and years.
pub(super) fn format_age(modified: SystemTime, now: SystemTime) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const WEEK: u64 = 7 * DAY;
    const MONTH: u64 = 30 * DAY;
    const YEAR: u64 = 365 * DAY;

    let secs = now.duration_since(modified).unwrap_or_default().as_secs();
    match secs {
        0..MINUTE => "now".to_owned(),
        MINUTE..HOUR => format!("{}m", secs / MINUTE),
        HOUR..DAY => format!("{}h", secs / HOUR),
        DAY..WEEK => format!("{}d", secs / DAY),
        WEEK..MONTH => format!("{}w", secs / WEEK),
        MONTH..YEAR => format!("{}mo", secs / MONTH),
        YEAR.. => format!("{}y", secs / YEAR),
    }
}

/// An instruction file `OpenCode` loads: every `AGENTS.md`, and a `CLAUDE.md` whose folder has
/// no plain-file `AGENTS.md` (a symlinked one leaves the brain on `CLAUDE.md`).
fn is_instruction_file(tree: &Tree, id: NodeId) -> bool {
    let name = tree.node(id).name();
    name == "AGENTS.md"
        || (name == "CLAUDE.md"
            && !tree
                .find(&tree.path(id).with_file_name("AGENTS.md"))
                .is_some_and(|agents| matches!(tree.node(agents).kind(), Kind::File)))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};
    use std::time::Instant;

    use agent_filetree::git_status::{Branch, Head};
    use agent_filetree::guards::paths::PathCase;
    use agent_filetree::search::Syntax;
    use agent_filetree::theme::{GlyphSet, TerminalColours};
    use agent_filetree::tree::{ScanDone, SortOrder};
    use agent_filetree_core::{Activity, FeedLine, GuardPath, Kind as ActivityKind, Phase, Store};
    use agent_filetree_core::{GitAction, WriteKind};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::buffer::Cell;

    use super::*;
    use crate::app::flow_for_input;
    use crate::test_fs::{self, MemFs, NOW_MS, SyntheticFs, dir, file, link};
    use crate::ui::tests::{app_with_config, press, render_sized, row_text, van_helsing_shades};

    const ROOT: &str = "/w";
    const MINUTE_MS: u64 = 60_000;
    const DAY: u64 = 86_400;

    /// When the scene's newest turn began.
    const TURN_START: u64 = NOW_MS - 10 * MINUTE_MS;
    /// A time in the scene's newest turn, four minutes ago.
    const THIS_TURN: u64 = NOW_MS - 4 * MINUTE_MS;
    /// A time in the turn before it.
    const EARLIER: u64 = NOW_MS - 30 * MINUTE_MS;

    fn at(path: &str) -> PathBuf {
        Path::new(ROOT).join(path)
    }

    fn counts(added: u64, deleted: u64) -> LineCounts {
        LineCounts { added, deleted }
    }

    fn project_fs() -> MemFs {
        MemFs {
            dirs: HashMap::from([
                (
                    ROOT.into(),
                    vec![
                        dir("docs", 6 * DAY),
                        dir("src", 6 * DAY),
                        dir("target", 6 * DAY),
                        file(".env", 90, 6 * DAY),
                        file("AGENTS.md", 2_400, 6 * DAY),
                        file("Cargo.lock", 9_000, 6 * DAY),
                        file("LICENSE", 1_100, 6 * DAY),
                        link("link", "docs/guide.md", 6 * DAY),
                    ],
                ),
                (at("docs"), vec![file("guide.md", 1_200, 6 * DAY)]),
                (
                    at("src"),
                    vec![dir("auth", 6 * DAY), file("main.rs", 700, 6 * DAY)],
                ),
                (
                    at("src/auth"),
                    vec![
                        file("mod.rs", 300, 6 * DAY),
                        file("session.rs", 5_000, 6 * DAY),
                    ],
                ),
            ]),
            links: HashMap::from([(at("link"), Some(at("docs/guide.md")))]),
            ..MemFs::default()
        }
    }

    /// A small project and what is known of it: `src` and `src/auth` are open, `docs` and the
    /// ignored `target` closed. Nothing has happened in it yet.
    struct Scene {
        tree: Tree,
        rows: Vec<Row>,
        badges: BTreeMap<PathBuf, FileBadge>,
        denied: BTreeSet<PathBuf>,
        touches: BTreeMap<PathBuf, Vec<Touch>>,
        feed: VecDeque<FeedLine>,
        repo: RepoView,
        guards: Guards,
        marks: Marks,
        cascades: Cascades,
    }

    impl Scene {
        fn new() -> Self {
            let fs = project_fs();
            let mut tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
            for folder in ["src", "src/auth"] {
                let id = tree.find(Path::new(folder)).unwrap();
                tree.expand(id, &fs).unwrap();
            }

            let mut scene = Self::of(tree);
            scene.set_git(&[("target", GitStatus::Ignored), (".env", GitStatus::Ignored)]);
            scene
        }

        fn of(tree: Tree) -> Self {
            let head = Head::Branch("main".into());
            let branch = Branch {
                head,
                upstream: None,
                ahead_behind: None,
                dirty: 0,
            };

            Self {
                rows: tree.visible_rows(),
                badges: BTreeMap::new(),
                denied: BTreeSet::new(),
                touches: BTreeMap::new(),
                feed: VecDeque::new(),
                repo: RepoView::new(branch, HashMap::new()),
                guards: Guards {
                    dir: ROOT.into(),
                    prefix: PathBuf::new(),
                    file: "/state/g.json".into(),
                    paths: [].into(),
                    case: PathCase::Sensitive,
                },
                marks: Marks::default(),
                cascades: Cascades::default(),
                tree,
            }
        }

        fn set_git(&mut self, statuses: &[(&str, GitStatus)]) {
            let statuses = statuses
                .iter()
                .map(|&(path, status)| (path.into(), status))
                .collect();
            self.tree.set_git_statuses(statuses);
            self.refresh();
        }

        fn refresh(&mut self) {
            let deleted: Vec<&Path> = self
                .badges
                .iter()
                .filter(|(_, file)| file.badge == Badge::Deleted)
                .map(|(path, _)| path.as_path())
                .collect();
            self.rows = self.tree.rows_with_ghosts(deleted);
        }

        /// The scene once the agent has left `badge` on `path` by changing it at `changed_at`.
        fn changed(mut self, path: &str, badge: Badge, changed_at: u64) -> Self {
            let file = FileBadge {
                badge,
                at: changed_at,
                changed_at: Some(changed_at),
            };
            self.badges.insert(at(path), file);
            self.refresh();
            self
        }

        fn read(mut self, path: &str, read_at: u64) -> Self {
            let file = FileBadge {
                badge: Badge::Read,
                at: read_at,
                changed_at: None,
            };
            self.badges.insert(at(path), file);
            self
        }

        fn counted(mut self, path: &str, counts: LineCounts) -> Self {
            self.repo.line_counts.insert(path.into(), counts);
            self
        }

        fn guarded(mut self, path: &str) -> Self {
            self.guards
                .paths
                .insert(GuardPath::try_from(path.to_owned()).unwrap());
            self
        }

        fn denied(mut self, path: &str) -> Self {
            self.denied.insert(at(path));
            self
        }

        /// The scene once `records` have folded into its session.
        fn after(mut self, records: &[Activity]) -> Self {
            let mut store = Store::default();
            for record in records {
                store.apply(record);
            }
            let family = store.family("ses_a").unwrap();
            self.touches = family.touches.clone();
            self.feed = family.feed.clone();
            self
        }

        fn index(&self, path: &str) -> usize {
            self.rows
                .iter()
                .position(|row| self.tree.path(row.id) == at(path))
                .unwrap_or_else(|| panic!("no row {path}"))
        }

        /// It in text glyphs with details off, the pane focused and the cursor on no row.
        fn view(&self) -> TreeView<'_> {
            TreeView {
                tree: &self.tree,
                rows: &self.rows,
                offset: 0,
                lines: self.rows.len().into(),
                cursor: usize::MAX,
                hovered: None,
                menu_button: None,
                glyphs: GlyphSet::Text.glyphs(),
                now: test_fs::now(),
                matcher: None,
                searched: None,
                marks: &self.marks,
                repo: Some(&self.repo),
                badges: Some(&self.badges),
                denied: self.denied.iter().map(PathBuf::as_path).collect(),
                turn_start: Some(TURN_START),
                columns: vec![ColumnChoice::Git],
                says_age: true,
                long_file_lines: None,
                guards: Some(&self.guards),
                flash: Vec::new(),
                touches: Some(ShownTouches {
                    rows: &self.touches,
                    feed: &self.feed,
                    hidden_calls: HashSet::new(),
                }),
                shimmers: true,
                cascades: &self.cascades,
                shades: Shades::default(),
                cursor_ground: Ground::Band,
            }
        }

        /// Draws [`Self::view`] `width` cells wide, once `adjust` has had its say.
        fn draw<'a>(
            &'a self,
            width: u16,
            adjust: impl FnOnce(TreeView<'a>) -> TreeView<'a>,
        ) -> Drawn {
            let area = Rect::new(0, 0, width, u16::try_from(self.rows.len()).unwrap());
            let mut buffer = Buffer::empty(area);
            adjust(self.view()).render(area, &mut buffer);

            Drawn {
                buffer,
                rows: self.rows.iter().map(|row| self.tree.path(row.id)).collect(),
            }
        }

        /// [`Self::draw`] 34 cells wide on Van Helsing's colours, with the cursor on `cursor`.
        fn in_colour(&self, cursor: &str) -> Drawn {
            self.draw(34, |view| TreeView {
                cursor: self.index(cursor),
                shades: van_helsing_shades(),
                ..view
            })
        }
    }

    /// A drawn scene, read back by path.
    struct Drawn {
        buffer: Buffer,
        rows: Vec<PathBuf>,
    }

    impl Drawn {
        #[track_caller]
        fn cells(&self, path: &str) -> Vec<&Cell> {
            let y = self
                .rows
                .iter()
                .position(|row| *row == at(path))
                .unwrap_or_else(|| panic!("no row {path}"));
            let y = u16::try_from(y).unwrap();
            (0..self.buffer.area.width)
                .map(|x| &self.buffer[(x, y)])
                .collect()
        }

        /// The row's text, its trailing blanks cut.
        #[track_caller]
        fn text(&self, path: &str) -> String {
            let text: String = self.cells(path).iter().map(|cell| cell.symbol()).collect();
            text.trim_end().to_owned()
        }

        /// The cells of `part` where it first shows in the row, in text glyphs.
        #[track_caller]
        fn part(&self, path: &str, part: &str) -> Vec<&Cell> {
            let text = self.text(path);
            let start = text
                .find(part)
                .unwrap_or_else(|| panic!("{part:?} is not in {text:?}"));
            self.cells(path)[start..start + part.len()].to_vec()
        }

        /// The one look every cell of `part` shares.
        #[track_caller]
        fn look(&self, path: &str, part: &str) -> (Color, Modifier) {
            let cells = self.part(path, part);
            let look = (cells[0].fg, cells[0].modifier);
            for cell in cells {
                assert_eq!((cell.fg, cell.modifier), look, "{part:?} of {path}");
            }
            look
        }

        #[track_caller]
        fn colour(&self, path: &str, part: &str) -> Color {
            self.look(path, part).0
        }

        /// The one ground the whole row lies on.
        #[track_caller]
        fn ground(&self, path: &str) -> Color {
            let cells = self.cells(path);
            for cell in &cells {
                assert_eq!(cell.bg, cells[0].bg, "{path}");
            }
            cells[0].bg
        }

        fn is_reversed(&self, path: &str) -> bool {
            self.cells(path)
                .iter()
                .all(|cell| cell.modifier.contains(Modifier::REVERSED))
        }
    }

    fn call(call_id: &str, path: &str, at_ms: u64, phase: Phase, kind: ActivityKind) -> Activity {
        Activity {
            paths: vec![at(path)],
            at: at_ms,
            ..test_fs::activity(call_id, kind, phase)
        }
    }

    fn started(path: &str, kind: ActivityKind) -> Activity {
        call(path, path, NOW_MS, Phase::Started, kind)
    }

    /// A call on `path` from `NOW_MS` that ends `phase` 100 ms later.
    fn short_call(path: &str, kind: ActivityKind, phase: Phase) -> [Activity; 2] {
        [
            started(path, kind),
            call(path, path, NOW_MS + 100, phase, kind),
        ]
    }

    fn after_ms(ms: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(ms)
    }

    /// The shades on Alucard, a light theme.
    fn alucard_shades() -> Shades {
        Shades::new(&TerminalColours {
            foreground: [0x1f, 0x1f, 0x1f],
            background: [0xf7, 0xf5, 0xf2],
            slots: [
                [0xf7, 0xf5, 0xf2],
                [0xde, 0x12, 0x1d],
                [0x14, 0x71, 0x0a],
                [0xc0, 0x25, 0xba],
                [0x77, 0x4c, 0xfb],
                [0xc7, 0x0f, 0x6f],
                [0x0c, 0x77, 0xa7],
                [0x1f, 0x1f, 0x1f],
                [0x63, 0x5d, 0x97],
                [0xf8, 0x16, 0x22],
                [0x19, 0x8d, 0x0c],
                [0xdb, 0x44, 0xd3],
                [0x86, 0x6e, 0xfc],
                [0xe4, 0x13, 0x80],
                [0x11, 0x8d, 0xc5],
                [0x2c, 0x2b, 0x31],
            ],
        })
    }

    /// The agent has edited, created, deleted, read and committed; a merge has stopped; and
    /// someone else has changed a file.
    fn busy() -> Scene {
        let mut scene = Scene::new()
            .changed("src/auth/session.rs", Badge::Edited, THIS_TURN)
            .changed("src/auth/token.rs", Badge::Deleted, THIS_TURN)
            .changed("docs/guide.md", Badge::Created, THIS_TURN)
            .changed("LICENSE", Badge::Committed, THIS_TURN)
            .read("AGENTS.md", THIS_TURN)
            .counted("src/auth/session.rs", counts(4, 9))
            .counted("src/auth/token.rs", counts(0, 96))
            .counted("docs", counts(72, 0))
            .counted("src/main.rs", counts(6, 1))
            .guarded("Cargo.lock");
        scene.set_git(&[
            ("target", GitStatus::Ignored),
            (".env", GitStatus::Ignored),
            ("src/auth/mod.rs", GitStatus::Conflicted),
            ("src/main.rs", GitStatus::Modified),
        ]);
        scene
    }

    #[test]
    fn draws_a_busy_tree_in_each_glyph_set() {
        let scene = busy();
        for (name, set) in [
            ("busy_nerd", GlyphSet::Nerd),
            ("busy_plain", GlyphSet::Plain),
            ("busy_text", GlyphSet::Text),
        ] {
            let drawn = scene.draw(34, |view| TreeView {
                glyphs: set.glyphs(),
                cursor: scene.index("src/auth/session.rs"),
                shades: van_helsing_shades(),
                ..view
            });
            insta::assert_snapshot!(name, screen(&drawn));
        }
    }

    #[test]
    fn draws_a_busy_tree_at_each_width() {
        let scene = busy();
        for width in [28, 48, 80] {
            let drawn = scene.draw(width, |view| view);
            insta::assert_snapshot!(format!("busy_at_{width}"), screen(&drawn));
        }
    }

    /// The screen's rows, each closed by a bar where the pane ends.
    fn screen(drawn: &Drawn) -> String {
        let rows = drawn.buffer.area.rows().map(|row| {
            let text: String = row
                .positions()
                .map(|position| drawn.buffer[position].symbol())
                .collect();
            format!("{text}|\n")
        });
        rows.collect()
    }

    #[test]
    fn a_name_is_lit_only_by_this_turns_changes() {
        let changed = |badge, at| Scene::new().changed("LICENSE", badge, at);
        for (case, scene, badge, icon, name) in [
            (
                "read",
                Scene::new().read("LICENSE", THIS_TURN),
                "R",
                Color::Blue,
                Color::Reset,
            ),
            (
                "edited",
                changed(Badge::Edited, THIS_TURN),
                "E",
                Color::Yellow,
                Color::Yellow,
            ),
            (
                "created",
                changed(Badge::Created, THIS_TURN),
                "N",
                Color::Green,
                Color::Green,
            ),
            (
                "committed",
                changed(Badge::Committed, THIS_TURN),
                "C",
                Color::Reset,
                Color::Reset,
            ),
            (
                "pushed",
                changed(Badge::Pushed, THIS_TURN),
                "P",
                Color::Reset,
                Color::Reset,
            ),
            (
                "edited before",
                changed(Badge::Edited, EARLIER),
                "E",
                Color::Yellow,
                Color::Reset,
            ),
        ] {
            let drawn = scene.draw(34, |view| view);

            assert_eq!(drawn.text("LICENSE"), format!("{badge} LICENSE"), "{case}");
            assert_eq!(
                drawn.look("LICENSE", badge),
                (icon, Modifier::empty()),
                "{case}"
            );
            assert_eq!(
                drawn.look("LICENSE", "LICENSE"),
                (name, Modifier::empty()),
                "{case}"
            );
        }
    }

    #[test]
    fn a_file_edited_before_and_read_since_stays_unlit() {
        let mut scene = Scene::new().changed("LICENSE", Badge::Edited, EARLIER);
        scene.badges.get_mut(&at("LICENSE")).unwrap().at = THIS_TURN;

        assert_eq!(
            scene.draw(34, |view| view).colour("LICENSE", "LICENSE"),
            Color::Reset
        );
    }

    #[test]
    fn a_whole_session_is_one_turn_while_none_has_ended() {
        let scene = Scene::new().changed("LICENSE", Badge::Edited, EARLIER);

        let drawn = scene.draw(34, |view| TreeView {
            turn_start: None,
            ..view
        });

        assert_eq!(drawn.colour("LICENSE", "LICENSE"), Color::Yellow);
    }

    #[test]
    fn a_deleted_file_is_struck_out_and_loses_its_red_with_its_turn() {
        for (deleted_at, name) in [(THIS_TURN, Color::Red), (EARLIER, Color::DarkGray)] {
            let scene = Scene::new().changed("src/gone.rs", Badge::Deleted, deleted_at);

            let drawn = scene.draw(34, |view| view);

            assert_eq!(drawn.text("src/gone.rs"), " D gone.rs");
            assert_eq!(drawn.colour("src/gone.rs", "D"), Color::Red);
            assert_eq!(
                drawn.look("src/gone.rs", "gone.rs"),
                (name, Modifier::CROSSED_OUT)
            );
        }
    }

    #[test]
    fn untouched_rows_are_three_greys() {
        let drawn = Scene::new().in_colour("docs");
        let shades = van_helsing_shades();
        let [rest, quiet, faint] = [Ink::Rest, Ink::Quiet, Ink::Faint].map(|ink| shades.ink(ink));

        for (path, icon, name, icon_ink, name_ink, modifier) in [
            ("LICENSE", ".", "LICENSE", faint, rest, Modifier::empty()),
            (
                "AGENTS.md",
                "*",
                "AGENTS.md",
                faint,
                rest,
                Modifier::empty(),
            ),
            ("target", "+", "target", quiet, quiet, Modifier::ITALIC),
            (".env", ".", ".env", faint, quiet, Modifier::ITALIC),
            ("src", "-", "src", quiet, rest, Modifier::empty()),
            ("link", "@", "link", faint, rest, Modifier::empty()),
        ] {
            assert_eq!(drawn.cells(path)[0].fg, icon_ink, "{icon} of {path}");
            assert_eq!(drawn.look(path, name), (name_ink, modifier), "{path}");
        }
    }

    #[test]
    fn an_ignored_file_the_agent_changed_is_lit_like_any_other() {
        let scene = Scene::new().changed(".env", Badge::Edited, THIS_TURN);

        let look = scene.draw(34, |view| view).look(".env", ".env");

        assert_eq!(look, (Color::Yellow, Modifier::empty()));
    }

    #[test]
    fn a_folder_the_agent_changed_colours_its_chevron_and_ends_with_its_badge() {
        let scene = Scene::new().changed("docs", Badge::Created, THIS_TURN);

        let drawn = scene.draw(20, |view| view);

        assert_eq!(drawn.text("docs"), "+ docs             N");
        for part in ["+", "docs", "N"] {
            assert_eq!(drawn.colour("docs", part), Color::Green, "{part}");
        }
    }

    #[test]
    fn a_closed_folder_ends_with_what_the_agent_did_inside() {
        let cases = [
            (
                vec![(Badge::Edited, "a"), (Badge::Edited, "b")],
                "E",
                Color::Yellow,
            ),
            (
                vec![(Badge::Created, "a"), (Badge::Read, "b")],
                "N",
                Color::Green,
            ),
            (
                vec![(Badge::Created, "a"), (Badge::Deleted, "b")],
                "E",
                Color::Yellow,
            ),
            (
                vec![(Badge::Read, "a"), (Badge::Read, "b")],
                "R",
                Color::Blue,
            ),
            (
                vec![(Badge::Committed, "a"), (Badge::Read, "b")],
                "C",
                Color::Reset,
            ),
            (vec![(Badge::Pushed, "a")], "P", Color::Reset),
        ];
        for (inside, badge, colour) in cases {
            let scene = inside.iter().fold(Scene::new(), |scene, &(badge, name)| {
                scene.changed(&format!("docs/deep/{name}"), badge, THIS_TURN)
            });

            let drawn = scene.draw(20, |view| view);

            assert_eq!(
                drawn.text("docs"),
                format!("+ docs             {badge}"),
                "{inside:?}"
            );
            assert_eq!(drawn.colour("docs", badge), colour, "{inside:?}");
            assert_eq!(drawn.colour("docs", "docs"), Color::Reset, "{inside:?}");
        }
    }

    #[test]
    fn a_sibling_with_a_longer_name_is_not_inside_the_folder() {
        let scene = Scene::new().changed("docs-old/a.md", Badge::Edited, THIS_TURN);

        assert_eq!(scene.draw(20, |view| view).text("docs"), "+ docs");
    }

    #[test]
    fn counts_are_quiet_and_an_open_folder_leaves_them_to_its_files() {
        let scene = busy()
            .counted("src", counts(10, 106))
            .counted("LICENSE", counts(1_500, 0));

        let drawn = scene.in_colour("target");

        let quiet = van_helsing_shades().ink(Ink::Quiet);
        for (path, text) in [
            ("src/main.rs", "+6 -1"),
            ("docs", "+72"),
            ("LICENSE", "+1.5k"),
            ("src/auth/token.rs", "-96"),
        ] {
            assert!(drawn.text(path).ends_with(text) || path == "docs", "{path}");
            assert_eq!(drawn.colour(path, text), quiet, "{path}");
        }
        assert_eq!(drawn.text("src"), "- src");
    }

    #[test]
    fn a_changed_file_with_no_count_ends_with_its_git_letter() {
        for (status, letter) in [
            (GitStatus::Modified, "M"),
            (GitStatus::Added, "A"),
            (GitStatus::Renamed, "R"),
            (GitStatus::Untracked, "?"),
        ] {
            let mut scene = Scene::new();
            scene.set_git(&[("LICENSE", status)]);

            let drawn = scene.draw(20, |view| view);

            assert_eq!(
                drawn.text("LICENSE"),
                format!(". LICENSE          {letter}")
            );
            assert_eq!(drawn.colour("LICENSE", letter), Color::DarkGray);
        }
    }

    #[test]
    fn a_conflict_says_so_in_red_in_place_of_its_counts() {
        let mut scene = Scene::new().counted("LICENSE", counts(6, 1));
        scene.set_git(&[("LICENSE", GitStatus::Conflicted)]);

        for (width, text, word) in [
            (19, ". LICENSE  conflict", "conflict"),
            (18, ". LICENSE        U", "U"),
        ] {
            let drawn = scene.draw(width, |view| view);
            assert_eq!(drawn.text("LICENSE"), text);
            assert_eq!(drawn.colour("LICENSE", word), Color::Red);
        }
    }

    #[test]
    fn git_says_nothing_where_the_config_leaves_it_out() {
        let scene = busy();

        let drawn = scene.draw(34, |view| TreeView {
            columns: Vec::new(),
            hovered: Some(scene.index(".env")),
            says_age: false,
            ..view
        });

        for (path, text) in [
            ("src/main.rs", " . main.rs"),
            ("src/auth/mod.rs", "  . mod.rs"),
            (".env", ". .env"),
        ] {
            assert_eq!(drawn.text(path), text);
        }
    }

    #[test]
    fn a_guard_locks_the_row_that_carries_it() {
        let scene = Scene::new().guarded("src").guarded("src/main.rs");

        let drawn = scene.draw(20, |view| view);

        for (path, text) in [
            ("src", "- src              #"),
            ("src/main.rs", " . main.rs         #"),
            ("src/auth/mod.rs", "  . mod.rs"),
        ] {
            assert_eq!(drawn.text(path), text);
        }
    }

    #[test]
    fn a_row_a_folders_guard_covers_shows_the_lock_while_pointed_at() {
        let scene = Scene::new().guarded("src");
        let row = scene.index("src/auth/mod.rs");

        let hovered = scene.draw(20, |view| TreeView {
            hovered: Some(row),
            ..view
        });
        let under_cursor = scene.draw(20, |view| TreeView {
            cursor: row,
            ..view
        });

        for drawn in [hovered, under_cursor] {
            // The guide of the cursor's folder stands beside it.
            let text = drawn.text("src/auth/mod.rs").replace('|', " ");
            assert_eq!(text, format!("{:19}#", "  . mod.rs"));
            assert_eq!(drawn.colour("src/auth/mod.rs", "#"), Color::DarkGray);
        }
    }

    #[test]
    fn a_denied_file_says_so_with_or_without_a_lock() {
        let denied = Scene::new().denied("src/auth/mod.rs");
        let locked = Scene::new()
            .guarded("src/auth/mod.rs")
            .denied("src/auth/mod.rs");
        for (scene, text) in [
            (denied, "  . mod.rs    denied"),
            (locked, "  . mod.rs  denied #"),
        ] {
            let drawn = scene.draw(20, |view| view);

            assert_eq!(drawn.text("src/auth/mod.rs"), text);
            let end = text.rsplit(' ').next().unwrap();
            assert_eq!(drawn.colour("src/auth/mod.rs", end), Color::Red);
        }
    }

    #[test]
    fn a_denied_edit_flashes_red_behind_a_lock_where_a_guard_stopped_it() {
        let guarded = Scene::new().guarded("LICENSE").denied("LICENSE");
        let refused = Scene::new();
        for (scene, text) in [(guarded, "# LICENSE"), (refused, ". LICENSE")] {
            let license = at("LICENSE");

            let drawn = scene.draw(34, |view| TreeView {
                flash: vec![(license.as_path(), Duration::from_millis(690))],
                ..view
            });

            assert_eq!(drawn.text("LICENSE"), text);
            let struck = Modifier::BOLD | Modifier::REVERSED;
            assert_eq!(drawn.look("LICENSE", &text[..1]).0, Color::Red);
            assert_eq!(drawn.look("LICENSE", "LICENSE"), (Color::Red, struck));
        }
    }

    #[test]
    fn a_closed_folder_flashes_for_a_denied_edit_inside_it() {
        let scene = Scene::new();
        let inside = at("docs/guide.md");

        let drawn = scene.draw(34, |view| TreeView {
            flash: vec![(inside.as_path(), Duration::from_millis(300))],
            ..view
        });

        assert_eq!(drawn.text("docs"), "+ docs");
        assert_eq!(drawn.cells("docs")[0].fg, Color::Red);
        assert_eq!(drawn.cells("src")[0].fg, Color::DarkGray);
    }

    #[test]
    fn the_row_pointed_at_says_one_quiet_fact() {
        let mut scene = Scene::new()
            .read("AGENTS.md", THIS_TURN)
            .changed("src/main.rs", Badge::Edited, THIS_TURN)
            .counted("src/main.rs", counts(6, 1));
        scene.set_git(&[
            (".env", GitStatus::Ignored),
            ("src/auth", GitStatus::Untracked),
        ]);

        for (path, text) in [
            (".env", ". .env         ignored"),
            ("src/auth/mod.rs", "  . mod.rs   untracked"),
            ("LICENSE", ". LICENSE           6d"),
            ("AGENTS.md", "R AGENTS.md         4m"),
            ("src/main.rs", " E main.rs       +6 -1"),
        ] {
            let row = scene.index(path);
            let hovered = scene.draw(22, |view| TreeView {
                hovered: Some(row),
                ..view
            });
            let focused = scene.draw(22, |view| TreeView {
                cursor: row,
                ..view
            });
            let unfocused = scene.draw(22, |view| TreeView {
                cursor: row,
                cursor_ground: Ground::Hover,
                ..view
            });

            for drawn in [hovered, focused, unfocused] {
                // The guide of the cursor's folder stands beside a nested row.
                assert_eq!(drawn.text(path).replace('|', " "), text);
            }
        }
    }

    /// The text of `path`'s row with its menu's button, in a pane `width` columns wide.
    fn with_button(scene: &Scene, path: &str, width: u16, button: MenuButton) -> String {
        let row = scene.index(path);
        let drawn = scene.draw(width, |view| TreeView {
            hovered: Some(row),
            menu_button: Some((row, button)),
            ..view
        });
        drawn.text(path)
    }

    #[test]
    fn a_rows_facts_step_aside_for_its_menus_button() {
        let scene = Scene::new()
            .changed("src/main.rs", Badge::Edited, THIS_TURN)
            .counted("src/main.rs", counts(6, 1))
            .guarded("Cargo.lock");

        for (path, text) in [
            ("docs", "+ docs            6d :"),
            ("src/main.rs", " E main.rs     +6 -1 :"),
            ("Cargo.lock", ". Cargo.lock       # :"),
            (".env", ". .env       ignored :"),
        ] {
            assert_eq!(with_button(&scene, path, 22, MenuButton::Resting), text);
        }
    }

    #[test]
    fn a_name_loses_its_middle_to_the_button_once_no_fact_can_give_way() {
        let scene = Scene::new().guarded("Cargo.lock");

        for (path, width, expected) in [
            ("Cargo.lock", 16, ". Cargo.lock # :"),
            ("Cargo.lock", 15, ". Cargo.lock  :"),
            ("Cargo.lock", 14, ". Cargo.lock :"),
            ("Cargo.lock", 13, ". Carg~lock :"),
            ("AGENTS.md", 13, "* AGENTS.md :"),
            ("AGENTS.md", 12, "* AGEN~.md :"),
            ("AGENTS.md", 11, "* AGE~.md :"),
            ("AGENTS.md", 10, "* AGE~md :"),
        ] {
            for button in [MenuButton::Resting, MenuButton::Lit] {
                assert_eq!(with_button(&scene, path, width, button), expected);
            }
        }

        let at_rest = scene.draw(12, |view| view).text("Cargo.lock");
        assert_eq!(at_rest, ". Carg~ock #", "a lone fact stays");
    }

    #[test]
    fn the_details_step_aside_for_the_button_too() {
        let scene = Scene::new();
        let row = scene.index("LICENSE");
        let text = |menu_button| {
            let drawn = scene.draw(22, |view| TreeView {
                columns: vec![ColumnChoice::Modified],
                menu_button,
                ..view
            });
            drawn.text("LICENSE")
        };

        assert_eq!(text(None), ". LICENSE           6d");
        let button = Some((row, MenuButton::Resting));
        assert_eq!(text(button), ". LICENSE         6d :");
    }

    #[test]
    fn a_wide_panes_button_stands_where_its_facts_end() {
        let text = with_button(&Scene::new(), "LICENSE", 100, MenuButton::Resting);

        assert_eq!(text.len(), usize::from(EDGE_MAX));
        assert!(text.ends_with(" 6d :"), "{text}");
    }

    #[test]
    fn the_button_is_quiet_until_it_lights() {
        let scene = Scene::new();
        let row = scene.index("LICENSE");
        let draw = |button| {
            scene.draw(34, |view| TreeView {
                hovered: Some(row),
                menu_button: Some((row, button)),
                shades: van_helsing_shades(),
                ..view
            })
        };
        let look = |drawn: &Drawn, x: usize| {
            let cell = drawn.cells("LICENSE")[x];
            (cell.fg, cell.bg, cell.modifier)
        };
        let (hover, menu) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x2c, 0x2e, 0x2f));
        let text = Color::Rgb(0xf8, 0xf8, 0xf2);

        let resting = draw(MenuButton::Resting);
        let (age, _, _) = look(&resting, 31);
        assert_eq!(look(&resting, 33), (age, hover, Modifier::empty()));

        let lit = draw(MenuButton::Lit);
        assert_eq!(look(&lit, 33), (text, menu, Modifier::BOLD));
        assert_eq!(look(&lit, 32).1, menu);
        assert_eq!(look(&lit, 31), (age, hover, Modifier::empty()));
    }

    #[test]
    fn without_colours_a_lit_button_is_reversed() {
        let scene = Scene::new();
        let row = scene.index("LICENSE");

        let drawn = scene.draw(34, |view| TreeView {
            hovered: Some(row),
            menu_button: Some((row, MenuButton::Lit)),
            ..view
        });

        let is_reversed = |x: usize| {
            let modifier = drawn.cells("LICENSE")[x].modifier;
            modifier.contains(Modifier::REVERSED)
        };
        assert_eq!([31, 32, 33].map(is_reversed), [false, true, true]);
    }

    #[test]
    fn the_guide_runs_beside_the_cursors_folder() {
        let scene = busy();
        let guided = |cursor: &str, cursor_ground| {
            let drawn = scene.draw(34, |view| TreeView {
                cursor: scene.index(cursor),
                cursor_ground,
                ..view
            });
            let guided = drawn.rows.iter().filter_map(|path| {
                let path = path.strip_prefix(ROOT).unwrap().to_str().unwrap();
                let x = drawn.text(path).find('|')?;
                Some((path.to_owned(), x))
            });
            guided.collect::<Vec<_>>()
        };
        let in_auth = ["mod.rs", "session.rs", "token.rs"].map(|name| format!("src/auth/{name}"));

        let beside_auth: Vec<_> = in_auth.iter().map(|path| (path.clone(), 1)).collect();
        assert_eq!(guided("src/auth/session.rs", Ground::Band), beside_auth);
        assert_eq!(guided("src/auth", Ground::Band), beside_auth);

        let mut beside_src = vec![("src/auth".to_owned(), 0)];
        beside_src.extend(in_auth.iter().map(|path| (path.clone(), 0)));
        beside_src.push(("src/main.rs".to_owned(), 0));
        assert_eq!(guided("src/main.rs", Ground::Band), beside_src);

        assert_eq!(guided("LICENSE", Ground::Band), []);
        assert_eq!(guided("src/main.rs", Ground::Hover), []);
    }

    impl Scene {
        /// It with icons on Van Helsing's colours, `ms` after `NOW_MS`, the cursor on `cursor`.
        fn with_icons(&self, cursor: &str, ms: u64, cursor_ground: Ground) -> Drawn {
            self.draw(34, |view| TreeView {
                glyphs: GlyphSet::Nerd.glyphs(),
                now: after_ms(ms),
                cursor: self.index(cursor),
                cursor_ground,
                shades: van_helsing_shades(),
                ..view
            })
        }
    }

    impl Drawn {
        /// The colours of the lines beside a row, from the left.
        #[track_caller]
        fn lines(&self, path: &str) -> Vec<Color> {
            let cells = self.cells(path).into_iter();
            cells
                .take_while(|cell| cell.symbol() == GlyphSet::Nerd.glyphs().line)
                .map(|cell| cell.fg)
                .collect()
        }
    }

    #[test]
    fn a_row_has_a_faint_line_for_each_folder_it_is_in() {
        let scene = busy();
        let line = van_helsing_shades().ink(Ink::Line);

        for cursor_ground in [Ground::Band, Ground::Hover] {
            let drawn = scene.with_icons("LICENSE", 0, cursor_ground);

            for (path, folders) in [
                ("src", 0),
                ("src/auth", 1),
                ("src/auth/mod.rs", 2),
                ("src/auth/token.rs", 2),
                ("src/main.rs", 1),
                ("target", 0),
            ] {
                assert_eq!(drawn.lines(path), vec![line; folders], "{path}");
            }
        }
    }

    #[test]
    fn the_line_of_the_cursors_folder_is_stronger_while_the_tree_has_the_keys() {
        let scene = Scene::new();
        let shades = van_helsing_shades();
        let [faint, line] = [Ink::Faint, Ink::Line].map(|ink| shades.ink(ink));

        for (cursor_ground, own) in [(Ground::Band, faint), (Ground::Hover, line)] {
            let drawn = scene.with_icons("src/main.rs", 0, cursor_ground);

            assert_eq!(drawn.lines("src/auth"), [own]);
            assert_eq!(drawn.lines("src/auth/mod.rs"), [own, line]);
        }
    }

    #[test]
    fn the_line_beside_a_row_takes_its_calls_colour_as_the_name_does() {
        let scene = Scene::new().after(&short_call(
            "src/auth/session.rs",
            ActivityKind::Write,
            Phase::Succeeded,
        ));
        let shades = van_helsing_shades();
        let on = |ground, colour| shades.on(ground, colour).unwrap().fg.unwrap();
        let yellow = on(Ground::Plain, Color::Yellow);
        let [faint, line] = [Ink::Faint, Ink::Line].map(|ink| shades.ink(ink));
        let beside = |ms| {
            let drawn = scene.with_icons("LICENSE", ms, Ground::Band);
            assert_eq!(drawn.lines("src/auth/mod.rs"), [line, line], "{ms}");
            let lines = drawn.lines("src/auth/session.rs");
            assert_eq!(lines[0], line, "{ms}");
            lines[1]
        };

        // Arriving, there, settling and at rest.
        assert_eq!(beside(0), line);
        assert!(![line, yellow].contains(&beside(200)));
        assert_eq!(beside(800), yellow);
        assert!(![line, yellow].contains(&beside(1_600)));
        assert_eq!(beside(2_000), line);

        let under_the_cursor = scene.with_icons("src/auth/session.rs", 800, Ground::Band);
        assert_eq!(
            under_the_cursor.lines("src/auth/session.rs"),
            [line, Color::Yellow].map(|colour| on(Ground::Band, colour))
        );
        assert_eq!(under_the_cursor.lines("src/auth/mod.rs"), [line, faint]);
    }

    #[test]
    fn a_call_inside_a_closed_folder_colours_the_line_beside_that_folder() {
        let fs = project_fs();
        let mut tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let src = tree.find(Path::new("src")).unwrap();
        tree.expand(src, &fs).unwrap();
        let scene = Scene::of(tree).after(&[started("src/auth/session.rs", ActivityKind::Read)]);

        let drawn = scene.with_icons("LICENSE", 550, Ground::Band);

        let blue = van_helsing_shades().on(Ground::Plain, Color::Blue).unwrap();
        assert_eq!(drawn.lines("src/auth"), [blue.fg.unwrap()]);
        assert_eq!(
            drawn.lines("src/main.rs"),
            [van_helsing_shades().ink(Ink::Line)]
        );
    }

    #[test]
    fn only_the_cursors_folder_has_a_line_where_none_can_be_fainter() {
        let scene = Scene::new().after(&[started("src/auth/session.rs", ActivityKind::Write)]);

        for (set, shades) in [
            (GlyphSet::Nerd, Shades::default()),
            (GlyphSet::Text, van_helsing_shades()),
        ] {
            let glyphs = set.glyphs();
            let drawn = scene.draw(34, |view| TreeView {
                glyphs,
                cursor: scene.index("src/main.rs"),
                now: after_ms(550),
                shades,
                ..view
            });

            let cells = drawn.cells("src/auth/session.rs");
            let grey = shades.ink(Ink::Faint);
            assert_eq!((cells[0].symbol(), cells[0].fg), (glyphs.guide, grey));
            assert_eq!(cells[1].symbol(), " ", "{set:?}");
        }
    }

    #[test]
    fn the_cursors_name_is_bold_and_its_counts_are_not() {
        let scene = busy().read("LICENSE", THIS_TURN);
        let text = Color::Rgb(0xf8, 0xf8, 0xf2);

        let drawn = scene.in_colour("src/main.rs");

        assert_eq!(drawn.look("src/main.rs", "main.rs"), (text, Modifier::BOLD));
        assert_eq!(drawn.look("src/main.rs", "+6 -1").1, Modifier::empty());
        assert_eq!(drawn.ground("src/main.rs"), Color::Rgb(0x23, 0x24, 0x26));
    }

    #[test]
    fn a_row_with_its_menu_open_is_bold_on_a_ground_of_its_own_marked_or_not() {
        let scene = marked(Scene::new(), "v");
        let (text, open) = (Color::Rgb(0xf8, 0xf8, 0xf2), Color::Rgb(0x1c, 0x1d, 0x1f));

        for path in ["docs", "LICENSE"] {
            let drawn = scene.draw(34, |view| TreeView {
                cursor: scene.index(path),
                cursor_ground: Ground::Open,
                shades: van_helsing_shades(),
                ..view
            });

            assert_eq!(drawn.ground(path), open, "{path}");
            let name = Path::new(path).file_name().unwrap().to_str().unwrap();
            assert_eq!(drawn.look(path, name), (text, Modifier::BOLD), "{path}");
        }
    }

    #[test]
    fn without_colours_a_row_with_its_menu_open_is_bold_on_a_rule() {
        let scene = Scene::new();

        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("LICENSE"),
            cursor_ground: Ground::Open,
            ..view
        });

        for cell in drawn.cells("LICENSE") {
            assert_eq!(cell.modifier, Modifier::BOLD | Modifier::UNDERLINED);
        }
    }

    #[test]
    fn a_hovered_name_comes_forward_without_turning_bold() {
        let scene = Scene::new();
        let text = Color::Rgb(0xf8, 0xf8, 0xf2);

        let drawn = scene.draw(34, |view| TreeView {
            hovered: Some(scene.index(".env")),
            shades: van_helsing_shades(),
            ..view
        });

        assert_eq!(drawn.look(".env", ".env"), (text, Modifier::ITALIC));
        assert_eq!(drawn.ground(".env"), Color::Rgb(0x1c, 0x1d, 0x1f));
    }

    #[test]
    fn the_cursor_out_of_focus_is_neither_bold_nor_forward() {
        let scene = Scene::new();
        let on_hover = Color::Rgb(0xb3, 0xb4, 0xb0);

        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("LICENSE"),
            shades: van_helsing_shades(),
            cursor_ground: Ground::Hover,
            ..view
        });

        assert_eq!(
            drawn.look("LICENSE", "LICENSE"),
            (on_hover, Modifier::empty())
        );
    }

    /// `scene` with the rows marked that `keys` mark in the closed project.
    fn marked(scene: Scene, keys: &str) -> Scene {
        let fs = project_fs();
        let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_config(tree, "");
        for key in keys.chars() {
            let key = Event::Key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
            flow_for_input(&mut app, &key, &fs);
        }

        Scene {
            marks: app.marks().clone(),
            ..scene
        }
    }

    #[test]
    fn without_colours_a_hover_underlines_the_row_from_its_icon() {
        let scene = Scene::new();
        let hovered = scene.index("src/main.rs");
        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("src"),
            hovered: Some(hovered),
            ..view
        });

        let y = u16::try_from(hovered).unwrap();
        let guide = &drawn.buffer[(0, y)];
        assert_eq!(guide.symbol(), GlyphSet::Text.glyphs().guide);
        assert!(!guide.modifier.contains(Modifier::UNDERLINED));
        assert!(drawn.buffer[(1, y)].modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn a_marked_row_is_checked_and_lies_a_step_up_from_where_it_would() {
        let scene = marked(Scene::new(), "v");
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));
        let docs = scene.index("docs");
        let draw = |cursor, hovered, cursor_ground| {
            scene.draw(34, |view| TreeView {
                cursor,
                hovered,
                cursor_ground,
                shades: van_helsing_shades(),
                ..view
            })
        };

        for (case, drawn, ground, modifier) in [
            (
                "marked",
                draw(usize::MAX, None, Ground::Band),
                hover,
                Modifier::empty(),
            ),
            (
                "hovered",
                draw(usize::MAX, Some(docs), Ground::Band),
                band,
                Modifier::empty(),
            ),
            (
                "cursor",
                draw(docs, None, Ground::Band),
                band,
                Modifier::BOLD,
            ),
            (
                "unfocused",
                draw(docs, None, Ground::Hover),
                band,
                Modifier::empty(),
            ),
        ] {
            assert_eq!(drawn.text("docs"), format!("{:33}*", "+ docs"), "{case}");
            assert_eq!(drawn.ground("docs"), ground, "{case}");
            assert_eq!(drawn.look("docs", "docs").1, modifier, "{case}");
        }
    }

    #[test]
    fn a_terminal_without_colours_reverses_the_cursor_and_underlines_the_pointer() {
        let scene = marked(Scene::new(), "v");

        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("LICENSE"),
            hovered: Some(scene.index("src")),
            ..view
        });

        assert!(drawn.is_reversed("LICENSE"));
        assert!(!drawn.is_reversed("docs"));
        assert!(drawn.text("docs").ends_with('*'));
        assert_eq!(drawn.look("src", "src").1, Modifier::UNDERLINED);
    }

    fn literal(query: &str) -> Matcher {
        Matcher::new(query, Syntax::Literal).unwrap()
    }

    #[test]
    fn a_match_is_underlined_on_a_lighter_patch_of_its_own_row() {
        let scene = busy();
        let matcher = literal("es");

        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("src/auth/session.rs"),
            matcher: Some(&matcher),
            shades: van_helsing_shades(),
            ..view
        });

        for cell in drawn.part("src/auth/session.rs", "es") {
            assert!(cell.modifier.contains(Modifier::UNDERLINED));
            assert_eq!(cell.fg, Color::Rgb(0xff, 0xff, 0x80), "it stays yellow");
            assert_ne!(cell.bg, Color::Rgb(0x23, 0x24, 0x26));
        }
        for cell in drawn.part("src/auth/session.rs", "sion.rs") {
            assert!(!cell.modifier.contains(Modifier::UNDERLINED));
            assert_eq!(cell.bg, Color::Rgb(0x23, 0x24, 0x26));
        }
    }

    #[test]
    fn a_search_of_one_folder_underlines_no_name_outside_it() {
        let matcher = literal("s");
        let folder = at("src/auth");

        let drawn = Scene::new().draw(34, |view| TreeView {
            matcher: Some(&matcher),
            searched: Some(&folder),
            ..view
        });

        let is_underlined = |path: &str| {
            let cells = drawn.cells(path);
            cells
                .iter()
                .any(|cell| cell.modifier.contains(Modifier::UNDERLINED))
        };
        assert_eq!(
            ["src/auth/session.rs", "src/main.rs", "docs"].map(is_underlined),
            [true, false, false]
        );
    }

    #[test]
    fn a_match_without_colours_reads_reversed_on_and_off_the_cursor() {
        let scene = Scene::new();
        let matcher = literal("rs");
        let on = |cursor: &str| {
            let drawn = scene.draw(34, |view| TreeView {
                cursor: scene.index(cursor),
                matcher: Some(&matcher),
                ..view
            });
            let reversed = |part: &str| {
                let (_, modifier) = drawn.look("src/main.rs", part);
                assert_eq!(modifier.contains(Modifier::UNDERLINED), part == "rs");
                modifier.contains(Modifier::REVERSED)
            };
            [reversed("main."), reversed("rs")]
        };

        assert_eq!(on("LICENSE"), [false, true]);
        assert_eq!(on("src/main.rs"), [true, false]);
    }

    #[test]
    fn a_match_the_cut_hides_lights_the_ellipsis() {
        let scene = Scene::new().changed("src/session-refresh.test.ts", Badge::Deleted, EARLIER);
        let matcher = literal("fresh");

        let drawn = scene.draw(16, |view| TreeView {
            matcher: Some(&matcher),
            ..view
        });

        assert_eq!(
            drawn.text("src/session-refresh.test.ts"),
            " D sessio~est.ts"
        );
        let underlined: String = drawn
            .cells("src/session-refresh.test.ts")
            .iter()
            .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(underlined, "~");
    }

    #[test]
    fn a_link_names_its_target_in_the_room_its_facts_leave() {
        let scene = Scene::new();
        for (width, text) in [
            (34, "@ link -> docs/guide.md"),
            (20, "@ link -> doc~ide.md"),
            (10, "@ link"),
        ] {
            assert_eq!(scene.draw(width, |view| view).text("link"), text);
        }
    }

    #[test]
    fn a_broken_link_says_so_in_red() {
        let broken = MemFs {
            links: HashMap::from([(at("link"), None)]),
            ..project_fs()
        };
        let broken = Tree::new(Path::new(ROOT), SortOrder::default(), &broken).unwrap();

        for (scene, colour) in [
            (Scene::of(broken), Color::Red),
            (Scene::new(), Color::DarkGray),
        ] {
            let drawn = scene.draw(34, |view| view);
            assert_eq!(drawn.colour("link", "-> docs/guide.md"), colour);
        }
    }

    /// The scene with every scan done, `main.rs` 1,200 lines long and the rest 100.
    fn scanned() -> Scene {
        let mut scene = busy();
        for job in scene.tree.take_scan_requests() {
            let lines = if job.path == at("src/main.rs") {
                1_200
            } else {
                100
            };
            scene.tree.apply_scan(ScanDone {
                path: job.path,
                totals: Some(Totals {
                    bytes: 4_000,
                    lines,
                }),
            });
        }
        scene
    }

    #[test]
    fn details_line_up_at_the_right_and_drop_as_the_pane_narrows() {
        let scene = scanned();
        for (width, session, main) in [
            (
                34,
                format!("{:24}+4 -9   4m", "  E session.rs"),
                format!("{:24}+6 -1   6d", " . main.rs"),
            ),
            (
                44,
                format!("{:28}+4 -9   100   4m", "    E session.rs"),
                format!("{:28}+6 -1  1.2k   6d", "  . main.rs"),
            ),
            (
                52,
                format!("{:30}+4 -9  4.8K   100   4m", "    E session.rs"),
                format!("{:30}+6 -1  700B  1.2k   6d", "  . main.rs"),
            ),
        ] {
            let drawn = scene.draw(width, |view| TreeView {
                columns: vec![
                    ColumnChoice::Git,
                    ColumnChoice::Size,
                    ColumnChoice::Lines,
                    ColumnChoice::Modified,
                ],
                ..view
            });

            assert_eq!(drawn.text("src/auth/session.rs"), session);
            assert_eq!(drawn.text("src/main.rs"), main);
        }
    }

    #[test]
    fn a_running_calls_seconds_take_the_place_of_the_age() {
        let running = Scene::new().after(&[
            started("LICENSE", ActivityKind::Read),
            started("docs/guide.md", ActivityKind::Write),
        ]);
        let ended =
            Scene::new().after(&short_call("LICENSE", ActivityKind::Read, Phase::Succeeded));
        for (scene, path, ms, said, colour) in [
            (&running, "LICENSE", 14_000, "14s", theme::WORKING),
            (&running, "LICENSE", 75_000, "1m", theme::WORKING),
            (&running, "docs", 14_000, "14s", theme::WORKING),
            (&ended, "LICENSE", 14_000, "6d", Color::DarkGray),
        ] {
            let pointed_at = scene.draw(34, |view| TreeView {
                now: after_ms(ms),
                hovered: Some(scene.index(path)),
                ..view
            });
            let in_its_column = scene.draw(34, |view| TreeView {
                now: after_ms(ms),
                columns: vec![ColumnChoice::Modified],
                ..view
            });
            let without_shimmers = scene.draw(34, |view| TreeView {
                now: after_ms(ms),
                columns: vec![ColumnChoice::Modified],
                shimmers: false,
                ..view
            });

            for drawn in [pointed_at, in_its_column, without_shimmers] {
                assert!(
                    drawn.text(path).ends_with(&format!(" {said}")),
                    "{path} at {ms} ms"
                );
                assert_eq!(drawn.colour(path, said), colour, "{path} at {ms} ms");
            }
        }
    }

    #[test]
    fn a_long_files_line_count_is_bold_and_quiet() {
        let scene = scanned();
        let bold = (Color::DarkGray, Modifier::BOLD);
        let quiet = (Color::DarkGray, Modifier::empty());

        for (limit, path, lines, look) in [
            (500, "src/main.rs", "1.2k", bold),
            (99, "LICENSE", "100", bold),
            (100, "LICENSE", "100", quiet),
            (99, "docs", "100", quiet),
        ] {
            let drawn = scene.draw(44, |view| TreeView {
                columns: vec![ColumnChoice::Lines],
                long_file_lines: NonZeroU64::new(limit),
                ..view
            });
            assert_eq!(drawn.look(path, lines), look, "{path} over {limit}");
        }
    }

    #[test]
    fn a_wide_pane_keeps_a_rows_end_near_its_name_and_its_ground_whole() {
        let drawn = busy().draw(80, |view| TreeView {
            cursor: 0,
            shades: van_helsing_shades(),
            ..view
        });

        assert_eq!(drawn.text("docs").len(), 56);
        assert_eq!(drawn.ground("docs"), Color::Rgb(0x23, 0x24, 0x26));
    }

    /// The scene `ms` after `NOW_MS`, its cursor out of the way on `target`.
    fn draw_after(scene: &Scene, ms: u64) -> Drawn {
        scene.draw(34, |view| TreeView {
            now: after_ms(ms),
            cursor: scene.index("target"),
            ..view
        })
    }

    #[test]
    fn a_running_call_lights_its_row_behind_the_badge_it_leaves() {
        let started = |kind| started("LICENSE", kind);
        for (record, icon, colour) in [
            (started(ActivityKind::Read), "R", Color::Blue),
            (started(ActivityKind::Write), "E", Color::Yellow),
            (
                Activity {
                    write_kind: Some(WriteKind::Created),
                    ..started(ActivityKind::Write)
                },
                "N",
                Color::Green,
            ),
            (
                Activity {
                    git_action: Some(GitAction::Commit),
                    ..started(ActivityKind::Git)
                },
                "C",
                Color::Reset,
            ),
            (started(ActivityKind::Search), ".", theme::WORKING),
        ] {
            let scene = Scene::new().after(std::slice::from_ref(&record));

            let drawn = draw_after(&scene, 2_990);

            assert_eq!(drawn.text("LICENSE"), format!("{icon} LICENSE"));
            for cell in drawn.part("LICENSE", "LICENSE") {
                assert_eq!(cell.fg, colour, "{icon}");
                assert!(cell.modifier.contains(Modifier::BOLD), "{icon}");
            }
        }
    }

    #[test]
    fn without_colours_the_light_underlines_three_letters() {
        let scene = Scene::new().after(&[started("LICENSE", ActivityKind::Write)]);
        let underlined = |ms| {
            let drawn = draw_after(&scene, ms);
            let cells = drawn.part("LICENSE", "E LICENSE");
            let marks = cells
                .iter()
                .map(|cell| cell.modifier.contains(Modifier::UNDERLINED));
            marks
                .map(|is_marked| if is_marked { '_' } else { '.' })
                .collect::<String>()
        };

        // The light's middle starts six cells to the left and moves 18 cells a second.
        assert_eq!(underlined(300), ".........");
        assert_eq!(underlined(400), ".._......");
        assert_eq!(underlined(583), "...___...");
        assert_eq!(underlined(750), "......___");
    }

    /// `after` drawn on Van Helsing's colours, `ms` after `NOW_MS`, the cursor out of the way.
    fn lit_after(scene: &Scene, ms: u64) -> Drawn {
        scene.draw(34, |view| TreeView {
            now: after_ms(ms),
            cursor: scene.index("target"),
            shades: van_helsing_shades(),
            ..view
        })
    }

    /// The WCAG 2 contrast ratio of two colours.
    fn contrast(one: Color, other: Color) -> f64 {
        let luminance = |colour: Color| {
            let Color::Rgb(red, green, blue) = colour else {
                panic!("{colour:?} is not in red, green and blue");
            };
            let linear = [red, green, blue].map(|channel| {
                let channel = f64::from(channel) / 255.0;
                if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
        };
        let (one, other) = (luminance(one), luminance(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn every_letter_reads_in_every_frame_of_a_light() {
        let or = |colour: Color, reset| {
            if colour == Color::Reset {
                reset
            } else {
                colour
            }
        };
        let dark = (
            van_helsing_shades(),
            Color::Rgb(0xf8, 0xf8, 0xf2),
            Color::Rgb(0x0b, 0x0d, 0x0f),
        );
        let light = (
            alucard_shades(),
            Color::Rgb(0x1f, 0x1f, 0x1f),
            Color::Rgb(0xf7, 0xf5, 0xf2),
        );
        let created = |phase| Activity {
            write_kind: Some(WriteKind::Created),
            ..call("LICENSE", "LICENSE", NOW_MS, phase, ActivityKind::Write)
        };
        let deleted = Activity {
            write_kind: Some(WriteKind::Deleted),
            ..started("LICENSE", ActivityKind::Write)
        };
        let commit = Activity {
            git_action: Some(GitAction::Commit),
            ..started("LICENSE", ActivityKind::Git)
        };
        let newer = |at, phase| call("new", "LICENSE", at, phase, ActivityKind::Read);
        let two_at_once = vec![
            started("LICENSE", ActivityKind::Write),
            newer(NOW_MS + 700, Phase::Started),
            newer(NOW_MS + 900, Phase::Succeeded),
        ];
        let is_denied = [true, false];
        let calls = [
            short_call("LICENSE", ActivityKind::Read, Phase::Succeeded).to_vec(),
            vec![started("LICENSE", ActivityKind::Write)],
            vec![created(Phase::Started)],
            vec![deleted],
            vec![started("LICENSE", ActivityKind::Search)],
            vec![commit],
            two_at_once,
        ];

        let denied = at("LICENSE");
        for (shades, text, background) in [dark, light] {
            for records in &calls {
                let scene = Scene::new().after(records);
                let row = scene.index("LICENSE");
                for (ground, is_denied) in
                    [Ground::Plain, Ground::Hover, Ground::Band, Ground::Open]
                        .into_iter()
                        .flat_map(|ground| is_denied.map(|is_denied| (ground, is_denied)))
                {
                    let has_cursor = matches!(ground, Ground::Band | Ground::Open);
                    for ms in (0..2_600).step_by(33) {
                        let is_flashing = is_denied && ms < 700;
                        let drawn = scene.draw(34, |view| TreeView {
                            now: after_ms(ms),
                            hovered: (ground == Ground::Hover).then_some(row),
                            cursor: if has_cursor { row } else { 0 },
                            cursor_ground: if has_cursor { ground } else { Ground::Band },
                            flash: is_flashing
                                .then_some((denied.as_path(), Duration::from_millis(ms)))
                                .into_iter()
                                .collect(),
                            shades,
                            ..view
                        });

                        for cell in drawn.part("LICENSE", "LICENSE") {
                            let ratio = contrast(or(cell.fg, text), or(cell.bg, background));
                            assert!(
                                ratio >= 4.5,
                                "{ratio} at {ms} ms on {ground:?}, {records:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_light_lifts_the_ground_under_a_name_and_a_little_past_it() {
        let resting = busy();
        let records = ["src/main.rs", "docs/guide.md", "LICENSE"]
            .map(|path| started(path, ActivityKind::Write));
        let lit = busy().after(&records);

        let mut has_glowed = false;
        for ms in (0..3_000).step_by(33) {
            let (lit, resting) = (lit_after(&lit, ms), lit_after(&resting, ms));
            for (path, name_end) in [("src/main.rs", 10), ("docs", 6), ("LICENSE", 9)] {
                let (lit, resting) = (lit.cells(path), resting.cells(path));
                assert_eq!(
                    lit[name_end + 2..],
                    resting[name_end + 2..],
                    "{path} at {ms}"
                );
                has_glowed |= lit[name_end - 1].bg != resting[name_end - 1].bg;
            }
        }
        assert!(has_glowed);
    }

    #[test]
    fn a_row_ends_as_it_rests_once_its_light_is_out() {
        for (kind, phase) in [
            (ActivityKind::Search, Phase::Succeeded),
            (ActivityKind::Read, Phase::Succeeded),
            (ActivityKind::Write, Phase::Failed),
        ] {
            let resting = || Scene::new().changed("LICENSE", Badge::Edited, THIS_TURN);
            let scene = resting().after(&short_call("LICENSE", kind, phase));

            let is_at_rest = |ms| {
                lit_after(&scene, ms).cells("LICENSE") == lit_after(&resting(), ms).cells("LICENSE")
            };

            assert!(!is_at_rest(1_300), "{kind:?}");
            assert!(is_at_rest(1_700), "{kind:?}");
        }
    }

    #[test]
    fn a_quick_change_colours_the_name_only_where_its_light_has_been() {
        let edit = || short_call("LICENSE", ActivityKind::Write, Phase::Succeeded);
        let edited = || Scene::new().changed("LICENSE", Badge::Edited, NOW_MS + 100);
        let grey = van_helsing_shades().ink(Ink::Rest);
        let yellow = Color::Rgb(0xff, 0xff, 0x80);
        let last_letter = |scene: &Scene, ms| lit_after(scene, ms).cells("LICENSE")[8].fg;

        let first = edited().after(&edit());
        assert_eq!(last_letter(&first, 130), grey);
        assert_eq!(last_letter(&first, 1_000), yellow);
        assert_eq!(last_letter(&first, 3_000), yellow);

        let mut records = vec![call(
            "earlier",
            "LICENSE",
            THIS_TURN,
            Phase::Succeeded,
            ActivityKind::Write,
        )];
        records.extend(edit());
        let second = edited().after(&records);
        assert_eq!(last_letter(&second, 130), yellow);
    }

    #[test]
    fn a_denied_call_is_dark_once_its_flash_is_over() {
        let denied = Scene::new().after(&short_call("LICENSE", ActivityKind::Write, Phase::Denied));

        let row = lit_after(&denied, 800);

        assert_eq!(
            row.cells("LICENSE"),
            lit_after(&Scene::new(), 800).cells("LICENSE")
        );
    }

    #[test]
    fn a_flash_holds_still_with_the_shimmer_off() {
        let scene = Scene::new();
        let denied = at("LICENSE");
        let flashing = |ms, shimmers| {
            scene.draw(34, |view| TreeView {
                flash: vec![(denied.as_path(), Duration::from_millis(ms))],
                shades: van_helsing_shades(),
                shimmers,
                ..view
            })
        };

        let (early, late) = (flashing(0, false), flashing(690, false));
        assert_eq!(early.cells("LICENSE"), late.cells("LICENSE"));
        assert_ne!(
            flashing(100, true).cells("LICENSE"),
            flashing(400, true).cells("LICENSE")
        );
    }

    #[test]
    fn a_row_shimmers_for_its_newest_call() {
        let search = |at, phase| call("new", "LICENSE", at, phase, ActivityKind::Search);
        let scene = Scene::new().after(&[
            started("LICENSE", ActivityKind::Write),
            search(NOW_MS + 100, Phase::Started),
            search(NOW_MS + 150, Phase::Succeeded),
        ]);
        let colours = |ms| {
            let drawn = draw_after(&scene, ms);
            let cells = drawn.part("LICENSE", "LICENSE");
            cells.iter().map(|cell| cell.fg).collect::<Vec<_>>()
        };

        assert_eq!(colours(1_000), [theme::WORKING; 7]);
        assert_eq!(colours(2_550), [Color::Yellow; 7]);
    }

    #[test]
    fn a_newer_calls_light_covers_an_older_ones_without_a_jump() {
        let read = |at, phase| call("new", "LICENSE", at, phase, ActivityKind::Read);
        let scene = Scene::new().after(&[
            started("LICENSE", ActivityKind::Write),
            // Its light reaches each cell just as the older one's middle does.
            read(NOW_MS + 330, Phase::Started),
            read(NOW_MS + 380, Phase::Succeeded),
        ]);
        let grounds = |ms| {
            let drawn = lit_after(&scene, ms);
            let cells = drawn.part("LICENSE", "LICENSE");
            let ground = |cell: &&Cell| match cell.bg {
                Color::Rgb(r, g, b) => [r, g, b],
                _ => [0x0b, 0x0d, 0x0f],
            };
            cells.iter().map(ground).collect::<Vec<_>>()
        };

        let frames: Vec<_> = (0..4_000).step_by(33).map(grounds).collect();

        for (at, pair) in frames.windows(2).enumerate() {
            for (one, next) in pair[0].iter().zip(&pair[1]) {
                let step = one.iter().zip(next).map(|(one, next)| one.abs_diff(*next));
                assert!(step.max() < Some(40), "{one:?} to {next:?} in frame {at}");
            }
        }
    }

    #[test]
    fn a_closed_folder_shimmers_for_a_call_inside_it() {
        let scene = Scene::new().after(&[
            started("docs/guide.md", ActivityKind::Write),
            started("src/auth/session.rs", ActivityKind::Read),
        ]);

        let drawn = draw_after(&scene, 2_990);

        for cell in drawn.part("docs", "+ docs") {
            assert_eq!(cell.fg, Color::Yellow);
        }
        assert_eq!(drawn.look("src", "src"), (Color::Reset, Modifier::empty()));
        assert_eq!(
            drawn.look("src/auth", "auth"),
            (Color::Reset, Modifier::empty())
        );
        assert_eq!(drawn.colour("src/auth/session.rs", "session"), Color::Blue);
    }

    #[test]
    fn nothing_panics_at_any_size() {
        let scene = marked(
            busy()
                .after(&[started("src/main.rs", ActivityKind::Write)])
                .denied("Cargo.lock"),
            "vjjV",
        );
        let matcher = literal("s");
        let denied = at("src/auth/mod.rs");

        for width in 0..=60 {
            for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
                scene.draw(width, |view| TreeView {
                    glyphs: set.glyphs(),
                    now: after_ms(550),
                    cursor: scene.index("src/main.rs"),
                    hovered: Some(0),
                    matcher: Some(&matcher),
                    flash: vec![(denied.as_path(), Duration::from_millis(500))],
                    columns: vec![
                        ColumnChoice::Git,
                        ColumnChoice::Size,
                        ColumnChoice::Lines,
                        ColumnChoice::Modified,
                    ],
                    shades: van_helsing_shades(),
                    ..view
                });
            }
        }
    }

    #[test]
    fn brain_marks_agents_md_and_a_lone_claude_md() {
        let tree = test_fs::fixture();
        let is_instruction =
            |path: &str| is_instruction_file(&tree, tree.find(Path::new(path)).unwrap());

        assert!(is_instruction("AGENTS.md"));
        assert!(is_instruction("crates/core/CLAUDE.md"));
        assert!(!is_instruction("CLAUDE.md"));
        assert!(!is_instruction("README.md"));
    }

    #[test]
    fn brain_marks_claude_md_when_agents_md_links_to_it() {
        let root = PathBuf::from("/linked");
        let fs = MemFs {
            dirs: HashMap::from([(
                root.clone(),
                vec![
                    test_fs::link("AGENTS.md", "CLAUDE.md", 1),
                    test_fs::file("CLAUDE.md", 1, 1),
                ],
            )]),
            links: HashMap::from([(root.join("AGENTS.md"), Some(root.join("CLAUDE.md")))]),
            ..MemFs::default()
        };
        let tree = Tree::new(&root, SortOrder::default(), &fs).unwrap();

        assert!(is_instruction_file(
            &tree,
            tree.find(Path::new("CLAUDE.md")).unwrap()
        ));
    }

    #[test]
    fn formats_sizes_lines_and_ages() {
        for (bytes, expected) in [
            (0, "0B"),
            (1023, "1023B"),
            (1024, "1.0K"),
            (10_239, "9.9K"),
            (10_240, "10K"),
            (1_047_552, "1023K"),
            (1_048_576, "1.0M"),
            (5 << 40, "5.0T"),
        ] {
            assert_eq!(format_size(bytes), expected, "{bytes} bytes");
        }

        for (lines, expected) in [
            (999, "999"),
            (1000, "1.0k"),
            (9_999, "9.9k"),
            (10_000, "10k"),
            (999_999, "999k"),
            (1_200_000, "1.2M"),
            (12_000_000, "12M"),
        ] {
            assert_eq!(format_lines(lines), expected, "{lines} lines");
        }

        let now = test_fs::now();
        let day = 86_400;
        for (ago, expected) in [
            (59, "now"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h"),
            (day, "1d"),
            (7 * day, "1w"),
            (30 * day, "1mo"),
            (365 * day, "1y"),
        ] {
            let modified = now - Duration::from_secs(ago);
            assert_eq!(format_age(modified, now), expected, "{ago}s ago");
        }
        assert_eq!(format_age(now + Duration::from_secs(90), now), "now");
    }

    #[test]
    fn names_and_link_text_drop_control_characters() {
        let fs = MemFs {
            dirs: HashMap::from([(
                ROOT.into(),
                vec![
                    file("evil\u{1b}[2Jname", 1, 1),
                    link("link", "to\u{9b}2Jthere", 1),
                ],
            )]),
            links: HashMap::from([(at("link"), None)]),
            ..MemFs::default()
        };
        let scene = Scene::of(Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap());

        let text = screen(&scene.draw(34, |view| view));

        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text}");
        assert!(text.contains("evil[2Jname"), "{text}");
        assert!(text.contains("to2Jthere"), "{text}");
    }

    #[test]
    fn scrolling_20000_rows_keeps_each_frame_under_16ms() {
        let mut tree =
            Tree::new(Path::new("/synthetic"), SortOrder::default(), &SyntheticFs).unwrap();
        for row in tree.visible_rows() {
            tree.expand(row.id, &SyntheticFs).unwrap();
        }
        let scene = Scene::of(tree);
        assert_eq!(scene.rows.len(), 20_000);
        let matcher = literal("f1");
        let area = Rect::new(0, 0, 80, 40);
        let offsets = (0..scene.rows.len())
            .step_by(97)
            .chain([scene.rows.len() - 40]);

        let slowest = offsets
            .map(|offset| {
                (0..3)
                    .map(|_| {
                        let mut buffer = Buffer::empty(area);
                        let start = Instant::now();
                        TreeView {
                            offset,
                            cursor: offset,
                            matcher: Some(&matcher),
                            shades: van_helsing_shades(),
                            ..scene.view()
                        }
                        .render(area, &mut buffer);
                        start.elapsed()
                    })
                    .min()
                    .unwrap()
            })
            .max()
            .unwrap();

        assert!(
            slowest < Duration::from_millis(16),
            "slowest frame {slowest:?}"
        );
    }

    #[test]
    fn a_tree_without_a_row_says_why() {
        let words = |files: Vec<_>, keys| {
            let fs = MemFs {
                dirs: HashMap::from([(ROOT.into(), files)]),
                ..MemFs::default()
            };
            let tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
            let mut app = app_with_config(tree, "");
            press(&mut app, keys);

            let terminal = render_sized(&mut app, 28, 16);
            row_text(&terminal, 1).trim_end().to_owned()
        };

        assert_eq!(words(vec![], ""), "  empty folder");
        assert_eq!(
            words(vec![file(".env", 1, DAY)], "H"),
            "  only hidden files"
        );
    }
}

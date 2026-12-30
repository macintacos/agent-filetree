//! The file tree: one row per visible node, with its icon, its name, and what there is to say
//! about it at the right end, the signs of what the agent did to it at the very edge. A name or a
//! sign takes a hue only for what the agent did.

mod flight;
mod light;
mod name;
mod right_end;

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::ops::{Bound, Range};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::git_status::LineCounts;
use agent_filetree::search::Matcher;
use agent_filetree::theme::{self, Glyphs, Ground, Ink, Shades, signs::Signs};
use agent_filetree::tree::{
    GitStatus, Kind, Node, NodeId, Row, RowKind, ScanState, SymlinkTarget, Totals, Tree,
};
use agent_filetree_core::{Badge, Done, FileBadge, Touch};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::Widget;

use crate::app::{
    ActivitySection, Cascades, ColumnChoice, Coming, CursorState, LineAt, Marks, MenuButton,
    RepoView, RowLines, ShownTouches, Tallied, Unfold, epoch_millis, is_searched,
};
use crate::ui::feed::elapsed;
use crate::ui::tree_view::light::Lights;
pub(super) use crate::ui::tree_view::name::ShownName;
use crate::ui::tree_view::name::width;
use crate::ui::tree_view::right_end::{Fact, Place, RightEnd};
use crate::ui::{ground, printable, saturate};

/// The cell past which a wide pane draws nothing but a row's ground, so a row's right end stays
/// near its name.
const EDGE_MAX: u16 = 56;

pub use agent_filetree::theme::ICON_WIDTH;

/// The button for a row's menu, and the blank before it.
const MENU_BUTTON: u16 = 2;

/// The most signs of what was done to it that a row shows.
const SIGNS: usize = 3;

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
    pub signs: Signs<'a>,
    pub now: SystemTime,
    /// Highlights the matching parts of names.
    pub matcher: Option<&'a Matcher>,
    /// The one folder whose names `matcher` highlights; `None` highlights every name.
    pub searched: Option<&'a Path>,
    /// Checks the marked rows.
    pub marks: &'a Marks,
    /// The last read of the root; `None` outside a repo.
    pub repo: Option<&'a RepoView>,
    /// The shown family's badges, by absolute path, those `[activity]` hides too; `None` while no
    /// family shows.
    pub badges: Option<&'a BTreeMap<PathBuf, FileBadge>>,
    /// Which of `badges` show.
    pub activity: &'a ActivitySection,
    /// When the shown family's newest turn began, in epoch milliseconds: a file changed since is
    /// lit. `None` counts the whole session as one turn.
    pub turn_start: Option<u64>,
    /// The columns to draw, in any order; `Git` stands for the counts and words git gives a row.
    pub columns: Vec<ColumnChoice>,
    /// Whether the row pointed at may say how old it is.
    pub says_age: bool,
    /// Flags the line count of a file with more lines; `None` flags none.
    pub long_file_lines: Option<NonZeroU64>,
    /// The shown family's touches by absolute path, less those of calls `[activity] kinds` hides;
    /// `None` while no family shows.
    pub touches: Option<ShownTouches<'a>>,
    /// Whether a touched row shimmers.
    pub shimmers: bool,
    /// When each light starts and what it does, the file in flight, and the counts that run.
    pub cascades: &'a Cascades,
    /// The rows coming out of a folder that opens.
    pub unfold: &'a Unfold,
    pub shades: Shades,
    pub cursor_state: CursorState,
}

/// How many cells each level of depth indents a row whose text has `width` cells.
pub const fn indent(width: u16) -> u16 {
    if width < 42 { 1 } else { 2 }
}

/// The last `cells` of the row in `area`, where a wide pane's row ends too.
pub fn row_end(area: Rect, cells: u16) -> Rect {
    let end = area.width.min(EDGE_MAX);
    clamped(area, end.saturating_sub(cells)..end)
}

impl Widget for TreeView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let columns = Columns::new(area.width, &self.columns);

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

            self.draw_row(&subject, &columns, row_area, buf);
        }

        self.draw_flight(&columns, area, buf);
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

/// Where one row puts its parts, in cells from its left, and what shows at its right end.
#[derive(Debug)]
struct RowLayout {
    icon_x: u16,
    name_x: u16,
    name_room: u16,
    /// The columns, moved left of the row's menu button.
    columns: Columns,
    end: RightEnd,
}

/// A row and what is known of it, looked up once a frame.
#[derive(Debug)]
struct Subject<'a> {
    row: &'a Row,
    node: &'a Node,
    path: PathBuf,
    /// What the row says: its name, or how many entries it stands for.
    name: String,
    pointed: Pointed,
    menu_button: Option<MenuButton>,
    is_marked: bool,
    file: Option<&'a FileBadge>,
    /// Whether it is where a file was before a call moved it within the tree.
    has_moved: bool,
    /// How far it is on its way out of the folder that holds it.
    coming: Option<Coming>,
    /// How strongly it is lit, from 0 to 1, for being a folder that has just opened.
    opening: Option<f32>,
}

/// Whether the user is on a row, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pointed {
    No,
    Hover,
    /// The cursor is on it.
    Cursor(CursorState),
}

impl Subject<'_> {
    /// What the agent did to it; a ghost stands for a file it deleted, or moved, which the file's
    /// new row says.
    fn badge(&self) -> Option<Badge> {
        self.file
            .map(|file| file.badge)
            .or(self.row.is_ghost().then_some(Badge::Deleted))
            .filter(|_| !self.has_moved)
    }

    /// The column its icon starts in. A new row slides there from its folder's.
    fn icon_x(&self, columns: &Columns) -> u16 {
        let of_depth = |depth: usize| columns.indent.saturating_mul(saturate(depth));
        let rests = of_depth(self.row.depth);

        self.coming.map_or(rests, |Coming { way, from_depth }| {
            let from = of_depth(from_depth);
            let gone = u64::from(rests.saturating_sub(from)) * way;
            from + u16::try_from((gone + 500) / 1000).unwrap_or(0)
        })
    }

    fn is_folder(&self) -> bool {
        matches!(self.node.kind(), Kind::Dir) && matches!(self.row.kind, RowKind::Entry { .. })
    }

    fn is_closed_folder(&self) -> bool {
        self.is_folder() && !self.node.is_expanded()
    }

    /// Whether git ignores it. A ghost shows as deleted or moved instead.
    fn is_ignored(&self) -> bool {
        self.row.dimmed && !self.row.is_ghost()
    }

    /// Whether its name and facts are dim, unless a change of this turn colours the name.
    fn recedes(&self) -> bool {
        let is_entry = matches!(self.row.kind, RowKind::Entry { .. });

        (self.is_ignored() || !is_entry) && !self.stands_out()
    }

    /// Whether a row that recedes comes forward: its name to the terminal's text colour, its facts
    /// to the grey of any other row's.
    fn stands_out(&self) -> bool {
        self.pointed == Pointed::Hover || self.has_keys()
    }

    /// Whether the cursor is on it and the keys act on it, or on its open menu.
    fn has_keys(&self) -> bool {
        matches!(self.pointed, Pointed::Cursor(state) if state.has_keys())
    }

    /// A mark lies on the pointer's ground, and on the band once it is pointed at, so the cursor
    /// still shows among marks.
    fn ground(&self) -> Ground {
        match (self.is_marked, self.pointed) {
            (_, Pointed::Cursor(state @ (CursorState::MenuOpen | CursorState::Tapped))) => {
                state.ground()
            }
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
            Pointed::Cursor(state) => state.ground(),
        }
    }
}

impl<'a> TreeView<'a> {
    fn subject(&self, index: usize, row: &'a Row) -> Subject<'a> {
        let node = self.tree.node(row.id);
        let path = self.tree.path(row.id);
        let pointed = if index == self.cursor {
            Pointed::Cursor(self.cursor_state)
        } else if Some(index) == self.hovered {
            Pointed::Hover
        } else {
            Pointed::No
        };

        let file = self
            .badges
            .filter(|_| !row.is_rest())
            .and_then(|badges| badges.get(&path));
        let moved_to = file.and_then(|file| file.moved_to.as_deref());

        Subject {
            row,
            node,
            name: match row.kind {
                RowKind::Entry { .. } | RowKind::Ghost => printable(&self.tree.row_name(row)),
                RowKind::Rest(count) => format!("{count} more"),
            },
            pointed,
            menu_button: self
                .menu_button
                .and_then(|(row, button)| (row == index).then_some(button)),
            is_marked: !row.is_rest() && self.marks.contains(&path),
            file,
            has_moved: row.is_ghost()
                && moved_to.is_some_and(|to| to.starts_with(self.tree.root())),
            coming: self.unfold.coming(self.rows, index),
            opening: self.unfold.opening(index),
            path,
        }
    }

    fn empty_text(&self) -> &'static str {
        if self.tree.is_empty() {
            "empty folder"
        } else {
            "only hidden files"
        }
    }

    fn layout(&self, subject: &Subject<'_>, lights: &Lights<'_>, columns: &Columns) -> RowLayout {
        let name = subject.name.as_str();
        let button = subject.menu_button.map_or(0, |_| MENU_BUTTON);
        let columns = columns.stepped_aside(button);
        let icon_x = subject.icon_x(&columns);
        let name_x = icon_x.saturating_add(ICON_WIDTH);
        let room = columns.facts_end.saturating_sub(name_x);

        let mut end = RightEnd::fit(self.facts(subject, lights), width(name), room);
        // The button takes a fact's cells before the name's.
        if button > 0 && width(name).saturating_add(end.width) > room {
            end = RightEnd::default();
        }

        RowLayout {
            icon_x,
            name_x,
            name_room: room - end.width,
            columns,
            end,
        }
    }

    fn draw_row(&self, subject: &Subject<'_>, columns: &Columns, area: Rect, buf: &mut Buffer) {
        let name = subject.name.as_str();
        let lights = self.lights(subject, ICON_WIDTH + width(name));
        let RowLayout {
            icon_x,
            name_x,
            name_room,
            columns,
            end,
        } = self.layout(subject, &lights, columns);
        let mut put = |x: u16, text: &str, style: Style| {
            if x < area.width {
                buf.set_stringn(area.x + x, area.y, text, usize::from(area.width - x), style);
            }
        };

        let shown = ShownName::new(name, name_room, self.glyphs.ellipsis);
        let lights = lights.cut_to(ICON_WIDTH + shown.width());
        let hue = lights.hue(self.hue(subject));
        let name_style = self.name_style(subject, hue);
        let (icon, icon_color) = self.type_icon(subject, hue);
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
        if let Some((link, style)) = self.link(subject) {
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
            let quiet = Style::new().fg(self.shades.ink(Ink::Quiet));
            put(button.x - area.x, &text, quiet);
        }

        let matches: Vec<Rect> = self
            .matcher
            .filter(|_| !subject.row.is_rest() && is_searched(self.searched, &subject.path))
            .into_iter()
            .flat_map(|matcher| matcher.ranges(name))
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

        self.draw_lights(&lights, subject, &columns, area, buf);
        self.draw_opening(subject, clamped(area, icon_x..name_end), buf);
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
        let dim = self.shades.ink(Ink::Dim);
        let under_matches: Vec<(Position, Color)> = matches
            .iter()
            .flat_map(|cells| cells.positions())
            .map(|position| {
                let colour = buf[position].fg;
                (position, if colour == dim { Color::Reset } else { colour })
            })
            .collect();

        if self.knows_colours() {
            ground::tint(buf, area, &self.shades, subject.ground());
        } else {
            // An underline starts at the icon, so it leaves the indent alone.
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

    fn touches_on(&self, subject: &Subject<'_>) -> impl Iterator<Item = &Touch> {
        self.touches
            .iter()
            .flat_map(|touches| touches.on_row(subject.row, &subject.path))
            .map(|(_, touch)| touch)
    }

    /// The colour a change of this turn gives the icon and the name. What git ignores has none,
    /// because it recedes.
    fn hue(&self, subject: &Subject<'_>) -> Option<Color> {
        let changed_at = subject.file.and_then(|file| file.changed_at);
        subject
            .badge()
            .filter(|badge| matches!(badge, Badge::Edited | Badge::Created | Badge::Deleted))
            .filter(|&badge| self.activity.shows_badge(badge))
            .filter(|_| changed_at.is_some_and(|at| self.is_this_turn(at)))
            .filter(|_| !self.is_quiet(subject))
            .map(theme::badge_color)
    }

    /// Whether the agent's activity on the row recedes with it, because git ignores it.
    fn is_quiet(&self, subject: &Subject<'_>) -> bool {
        subject.is_ignored() && !self.activity.gitignored
    }

    /// The name in `hue`, else in the terminal's text colour, or dim where it recedes.
    fn name_style(&self, subject: &Subject<'_>, hue: Option<Color>) -> Style {
        let resting = if subject.recedes() {
            self.shades.ink(Ink::Dim)
        } else {
            Color::Reset
        };

        let style = Style::new().fg(hue.unwrap_or(resting));
        if subject.row.is_ghost() {
            style.add_modifier(Modifier::CROSSED_OUT)
        } else if subject.is_ignored() && hue.is_none() {
            style.add_modifier(Modifier::ITALIC)
        } else {
            style
        }
    }

    /// What stands for the call behind `touch` on the row: the tool it runs, else the badge it
    /// leaves, else what kind of call it is. `None` on the row for what a folder leaves out.
    fn sign(&self, subject: &Subject<'_>, touch: &Touch) -> Option<(&str, Color)> {
        if subject.row.is_rest() {
            return None;
        }

        let tool = self.tool(subject, touch);
        let kind = || Some(self.glyphs.kind(self.touches.as_ref()?.line(touch)?.kind));
        let icon = tool
            .map(|tool| tool.icon)
            .or_else(|| touch.badge.map(|badge| self.glyphs.badge(badge)))
            .or_else(kind)?;
        let colour = touch
            .badge
            .map(theme::badge_color)
            .or_else(|| tool?.colour)
            .unwrap_or(theme::WORKING);

        Some((icon, colour))
    }

    /// The icon of what the row is, in `hue`, else in its type's colour, or dim where git ignores it
    /// or its file is gone.
    fn type_icon(&self, subject: &Subject<'_>, hue: Option<Color>) -> (&'static str, Color) {
        let (icon, colour) = match subject.node.kind() {
            _ if subject.row.is_rest() => (" ", Color::Reset),
            Kind::Dir if subject.node.is_expanded() => (self.glyphs.folder_open, theme::FOLDER),
            Kind::Dir => (self.glyphs.folder_closed, theme::FOLDER),
            Kind::Symlink { .. } => (self.glyphs.symlink, theme::SYMLINK),
            Kind::File if is_instruction_file(self.tree, subject.row.id) => {
                (self.glyphs.instruction, theme::INSTRUCTION)
            }
            Kind::File => self.glyphs.file_icon(&printable(subject.node.name())),
        };

        let resting = if subject.is_ignored() || subject.row.is_ghost() {
            self.shades.ink(Ink::Dim)
        } else {
            colour
        };

        (icon, hue.unwrap_or(resting))
    }

    /// What was done to the row, newest first: the sign of each call whose light is on it or keeps
    /// it warm, and of each kind of thing done to it before. On a closed folder, to all inside it.
    fn signs_of(&self, subject: &Subject<'_>, lights: &Lights<'_>) -> Vec<(&str, Color)> {
        struct RowSign<'a> {
            badge: Option<Badge>,
            at: u64,
            icon: &'a str,
            colour: Color,
        }

        let mut signs: Vec<RowSign<'_>> = self
            .done_to(subject)
            .iter()
            .rev()
            .map(|(badge, at)| RowSign {
                badge: Some(badge),
                at,
                icon: self.glyphs.badge(badge),
                colour: theme::badge_color(badge),
            })
            .collect();
        for touch in lights.touches() {
            let Some((icon, colour)) = self.sign(subject, touch) else {
                continue;
            };
            let is_same = |sign: &RowSign<'_>| match touch.badge {
                Some(badge) => sign.badge == Some(badge),
                None => sign.icon == icon,
            };
            let last = signs.iter().find(|sign| is_same(sign));
            let at = last.map_or(touch.at, |sign| sign.at.max(touch.at));
            signs.retain(|sign| !is_same(sign));
            signs.push(RowSign {
                badge: touch.badge,
                at,
                icon,
                colour,
            });
        }
        signs.sort_by_key(|sign| Reverse(sign.at));

        signs
            .into_iter()
            .take(SIGNS)
            .map(|sign| (sign.icon, sign.colour))
            .collect()
    }

    /// Each kind of thing calls did to the row and when they last did it: to the file or folder it
    /// names, and while it is a closed folder, to everything inside it. A file that moved away says
    /// nothing, because its new row does.
    fn done_to(&self, subject: &Subject<'_>) -> Done {
        let mut done = Done::default();
        if subject.has_moved {
            return done;
        }

        let inside = self
            .badges
            .filter(|_| subject.is_closed_folder())
            .into_iter()
            // A folder's descendants sort straight after it.
            .flat_map(|badges| {
                badges.range::<Path, _>((Bound::Excluded(subject.path.as_path()), Bound::Unbounded))
            })
            .take_while(|(path, _)| path.starts_with(&subject.path))
            .filter(|(path, _)| subject.is_ignored() || !self.activity.leaves_out(self.tree, path))
            .map(|(_, file)| file);
        let shown = subject
            .file
            .into_iter()
            .chain(inside)
            .flat_map(|file| file.done.iter())
            .filter(|&(badge, _)| self.activity.shows_badge(badge));
        for (badge, at) in shown {
            done.note(badge, at);
        }

        done
    }

    /// What the row's right end has to say, most important first. A row pointed at that says nothing
    /// but what was done to it says one quiet fact too.
    fn facts(&self, subject: &Subject<'_>, lights: &Lights<'_>) -> Vec<Fact> {
        if subject.row.is_rest() {
            return Vec::new();
        }

        let mark = subject
            .is_marked
            .then(|| Span::styled(self.glyphs.check, Color::Reset))
            .map(|check| Fact::new(Place::Mark, check));
        let recedes_by = if self.is_quiet(subject) { SIGNS - 1 } else { 0 };
        let mut signs =
            self.signs_of(subject, lights)
                .into_iter()
                .enumerate()
                .map(|(age, (icon, colour))| {
                    let colour = self.shades.receded(colour, age + recedes_by);
                    // An icon can be drawn wider than its cell, and the next sign or the row's
                    // rounded end would cover the rest of it.
                    Fact::new(Place::Sign(age), Span::styled(format!("{icon} "), colour))
                });
        let newest = signs.next();
        let is_blank = mark.is_none() && newest.is_none();
        let word = self.word_or_quiet_fact(subject, is_blank);

        mark.into_iter()
            .chain(newest)
            .chain(word)
            .chain(signs)
            .collect()
    }

    /// What git says of the row, else its quiet fact while it is pointed at, else, on a row that
    /// `is_blank` but for this, that git ignores it.
    fn word_or_quiet_fact(&self, subject: &Subject<'_>, is_blank: bool) -> Option<Fact> {
        let is_asked = subject.pointed != Pointed::No && !subject.is_marked;
        let is_told = is_blank && self.is_ignored(subject) && !self.glyphs.ignored.is_empty();

        self.word(subject)
            .or_else(|| is_asked.then(|| self.quiet_fact(subject)).flatten())
            .or_else(|| is_told.then(|| Fact::word(self.fact_span(subject, self.glyphs.ignored))))
    }

    fn fact_span(
        &self,
        subject: &Subject<'_>,
        text: impl Into<Cow<'static, str>>,
    ) -> Span<'static> {
        Span::styled(text, self.fact_style(subject))
    }

    /// How the row's facts draw: quiet, or dim beside a dim name.
    fn fact_style(&self, subject: &Subject<'_>) -> Style {
        let ink = if subject.recedes() && self.hue(subject).is_none() {
            Ink::Dim
        } else {
            Ink::Quiet
        };

        Style::new().fg(self.shades.ink(ink))
    }

    /// What a merge left, or how many lines changed; on a file git counts no lines of, its status
    /// letter. An open folder leaves all of it to its rows.
    fn word(&self, subject: &Subject<'_>) -> Option<Fact> {
        let repo = self.repo.filter(|_| self.shows_git())?;
        if subject.is_folder() && !subject.is_closed_folder() {
            return None;
        }
        let status = subject.node.git_status();
        if status == Some(GitStatus::Conflicted) {
            let letter = theme::git_status_glyph(GitStatus::Conflicted).0;
            let conflict = Fact::word(Span::styled("conflict", Color::Red));
            return Some(conflict.or(Span::styled(letter, Color::Red)));
        }

        let counts = repo
            .line_counts
            .get(&self.tree.relative_path(subject.row.id))
            .copied()
            .unwrap_or_default();
        let text = Some(counts_text(counts, self.glyphs)).filter(|text| !text.is_empty());
        if text.is_some()
            && let Some(tallied) = self.cascades.tally(&subject.path, counts, self.now)
        {
            return Some(Fact::word(tally_span(tallied, counts, self.glyphs)));
        }
        let letter = status
            .filter(|&status| status != GitStatus::Ignored && !subject.is_folder())
            .map(|status| theme::git_status_glyph(status).0.to_owned());

        text.or(letter)
            .map(|text| Fact::word(self.fact_span(subject, text)))
    }

    /// Why git leaves the row out, else how old it is.
    fn quiet_fact(&self, subject: &Subject<'_>) -> Option<Fact> {
        if self.is_ignored(subject) {
            return Some(Fact::word(self.fact_span(subject, "ignored")));
        }
        if self.shows_git() && self.is_untracked(subject) {
            return Some(Fact::word(self.fact_span(subject, "untracked")));
        }

        let has_ages = self.columns.contains(&ColumnChoice::Modified);
        (self.says_age && !has_ages)
            .then(|| self.age(subject))
            .flatten()
            .map(|(age, style)| Fact::word(Span::styled(age, style)))
    }

    fn shows_git(&self) -> bool {
        self.columns.contains(&ColumnChoice::Git)
    }

    fn is_ignored(&self, subject: &Subject<'_>) -> bool {
        self.shows_git() && subject.is_ignored()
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
            .map(|at| (format_age(at, self.now), self.fact_style(subject)))
    }

    /// A symlink's arrow and the target it names.
    fn link(&self, subject: &Subject<'_>) -> Option<(String, Style)> {
        let Kind::Symlink { link, target } = subject.node.kind() else {
            return None;
        };
        let style = match target {
            SymlinkTarget::InRoot | SymlinkTarget::OutOfRoot => self.fact_style(subject),
            SymlinkTarget::Broken => Style::new().fg(Color::Red),
        };
        let text = format!("{} {}", self.glyphs.link_arrow, printable(link.as_os_str()));

        Some((text, style))
    }

    fn detail(&self, detail: ColumnChoice, subject: &Subject<'_>) -> (String, Style) {
        if subject.row.is_rest() {
            return <(String, Style)>::default();
        }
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
            (_, _) if subject.row.is_ghost() => String::new(),
            (ColumnChoice::Lines, _) => scanned(|totals| format_lines(totals.lines)),
            (ColumnChoice::Size, Kind::File) => format_size(node.size()),
            (ColumnChoice::Size, Kind::Dir) => scanned(|totals| format_size(totals.bytes)),
        };

        let style = if detail == ColumnChoice::Lines && self.is_long_file(node) {
            self.fact_style(subject).add_modifier(Modifier::BOLD)
        } else {
            self.fact_style(subject)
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

/// `cells` of the row at `area`, those past its right edge left out.
fn clamped(area: Rect, cells: Range<u16>) -> Rect {
    let start = cells.start.min(area.width);
    let end = cells.end.min(area.width);
    Rect::new(area.x + start, area.y, end.saturating_sub(start), 1)
}

/// `+added −deleted`, each side left out when zero.
pub(super) fn counts_text(counts: LineCounts, glyphs: &Glyphs) -> String {
    running_text(counts, counts, glyphs)
}

/// [`counts_text`] of `counts` on their way to `to`, each digit where it is once they are there
/// and a side blank until it counts something.
fn running_text(counts: LineCounts, to: LineCounts, glyphs: &Glyphs) -> String {
    let sides = [
        ("+", counts.added, to.added),
        (glyphs.minus, counts.deleted, to.deleted),
    ];

    sides
        .into_iter()
        .filter(|&(_, _, to)| to > 0)
        .map(|(sign, lines, to)| {
            let final_text = format!("{sign}{}", format_lines(to));
            let running = format!("{sign}{}", format_lines(lines));
            let cells = final_text.chars().count();
            if lines == 0 {
                return " ".repeat(cells);
            }
            // `9.9k` takes a cell more than the `10k` it runs to.
            if running.chars().count() > cells {
                final_text
            } else {
                format!("{running:>cells$}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Counts that run to `to`, in the colour of the call that changed them.
fn tally_span(tallied: Tallied, to: LineCounts, glyphs: &Glyphs) -> Span<'static> {
    let style = Style::new().fg(tallied.colour);
    let style = if tallied.is_heavy {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    };

    Span::styled(running_text(tallied.counts, to, glyphs), style)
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
    use std::collections::{HashMap, HashSet, VecDeque};

    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::git_status::{Branch, Head};
    use agent_filetree::search::Syntax;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::theme::signs::ToolSigns;
    use agent_filetree::tree::{ScanDone, SortOrder};
    use agent_filetree_core::{Activity, FeedLine, Kind as ActivityKind, Phase, Store};
    use agent_filetree_core::{GitAction, WriteKind};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::buffer::Cell;

    use super::*;
    use crate::app::git::tests::hear_git;
    use crate::app::{AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs::{self, Folders, MemFs, NOW_MS, dir, file, link};
    use crate::ui::tests::{
        alucard_shades, app_with_config, press, render_after, render_sized, row_text, typed,
        van_helsing_shades,
    };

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

    fn done_once(badge: Badge, at: u64) -> Done {
        let mut done = Done::default();
        done.note(badge, at);
        done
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
        touches: BTreeMap<PathBuf, Vec<Touch>>,
        feed: VecDeque<FeedLine>,
        repo: RepoView,
        marks: Marks,
        activity: ActivitySection,
        cascades: Cascades,
        unfold: Unfold,
        tools: ToolSigns,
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
                touches: BTreeMap::new(),
                feed: VecDeque::new(),
                repo: RepoView::new(branch, HashMap::new()),
                marks: Marks::default(),
                activity: ActivitySection::default(),
                cascades: Cascades::default(),
                unfold: Unfold::default(),
                tools: ToolSigns::default(),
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
                moved_to: None,
                done: done_once(badge, changed_at),
            };
            self.badges.insert(at(path), file);
            self.refresh();
            self
        }

        /// The scene once the agent has moved the file at `from` to `to`, an absolute path.
        fn moved(self, from: &str, to: PathBuf) -> Self {
            let mut scene = self.changed(from, Badge::Deleted, THIS_TURN);
            scene.badges.get_mut(&at(from)).unwrap().moved_to = Some(to);
            scene
        }

        fn read(mut self, path: &str, read_at: u64) -> Self {
            let file = FileBadge {
                badge: Badge::Read,
                at: read_at,
                changed_at: None,
                moved_to: None,
                done: done_once(Badge::Read, read_at),
            };
            self.badges.insert(at(path), file);
            self
        }

        fn counted(mut self, path: &str, counts: LineCounts) -> Self {
            self.repo.line_counts.insert(path.into(), counts);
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
                signs: Signs::new(&self.tools, GlyphSet::Text.glyphs()),
                now: test_fs::now(),
                matcher: None,
                searched: None,
                marks: &self.marks,
                repo: Some(&self.repo),
                badges: Some(&self.badges),
                activity: &self.activity,
                turn_start: Some(TURN_START),
                columns: vec![ColumnChoice::Git],
                says_age: true,
                long_file_lines: None,
                touches: Some(ShownTouches {
                    root: Path::new(ROOT),
                    tree: &self.tree,
                    activity: &self.activity,
                    rows: &self.touches,
                    feed: &self.feed,
                    hidden_calls: HashSet::new(),
                }),
                shimmers: true,
                cascades: &self.cascades,
                unfold: &self.unfold,
                shades: Shades::default(),
                cursor_state: CursorState::Keys,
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

    /// The sum of the colour's three parts, or nothing for the terminal's own.
    fn brightness(colour: Color) -> u32 {
        match colour {
            Color::Rgb(red, green, blue) => [red, green, blue].map(u32::from).iter().sum(),
            _ => 0,
        }
    }

    /// The text of a row `width` cells wide that starts with `row` and ends with `sign`, whose icon
    /// has two cells.
    fn ends_in(row: &str, sign: &str, width: usize) -> String {
        format!("{row}{sign:>room$}", room = width - row.len() - 1)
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

    /// The agent has edited, created, deleted, read and committed; a merge has stopped; and
    /// someone else has changed a file.
    fn busy() -> Scene {
        let mut scene = Scene::new()
            .changed("src/auth/session.rs", Badge::Edited, THIS_TURN)
            .changed("src/auth/token.rs", Badge::Deleted, THIS_TURN)
            .changed("docs/guide.md", Badge::Created, THIS_TURN)
            .moved("src/guide.md", at("docs/guide.md"))
            .changed("LICENSE", Badge::Committed, THIS_TURN)
            .read("AGENTS.md", THIS_TURN)
            .counted("src/auth/session.rs", counts(4, 9))
            .counted("src/auth/token.rs", counts(0, 96))
            .counted("docs", counts(72, 0))
            .counted("src/main.rs", counts(6, 1));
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
    fn a_file_moved_within_the_tree_leaves_a_dim_row_and_one_moved_out_a_deleted_one() {
        let dim = van_helsing_shades().ink(Ink::Dim);
        for (to, sign, colour) in [
            (at("src/new.rs"), "", dim),
            (
                "/elsewhere/old.rs".into(),
                "D",
                Color::Rgb(0xff, 0x95, 0x80),
            ),
        ] {
            let scene = Scene::new().moved("src/old.rs", to.clone());

            let drawn = scene.in_colour("LICENSE");

            let text = ends_in(" . old.rs", sign, 34);
            assert_eq!(drawn.text("src/old.rs"), text.trim_end(), "{to:?}");
            let look = (colour, Modifier::CROSSED_OUT);
            assert_eq!(drawn.look("src/old.rs", "old.rs"), look, "{to:?}");
        }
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

            let text = ends_in(". LICENSE", badge, 34);
            assert_eq!(drawn.text("LICENSE"), text, "{case}");
            let sign = drawn.cells("LICENSE")[32];
            assert_eq!(
                (sign.fg, sign.modifier),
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

            assert_eq!(drawn.text("src/gone.rs"), ends_in(" . gone.rs", "D", 34));
            assert_eq!(drawn.colour("src/gone.rs", "D"), Color::Red);
            assert_eq!(drawn.colour("src/gone.rs", "."), name);
            assert_eq!(
                drawn.look("src/gone.rs", "gone.rs"),
                (name, Modifier::CROSSED_OUT)
            );
        }
    }

    #[test]
    fn untouched_rows_rest_in_the_text_colour_and_ignored_ones_recede() {
        let scene = Scene::new();
        let drawn = scene.draw(34, |view| TreeView {
            glyphs: GlyphSet::Nerd.glyphs(),
            cursor: scene.index("docs"),
            shades: van_helsing_shades(),
            ..view
        });
        let (text, plain) = (Color::Reset, Modifier::empty());
        let shades = van_helsing_shades();
        let dim = shades.ink(Ink::Dim);
        let [blue, magenta, yellow, cyan] =
            [theme::FOLDER, Color::Magenta, Color::Yellow, Color::Cyan]
                .map(|slot| shades.on(Ground::Plain, slot).unwrap().fg.unwrap());

        for (path, icon_colour, name_colour, modifier) in [
            ("src", blue, text, plain),
            ("Cargo.lock", magenta, text, plain),
            ("LICENSE", yellow, text, plain),
            ("AGENTS.md", magenta, text, plain),
            ("link", cyan, text, plain),
            ("target", dim, dim, Modifier::ITALIC),
            (".env", dim, dim, Modifier::ITALIC),
        ] {
            let cells = drawn.cells(path);
            assert_eq!(cells[0].fg, icon_colour, "the icon of {path}");
            assert_eq!(
                (cells[2].fg, cells[2].modifier),
                (name_colour, modifier),
                "{path}"
            );
        }
    }

    #[test]
    fn an_ignored_file_the_agent_changed_is_lit_like_any_other() {
        let mut scene = Scene::new().changed(".env", Badge::Edited, THIS_TURN);
        scene.activity.gitignored = true;

        let look = scene.draw(34, |view| view).look(".env", ".env");

        assert_eq!(look, (Color::Yellow, Modifier::empty()));
    }

    #[test]
    fn a_folder_the_agent_changed_colours_its_icon_and_ends_with_its_badge() {
        let scene = Scene::new().changed("docs", Badge::Created, THIS_TURN);

        let drawn = scene.draw(20, |view| view);

        assert_eq!(drawn.text("docs"), "+ docs            N");
        for part in ["+", "docs", "N"] {
            assert_eq!(drawn.colour("docs", part), Color::Green, "{part}");
        }
    }

    #[test]
    fn a_closed_folder_ends_with_all_that_the_agent_did_inside_newest_last() {
        let [yellow, green, blue] = [Color::Yellow, Color::Green, Color::Blue];
        for (inside, signs) in [
            (
                &[(Badge::Edited, "a"), (Badge::Edited, "b")][..],
                &[("E", yellow)][..],
            ),
            (
                &[(Badge::Created, "a"), (Badge::Read, "b")],
                &[("N", green), ("R", blue)],
            ),
            (
                &[
                    (Badge::Deleted, "a"),
                    (Badge::Read, "b"),
                    (Badge::Edited, "c"),
                    (Badge::Created, "d"),
                    (Badge::Read, "e"),
                ],
                &[("E", yellow), ("N", green), ("R", blue)],
            ),
            (&[(Badge::Pushed, "a")], &[("P", Color::Reset)]),
        ] {
            let scene = (0..)
                .zip(inside)
                .fold(Scene::new(), |scene, (at, &(badge, name))| {
                    scene.changed(&format!("docs/deep/{name}"), badge, THIS_TURN + at)
                });

            let drawn = scene.draw(20, |view| view);

            let letters: Vec<&str> = signs.iter().map(|&(letter, _)| letter).collect();
            let letters = letters.join("  ");
            assert_eq!(drawn.text("docs"), format!("+ docs{letters:>13}"));
            for &(letter, colour) in signs {
                assert_eq!(drawn.colour("docs", letter), colour, "{inside:?}");
            }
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
            assert!(drawn.text(path).contains(&format!(" {text}")), "{path}");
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
            ("AGENTS.md", "* AGENTS.md      4m R"),
            ("src/main.rs", " . main.rs    +6 -1 E"),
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
                cursor_state: CursorState::Away,
                ..view
            });

            for drawn in [hovered, focused, unfocused] {
                assert_eq!(drawn.text(path), text);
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
    fn a_file_shows_each_kind_of_thing_done_to_it_and_keeps_its_own_icon() {
        let step = |id: &str, after, kind, write_kind| Activity {
            write_kind,
            ..call(id, "LICENSE", THIS_TURN + after, Phase::Succeeded, kind)
        };
        let mut store = Store::default();
        for record in [
            step("1", 1, ActivityKind::Write, Some(WriteKind::Created)),
            step("2", 2, ActivityKind::Read, None),
            step("3", 3, ActivityKind::Write, Some(WriteKind::Modified)),
            step("4", 4, ActivityKind::Read, None),
            Activity {
                git_action: Some(GitAction::Commit),
                ..step("5", 5, ActivityKind::Git, None)
            },
        ] {
            store.apply(&record);
        }
        let mut scene = Scene::new().counted("LICENSE", counts(6, 1));
        scene.badges = store.family("ses_a").unwrap().badges.clone();

        let drawn = scene.in_colour("Cargo.lock");

        // The oldest of the four gives way, and those that stay recede by age.
        assert_eq!(
            drawn.text("LICENSE"),
            ends_in(". LICENSE", "+6 -1 E  R  C", 34)
        );
        let [edited, read] = [27, 30].map(|x| brightness(drawn.cells("LICENSE")[x].fg));
        let full = |badge| {
            let scene = Scene::new().changed("LICENSE", badge, THIS_TURN);
            brightness(scene.in_colour("Cargo.lock").cells("LICENSE")[32].fg)
        };
        assert!(edited * 5 < full(Badge::Edited) * 4);
        assert!(read < full(Badge::Read));
        for (width, text) in [
            (22, ". LICENSE  +6 -1 R  C"),
            (19, ". LICENSE  +6 -1 C"),
            (18, ". LICENSE +6 -1 C"),
            (13, ". LICENSE  C"),
        ] {
            assert_eq!(scene.draw(width, |view| view).text("LICENSE"), text);
        }
    }

    #[test]
    fn a_rows_facts_step_aside_for_its_menus_button() {
        let scene = Scene::new()
            .changed("src/main.rs", Badge::Edited, THIS_TURN)
            .counted("src/main.rs", counts(6, 1));

        for (path, text) in [
            ("docs", "+ docs            6d :"),
            ("src/main.rs", " . main.rs  +6 -1 E  :"),
            (".env", ". .env       ignored :"),
        ] {
            assert_eq!(with_button(&scene, path, 22, MenuButton::Resting), text);
        }
    }

    #[test]
    fn a_name_loses_its_middle_to_the_button_once_no_fact_can_give_way() {
        let mut scene = Scene::new();
        scene.set_git(&[("Cargo.lock", GitStatus::Modified)]);

        for (path, width, expected) in [
            ("Cargo.lock", 16, ". Cargo.lock M :"),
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
        assert_eq!(at_rest, ". Carg~ock M", "a lone fact stays");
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
                cursor_state: CursorState::MenuOpen,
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
            cursor_state: CursorState::MenuOpen,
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
    fn a_receding_name_comes_forward_under_the_cursor_while_it_has_the_keys() {
        let scene = Scene::new();
        let shades = van_helsing_shades();
        let text = Color::Rgb(0xf8, 0xf8, 0xf2);
        let dim_on_hover = shades.on(Ground::Hover, shades.ink(Ink::Dim)).unwrap();
        let bold_italic = Modifier::BOLD | Modifier::ITALIC;

        for (cursor_state, look) in [
            (CursorState::Keys, (text, bold_italic)),
            (CursorState::MenuOpen, (text, bold_italic)),
            (CursorState::Tapped, (text, bold_italic)),
            (
                CursorState::Away,
                (dim_on_hover.fg.unwrap(), Modifier::ITALIC),
            ),
        ] {
            let drawn = scene.draw(34, |view| TreeView {
                cursor: scene.index(".env"),
                cursor_state,
                shades,
                ..view
            });

            assert_eq!(drawn.look(".env", ".env"), look, "{cursor_state:?}");
        }
    }

    #[test]
    fn the_facts_of_a_row_recede_with_its_name() {
        let shades = van_helsing_shades();
        let on = |ground, ink| shades.on(ground, shades.ink(ink)).unwrap().fg.unwrap();
        let mut scene = Scene::new()
            .changed("src/gone.rs", Badge::Deleted, EARLIER)
            .counted("src/gone.rs", counts(0, 96))
            .changed("src/fresh.rs", Badge::Deleted, THIS_TURN)
            .counted("src/fresh.rs", counts(0, 7));
        scene.set_git(&[
            (".env", GitStatus::Ignored),
            ("link", GitStatus::Ignored),
            ("target", GitStatus::Ignored),
        ]);

        let resting = scene.draw(44, |view| TreeView {
            columns: vec![ColumnChoice::Git, ColumnChoice::Modified],
            shades,
            ..view
        });
        for (path, fact, ink) in [
            ("target", "6d", Ink::Dim),
            (".env", "!", Ink::Dim),
            ("link", "docs/guide.md", Ink::Dim),
            ("src/gone.rs", "-96", Ink::Dim),
            ("src/gone.rs", "30m", Ink::Dim),
            ("src/fresh.rs", "-7", Ink::Quiet),
            ("LICENSE", "6d", Ink::Quiet),
        ] {
            let colour = resting.colour(path, fact);
            assert_eq!(colour, on(Ground::Plain, ink), "{fact} of {path}");
        }

        for (cursor_state, colour) in [
            (CursorState::Keys, on(Ground::Band, Ink::Quiet)),
            (CursorState::Away, on(Ground::Hover, Ink::Dim)),
        ] {
            let pointed = scene.draw(34, |view| TreeView {
                cursor: scene.index(".env"),
                cursor_state,
                shades,
                ..view
            });
            assert_eq!(pointed.colour(".env", "ignored"), colour);
        }
    }

    #[test]
    fn the_cursor_out_of_focus_is_not_bold() {
        let scene = Scene::new();
        let text = Color::Rgb(0xf8, 0xf8, 0xf2);

        let drawn = scene.draw(34, |view| TreeView {
            cursor: scene.index("LICENSE"),
            shades: van_helsing_shades(),
            cursor_state: CursorState::Away,
            ..view
        });

        assert_eq!(drawn.look("LICENSE", "LICENSE"), (text, Modifier::empty()));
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
        let is_underlined = |x| {
            let cell = &drawn.buffer[(x, y)];
            cell.modifier.contains(Modifier::UNDERLINED)
        };
        assert_eq!([0, 1].map(is_underlined), [false, true]);
    }

    #[test]
    fn a_marked_row_is_checked_and_lies_a_step_up_from_where_it_would() {
        let scene = marked(Scene::new(), "v");
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));
        let picked = van_helsing_shades().on(Ground::Picked, Color::Reset);
        let picked = picked.unwrap().bg.unwrap();
        let docs = scene.index("docs");
        let draw = |cursor, hovered, cursor_state| {
            scene.draw(34, |view| TreeView {
                cursor,
                hovered,
                cursor_state,
                shades: van_helsing_shades(),
                ..view
            })
        };

        for (case, drawn, ground, modifier) in [
            (
                "marked",
                draw(usize::MAX, None, CursorState::Keys),
                hover,
                Modifier::empty(),
            ),
            (
                "hovered",
                draw(usize::MAX, Some(docs), CursorState::Keys),
                band,
                Modifier::empty(),
            ),
            (
                "cursor",
                draw(docs, None, CursorState::Keys),
                band,
                Modifier::BOLD,
            ),
            (
                "tapped",
                draw(docs, None, CursorState::Tapped),
                picked,
                Modifier::BOLD,
            ),
            (
                "unfocused",
                draw(docs, None, CursorState::Away),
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
    fn a_match_in_a_receding_name_comes_forward() {
        let matcher = literal("nv");
        let shades = van_helsing_shades();

        let drawn = Scene::new().draw(34, |view| TreeView {
            matcher: Some(&matcher),
            shades,
            ..view
        });

        let text = Color::Rgb(0xf8, 0xf8, 0xf2);
        assert_eq!(drawn.colour(".env", "nv"), text);
        assert_eq!(drawn.colour(".env", ".e"), shades.ink(Ink::Dim));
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

        assert_eq!(drawn.text("src/session-refresh.test.ts"), " . sessi~t.ts D");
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
                format!("{:21}+4 -9 E    4m", "  . session.rs"),
                format!("{:24}+6 -1   6d", " . main.rs"),
            ),
            (
                44,
                format!("{:25}+4 -9 E    100   4m", "    . session.rs"),
                format!("{:28}+6 -1  1.2k   6d", "  . main.rs"),
            ),
            (
                52,
                format!("{:27}+4 -9 E   4.8K   100   4m", "    . session.rs"),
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
                let text = drawn.text(path);
                assert!(text.contains(&format!(" {said}")), "{text:?} at {ms} ms");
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

        assert_eq!(drawn.text("docs").len(), 55);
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
        let shell = Activity {
            paths: Vec::new(),
            ..started(ActivityKind::Shell)
        };
        for (records, icon, colour) in [
            (vec![started(ActivityKind::Read)], "R", Color::Blue),
            (vec![shell, started(ActivityKind::Read)], "R", Color::Blue),
            (vec![started(ActivityKind::Write)], "E", Color::Yellow),
            (
                vec![Activity {
                    write_kind: Some(WriteKind::Created),
                    ..started(ActivityKind::Write)
                }],
                "N",
                Color::Green,
            ),
            (
                vec![Activity {
                    git_action: Some(GitAction::Commit),
                    ..started(ActivityKind::Git)
                }],
                "C",
                Color::Reset,
            ),
            (vec![started(ActivityKind::Search)], "?", theme::WORKING),
            (vec![started(ActivityKind::Other)], "*", theme::WORKING),
        ] {
            let scene = Scene::new().after(&records);

            let drawn = draw_after(&scene, 2_990);

            assert_eq!(drawn.text("LICENSE"), ends_in(". LICENSE", icon, 34));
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
            let cells = drawn.part("LICENSE", ". LICENSE");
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

    /// `scene` drawn on Van Helsing's colours, `ms` after `NOW_MS`, the cursor out of the way.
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
        let calls = [
            short_call("LICENSE", ActivityKind::Read, Phase::Succeeded).to_vec(),
            vec![started("LICENSE", ActivityKind::Write)],
            vec![created(Phase::Started)],
            vec![deleted],
            vec![started("LICENSE", ActivityKind::Search)],
            vec![commit],
            two_at_once,
        ];

        for (shades, text, background) in [dark, light] {
            for records in &calls {
                let scene = Scene::new().after(records);
                let row = scene.index("LICENSE");
                for ground in [Ground::Plain, Ground::Hover, Ground::Band, Ground::Open] {
                    let has_cursor = matches!(ground, Ground::Band | Ground::Open);
                    for ms in (0..2_600).step_by(33) {
                        let drawn = scene.draw(34, |view| TreeView {
                            now: after_ms(ms),
                            hovered: (ground == Ground::Hover).then_some(row),
                            cursor: if has_cursor { row } else { 0 },
                            cursor_state: if ground == Ground::Open {
                                CursorState::MenuOpen
                            } else {
                                CursorState::Keys
                            },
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
                let signs = name_end + 2..20;
                assert_eq!(lit[signs.clone()], resting[signs], "{path} at {ms}");
                has_glowed |= lit[name_end - 1].bg != resting[name_end - 1].bg;
            }
        }
        assert!(has_glowed);
    }

    #[test]
    fn a_row_ends_as_it_rests_once_it_is_cold() {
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

            assert!(!is_at_rest(7_000), "{kind:?}");
            assert!(is_at_rest(8_600), "{kind:?}");
        }
    }

    #[test]
    fn the_files_of_the_last_calls_are_lit_together_in_their_resting_text() {
        let mut records = Vec::new();
        for (at, path) in ["LICENSE", "AGENTS.md", "Cargo.lock"]
            .into_iter()
            .enumerate()
        {
            let start = NOW_MS + 1_000 * u64::try_from(at).unwrap();
            let read = |at, phase| call(path, path, at, phase, ActivityKind::Read);
            records.extend([
                read(start, Phase::Started),
                read(start + 40, Phase::Succeeded),
            ]);
        }

        let drawn = lit_after(&Scene::new().after(&records), 5_000);

        let text = Color::Rgb(0xf8, 0xf8, 0xf2);
        for path in ["LICENSE", "AGENTS.md", "Cargo.lock"] {
            for cell in drawn.part(path, path) {
                assert_ne!(cell.bg, Color::Reset, "{path}");
                assert_eq!((cell.fg, cell.modifier), (text, Modifier::empty()));
            }
        }
        assert_eq!(drawn.part("docs", "docs")[0].bg, Color::Reset);
    }

    #[test]
    fn a_quick_change_colours_the_name_only_where_its_light_has_been() {
        let edit = || short_call("LICENSE", ActivityKind::Write, Phase::Succeeded);
        let edited = || Scene::new().changed("LICENSE", Badge::Edited, NOW_MS + 100);
        let yellow = Color::Rgb(0xff, 0xff, 0x80);
        let last_letter = |scene: &Scene, ms| lit_after(scene, ms).cells("LICENSE")[8].fg;

        let first = edited().after(&edit());
        assert_eq!(last_letter(&first, 130), Color::Reset);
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
    fn a_denied_calls_row_stays_dark() {
        let denied = Scene::new().after(&short_call("LICENSE", ActivityKind::Write, Phase::Denied));

        for ms in [100, 400, 800] {
            assert_eq!(
                lit_after(&denied, ms).cells("LICENSE"),
                lit_after(&Scene::new(), ms).cells("LICENSE"),
                "{ms}"
            );
        }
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

    /// The project with each of `paths` shown by the agent alone.
    fn sifted(paths: &[&str]) -> Scene {
        let fs = project_fs();
        let mut tree = Tree::new(Path::new(ROOT), SortOrder::default(), &fs).unwrap();
        for path in paths {
            tree.sift(Path::new(path), &fs).unwrap();
        }

        Scene::of(tree)
    }

    #[test]
    fn folders_that_share_a_row_show_as_one_path_and_a_quiet_row_counts_the_rest() {
        let scene = sifted(&["src/auth/session.rs"]);

        insta::assert_snapshot!("sifted", screen(&scene.draw(34, |view| view)));
        insta::assert_snapshot!("sifted_at_12", screen(&scene.draw(12, |view| view)));

        let rest = scene.rows.iter().position(Row::is_rest).unwrap();
        let under_cursor = scene.draw(34, |view| TreeView {
            cursor: rest,
            shades: van_helsing_shades(),
            ..view
        });
        let y = u16::try_from(rest).unwrap();
        let text: String = (0..34)
            .map(|x| under_cursor.buffer[(x, y)].symbol())
            .collect();
        assert_eq!(text.trim(), "1 more");
    }

    #[test]
    fn a_call_on_a_file_that_a_sift_left_out_lights_the_row_that_counts_it() {
        let scene = sifted(&["src/auth/session.rs"])
            .after(&[started("src/auth/mod.rs", ActivityKind::Read)]);
        let drawn = scene.draw(34, |view| TreeView {
            now: after_ms(400),
            shades: van_helsing_shades(),
            ..view
        });
        let is_lit = |y: u16| (0..12).any(|x| drawn.buffer[(x, y)].bg != Color::Reset);

        let lit: Vec<usize> = (0..scene.rows.len())
            .filter(|&row| is_lit(u16::try_from(row).unwrap()))
            .collect();
        let rest = scene.rows.iter().position(Row::is_rest);
        assert_eq!(lit, [rest.unwrap()]);
    }

    #[test]
    fn a_call_on_a_folder_lights_the_row_it_shares() {
        let scene = sifted(&["src/auth/session.rs"]).after(&[started("src", ActivityKind::Search)]);

        let drawn = draw_after(&scene, 2_990);

        for cell in drawn.part("src/auth", "src/auth") {
            assert_eq!(cell.fg, theme::WORKING);
        }
        assert_eq!(drawn.colour("src/auth/session.rs", "session"), Color::Reset);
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
    fn a_row_shows_what_runs_on_it_until_the_light_is_out() {
        let mut scene = Scene::new();
        scene.tools = test_fs::sections(
            "[theme.tools]\nsed = { icon = \"S\" }\nwrk = { icon = \"W\", colour = \"magenta\" }\n",
        )
        .theme
        .tools;
        let ran = |path: &str, command: &str, kind| Activity {
            commands: vec![command.into()],
            ..started(path, kind)
        };
        let scene = scene.after(&[
            ran(
                "src/main.rs",
                "sed -i s/a/b/ src/main.rs",
                ActivityKind::Write,
            ),
            ran(
                "src/auth/mod.rs",
                "sed -n 1,9p src/auth/mod.rs",
                ActivityKind::Read,
            ),
            ran(
                "AGENTS.md",
                "wrk claim --evidence AGENTS.md",
                ActivityKind::Shell,
            ),
            started("LICENSE", ActivityKind::Search),
            started("Cargo.lock", ActivityKind::Write),
            started("docs", ActivityKind::Search),
        ]);

        let drawn = draw_after(&scene, 2_990);

        for (path, name, sign, colour) in [
            ("src/main.rs", ". main", "S", Color::Yellow),
            ("src/auth/mod.rs", ". mod", "S", Color::Blue),
            ("AGENTS.md", "* AGENTS", "W", Color::Magenta),
            ("LICENSE", ". LICENSE", "?", theme::WORKING),
            ("Cargo.lock", ". Cargo", "E", Color::Yellow),
            ("docs", "+ docs", "?", theme::WORKING),
        ] {
            assert!(drawn.text(path).ends_with(&format!(" {sign}")), "{path}");
            let sign = drawn.cells(path)[32];
            for cell in drawn.part(path, name).into_iter().chain([sign]) {
                assert_eq!(cell.fg, colour, "{path}");
            }
        }
    }

    #[test]
    fn nothing_panics_at_any_size() {
        let scene = marked(
            busy().after(&[started("src/main.rs", ActivityKind::Write)]),
            "vjjV",
        );
        let matcher = literal("s");

        for width in 0..=60 {
            for set in [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text] {
                scene.draw(width, |view| TreeView {
                    glyphs: set.glyphs(),
                    now: after_ms(550),
                    cursor: scene.index("src/main.rs"),
                    hovered: Some(0),
                    matcher: Some(&matcher),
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
    fn what_the_agent_does_to_a_gitignored_file_shows_but_recedes_with_its_row() {
        for gitignored in [false, true] {
            let mut scene = Scene::new()
                .changed(".env", Badge::Edited, THIS_TURN)
                .changed("target/out.o", Badge::Edited, THIS_TURN)
                .changed("docs/guide.md", Badge::Edited, THIS_TURN);
            scene.activity.gitignored = gitignored;

            let drawn = scene.in_colour("LICENSE");

            let full = drawn.colour("docs", "E");
            for path in [".env", "target"] {
                assert_eq!(drawn.colour(path, "E") == full, gitignored, "{path}");
            }
            let dim = van_helsing_shades().ink(Ink::Dim);
            assert_eq!(drawn.colour(".env", ".env") != dim, gitignored);
        }
    }

    #[test]
    fn a_light_on_what_git_ignores_is_weaker_and_reaches_the_folder_that_hides_it() {
        let glow = |path: &str, row: &str, gitignored| {
            let mut scene = Scene::new().after(&[started(path, ActivityKind::Write)]);
            scene.activity.gitignored = gitignored;
            let grounds = (0..1_500)
                .step_by(33)
                .map(|ms| brightness(lit_after(&scene, ms).cells(row)[4].bg));
            grounds.max().unwrap()
        };

        for (path, row) in [("target/debug/out.o", "target"), (".env", ".env")] {
            let (quiet, full) = (glow(path, row, false), glow(path, row, true));
            assert!(quiet > 0, "{row} is lit");
            assert!(quiet + 40 < full, "{row}: {quiet} of {full}");
        }
        assert!(glow("LICENSE", "LICENSE", false) > glow(".env", ".env", false) + 40);
    }

    #[test]
    fn a_frame_over_20000_rows_looks_only_at_the_rows_it_shows() {
        const ROWS: usize = 20_000;
        const SHOWN: usize = 40;
        let mut scene = Scene::of(test_fs::synthetic_tree(Folders::Closed));
        let known = scene.rows.clone();
        // Of a node that only the open tree has, so looking at one of these panics.
        let unknown = *test_fs::synthetic_tree(Folders::Open)
            .visible_rows()
            .last()
            .unwrap();
        let matcher = literal("d0");

        for offset in [0, 7, ROWS / 2, ROWS - SHOWN] {
            scene.rows = vec![unknown; ROWS];
            scene.rows[offset..offset + SHOWN].copy_from_slice(&known[..SHOWN]);
            let area = Rect::new(0, 0, 80, SHOWN.try_into().unwrap());
            let mut buffer = Buffer::empty(area);

            TreeView {
                offset,
                cursor: offset + 1,
                matcher: Some(&matcher),
                shades: van_helsing_shades(),
                ..scene.view()
            }
            .render(area, &mut buffer);
        }
    }

    #[test]
    fn a_file_whose_counts_have_just_gone_keeps_gits_letter() {
        let fs = test_fs::fixture_fs();
        let mut app = typed("");
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        let modified = [("modified.rs", GitStatus::Modified)];
        hear_git(&mut app, &modified, &[("modified.rs", counts(10, 2))]);
        app.advance(test_fs::now(), &fs);
        let session = SessionIds {
            id: "ses_a".into(),
            root: "ses_a".into(),
        };
        let target = Followed::Target(Target {
            directory: test_fs::ROOT.into(),
            session: Some(session),
            at: 0,
        });
        let edit = Followed::Activity(vec![Activity {
            paths: vec![Path::new(test_fs::ROOT).join("modified.rs")],
            at: NOW_MS,
            ..test_fs::activity("call_edit", ActivityKind::Write, Phase::Succeeded)
        }]);
        for followed in [target, edit] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        hear_git(&mut app, &modified, &[]);
        app.advance(after_ms(100), &fs);

        let terminal = render_after(&mut app, (34, 24), Duration::from_millis(116));
        let row = (0..24)
            .map(|y| row_text(&terminal, y))
            .find(|row| row.contains("modified.rs"))
            .unwrap();
        assert!(row.trim_end().ends_with(" M E"), "{row:?}");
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

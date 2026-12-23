//! The file tree: one row per visible node, with icons, guides and right-aligned columns.

use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agent_filetree::git_status::LineCounts;
use agent_filetree::guards::{Coverage, Guards};
use agent_filetree::search::Matcher;
use agent_filetree::theme::{self, Glyphs, Ground, Shades};
use agent_filetree::tree::{Kind, NodeId, Row, ScanState, Totals, Tree};
use agent_filetree_core::{Badge, FileBadge};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{ColumnChoice, Marks, RepoView, ShownTouches, ripple_of};
use crate::ui::ground;
use crate::ui::printable;

/// Draws `rows[offset..]` that fit the area, highlighting `cursor`.
#[derive(Debug)]
pub struct TreeView<'a> {
    pub tree: &'a Tree,
    pub rows: &'a [Row],
    /// The first row on screen.
    pub offset: usize,
    /// The highlighted row.
    pub cursor: usize,
    /// The row under the pointer.
    pub hovered: Option<usize>,
    pub glyphs: &'static Glyphs,
    pub now: SystemTime,
    /// Highlights the matching parts of names.
    pub matcher: Option<&'a Matcher>,
    /// Shades the marked rows.
    pub marks: &'a Marks,
    /// The last read of the root; `None` outside a repo, which hides the Git and Diff columns.
    pub repo: Option<&'a RepoView>,
    /// The shown family's badges that `[activity] kinds` shows, by absolute path; `None` while no
    /// family shows, which hides the Badge column.
    pub badges: Option<&'a BTreeMap<PathBuf, FileBadge>>,
    /// The columns to offer beside Badge, in any order; `Git` stands for Git and Diff.
    pub columns: Vec<ColumnChoice>,
    /// Flags the line count of a file with more lines; `None` flags none.
    pub long_file_lines: Option<NonZeroU64>,
    /// Locks the guarded rows; `None` draws no locks.
    pub guards: Option<&'a Guards>,
    /// Rows a denied edit flashes; a collapsed folder flashes for a path inside it.
    pub flash: Vec<&'a Path>,
    /// The shown family's touches by absolute path, less those of calls `[activity] kinds` hides;
    /// `None` while the shimmer is off or no family shows.
    pub touches: Option<ShownTouches<'a>>,
    /// What the cursor row draws on; `None` draws it in reverse video.
    pub shades: Shades,
    pub cursor_ground: Ground,
}

impl Widget for TreeView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let offered = offered(self.repo, self.badges, &self.columns);
        let columns = columns_for_width(area.width, &offered);
        let columns_width: u16 = columns.iter().map(|column| column.width() + 1).sum();
        let name_width = area.width.saturating_sub(columns_width);

        let on_screen = self
            .rows
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(usize::from(area.height));
        for (y, (index, row)) in (area.y..).zip(on_screen) {
            let row_area = Rect::new(area.x, y, area.width, 1);

            let resting = self.resting(row);
            let NameLine { line, run } = self.name_line(row, resting);
            buf.set_line(area.x, y, &line, name_width);
            if line.width() > usize::from(name_width) && name_width > 0 {
                buf[(area.x + name_width - 1, y)].set_symbol(self.glyphs.ellipsis);
            }

            let mut x = area.x + name_width;
            for &column in &columns {
                let cell = self.cell(column, row);
                let text_width = u16::try_from(cell.width()).unwrap_or(u16::MAX);
                let pad = (column.width() + 1).saturating_sub(text_width);
                buf.set_line(x + pad, y, &cell, column.width());
                x += column.width() + 1;
            }

            if row.dimmed {
                let dimmed_area = if resting.is_some() {
                    let past_name = u16::try_from(line.width())
                        .unwrap_or(u16::MAX)
                        .min(name_width);
                    Rect::new(area.x + past_name, y, area.width - past_name, 1)
                } else {
                    row_area
                };
                buf.set_style(dimmed_area, theme::DIMMED);
            }
            let path = self.tree.path(row.id);
            if let Some(ripple) = self.ripple(&path, rest_colour(resting)) {
                draw_ripple(
                    buf,
                    run.within(Rect::new(area.x, y, name_width, 1)),
                    &ripple,
                );
            }
            // Before the mark and the flash, whose fills stay on the cursor row.
            if index == self.cursor {
                ground::lay(buf, row_area, &self.shades, self.cursor_ground);
            } else if Some(index) == self.hovered {
                ground::lay(buf, row_area, &self.shades, Ground::Hover);
            }
            if self.marks.contains(&path) {
                buf.set_style(row_area, theme::MARKED);
            }
            if self.is_flashed(row.id) {
                buf.set_style(row_area, theme::GUARD_FLASH);
            }
        }
    }
}

/// The colour a row's name rests in: its resting name style's, else the default.
fn rest_colour(resting: Option<(Style, Style)>) -> Color {
    resting
        .and_then(|(_, name)| name.fg)
        .unwrap_or(Color::Reset)
}

/// A row's name line and where its icon and name sit in it.
#[derive(Debug)]
struct NameLine {
    line: Line<'static>,
    run: Run,
}

/// The cells of a name line a ripple may style, in cells from the line's start: the icon
/// from `start`, the name from `name_at`, up to `end`.
#[derive(Debug, Clone, Copy)]
struct Run {
    start: u16,
    name_at: u16,
    end: u16,
}

impl Run {
    /// The run's cells in a line drawn at `name_area`, clamped to its width.
    fn within(self, name_area: Rect) -> IconAndName {
        let x = self.start.min(name_area.width);
        let end = self.end.min(name_area.width);
        IconAndName {
            area: Rect::new(name_area.x + x, name_area.y, end - x, 1),
            name_at: self.name_at - self.start,
        }
    }
}

/// The cells a ripple may style: a row's icon, the space after it, and its name.
#[derive(Debug, Clone, Copy)]
struct IconAndName {
    area: Rect,
    /// Where the name starts, in cells from `area`'s left.
    name_at: u16,
}

/// What a row's icon draws: the instruction mark, or any other glyph.
#[derive(Debug, Clone, Copy)]
enum Icon {
    Instruction(&'static str),
    Plain(&'static str),
}

/// The width of `spans` in cells.
fn width(spans: &[Span]) -> u16 {
    u16::try_from(spans.iter().map(Span::width).sum::<usize>()).unwrap_or(u16::MAX)
}

/// Styles each cell of `icon_and_name` as `ripple` lights it, leaving the cells it does not light.
fn draw_ripple(buf: &mut Buffer, icon_and_name: IconAndName, ripple: &theme::Ripple) {
    let IconAndName { area, name_at } = icon_and_name;
    for cell in 0..area.width {
        if let Some(style) = ripple.cell(cell, area.width, name_at) {
            buf[(area.x + cell, area.y)].set_style(style);
        }
    }
}

impl TreeView<'_> {
    /// The glyph a row's icon draws: an open or closed folder, a symlink, the instruction
    /// mark, or the file's icon.
    fn icon(&self, row: &Row) -> Icon {
        let node = self.tree.node(row.id);
        match node.kind() {
            Kind::Dir if node.is_expanded() => Icon::Plain(self.glyphs.folder_open),
            Kind::Dir => Icon::Plain(self.glyphs.folder_closed),
            Kind::Symlink { .. } => Icon::Plain(self.glyphs.symlink),
            Kind::File if is_instruction_file(self.tree, row.id) => {
                Icon::Instruction(self.glyphs.instruction)
            }
            Kind::File => Icon::Plain(self.glyphs.file_icon(&printable(node.name()))),
        }
    }

    /// The newest of `path`'s touches whose ripple still lights at `now`, handing back to
    /// `rest`.
    fn ripple(&self, path: &Path, rest: Color) -> Option<theme::Ripple> {
        self.touches
            .as_ref()?
            .on(path)
            .filter_map(|touch| {
                let ripple = ripple_of(touch, self.now, Some(rest));
                ripple.is_lit().then_some((touch.at, ripple))
            })
            .max_by_key(|&(at, _)| at)
            .map(|(_, ripple)| ripple)
    }

    /// Guides, icon, name, a lock on a guarded path and, for a symlink, its arrow and link
    /// text. The icon and name take `resting`'s styles, else their kind's.
    fn name_line(&self, row: &Row, resting: Option<(Style, Style)>) -> NameLine {
        let node = self.tree.node(row.id);
        let name = printable(node.name());
        let mut spans = vec![Span::styled(
            format!("{} ", self.glyphs.guide).repeat(row.depth),
            theme::MUTED,
        )];
        let (icon_style, name_style) = resting.unwrap_or(match node.kind() {
            Kind::Dir => (theme::FOLDER, theme::FOLDER),
            _ => (Style::new(), Style::new()),
        });

        let start = width(&spans);
        match self.icon(row) {
            Icon::Instruction(icon) => {
                spans.push(Span::styled(icon, theme::INSTRUCTION.patch(icon_style)));
                spans.push(Span::raw(" "));
            }
            Icon::Plain(icon) => spans.push(Span::styled(format!("{icon} "), icon_style)),
        }
        let name_at = width(&spans);
        spans.extend(name_spans(&name, name_style, self.matcher));
        let run = Run {
            start,
            name_at,
            end: width(&spans),
        };

        spans.extend(self.lock(row.id));
        if let Kind::Symlink { link, target } = node.kind() {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                format!("{} {}", self.glyphs.link_arrow, printable(link.as_os_str())),
                theme::symlink_style(*target),
            ));
        }

        NameLine {
            line: Line::from(spans),
            run,
        }
    }

    /// A space and the lock, bright for a row's own guard and muted under a guarded folder.
    fn lock(&self, id: NodeId) -> Option<Span<'static>> {
        let style = match self.guards?.coverage(&self.tree.path(id)) {
            Coverage::Unguarded => return None,
            Coverage::Own => theme::GUARDED,
            Coverage::Inherited => theme::MUTED,
        };
        Some(Span::styled(format!(" {}", self.glyphs.lock), style))
    }

    fn is_flashed(&self, id: NodeId) -> bool {
        if self.flash.is_empty() {
            return false;
        }

        let path = self.tree.path(id);
        let node = self.tree.node(id);
        let collapsed = matches!(node.kind(), Kind::Dir) && !node.is_expanded();
        self.flash
            .iter()
            .any(|flashed| *flashed == path.as_path() || (collapsed && flashed.starts_with(&path)))
    }

    fn cell(&self, column: Column, row: &Row) -> Line<'static> {
        let id = row.id;
        let node = self.tree.node(id);
        let scanned = |format: fn(&Totals) -> String| match node.scan() {
            ScanState::Done(totals) => format(totals),
            ScanState::Scanning(_) => self.glyphs.pending.to_owned(),
            ScanState::Unscanned | ScanState::Blank => String::new(),
        };
        let muted = |text: String| Line::styled(text, theme::MUTED);

        match (column, node.kind()) {
            (Column::Badge, _) => self.badge_cell(id),
            (Column::Size | Column::Lines, Kind::Symlink { .. }) => muted(String::new()),
            (Column::Size, _) if row.ghost => muted(String::new()),
            (Column::Size, Kind::File) => muted(format_size(node.size())),
            (Column::Size, _) => muted(scanned(|totals| format_size(totals.bytes))),
            (Column::Lines, _) => {
                let style = if self.is_long_file(id) {
                    theme::LONG_FILE
                } else {
                    theme::MUTED
                };
                Line::styled(scanned(|totals| format_lines(totals.lines)), style)
            }
            (Column::Modified, _) => muted(
                node.modified()
                    .map_or_default(|modified| format_age(modified, self.now)),
            ),
            (Column::Git, _) => node.git_status().map_or_else(
                || muted(String::new()),
                |status| {
                    let (glyph, style) = theme::git_status_glyph(status);
                    Line::styled(glyph, style)
                },
            ),
            (Column::Diff(_), Kind::File) => self
                .repo
                .and_then(|repo| repo.line_counts.get(&self.tree.relative_path(id)))
                .map_or_default(|&counts| diff_line(counts)),
            (Column::Diff(_), _) => Line::default(),
        }
    }

    /// Whether the node is a file whose finished scan counted more lines than the limit.
    fn is_long_file(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        match (self.long_file_lines, node.kind(), node.scan()) {
            (Some(limit), Kind::File, ScanState::Done(totals)) => totals.lines > limit.get(),
            _ => false,
        }
    }

    /// The row's own badge in the shown family, if it has one.
    fn badge(&self, id: NodeId) -> Option<Badge> {
        self.badges?.get(&self.tree.path(id)).map(|file| file.badge)
    }

    /// The icon and name styles of a row whose name rests in a colour: a ghost's red, else
    /// its badge's colour; `None` for a row with neither.
    fn resting(&self, row: &Row) -> Option<(Style, Style)> {
        if row.ghost {
            return Some((theme::GHOST_ICON, theme::GHOST));
        }

        let style = Style::new().fg(theme::badge_color(self.badge(row.id)?));

        Some((style, style))
    }

    /// The row's own badge, else the touched glyph on a collapsed folder with a badge below.
    fn badge_cell(&self, id: NodeId) -> Line<'static> {
        let Some(badges) = self.badges else {
            return Line::default();
        };
        if let Some(badge) = self.badge(id) {
            return Line::styled(self.glyphs.badge(badge), theme::badge_color(badge));
        }
        let path = self.tree.path(id);
        let node = self.tree.node(id);
        if matches!(node.kind(), Kind::Dir) && !node.is_expanded() && touched_below(badges, &path) {
            return Line::styled(self.glyphs.touched, theme::TOUCHED);
        }
        Line::default()
    }
}

/// Whether any badge sits strictly below `dir`: its descendants sort straight after it.
fn touched_below(badges: &BTreeMap<PathBuf, FileBadge>, dir: &Path) -> bool {
    badges
        .range::<Path, _>((Bound::Excluded(dir), Bound::Unbounded))
        .next()
        .is_some_and(|(path, _)| path.starts_with(dir))
}

/// `name` in `base`, with [`theme::SEARCH_MATCH`] patched over each part `matcher` matches.
fn name_spans(name: &str, base: Style, matcher: Option<&Matcher>) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut end = 0;
    for range in matcher.into_iter().flat_map(|matcher| matcher.ranges(name)) {
        spans.push(Span::styled(name[end..range.start].to_owned(), base));
        spans.push(Span::styled(
            name[range.clone()].to_owned(),
            base.patch(theme::SEARCH_MATCH),
        ));
        end = range.end;
    }
    spans.push(Span::styled(name[end..].to_owned(), base));
    spans
}

/// The narrowest the name may get before a column drops.
const NAME_MIN: u16 = 20;

/// Right-aligned columns, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Size,
    Lines,
    Modified,
    /// `+added -deleted`, as wide as the widest file's.
    Diff(u16),
    Git,
    /// What the shown family did to the file.
    Badge,
}

impl Column {
    fn width(self) -> u16 {
        match self {
            Column::Size | Column::Lines => 5,
            Column::Modified => 4,
            Column::Diff(width) => width,
            Column::Git | Column::Badge => 1,
        }
    }
}

/// The columns the tree can fill, most important first whatever the order of `columns`. Badge
/// never depends on `columns`, and Diff goes with Git.
fn offered(
    repo: Option<&RepoView>,
    badges: Option<&BTreeMap<PathBuf, FileBadge>>,
    columns: &[ColumnChoice],
) -> Vec<Column> {
    let mut offered = Vec::new();
    if badges.is_some() {
        offered.push(Column::Badge);
    }
    if let Some(repo) = repo
        && columns.contains(&ColumnChoice::Git)
    {
        offered.push(Column::Git);
        offered.extend(repo.diff_width.map(Column::Diff));
    }
    for (choice, column) in [
        (ColumnChoice::Modified, Column::Modified),
        (ColumnChoice::Lines, Column::Lines),
        (ColumnChoice::Size, Column::Size),
    ] {
        if columns.contains(&choice) {
            offered.push(column);
        }
    }

    offered
}

/// `+added -deleted`, each side left out when zero.
pub fn diff_line(counts: LineCounts) -> Line<'static> {
    let added = (counts.added > 0).then(|| {
        Span::styled(
            format!("+{}", format_lines(counts.added)),
            theme::DIFF_ADDED,
        )
    });
    let deleted = (counts.deleted > 0).then(|| {
        Span::styled(
            format!("-{}", format_lines(counts.deleted)),
            theme::DIFF_DELETED,
        )
    });
    let gap = (added.is_some() && deleted.is_some()).then(|| Span::raw(" "));

    Line::from_iter([added, gap, deleted].into_iter().flatten())
}

/// The `offered` columns that leave the name at least [`NAME_MIN`], dropping the least
/// important first, each with a one-cell gap before it.
fn columns_for_width(width: u16, offered: &[Column]) -> Vec<Column> {
    let mut used = NAME_MIN;
    let mut kept: Vec<Column> = offered
        .iter()
        .copied()
        .take_while(|column| {
            used += column.width() + 1;
            used <= width
        })
        .collect();

    kept.reverse();
    kept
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
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use agent_filetree::git_status::{Branch, Head, LineCounts};
    use agent_filetree::search::Syntax;
    use agent_filetree::theme::{self, GlyphSet};
    use agent_filetree::tree::GitStatus;
    use agent_filetree::tree::{Kind, SortOrder};
    use agent_filetree_core::Badge;
    use agent_filetree_core::Kind as ActivityKind;
    use agent_filetree_core::{Activity, GitAction, Phase, Store, Touch, WriteKind};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::{Color, Modifier};

    use super::*;
    use crate::app::{Marks, flow_for_input};
    use crate::test_fs::{self, MemFs, SyntheticFs};
    use crate::ui::tests::{typed, van_helsing_shades};

    /// Every column the config can name.
    const ALL: [ColumnChoice; 4] = [
        ColumnChoice::Size,
        ColumnChoice::Lines,
        ColumnChoice::Modified,
        ColumnChoice::Git,
    ];

    /// A view of `rows` at the top, text glyphs, offering every column but with no repo, badges,
    /// search, guards or shimmer.
    fn bare<'a>(tree: &'a Tree, rows: &'a [Row], marks: &'a Marks) -> TreeView<'a> {
        TreeView {
            tree,
            rows,
            offset: 0,
            cursor: 0,
            hovered: None,
            glyphs: GlyphSet::Text.glyphs(),
            now: test_fs::now(),
            matcher: None,
            marks,
            repo: None,
            badges: None,
            columns: ALL.to_vec(),
            long_file_lines: None,
            guards: None,
            flash: Vec::new(),
            touches: None,
            shades: Shades::default(),
            cursor_ground: Ground::Band,
        }
    }

    fn render(tree: &Tree, glyphs: GlyphSet, width: u16) -> Terminal<TestBackend> {
        render_matching(tree, glyphs, width, None)
    }

    fn render_matching(
        tree: &Tree,
        glyphs: GlyphSet,
        width: u16,
        matcher: Option<&Matcher>,
    ) -> Terminal<TestBackend> {
        render_with_line_counts(tree, glyphs, width, matcher, &HashMap::new())
    }

    fn repo_view(line_counts: HashMap<PathBuf, LineCounts>) -> RepoView {
        let branch = Branch {
            head: Head::Branch("main".into()),
            upstream: None,
            ahead_behind: None,
            dirty: 0,
        };
        RepoView::new(branch, line_counts)
    }

    fn render_with_line_counts(
        tree: &Tree,
        glyphs: GlyphSet,
        width: u16,
        matcher: Option<&Matcher>,
        line_counts: &HashMap<PathBuf, LineCounts>,
    ) -> Terminal<TestBackend> {
        let rows = tree.visible_rows();
        let repo = repo_view(line_counts.clone());
        let marks = Marks::default();
        draw(
            width,
            20,
            TreeView {
                cursor: 2,
                glyphs: glyphs.glyphs(),
                matcher,
                repo: Some(&repo),
                ..bare(tree, &rows, &marks)
            },
        )
    }

    fn draw(width: u16, height: u16, view: TreeView<'_>) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut view = Some(view);
        terminal
            .draw(|frame| frame.render_widget(view.take().unwrap(), frame.area()))
            .unwrap();
        terminal
    }

    /// One file per badge, a deleted `gone.rs` that draws as a ghost row, and an edited file
    /// inside the collapsed `docs`.
    fn fixture_badges() -> BTreeMap<PathBuf, FileBadge> {
        [
            ("README.md", Badge::Read),
            ("modified.rs", Badge::Edited),
            ("crates/Cargo.toml", Badge::Created),
            ("AGENTS.md", Badge::Committed),
            ("CLAUDE.md", Badge::Pushed),
            ("gone.rs", Badge::Deleted),
            ("docs/config.md", Badge::Edited),
        ]
        .into_iter()
        .map(|(path, badge)| {
            (
                Path::new(test_fs::ROOT).join(path),
                FileBadge {
                    badge,
                    at: 0,
                    changed_at: (badge != Badge::Read).then_some(0),
                },
            )
        })
        .collect()
    }

    /// The fixture with [`fixture_badges`], and its rows with their ghosts.
    fn badged_fixture() -> (Tree, Vec<Row>, BTreeMap<PathBuf, FileBadge>) {
        let mut tree = test_fs::fixture();
        let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT).join("gone.rs").as_path()]);
        (tree, rows, fixture_badges())
    }

    fn render_badges(glyphs: GlyphSet) -> Terminal<TestBackend> {
        let (tree, rows, badges) = badged_fixture();
        draw_badged(&tree, &rows, &badges, glyphs)
    }

    fn draw_badged(
        tree: &Tree,
        rows: &[Row],
        badges: &BTreeMap<PathBuf, FileBadge>,
        glyphs: GlyphSet,
    ) -> Terminal<TestBackend> {
        let repo = repo_view(HashMap::new());
        let marks = Marks::default();
        draw(
            80,
            20,
            TreeView {
                cursor: 2,
                glyphs: glyphs.glyphs(),
                repo: Some(&repo),
                badges: Some(badges),
                ..bare(tree, rows, &marks)
            },
        )
    }

    /// The y of the row for `path`, relative to the fixture root; ghost rows included.
    fn row_y(tree: &Tree, rows: &[Row], path: &str) -> u16 {
        let path = Path::new(test_fs::ROOT).join(path);
        let index = rows
            .iter()
            .position(|r| tree.path(r.id) == path)
            .unwrap_or_else(|| panic!("no row {}", path.display()));
        u16::try_from(index).unwrap()
    }

    /// The badged fixture's rightmost cell on the row for `path`.
    fn last_cell(path: &str) -> ratatui::buffer::Cell {
        let (tree, rows, _) = badged_fixture();
        let terminal = render_badges(GlyphSet::Text);
        let buffer = terminal.backend().buffer();
        buffer[(buffer.area.width - 1, row_y(&tree, &rows, path))].clone()
    }

    #[test]
    fn draws_every_badge_in_nerd_glyphs() {
        insta::assert_snapshot!(format!(
            "{:?}",
            render_badges(GlyphSet::Nerd).backend().buffer()
        ));
    }

    #[test]
    fn draws_every_badge_in_plain_glyphs() {
        insta::assert_snapshot!(format!(
            "{:?}",
            render_badges(GlyphSet::Plain).backend().buffer()
        ));
    }

    #[test]
    fn draws_every_badge_in_text_glyphs() {
        insta::assert_snapshot!(format!(
            "{:?}",
            render_badges(GlyphSet::Text).backend().buffer()
        ));
    }

    #[test]
    fn a_badge_takes_its_colour() {
        let cell = last_cell("README.md");

        assert_eq!(cell.symbol(), GlyphSet::Text.glyphs().badge(Badge::Read));
        assert_eq!(cell.fg, theme::badge_color(Badge::Read));
    }

    #[test]
    fn a_ghost_row_keeps_its_badge_colour() {
        let cell = last_cell("gone.rs");

        assert_eq!(cell.symbol(), GlyphSet::Text.glyphs().badge(Badge::Deleted));
        assert_eq!(cell.fg, theme::badge_color(Badge::Deleted));
    }

    #[test]
    fn a_ghost_row_strikes_through_its_name_alone() {
        let mut tree = test_fs::fixture();
        let name = "gone.rs";
        let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT)
            .join("crates/core")
            .join(name)
            .as_path()]);
        let terminal = draw_badged(&tree, &rows, &fixture_badges(), GlyphSet::Text);
        let buffer = terminal.backend().buffer();
        let y = row_y(&tree, &rows, &format!("crates/core/{name}"));
        let struck = |x: u16| buffer[(x, y)].modifier.contains(Modifier::CROSSED_OUT);

        // Depth 2: two guides, the icon and a space, then the name.
        let name_start = 6;
        let name_end = name_start + u16::try_from(name.len()).unwrap();

        assert!((name_start..name_end).all(struck));
        assert!(!struck(0), "guide");
        assert!(!struck(name_end), "cell after the name");
    }

    #[test]
    fn a_lit_ghost_strike_stops_at_its_name() {
        let mut tree = test_fs::fixture();
        let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT)
            .join("crates/core/gone.rs")
            .as_path()]);
        let badges = fixture_badges();
        let lit = touches(&[
            "crates/core/CLAUDE.md",
            "crates/core/lib.rs",
            "crates/core/gone.rs",
            "crates/Cargo.toml",
        ]);
        let marks = Marks::default();
        let (y, _, name) = name_cells(&tree, &rows, "crates/core/gone.rs");

        for ms in (0..=2_100).step_by(100) {
            let terminal = draw(
                80,
                20,
                TreeView {
                    badges: Some(&badges),
                    touches: Some(all_shown(&lit)),
                    now: test_fs::now() + Duration::from_millis(ms),
                    cursor: usize::MAX,
                    ..bare(&tree, &rows, &marks)
                },
            );

            let buffer = terminal.backend().buffer();
            let struck = |x: u16| buffer[(x, y)].modifier.contains(Modifier::CROSSED_OUT);
            assert!(name.clone().all(struck), "name at {ms}ms");
            assert!(!(name.end..80).any(struck), "after the name at {ms}ms");
        }
    }

    #[test]
    fn only_a_collapsed_folder_shows_the_touched_glyph() {
        let docs = last_cell("docs");
        let crates = last_cell("crates");

        assert_eq!(docs.symbol(), GlyphSet::Text.glyphs().touched);
        assert_eq!(docs.fg, theme::TOUCHED.fg.unwrap());
        assert_eq!(crates.symbol(), " ");
    }

    /// Where `path`'s row draws in text glyphs: its y, its icon's x, and its name's columns.
    fn name_cells(tree: &Tree, rows: &[Row], path: &str) -> (u16, u16, std::ops::Range<u16>) {
        let y = row_y(tree, rows, path);
        let icon_x = 2 * u16::try_from(rows[usize::from(y)].depth).unwrap();
        let name_len = u16::try_from(Path::new(path).file_name().unwrap().len()).unwrap();
        (y, icon_x, icon_x + 2..icon_x + 2 + name_len)
    }

    /// The icon cell and the name cells of `path`'s row, drawn in text glyphs.
    fn icon_and_name(
        buffer: &Buffer,
        tree: &Tree,
        rows: &[Row],
        path: &str,
    ) -> (ratatui::buffer::Cell, Vec<ratatui::buffer::Cell>) {
        let (y, icon, name) = name_cells(tree, rows, path);
        (
            buffer[(icon, y)].clone(),
            name.map(|x| buffer[(x, y)].clone()).collect(),
        )
    }

    #[test]
    fn a_badged_row_rests_in_its_badge_colour() {
        let (tree, rows, badges) = badged_fixture();
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let buffer = terminal.backend().buffer();

        for (path, file) in &badges {
            let path = path.strip_prefix(test_fs::ROOT).unwrap().to_str().unwrap();
            if matches!(path, "gone.rs" | "docs/config.md") {
                continue;
            }
            let (icon, name) = icon_and_name(buffer, &tree, &rows, path);
            for cell in std::iter::once(&icon).chain(&name) {
                assert_eq!(cell.fg, theme::badge_color(file.badge), "{path}");
                assert!(!cell.modifier.contains(Modifier::DIM), "{path}");
            }
        }
    }

    #[test]
    fn an_unbadged_row_keeps_its_style() {
        let (tree, rows, badges) = badged_fixture();
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let (_, name) = icon_and_name(terminal.backend().buffer(), &tree, &rows, "image.png");

        for cell in &name {
            assert_eq!(cell.style(), ratatui::buffer::Cell::EMPTY.style());
        }
    }

    #[test]
    fn a_badged_folder_rests_in_its_badge_colour() {
        let (tree, rows, mut badges) = badged_fixture();
        badges.insert(
            Path::new(test_fs::ROOT).join("crates"),
            FileBadge {
                badge: Badge::Read,
                at: 0,
                changed_at: None,
            },
        );
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let (icon, name) = icon_and_name(terminal.backend().buffer(), &tree, &rows, "crates");

        for cell in std::iter::once(&icon).chain(&name) {
            assert_eq!(cell.fg, theme::badge_color(Badge::Read));
        }
    }

    #[test]
    fn a_ghost_row_rests_red_and_struck() {
        let (tree, rows, badges) = badged_fixture();
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let (icon, name) = icon_and_name(terminal.backend().buffer(), &tree, &rows, "gone.rs");

        assert_eq!(icon.fg, theme::GHOST_ICON.fg.unwrap());
        assert!(!icon.modifier.contains(Modifier::CROSSED_OUT));
        assert!(!icon.modifier.contains(Modifier::DIM));
        for cell in &name {
            assert_eq!(cell.fg, theme::GHOST.fg.unwrap());
            assert!(cell.modifier.contains(Modifier::CROSSED_OUT));
            assert!(!cell.modifier.contains(Modifier::DIM));
        }
    }

    #[test]
    fn an_ignored_badged_row_dims_past_its_name() {
        let (tree, rows, mut badges) = badged_fixture();
        badges.insert(
            Path::new(test_fs::ROOT).join("ignored.log"),
            FileBadge {
                badge: Badge::Edited,
                at: 0,
                changed_at: Some(0),
            },
        );
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let buffer = terminal.backend().buffer();
        let (icon, name) = icon_and_name(buffer, &tree, &rows, "ignored.log");
        let (y, _, name_x) = name_cells(&tree, &rows, "ignored.log");
        let past_name = &buffer[(name_x.end, y)];
        let badge = &buffer[(buffer.area.width - 1, y)];

        for cell in std::iter::once(&icon).chain(&name) {
            assert_eq!(cell.fg, theme::badge_color(Badge::Edited));
            assert!(!cell.modifier.contains(Modifier::DIM));
        }
        assert!(past_name.modifier.contains(Modifier::DIM));
        assert!(badge.modifier.contains(Modifier::DIM));
        assert_eq!(badge.fg, theme::DIMMED.fg.unwrap());
    }

    #[test]
    fn a_narrow_ignored_badged_row_keeps_its_colour() {
        let (tree, rows, mut badges) = badged_fixture();
        badges.insert(
            Path::new(test_fs::ROOT).join("ignored.log"),
            FileBadge {
                badge: Badge::Edited,
                at: 0,
                changed_at: Some(0),
            },
        );
        let marks = Marks::default();
        let terminal = draw(
            10,
            20,
            TreeView {
                badges: Some(&badges),
                cursor: usize::MAX,
                ..bare(&tree, &rows, &marks)
            },
        );
        let buffer = terminal.backend().buffer();
        let ellipsis = &buffer[(9, row_y(&tree, &rows, "ignored.log"))];

        assert_eq!(ellipsis.symbol(), GlyphSet::Text.glyphs().ellipsis);
        assert_eq!(ellipsis.fg, theme::badge_color(Badge::Edited));
        assert!(!ellipsis.modifier.contains(Modifier::DIM));
    }

    #[test]
    fn an_ignored_unbadged_row_stays_dimmed() {
        let (tree, rows, badges) = badged_fixture();
        let terminal = draw_badged(&tree, &rows, &badges, GlyphSet::Text);
        let (_, name) = icon_and_name(terminal.backend().buffer(), &tree, &rows, "ignored.log");

        for cell in &name {
            assert_eq!(cell.fg, theme::DIMMED.fg.unwrap());
            assert!(cell.modifier.contains(Modifier::DIM));
        }
    }

    fn row_of(tree: &Tree, path: &str) -> u16 {
        let id = tree.find(Path::new(path)).unwrap();
        let index = tree.visible_rows().iter().position(|r| r.id == id).unwrap();
        u16::try_from(index).unwrap()
    }

    #[test]
    fn renders_nerd_glyphs_at_80_columns() {
        insta::assert_snapshot!(render(&test_fs::fixture(), GlyphSet::Nerd, 80).backend());
    }

    #[test]
    fn renders_guarded_rows_and_a_denied_flash() {
        let mut tree = test_fs::fixture();
        let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT)
            .join("crates/core/gone.rs")
            .as_path()]);
        let guards = Guards {
            dir: PathBuf::from(test_fs::ROOT),
            prefix: PathBuf::new(),
            file: PathBuf::from("/state/g.json"),
            paths: ["crates/core", "modified.rs"]
                .map(|path| agent_filetree_core::GuardPath::try_from(path.to_owned()).unwrap())
                .into_iter()
                .collect(),
            case: agent_filetree::guards::paths::PathCase::Sensitive,
        };
        let flash = Path::new(test_fs::ROOT).join("README.md");
        let marks = Marks::default();

        let terminal = draw(
            80,
            20,
            TreeView {
                glyphs: GlyphSet::Nerd.glyphs(),
                guards: Some(&guards),
                flash: vec![flash.as_path()],
                ..bare(&tree, &rows, &marks)
            },
        );

        insta::assert_snapshot!(format!("{:?}", terminal.backend().buffer()));
    }

    #[test]
    fn renders_nerd_glyphs_at_30_columns() {
        insta::assert_snapshot!(render(&test_fs::fixture(), GlyphSet::Nerd, 30).backend());
    }

    #[test]
    fn renders_plain_glyphs_at_80_columns() {
        insta::assert_snapshot!(render(&test_fs::fixture(), GlyphSet::Plain, 80).backend());
    }

    #[test]
    fn renders_plain_glyphs_at_30_columns() {
        insta::assert_snapshot!(render(&test_fs::fixture(), GlyphSet::Plain, 30).backend());
    }

    #[test]
    fn renders_text_glyphs_at_80_columns() {
        insta::assert_snapshot!(render(&test_fs::fixture(), GlyphSet::Text, 80).backend());
    }

    /// The text of row `y` drawn in [`theme::SEARCH_MATCH`]'s reverse video. `y` must not be
    /// the cursor's row, which draws reversed without a band.
    fn highlighted(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width)
            .map(|x| &buffer[(x, y)])
            .filter(|cell| cell.modifier.contains(theme::SEARCH_MATCH.add_modifier))
            .map(ratatui::buffer::Cell::symbol)
            .collect()
    }

    #[test]
    fn highlights_smart_case_matches() {
        let matcher = Matcher::new("readme", Syntax::Literal).unwrap();
        let terminal = render_matching(&test_fs::fixture(), GlyphSet::Nerd, 40, Some(&matcher));
        insta::assert_snapshot!(format!("{:?}", terminal.backend().buffer()));
    }

    #[test]
    fn highlights_regex_matches() {
        let matcher = Matcher::new(r"\.rs$", Syntax::Regex).unwrap();
        let terminal = render_matching(&test_fs::fixture(), GlyphSet::Nerd, 40, Some(&matcher));
        insta::assert_snapshot!(format!("{:?}", terminal.backend().buffer()));
    }

    #[test]
    fn an_uppercase_query_matches_case() {
        let tree = test_fs::fixture();
        let rows = ["CLAUDE.md", "crates/core/CLAUDE.md"].map(|path| row_of(&tree, path));

        let upper = Matcher::new("CLAUDE", Syntax::Literal).unwrap();
        let terminal = render_matching(&tree, GlyphSet::Text, 80, Some(&upper));
        for y in rows {
            assert_eq!(
                highlighted(terminal.backend().buffer(), y),
                "CLAUDE",
                "y={y}"
            );
        }

        let mixed = Matcher::new("Claude", Syntax::Literal).unwrap();
        let terminal = render_matching(&tree, GlyphSet::Text, 80, Some(&mixed));
        for y in rows {
            assert_eq!(highlighted(terminal.backend().buffer(), y), "", "y={y}");
        }
    }

    /// The badged fixture, with `image.png` a deleted file that is on disk again, so its row
    /// is no ghost.
    fn matched_fixture() -> (Tree, Vec<Row>, BTreeMap<PathBuf, FileBadge>) {
        let (tree, rows, mut badges) = badged_fixture();
        let deleted = FileBadge {
            badge: Badge::Deleted,
            at: 0,
            changed_at: Some(0),
        };
        badges.insert(Path::new(test_fs::ROOT).join("image.png"), deleted);

        (tree, rows, badges)
    }

    /// A read, an edited, a created and a deleted file, and a deleted file's ghost.
    const MATCHED: [&str; 5] = [
        "README.md",
        "modified.rs",
        "crates/Cargo.toml",
        "image.png",
        "gone.rs",
    ];

    fn first_two_letters() -> Matcher {
        Matcher::new("^..", Syntax::Regex).unwrap()
    }

    #[test]
    fn a_match_is_the_names_own_colours_in_reverse_video() {
        let (tree, rows, badges) = matched_fixture();
        let marks = Marks::default();
        let matcher = first_two_letters();
        let draw_with = |matcher| {
            draw(
                40,
                20,
                TreeView {
                    badges: Some(&badges),
                    matcher,
                    cursor: usize::MAX,
                    ..bare(&tree, &rows, &marks)
                },
            )
            .backend()
            .buffer()
            .clone()
        };
        let plain = draw_with(None);
        let searched = draw_with(Some(&matcher));

        for path in MATCHED {
            let (_, mut want) = icon_and_name(&plain, &tree, &rows, path);
            for cell in &mut want[..2] {
                cell.modifier |= Modifier::REVERSED;
            }
            let (_, name) = icon_and_name(&searched, &tree, &rows, path);
            assert_eq!(name, want, "{path}");
        }
    }

    #[test]
    fn a_match_on_the_cursor_row_is_a_gap_in_the_bar() {
        let (tree, rows, badges) = matched_fixture();
        let marks = Marks::default();
        let matcher = first_two_letters();

        for path in MATCHED {
            let (y, _, name) = name_cells(&tree, &rows, path);
            let terminal = draw(
                40,
                20,
                TreeView {
                    badges: Some(&badges),
                    matcher: Some(&matcher),
                    cursor: usize::from(y),
                    ..bare(&tree, &rows, &marks)
                },
            );
            let buffer = terminal.backend().buffer();

            let gap = name.start..name.start + 2;
            for x in 0..40 {
                assert_eq!(
                    buffer[(x, y)].modifier.contains(Modifier::REVERSED),
                    !gap.contains(&x),
                    "{path} at x={x}"
                );
            }
        }
    }

    #[test]
    fn a_match_stays_reverse_video_while_its_row_ripples() {
        let (tree, rows, badges) = matched_fixture();
        let marks = Marks::default();
        let matcher = first_two_letters();
        let touches = folded_touches(&[call(
            "c1",
            "modified.rs",
            test_fs::NOW_MS,
            Phase::Started,
            ActivityKind::Write,
        )]);
        let (y, _, name) = name_cells(&tree, &rows, "modified.rs");
        let match_cells_at = |ms, cursor| {
            let terminal = draw(
                40,
                20,
                TreeView {
                    badges: Some(&badges),
                    matcher: Some(&matcher),
                    touches: Some(all_shown(&touches)),
                    now: test_fs::now() + Duration::from_millis(ms),
                    cursor,
                    ..bare(&tree, &rows, &marks)
                },
            );
            let buffer = terminal.backend().buffer();
            [name.start, name.start + 1].map(|x| buffer[(x, y)].clone())
        };
        let reversed = |cell: &ratatui::buffer::Cell| cell.modifier.contains(Modifier::REVERSED);

        let mut colours = Vec::new();
        for ms in (0..=1_000).step_by(50) {
            let match_cells = match_cells_at(ms, usize::MAX);
            assert!(match_cells.iter().all(reversed), "{ms}ms: {match_cells:?}");
            colours.extend(match_cells.map(|cell| cell.fg));

            let under_cursor = match_cells_at(ms, usize::from(y));
            assert!(
                !under_cursor.iter().any(reversed),
                "{ms}ms under the cursor: {under_cursor:?}"
            );
        }

        assert!(
            colours.contains(&Color::LightYellow),
            "the light never crossed the match: {colours:?}"
        );
    }

    #[test]
    fn a_denied_flash_keeps_the_match() {
        let (tree, rows, badges) = matched_fixture();
        let marks = Marks::default();
        let matcher = first_two_letters();
        let flash = Path::new(test_fs::ROOT).join("modified.rs");
        let (y, _, name) = name_cells(&tree, &rows, "modified.rs");

        let terminal = draw(
            40,
            20,
            TreeView {
                badges: Some(&badges),
                matcher: Some(&matcher),
                flash: vec![flash.as_path()],
                cursor: usize::MAX,
                ..bare(&tree, &rows, &marks)
            },
        );
        let buffer = terminal.backend().buffer();

        let matched_columns = name.start..name.start + 2;
        for x in 0..40 {
            let cell = &buffer[(x, y)];
            assert_eq!(Some(cell.fg), theme::GUARD_FLASH.fg, "x={x}");
            assert_eq!(Some(cell.bg), theme::GUARD_FLASH.bg, "x={x}");
            assert_eq!(
                cell.modifier.contains(Modifier::REVERSED),
                matched_columns.contains(&x),
                "x={x}"
            );
        }
    }

    #[test]
    fn highlights_a_match_on_an_edited_name() {
        let (tree, rows, badges) = badged_fixture();
        let marks = Marks::default();
        let matcher = Matcher::new("mod", Syntax::Literal).unwrap();
        let y = usize::from(row_y(&tree, &rows, "modified.rs"));
        let snapshot = |cursor| {
            let terminal = draw(
                40,
                3,
                TreeView {
                    offset: y - 1,
                    cursor,
                    badges: Some(&badges),
                    matcher: Some(&matcher),
                    ..bare(&tree, &rows, &marks)
                },
            );
            format!("{:?}", terminal.backend().buffer())
        };

        insta::assert_snapshot!("highlights_a_match_on_an_edited_name", snapshot(usize::MAX));
        insta::assert_snapshot!(
            "highlights_a_match_on_an_edited_name_under_the_cursor",
            snapshot(y)
        );
    }

    #[test]
    fn symlink_arrows_take_their_state_style() {
        let tree = test_fs::fixture();
        let terminal = render(&tree, GlyphSet::Text, 80);
        let buffer = terminal.backend().buffer();

        for name in ["link-in-root", "link-out", "link-broken"] {
            let id = tree.find(Path::new(name)).unwrap();
            let Kind::Symlink { target, .. } = tree.node(id).kind() else {
                panic!("{name} is not a symlink");
            };
            let y = row_of(&tree, name);
            // Text glyphs: "@ " then the name, a space, then "->".
            let x = u16::try_from(2 + name.len() + 1).unwrap();
            assert_eq!(buffer[(x, y)].symbol(), "-", "{name}");
            assert_eq!(
                buffer[(x, y)].fg,
                theme::symlink_style(*target).fg.unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn the_cursor_row_is_highlighted() {
        let terminal = render(&test_fs::fixture(), GlyphSet::Nerd, 80);
        let buffer = terminal.backend().buffer();
        let modifiers = theme::CURSOR_ROW.add_modifier;

        for x in 0..80 {
            assert!(buffer[(x, 2)].modifier.contains(modifiers), "x={x}");
        }
        assert!(!buffer[(0, 3)].modifier.contains(modifiers));
    }

    #[test]
    fn a_marked_row_is_shaded_and_the_cursor_still_shows() {
        let mut app = crate::ui::tests::app_with_config(test_fs::fixture(), "");
        for code in [
            KeyCode::Char('2'),
            KeyCode::Char('j'),
            KeyCode::Char('V'),
            KeyCode::Char('J'),
        ] {
            let key = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
            flow_for_input(&mut app, &key, &MemFs::default());
        }
        let repo = repo_view(HashMap::new());
        let terminal = draw(
            80,
            20,
            TreeView {
                cursor: app.cursor(),
                glyphs: GlyphSet::Nerd.glyphs(),
                repo: Some(&repo),
                ..bare(app.tree(), app.rows(), app.marks())
            },
        );
        let buffer = terminal.backend().buffer();
        let cursor = u16::try_from(app.cursor()).unwrap();
        assert_eq!(cursor, 3);

        for x in 0..80 {
            assert_eq!(buffer[(x, 2)].bg, theme::MARKED.bg.unwrap(), "x={x}");
            assert!(
                buffer[(x, cursor)].modifier.contains(Modifier::REVERSED),
                "x={x}"
            );
        }
        assert_ne!(buffer[(0, 4)].bg, theme::MARKED.bg.unwrap());
    }

    #[test]
    fn the_tree_cursor_is_bold_on_the_band() {
        let (tree, rows, badges) = badged_fixture();
        let marks = Marks::default();
        let matcher = Matcher::new("mod", Syntax::Literal).unwrap();
        let shades = van_helsing_shades();
        let y = usize::from(row_y(&tree, &rows, "modified.rs"));

        let terminal = draw(
            40,
            3,
            TreeView {
                offset: y - 1,
                cursor: y,
                badges: Some(&badges),
                matcher: Some(&matcher),
                shades,
                cursor_ground: Ground::Band,
                ..bare(&tree, &rows, &marks)
            },
        );

        insta::assert_debug_snapshot!(terminal.backend().buffer());
    }

    #[test]
    fn a_mark_a_flash_and_a_match_keep_their_fills_on_the_band() {
        let app = typed("V");
        let (tree, rows, no_marks) = (app.tree(), app.rows(), Marks::default());
        let shades = van_helsing_shades();
        let cursor_row = |view: TreeView<'_>| {
            let y = u16::try_from(view.cursor).unwrap();
            let terminal = draw(
                40,
                20,
                TreeView {
                    shades,
                    cursor_ground: Ground::Band,
                    ..view
                },
            );
            let buffer = terminal.backend().buffer();
            (0..40).map(|x| buffer[(x, y)].clone()).collect::<Vec<_>>()
        };

        let marked = cursor_row(bare(tree, rows, app.marks()));
        for cell in &marked {
            assert_eq!((cell.fg, cell.bg), (Color::Black, Color::Cyan));
            assert!(!cell.modifier.contains(Modifier::REVERSED));
        }

        let first_row = tree.path(rows[0].id);
        let flashed = cursor_row(TreeView {
            flash: vec![&first_row],
            ..bare(tree, rows, &no_marks)
        });
        for cell in &flashed {
            assert_eq!((cell.fg, cell.bg), (Color::Black, Color::Red));
            assert!(!cell.modifier.contains(Modifier::REVERSED));
        }

        let (y, _, name) = name_cells(tree, rows, "ignored.log");
        let matcher = Matcher::new("ignored", Syntax::Literal).unwrap();
        let searched = cursor_row(TreeView {
            cursor: usize::from(y),
            matcher: Some(&matcher),
            ..bare(tree, rows, &no_marks)
        });
        let matched_columns = name.start..name.start + 7;
        for (x, cell) in (0..).zip(&searched) {
            assert_eq!(cell.bg, Color::Rgb(35, 36, 38), "x={x}");
            assert_eq!(
                cell.modifier.contains(Modifier::REVERSED),
                matched_columns.contains(&x),
                "x={x}"
            );
        }
        // Dark grey, stepped until it reads on the band.
        assert_eq!(
            searched[usize::from(name.start)].fg,
            Color::Rgb(0x73, 0x8e, 0xaa)
        );
    }

    #[test]
    fn an_ignored_row_is_not_dim_on_the_band() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let marks = Marks::default();
        let shades = van_helsing_shades();
        let y = row_y(&tree, &rows, "ignored.log");

        let terminal = draw(
            40,
            20,
            TreeView {
                cursor: usize::from(y),
                shades,
                cursor_ground: Ground::Band,
                ..bare(&tree, &rows, &marks)
            },
        );

        let buffer = terminal.backend().buffer();
        for x in 0..40 {
            assert!(!buffer[(x, y)].modifier.contains(Modifier::DIM), "x={x}");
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

    /// The fixture with all seven statuses, and line counts on two files.
    fn git_fixture() -> (Tree, HashMap<PathBuf, LineCounts>) {
        let mut tree = test_fs::fixture();
        tree.set_git_statuses(HashMap::from([
            (PathBuf::from("modified.rs"), GitStatus::Conflicted),
            (PathBuf::from("README.md"), GitStatus::Modified),
            (PathBuf::from("AGENTS.md"), GitStatus::Added),
            (PathBuf::from("CLAUDE.md"), GitStatus::Renamed),
            (PathBuf::from("image.png"), GitStatus::Deleted),
            (
                PathBuf::from("a-file-name-longer-than-thirty-cells.txt"),
                GitStatus::Untracked,
            ),
            (PathBuf::from("ignored.log"), GitStatus::Ignored),
        ]));
        let counts = HashMap::from([
            (
                PathBuf::from("README.md"),
                LineCounts {
                    added: 12,
                    deleted: 3,
                },
            ),
            (
                PathBuf::from("AGENTS.md"),
                LineCounts {
                    added: 1_500,
                    deleted: 0,
                },
            ),
        ]);
        (tree, counts)
    }

    #[test]
    fn renders_every_git_status_and_line_counts() {
        let (tree, counts) = git_fixture();

        let terminal = render_with_line_counts(&tree, GlyphSet::Nerd, 80, None, &counts);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn line_counts_take_the_added_and_deleted_styles() {
        let (tree, counts) = git_fixture();
        let terminal = render_with_line_counts(&tree, GlyphSet::Text, 80, None, &counts);
        let buffer = terminal.backend().buffer();
        let y = row_of(&tree, "README.md");
        let text: String = (0..80).map(|x| buffer[(x, y)].symbol()).collect();
        let column_of = |needle: &str| u16::try_from(text.find(needle).unwrap()).unwrap();

        assert_eq!(
            buffer[(column_of("+12"), y)].fg,
            theme::DIFF_ADDED.fg.unwrap()
        );
        assert_eq!(
            buffer[(column_of("-3"), y)].fg,
            theme::DIFF_DELETED.fg.unwrap()
        );
    }

    #[test]
    fn columns_drop_in_priority_order_as_the_pane_narrows() {
        use Column::{Diff, Git, Lines, Modified, Size};

        let in_repo = [Git, Diff(6), Modified, Lines, Size];
        let cases: [(u16, &[Column]); 8] = [
            (80, &[Size, Lines, Modified, Diff(6), Git]),
            (46, &[Size, Lines, Modified, Diff(6), Git]),
            (45, &[Lines, Modified, Diff(6), Git]),
            (39, &[Modified, Diff(6), Git]),
            (33, &[Diff(6), Git]),
            (28, &[Git]),
            (21, &[]),
            (0, &[]),
        ];
        for (width, expected) in cases {
            assert_eq!(
                columns_for_width(width, &in_repo),
                expected,
                "width {width}"
            );
        }

        let outside = [Modified, Lines, Size];
        assert_eq!(columns_for_width(37, &outside), [Size, Lines, Modified]);
        assert_eq!(columns_for_width(36, &outside), [Lines, Modified]);

        let with_badge = offered(None, Some(&BTreeMap::new()), &ALL);
        assert_eq!(columns_for_width(22, &with_badge), [Column::Badge]);
    }

    #[test]
    fn a_repo_offers_diff_only_when_a_file_has_counts() {
        use Column::{Diff, Git, Lines, Modified, Size};
        let (_, counts) = git_fixture();

        assert_eq!(offered(None, None, &ALL), [Modified, Lines, Size]);
        assert_eq!(
            offered(Some(&repo_view(HashMap::new())), None, &ALL),
            [Git, Modified, Lines, Size]
        );
        assert_eq!(
            offered(Some(&repo_view(counts)), None, &ALL),
            [Git, Diff(6), Modified, Lines, Size]
        );
        assert_eq!(
            offered(None, Some(&BTreeMap::new()), &ALL),
            [Column::Badge, Modified, Lines, Size]
        );
    }

    #[test]
    fn offers_the_allowed_columns_by_importance_whatever_their_order() {
        use Column::{Badge, Diff, Git, Lines, Modified, Size};
        use ColumnChoice as Choice;
        let (_, counts) = git_fixture();
        let repo = repo_view(counts);
        let badges = BTreeMap::new();

        let cases: [(&[ColumnChoice], &[Column]); 8] = [
            (&ALL, &[Badge, Git, Diff(6), Modified, Lines, Size]),
            (
                &[Choice::Git, Choice::Modified, Choice::Size, Choice::Lines],
                &[Badge, Git, Diff(6), Modified, Lines, Size],
            ),
            (
                &[Choice::Size, Choice::Lines, Choice::Modified],
                &[Badge, Modified, Lines, Size],
            ),
            (
                &[Choice::Lines, Choice::Modified, Choice::Git],
                &[Badge, Git, Diff(6), Modified, Lines],
            ),
            (
                &[Choice::Size, Choice::Modified, Choice::Git],
                &[Badge, Git, Diff(6), Modified, Size],
            ),
            (
                &[Choice::Size, Choice::Lines, Choice::Git],
                &[Badge, Git, Diff(6), Lines, Size],
            ),
            (&[Choice::Git], &[Badge, Git, Diff(6)]),
            (&[], &[Badge]),
        ];
        for (columns, expected) in cases {
            assert_eq!(
                offered(Some(&repo), Some(&badges), columns),
                expected,
                "{columns:?}"
            );
        }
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
        let root = PathBuf::from("/hostile");
        let fs = MemFs {
            dirs: HashMap::from([(
                root.clone(),
                vec![
                    test_fs::file("evil\u{1b}[2Jname", 1, 1),
                    test_fs::link("link", "to\u{9b}2Jthere", 1),
                ],
            )]),
            links: HashMap::from([(root.join("link"), None)]),
            ..MemFs::default()
        };
        let tree = Tree::new(&root, SortOrder::default(), &fs).unwrap();

        let text = render(&tree, GlyphSet::Text, 80).backend().to_string();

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
        let rows = tree.visible_rows();
        assert_eq!(rows.len(), 20_000);
        let matcher = Matcher::new("f1", Syntax::Literal).unwrap();
        let repo = repo_view(HashMap::new());
        let marks = Marks::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 40)).unwrap();
        let offsets = (0..rows.len()).step_by(97).chain([rows.len() - 40]);

        let slowest = offsets
            .map(|offset| {
                (0..3)
                    .map(|_| {
                        let start = Instant::now();
                        terminal
                            .draw(|frame| {
                                frame.render_widget(
                                    TreeView {
                                        offset,
                                        cursor: offset,
                                        glyphs: GlyphSet::Nerd.glyphs(),
                                        matcher: Some(&matcher),
                                        repo: Some(&repo),
                                        ..bare(&tree, &rows, &marks)
                                    },
                                    frame.area(),
                                );
                            })
                            .unwrap();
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

    /// A running touch from `NOW_MS` on each of `paths`.
    fn touches(paths: &[&str]) -> BTreeMap<PathBuf, Vec<Touch>> {
        paths
            .iter()
            .map(|&path| {
                (
                    Path::new(test_fs::ROOT).join(path),
                    vec![Touch::started(test_fs::NOW_MS, path.to_owned())],
                )
            })
            .collect()
    }

    /// `rows` with no call hidden.
    fn all_shown(rows: &BTreeMap<PathBuf, Vec<Touch>>) -> ShownTouches<'_> {
        ShownTouches {
            rows,
            hidden_calls: HashSet::new(),
        }
    }

    /// The fixture's rows that `touches` lights, in tree order.
    fn lit_rows(tree: &Tree, touches: &BTreeMap<PathBuf, Vec<Touch>>) -> Vec<Row> {
        tree.visible_rows()
            .into_iter()
            .filter(|row| touches.contains_key(&tree.path(row.id)))
            .collect()
    }

    /// Draws only the lit rows, 40 columns wide, with no cursor among them.
    fn render_shimmer(
        touches: &BTreeMap<PathBuf, Vec<Touch>>,
        now: SystemTime,
    ) -> Terminal<TestBackend> {
        let tree = test_fs::fixture();
        let rows = lit_rows(&tree, touches);
        let marks = Marks::default();
        let height = u16::try_from(rows.len()).unwrap();

        draw(
            40,
            height,
            TreeView {
                cursor: usize::MAX,
                now,
                touches: Some(all_shown(touches)),
                ..bare(&tree, &rows, &marks)
            },
        )
    }

    fn first_cell(
        terminal: &Terminal<TestBackend>,
        touches: &BTreeMap<PathBuf, Vec<Touch>>,
        path: &str,
    ) -> ratatui::buffer::Cell {
        let tree = test_fs::fixture();
        let rows = lit_rows(&tree, touches);
        terminal.backend().buffer()[(0, row_y(&tree, &rows, path))].clone()
    }

    #[test]
    fn ripples_each_badge_in_its_colour() {
        let started = |path, kind| call(path, path, test_fs::NOW_MS, Phase::Started, kind);
        let rippling = folded_touches(&[
            started("README.md", ActivityKind::Read),
            started("modified.rs", ActivityKind::Write),
            Activity {
                write_kind: Some(WriteKind::Created),
                ..started("crates/Cargo.toml", ActivityKind::Write)
            },
            Activity {
                write_kind: Some(WriteKind::Deleted),
                ..started("image.png", ActivityKind::Write)
            },
            Activity {
                git_action: Some(GitAction::Commit),
                ..started("AGENTS.md", ActivityKind::Git)
            },
            started("CLAUDE.md", ActivityKind::Search),
        ]);
        let badges: Vec<_> = rippling.values().map(|row| row[0].badge).collect();
        assert_eq!(
            badges,
            [
                Some(Badge::Committed),
                None,
                Some(Badge::Read),
                Some(Badge::Created),
                Some(Badge::Deleted),
                Some(Badge::Edited),
            ]
        );

        let terminal = render_shimmer(&rippling, test_fs::now() + Duration::from_millis(550));
        insta::assert_snapshot!(format!("{:?}", terminal.backend().buffer()));
    }

    #[test]
    fn a_rippling_ignored_row_is_bold_not_dim() {
        let ignored = touches(&["ignored.log"]);
        let terminal = render_shimmer(&ignored, test_fs::now() + Duration::from_millis(250));

        let modifier = first_cell(&terminal, &ignored, "ignored.log").modifier;
        assert!(modifier.contains(Modifier::BOLD), "{modifier:?}");
        assert!(!modifier.contains(Modifier::DIM), "{modifier:?}");
    }

    #[test]
    fn a_denied_flash_covers_the_shimmer() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let marks = Marks::default();
        let readme = Path::new(test_fs::ROOT).join("README.md");
        let lit = touches(&["README.md"]);

        let terminal = draw(
            40,
            20,
            TreeView {
                flash: vec![readme.as_path()],
                touches: Some(all_shown(&lit)),
                now: test_fs::now() + Duration::from_millis(500),
                cursor: usize::MAX,
                ..bare(&tree, &rows, &marks)
            },
        );

        let cell = &terminal.backend().buffer()[(0, row_y(&tree, &rows, "README.md"))];
        assert_eq!(cell.style().patch(theme::GUARD_FLASH), cell.style());
        assert_eq!(cell.fg, theme::GUARD_FLASH.fg.unwrap());
    }

    #[test]
    fn no_shimmer_without_touches() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let marks = Marks::default();
        let empty = BTreeMap::new();
        let render = |touches| {
            let view = TreeView {
                touches,
                now: test_fs::now() + Duration::from_millis(500),
                ..bare(&tree, &rows, &marks)
            };
            draw(40, 20, view).backend().buffer().clone()
        };

        assert_eq!(render(Some(all_shown(&empty))), render(None));
    }

    /// A record of call `call_id` on `path`, relative to the fixture root, at `at`.
    fn call(call_id: &str, path: &str, at: u64, phase: Phase, kind: ActivityKind) -> Activity {
        Activity {
            paths: vec![Path::new(test_fs::ROOT).join(path)],
            at,
            ..test_fs::activity(call_id, kind, phase)
        }
    }

    /// The touches `ses_a`'s family keeps once `records` fold into a store.
    fn folded_touches(records: &[Activity]) -> BTreeMap<PathBuf, Vec<Touch>> {
        let mut store = Store::default();
        for record in records {
            store.apply(record);
        }
        store
            .family("ses_a")
            .expect("the records should fold into ses_a's family")
            .touches
            .clone()
    }

    /// Draws `rows` 40 wide with no cursor, `ms` after `NOW_MS`.
    fn draw_touched(
        tree: &Tree,
        rows: &[Row],
        badges: Option<&BTreeMap<PathBuf, FileBadge>>,
        touches: Option<&BTreeMap<PathBuf, Vec<Touch>>>,
        ms: u64,
    ) -> Buffer {
        let marks = Marks::default();
        draw(
            40,
            20,
            TreeView {
                badges,
                touches: touches.map(all_shown),
                now: test_fs::now() + Duration::from_millis(ms),
                cursor: usize::MAX,
                ..bare(tree, rows, &marks)
            },
        )
        .backend()
        .buffer()
        .clone()
    }

    /// The cells of `path`'s icon, the space after it, and its name, in text glyphs.
    fn run(buffer: &Buffer, tree: &Tree, rows: &[Row], path: &str) -> Vec<ratatui::buffer::Cell> {
        let (y, icon, name) = name_cells(tree, rows, path);
        (icon..name.end).map(|x| buffer[(x, y)].clone()).collect()
    }

    fn glows(cells: &[ratatui::buffer::Cell]) -> Vec<(Color, Modifier)> {
        cells.iter().map(|cell| (cell.fg, cell.modifier)).collect()
    }

    fn is_bold(cell: &ratatui::buffer::Cell) -> bool {
        cell.modifier.contains(Modifier::BOLD)
    }

    #[test]
    fn the_head_is_a_block_on_two_letters_and_white_on_the_icon() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let touches = folded_touches(&[call(
            "c1",
            "README.md",
            test_fs::NOW_MS,
            Phase::Started,
            ActivityKind::Write,
        )]);
        let glows_at = |ms| {
            let buffer = draw_touched(&tree, &rows, None, Some(&touches), ms);
            glows(&run(&buffer, &tree, &rows, "README.md"))
        };
        let body = (Color::Yellow, Modifier::BOLD);
        let light = (Color::LightYellow, Modifier::BOLD);
        let block = (Color::Yellow, Modifier::BOLD | Modifier::REVERSED);
        let white = (Color::White, Modifier::BOLD);
        let none = (Color::Reset, Modifier::empty());

        assert_eq!(
            glows_at(550),
            [
                body, body, body, body, light, block, block, light, body, none, none
            ]
        );
        assert_eq!(glows_at(235)[..2], [white, white]);
    }

    #[test]
    fn no_cell_outside_the_icon_and_name_changes() {
        let mut tree = test_fs::fixture();
        let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT)
            .join("crates/core/gone.rs")
            .as_path()]);
        let badges = fixture_badges();
        let guards = Guards {
            dir: PathBuf::from(test_fs::ROOT),
            prefix: PathBuf::new(),
            file: PathBuf::from("/state/g.json"),
            paths: ["crates/core", "modified.rs"]
                .map(|path| agent_filetree_core::GuardPath::try_from(path.to_owned()).unwrap())
                .into_iter()
                .collect(),
            case: agent_filetree::guards::paths::PathCase::Sensitive,
        };
        let repo = repo_view(HashMap::new());
        let marks = Marks::default();
        let shown = &rows[..rows.len().min(20)];
        let records: Vec<_> = shown
            .iter()
            .enumerate()
            .map(|(index, row)| Activity {
                paths: vec![tree.path(row.id)],
                at: test_fs::NOW_MS,
                ..test_fs::activity(&format!("c{index}"), ActivityKind::Write, Phase::Started)
            })
            .collect();
        let touches = folded_touches(&records);
        let render = |touches, ms| {
            draw(
                80,
                20,
                TreeView {
                    repo: Some(&repo),
                    badges: Some(&badges),
                    guards: Some(&guards),
                    touches,
                    now: test_fs::now() + Duration::from_millis(ms),
                    cursor: usize::MAX,
                    ..bare(&tree, &rows, &marks)
                },
            )
            .backend()
            .buffer()
            .clone()
        };

        for ms in [200, 550, 1_500, 2_500] {
            let rippling = render(Some(all_shown(&touches)), ms);
            let resting = render(None, ms);
            for (y, row) in (0..).zip(shown) {
                let path = tree.path(row.id);
                let relative = path.strip_prefix(test_fs::ROOT).unwrap().to_str().unwrap();
                let (_, icon, name) = name_cells(&tree, &rows, relative);
                for x in (0..80).filter(|x| !(icon..name.end).contains(x)) {
                    assert_eq!(
                        rippling[(x, y)],
                        resting[(x, y)],
                        "{relative} x={x} at {ms}ms"
                    );
                }
            }
        }
    }

    #[test]
    fn the_name_is_bold_while_its_call_runs_and_rests_after() {
        let (tree, rows, badges) = badged_fixture();
        let running = folded_touches(&[call(
            "c1",
            "modified.rs",
            test_fs::NOW_MS,
            Phase::Started,
            ActivityKind::Write,
        )]);
        let ended = folded_touches(&[
            call(
                "c1",
                "modified.rs",
                test_fs::NOW_MS,
                Phase::Started,
                ActivityKind::Write,
            ),
            call(
                "c1",
                "modified.rs",
                test_fs::NOW_MS + 1_000,
                Phase::Succeeded,
                ActivityKind::Write,
            ),
        ]);
        let name_of = |buffer: &Buffer| {
            let (y, _, name) = name_cells(&tree, &rows, "modified.rs");
            name.map(|x| buffer[(x, y)].clone()).collect::<Vec<_>>()
        };

        let lit = name_of(&draw_touched(
            &tree,
            &rows,
            Some(&badges),
            Some(&running),
            1_550,
        ));
        assert!(lit.iter().all(is_bold));

        let after = name_of(&draw_touched(
            &tree,
            &rows,
            Some(&badges),
            Some(&ended),
            2_500,
        ));
        let resting = name_of(&draw_touched(&tree, &rows, Some(&badges), None, 2_500));
        assert!(!after.iter().any(is_bold));
        assert_eq!(after, resting);
    }

    #[test]
    fn a_folder_and_a_ghost_ripple_like_a_file() {
        let (tree, rows, badges) = {
            let mut tree = test_fs::fixture();
            let rows = tree.rows_with_ghosts([Path::new(test_fs::ROOT)
                .join("crates/core/gone.rs")
                .as_path()]);
            (tree, rows, fixture_badges())
        };
        let touches = folded_touches(&[
            call(
                "c1",
                "docs",
                test_fs::NOW_MS,
                Phase::Started,
                ActivityKind::Write,
            ),
            call(
                "c2",
                "crates/core/gone.rs",
                test_fs::NOW_MS,
                Phase::Started,
                ActivityKind::Write,
            ),
        ]);
        let buffer = draw_touched(&tree, &rows, Some(&badges), Some(&touches), 550);
        let block = |cell: &ratatui::buffer::Cell| {
            cell.fg == theme::badge_color(Badge::Edited)
                && cell.modifier.contains(Modifier::REVERSED)
        };

        for path in ["docs", "crates/core/gone.rs"] {
            assert!(run(&buffer, &tree, &rows, path).iter().any(block), "{path}");
        }
        let (y, _, name) = name_cells(&tree, &rows, "crates/core/gone.rs");
        assert!(
            name.clone()
                .all(|x| buffer[(x, y)].modifier.contains(Modifier::CROSSED_OUT))
        );

        let marks = Marks::default();
        let view = bare(&tree, &rows, &marks);
        let ghost = &rows[usize::from(y)];
        assert_eq!(rest_colour(view.resting(ghost)), Color::Red);
    }

    /// `path`'s run as `records` ripple it on the badged fixture, `ms` after `NOW_MS`.
    fn badged_run_at(records: &[Activity], path: &str, ms: u64) -> Vec<ratatui::buffer::Cell> {
        let (tree, rows, badges) = badged_fixture();
        let touches = folded_touches(records);
        let buffer = draw_touched(&tree, &rows, Some(&badges), Some(&touches), ms);
        run(&buffer, &tree, &rows, path)
    }

    /// A call of `kind` on `path` from `NOW_MS` that ends `phase` 100 ms later.
    fn short_call(path: &str, kind: ActivityKind, phase: Phase) -> [Activity; 2] {
        [
            call("c1", path, test_fs::NOW_MS, Phase::Started, kind),
            call("c1", path, test_fs::NOW_MS + 100, phase, kind),
        ]
    }

    #[test]
    fn a_search_ripples_cyan_and_hands_back() {
        let search = short_call("modified.rs", ActivityKind::Search, Phase::Succeeded);
        let fg = |cells: &[ratatui::buffer::Cell]| cells.iter().map(|c| c.fg).collect::<Vec<_>>();

        let first = fg(&badged_run_at(&search, "modified.rs", 550));
        assert!(first[..5].iter().all(|&c| c == theme::WORKING), "{first:?}");
        assert!(first[10..].iter().all(|&c| c == Color::Yellow), "{first:?}");

        let hand_back = fg(&badged_run_at(&search, "modified.rs", 1_550));
        assert!(
            hand_back[..4].iter().all(|&c| c == Color::Yellow),
            "{hand_back:?}"
        );
        assert!(
            hand_back[10..].iter().all(|&c| c == theme::WORKING),
            "{hand_back:?}"
        );

        let rested = badged_run_at(&search, "modified.rs", 2_000);
        assert!(rested.iter().all(|c| c.fg == Color::Yellow && !is_bold(c)));
    }

    #[test]
    fn a_read_of_an_edited_file_hands_back_to_yellow() {
        let read = short_call("modified.rs", ActivityKind::Read, Phase::Succeeded);
        let read_colour = theme::badge_color(Badge::Read);

        let hand_back = badged_run_at(&read, "modified.rs", 1_550);
        assert!(hand_back[..4].iter().all(|c| c.fg == Color::Yellow));
        assert!(hand_back[10..].iter().all(|c| c.fg == read_colour));

        let rested = badged_run_at(&read, "modified.rs", 2_000);
        assert!(rested.iter().all(|c| c.fg == Color::Yellow && !is_bold(c)));
    }

    #[test]
    fn a_failed_edit_hands_back_to_the_resting_colour() {
        let (tree, rows, badges) = badged_fixture();
        let failed = short_call("image.png", ActivityKind::Write, Phase::Failed);
        let resting = draw_touched(&tree, &rows, Some(&badges), None, 2_000);

        let hand_back = badged_run_at(&failed, "image.png", 1_550);
        assert!(hand_back[..3].iter().all(|c| c.fg == Color::Reset));
        assert!(hand_back[10..].iter().all(|c| c.fg == theme::WORKING));

        assert_eq!(
            badged_run_at(&failed, "image.png", 2_000),
            run(&resting, &tree, &rows, "image.png")
        );
    }

    #[test]
    fn a_row_draws_its_newest_rippling_touch() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let touches = folded_touches(&[
            call(
                "old",
                "README.md",
                test_fs::NOW_MS,
                Phase::Started,
                ActivityKind::Write,
            ),
            call(
                "new",
                "README.md",
                test_fs::NOW_MS + 100,
                Phase::Started,
                ActivityKind::Search,
            ),
            call(
                "new",
                "README.md",
                test_fs::NOW_MS + 150,
                Phase::Succeeded,
                ActivityKind::Search,
            ),
        ]);
        let colours = |ms| {
            let buffer = draw_touched(&tree, &rows, None, Some(&touches), ms);
            run(&buffer, &tree, &rows, "README.md")
                .iter()
                .map(|cell| cell.fg)
                .collect::<Vec<_>>()
        };

        let both = colours(1_550);
        assert!(
            both.contains(&theme::WORKING) && !both.contains(&Color::Yellow),
            "{both:?}"
        );
        let older = colours(2_550);
        assert!(
            older.contains(&Color::Yellow) && !older.contains(&theme::WORKING),
            "{older:?}"
        );
    }

    #[test]
    fn the_cursor_inverts_a_rippling_row() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let marks = Marks::default();
        let touches = folded_touches(&[call(
            "c1",
            "README.md",
            test_fs::NOW_MS,
            Phase::Started,
            ActivityKind::Write,
        )]);
        let y = row_y(&tree, &rows, "README.md");
        let buffer = draw(
            40,
            20,
            TreeView {
                touches: Some(all_shown(&touches)),
                now: test_fs::now() + Duration::from_millis(550),
                cursor: usize::from(y),
                ..bare(&tree, &rows, &marks)
            },
        )
        .backend()
        .buffer()
        .clone();
        let reversed: Vec<_> = (0..40)
            .map(|x| buffer[(x, y)].modifier.contains(Modifier::REVERSED))
            .collect();

        let (_, icon, _) = name_cells(&tree, &rows, "README.md");
        let head = usize::from(icon) + 5..usize::from(icon) + 7;
        for (x, &is_reversed) in reversed.iter().enumerate() {
            assert_eq!(is_reversed, !head.contains(&x), "x={x}");
        }
    }

    #[test]
    fn a_long_touched_name_ripples_within_a_narrow_pane() {
        let tree = test_fs::fixture();
        let rows = tree.visible_rows();
        let marks = Marks::default();
        let touches = touches(&[
            "a-file-name-longer-than-thirty-cells.txt",
            "crates/core/lib.rs",
        ]);

        for width in 1..=24 {
            for ms in [250, 550] {
                draw(
                    width,
                    20,
                    TreeView {
                        glyphs: GlyphSet::Nerd.glyphs(),
                        touches: Some(all_shown(&touches)),
                        now: test_fs::now() + Duration::from_millis(ms),
                        cursor: usize::MAX,
                        ..bare(&tree, &rows, &marks)
                    },
                );
            }
        }
    }
}

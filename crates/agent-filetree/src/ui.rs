//! Rendering the companion's regions.

mod code;
mod command;
mod corner;
mod excerpt;
mod expander;
mod feed;
mod footer;
mod grep;
mod ground;
mod header;
mod help;
mod inspect;
mod jump;
mod keys;
mod lanes;
mod look;
mod menu;
mod page;
mod palette;
mod peek;
mod pointer;
mod review;
mod search;
mod switch;
mod toggles;
mod trail;
mod tree_view;

pub(crate) use expander::target as expander_target;
pub(crate) use feed::shown_paths;
pub(crate) use tree_view::{ICON_WIDTH, indent, row_end};

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, SystemTime};

use agent_filetree::preview::PreviewPosition;
use agent_filetree::theme::{Glyphs, Ground, Shades, SlotOverrides, row_arrived};
use agent_filetree_core::Family;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::app::{App, ColourOutput, ColumnChoice, LookAreas, Target};
use crate::ui::feed::{FeedView, LineContext};
use crate::ui::page::Spot;
use crate::ui::tree_view::TreeView;

/// The blank cells at each side of the text, where a row's ground ends.
pub(crate) const MARGIN: Margin = Margin::new(1, 0);

/// The fewest rows a pane has for the blank ones that set the header and the feed apart.
const TALL: u16 = 24;
/// The fewest rows a pane has for the switch's row while nothing needs that row.
const MEDIUM: u16 = 16;

/// Draws every region of the companion; `now` dates the ages they show.
///
/// - The header (the project and its branch, or the toggles under the pointer), the tree (with what
///   git says only in a repo and the signs of what the agent did while a family shows, and each row a
///   little after the one above on a new root), the activity feed while it is open, and the footer
///   (the help key and the counts, a notice or the name search, then the corner). A pane of `TALL`
///   rows sets the header and the feed apart with a blank row each.
/// - The root's path in its project, and on to the cursor's folder once that folder's row has
///   scrolled away, then the switch between every file and the touched ones, on the row under the
///   header, which a shorter pane has only while either shows.
/// - The keys worth showing, on the row above the footer.
/// - A file's peek under its row.
/// - A page, over everything but those keys and the footer, or in a frame beside or below the tree
///   in a pane of 100 columns, a loaded picture drawn into its body.
/// - During a look, all of the above but the page in the tree's own column, and the page over the
///   rest of the frame, with the agent's status and more keys under it.
/// - During a review, the review in place of all of the above.
/// - The keys sheet, the `g/` palette or the jump picker, when open, over everything between the
///   header and the footer, or the open menu beside its row.
/// - The header's hint, over whatever is on the row under it, while the pointer is on the header.
///
/// `[theme.palette]` replaces its slots' colours last, so nothing drawn escapes it.
///
/// Records the page sizes scrolling needs with `App::set_viewport`, `App::set_feed_viewport`,
/// `App::lay_out_page`, `App::lay_out_inspect`, `App::set_help_viewport`,
/// `App::set_grep_viewport` and `App::set_jump_viewport`, the areas the wheel scrolls with
/// `App::set_areas`, and every row and control drawn with `App::place_target`, so a click and the
/// pointer know what they hit. Records each ground with round corners with `App::round`.
pub fn draw(frame: &mut Frame, app: &mut App, now: SystemTime) {
    let look = app.lay_out_look(frame.area());
    let pane = look.map_or(frame.area(), |look| look.tree);
    app.set_text_area(pane.inner(MARGIN));
    app.clear_targets();
    app.clear_rounded();

    if app.is_reviewing() {
        let under_palette = review::draw(frame, app, look);
        draw_palette(frame, app, under_palette);
    } else {
        draw_browser(frame, app, look, now);
    }

    if let Some((cells, ground)) = app.lit_key() {
        ground::lay_control(frame.buffer_mut(), cells, &app.shades(), ground);
    }
    ground::spread(frame.buffer_mut(), app);
    match app.colour_output() {
        ColourOutput::Colours => override_slots(frame.buffer_mut(), app.slot_overrides()),
        ColourOutput::None => drop_colours(frame.buffer_mut()),
    }
}

/// Draws everything but a review: the header, the tree or a page, the feed, the keys and the footer,
/// and what is open over them.
fn draw_browser(frame: &mut Frame, app: &mut App, look: Option<LookAreas>, now: SystemTime) {
    let pane = look.map_or(frame.area(), |look| look.tree);
    let text = pane.inner(MARGIN);
    let [header, bar, place, body, keys, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(toggles::bar_rows(app, pane.height)),
        Constraint::Length(place_rows(app, pane.height)),
        Constraint::Fill(1),
        Constraint::Length(keys::rows(app, pane.height)),
        Constraint::Length(1),
    ])
    .areas(text);
    let feed_rows = app
        .feed_rows(place.height + body.height)
        .min(body.height.saturating_sub(1));
    let [tree, feed] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(feed_rows)]).areas(body);

    let tree_rows = if app.is_page_covering() {
        let over = Rect {
            height: text.height - footer.height - keys.height - feed.height,
            ..text
        };
        // The tree keeps the viewport it had, so going back finds it where it was.
        app.set_areas(Rect::ZERO, Some(over));
        page::draw(frame, app, over, Spot::Cover, now);
        tree
    } else {
        header::draw(frame, app, header, !bar.is_empty());
        if !app.is_list_shown() {
            toggles::draw_bar(frame, app, bar, place);
        }

        let shows_page = app.is_page_shown() || app.inspected().is_some();
        let (rows, beside) = match look {
            _ if !shows_page => (tree, None),
            Some(look) => (tree, Some(look.preview)),
            // Between a look's pane narrowing and the resize that closes the look.
            None if app.is_look_across_window() => (tree, None),
            None => {
                let [rows, beside] = split(tree.outer(MARGIN), app.preview_position());
                (rows.inner(MARGIN), Some(beside))
            }
        };
        app.set_viewport(usize::from(rows.height));
        app.set_areas(rows, beside);
        header::draw_place(frame, app, place);
        if let Some(beside) = beside {
            page::draw(frame, app, beside, Spot::Frame, now);
        }
        draw_tree(frame, app, rows, now);
        rows
    };
    draw_feed(frame, app, feed, now);
    if let Some(look) = look {
        look::draw_beside(frame, app, look);
    }

    let hints = app.key_hints();
    keys::draw(frame, app, keys, &hints);
    footer::draw(frame, app, footer, now);
    let under_header = bar.union(place).union(body);
    let has_no_bar = app.is_page_covering() || app.is_list_shown();
    let for_palette = if has_no_bar {
        under_header
    } else {
        place.union(body)
    };
    draw_palette(frame, app, for_palette);
    let (row, below) = if app.is_page_covering() {
        (pane.y, under_header)
    } else {
        let line = app.drawn_lines().line_of(app.cursor());
        let columns = Rect {
            y: body.y,
            height: body.height,
            ..tree_rows
        };
        (
            tree.y + saturate(line.saturating_sub(app.drawn_offset())),
            columns,
        )
    };
    menu::draw(frame, app, row, below, now);

    // After the tree and the palettes, which may already have drawn on this row.
    if !app.is_page_covering()
        && let Some(below) = place.rows().chain(body.rows()).next()
    {
        header::draw_hint(frame, app, below, now);
    }
}

/// The rows under the header: one for the root's path and the switch, while either shows, and in a
/// tall pane a blank one. A pane too short to spare the switch a row has it only while it is on.
fn place_rows(app: &App, height: u16) -> u16 {
    let has_path = app.root() != app.project();
    let has_switch = app.is_touched_only() || height >= MEDIUM && switch::is_shown(app);

    u16::from(has_path || has_switch) + u16::from(height >= TALL)
}

/// Takes every colour out of the frame. Under `NO_COLOR` crossterm writes a change of colour as an
/// empty code, which resets a cell's reverse video, weight and strike-through too.
fn drop_colours(buf: &mut Buffer) {
    for cell in &mut buf.content {
        cell.fg = Color::Reset;
        cell.bg = Color::Reset;
    }
}

/// Swaps each overridden slot's colour for its override in every cell.
fn override_slots(buf: &mut Buffer, overrides: &SlotOverrides) {
    if overrides.is_empty() {
        return;
    }

    for cell in &mut buf.content {
        cell.fg = overrides.colour(cell.fg);
        cell.bg = overrides.colour(cell.bg);
    }
}

/// Draws the palette to show over `area`, `?`, else `g/`, else the jump picker, or only its filter
/// line while it has nothing to list, with the terminal cursor in the focused filter line. Records
/// how many results each shows with `App::set_help_viewport`, `App::set_grep_viewport` and
/// `App::set_jump_viewport`.
fn draw_palette(frame: &mut Frame, app: &mut App, area: Rect) {
    if !app.is_palette_shown() {
        return;
    }

    let areas = palette::areas(area, app.palette_gap());
    let list_rows = usize::from(areas.list.height);
    app.set_help_viewport(list_rows);
    app.set_grep_viewport(grep::hit_rows(app, areas.list));
    app.set_jump_viewport(list_rows);

    let items = app.palette_items();
    let areas = if app.is_list_shown() {
        app.cover_targets(area);
        areas
    } else {
        areas.without_list()
    };
    for (index, cells) in items.into_iter().zip(areas.list.rows()) {
        if let Some(index) = index {
            app.place_target(cells, Target::Item(index));
        }
    }
    help::place_keys(app, areas.list);

    let palette = if let Some(help) = app.help() {
        help::palette(app, help, list_rows)
    } else if app.grep().is_active() {
        grep::palette(app, areas.list)
    } else if let Some(jump) = app.jump() {
        jump::palette(app, jump, areas.list)
    } else {
        return;
    };

    if let Some(cursor) = palette.filter.cursor(areas.filter) {
        frame.set_cursor_position(cursor);
    }
    let targets = palette.filter.targets(areas.filter);
    let covered = match palette.notice {
        Some(_) => areas.whole.union(areas.list),
        None => areas.whole,
    };
    palette.render(areas, frame.buffer_mut());
    ground::draw_ends(frame, app, covered);
    for (cells, target) in targets {
        app.place_target(cells, target);
    }
}

fn line_context(app: &App, now: SystemTime) -> LineContext<'_> {
    LineContext {
        root: app.root(),
        glyphs: app.glyphs(),
        signs: app.signs(),
        shades: app.shades(),
        now,
    }
}

/// Draws the tree in `area`, with the shown family's badges and shimmer, and the open peek.
fn draw_tree(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    let family = app.shown_family();
    let cursor = app.drawn_cursor();

    frame.render_widget(
        TreeView {
            tree: app.tree(),
            rows: app.rows(),
            offset: app.drawn_offset(),
            lines: app.drawn_lines(),
            cursor,
            hovered: app.hovered_row(),
            menu_button: app.menu_button(),
            glyphs: app.glyphs(),
            signs: app.signs(),
            now,
            matcher: app.search().matcher(),
            searched: app.search().folder(),
            marks: app.marks(),
            repo: app.repo(),
            badges: family.map(|family| &family.badges),
            activity: app.activity_section(),
            turn_start: family.and_then(Family::turn_start),
            columns: app.columns(),
            says_age: app.allows(ColumnChoice::Modified),
            long_file_lines: app.long_file_lines(),
            touches: app.shown_touches(),
            shimmers: app.is_shimmer_on(),
            cascades: app.cascades(),
            unfold: app.unfolding(),
            shades: app.shades(),
            cursor_state: app.tree_cursor_state(),
        },
        area,
    );
    if let Some(age) = app.time_arrival(now) {
        raise(frame.buffer_mut(), &app.shades(), area, age);
    }
    if !app.unfolding().is_at_rest() {
        let lines = app.drawn_lines();
        for (line, cells) in (app.drawn_offset()..).zip(area.rows()) {
            if let Some(percent) = app.row_unfolded(lines, line) {
                raise_text(frame.buffer_mut(), &app.shades(), cells, percent);
            }
        }
    }

    peek::draw(frame, app, area, now);
    peek::draw_keys(frame, app, area);

    if let Some(cells) = app.pressed_icon() {
        ground::lay(frame.buffer_mut(), cells, &app.shades(), Ground::Band);
    }
    ground::draw_ends(frame, app, area);
}

/// Takes the text of the tree in `area` back to where it is `age` after the tree began to come up on
/// a new root.
fn raise(buf: &mut Buffer, shades: &Shades, area: Rect, age: Duration) {
    for (row, cells) in (0..).zip(area.rows()) {
        raise_text(buf, shades, cells, row_arrived(age, row, area.height));
    }
}

/// Takes the text in `cells` back to `percent` of its strength.
fn raise_text(buf: &mut Buffer, shades: &Shades, cells: Rect, percent: u16) {
    if percent == 100 {
        return;
    }

    for at in cells.positions() {
        let cell = &mut buf[at];
        // A blank cell shows no text, but a new colour would send it to the terminal again.
        if cell.symbol() == " " {
            continue;
        }

        let Some(colour) = shades.risen(cell.fg, cell.bg, percent) else {
            return;
        };
        cell.fg = colour;
    }
}

/// Draws the shown family's feed in `area` while it is open, or its empty state when no line
/// shows, recording its area with `App::set_feed_area`, how many of its rows hold a line with
/// `App::set_feed_viewport` and which with `App::place_feed_lines`.
fn draw_feed(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    if area.is_empty() {
        return;
    }
    app.set_feed_area(area);
    let air = u16::from(frame.area().height >= TALL && area.height > 2);
    let area = Rect {
        height: area.height - air,
        ..area
    };

    let lines = feed::lines_area(area);
    app.set_feed_viewport(usize::from(lines.height));
    app.place_feed_lines(lines);
    frame.render_widget(
        FeedView {
            family: app.shown_family(),
            filter: app.feed_filter(),
            context: line_context(app, now),
            offset: app.feed_offset(),
            is_active: app.are_keys_on_feed_lines(),
            cursor: app.shown_feed_cursor(),
            hovered: app.hovered_feed_line(),
            is_rule_lit: app.is_feed_rule_lit(),
            cursor_state: app.feed_cursor_state(),
        },
        area,
    );
    ground::draw_ends(frame, app, area);
}

/// Splits the tree's region in a wide pane into the tree and the page's place, beside or below per
/// `position`.
fn split(area: Rect, position: PreviewPosition) -> [Rect; 2] {
    let is_beside = match position {
        PreviewPosition::Auto | PreviewPosition::Beside => true,
        PreviewPosition::Below => false,
    };

    if is_beside {
        Layout::horizontal([Constraint::Percentage(40), Constraint::Fill(1)]).areas(area)
    } else {
        Layout::vertical([Constraint::Percentage(50), Constraint::Fill(1)]).areas(area)
    }
}

/// How many cells `text` takes.
pub(super) fn cells(text: &str) -> usize {
    Span::raw(text).width()
}

/// `text`, or its longest start that fits `room` columns with `ellipsis` after it.
pub(super) fn cut_end(text: &str, room: usize, ellipsis: &str) -> String {
    if cells(text) <= room {
        return text.to_owned();
    }
    let Some(room) = room.checked_sub(cells(ellipsis)) else {
        return String::new();
    };

    let end = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take_while(|&end| cells(&text[..end]) <= room)
        .last()
        .unwrap_or(0);

    format!("{}{ellipsis}", &text[..end])
}

/// `facts` on one line, set apart by the separator glyph in `quiet`.
fn join(
    facts: impl IntoIterator<Item = Span<'static>>,
    glyphs: &Glyphs,
    quiet: Style,
) -> Line<'static> {
    let mut line = Line::default();
    for fact in facts {
        if !line.spans.is_empty() {
            line.push_span(Span::styled(format!(" {} ", glyphs.separator), quiet));
        }
        line.push_span(fact);
    }

    line
}

/// A session id's last 8 characters, printable.
fn short_id(id: &str) -> String {
    let id = printable(OsStr::new(id));
    let skip = id.chars().count().saturating_sub(8);
    id.chars().skip(skip).collect()
}

/// The root's final component (the whole path for `/`), printable.
pub fn root_name(root: &Path) -> String {
    printable(root.file_name().unwrap_or(root.as_os_str()))
}

/// `text` with control characters dropped, so a hostile name cannot write escape sequences to
/// the terminal.
pub(super) fn printable(text: &OsStr) -> String {
    text.to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// `verb` and what a diff is compared with, such as `unchanged since main`, in `room` columns, or
/// `verb` alone; `base` is `None` for the last commit.
fn since(verb: &str, base: Option<&str>, room: usize) -> String {
    let bases = match base {
        Some(base) => vec![printable(OsStr::new(base))],
        None => vec!["the last commit".to_owned(), "last commit".to_owned()],
    };

    bases
        .into_iter()
        .map(|base| format!("{verb} since {base}"))
        .find(|words| cells(words) <= room)
        .unwrap_or_else(|| verb.to_owned())
}

fn saturate(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::{HashMap, HashSet};
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::tree::GitStatus;

    use agent_filetree::grep::{Grepped, Hit, Hits, LIMIT, Progress, Tool};
    use agent_filetree::keymap::KeySequence;
    use agent_filetree::preview::PreviewPosition;
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::rex;
    use agent_filetree::theme::signs::{Signs, ToolSigns};
    use agent_filetree::theme::{self, GlyphSet, Ground, Shades, TerminalColours};
    use agent_filetree::tree::Tree;
    use agent_filetree_core::{Activity, GitAction, Kind, Phase};
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};
    use ratatui::layout::Rect;

    use std::sync::{Arc, LazyLock};

    use agent_filetree::preview::{
        Content, LineKind, Patch, PatchLine, Picture, PreviewDone, PreviewKind,
    };
    use image::{DynamicImage, Rgb, RgbImage};
    use ratatui::style::{Color, Modifier};
    use ratatui::text::Line;
    use ratatui_image::picker::{Picker, ProtocolType};

    use super::{MARGIN, draw, split};
    use agent_filetree::corners::{Rounded, Sides};
    use agent_filetree::follow::{Followed, SessionIds, Target};

    use crate::app::{
        App, AppEvent, Flow, flow_for_event, flow_for_input, flow_for_mouse, mouse, touch,
    };
    use crate::test_fs::{self, MemFs};

    pub(super) fn render(app: &mut App) -> Terminal<TestBackend> {
        render_at(app, 40)
    }

    fn render_at(app: &mut App, width: u16) -> Terminal<TestBackend> {
        render_sized(app, width, 12)
    }

    /// Draws `app` in a pane with room for `width` cells of text, and returns the text alone.
    pub(super) fn render_sized(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        render_after(app, (width, height), Duration::ZERO)
    }

    /// Tells `app` that its pane is at the right of a window with room for more, as Rex does.
    pub(super) fn locate(app: &mut App) {
        let share = rex::Share {
            left: 0.7,
            width: 0.3,
        };
        locate_at(app, share);
    }

    /// Tells `app` that its pane takes `share` of its window, as Rex does.
    pub(super) fn locate_at(app: &mut App, share: rex::Share) {
        let place = rex::Place {
            window: rex::Window {
                session: "session:s".into(),
                id: "window:w".into(),
            },
            focus: rex::Focus::Own,
            has_window_focus: true,
            is_zoomed: false,
            share: Some(share),
            visibility: rex::Visibility::Shown,
        };
        let news = AppEvent::Rex(rex::News::Place(Some(place)));
        flow_for_event(app, news, &test_fs::fixture_fs());
    }

    /// As [`render_sized`] at `size`, once `waited` has passed.
    pub(crate) fn render_after(
        app: &mut App,
        size: (u16, u16),
        waited: Duration,
    ) -> Terminal<TestBackend> {
        let margin = MARGIN.horizontal;
        let mut pane = render_pane_after(app, (size.0 + 2 * margin, size.1), waited);
        let cursor = pane.backend_mut().get_cursor_position().unwrap();

        let mut text = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        text.draw(|frame| {
            for at in frame.area().positions() {
                let cell = &pane.backend().buffer()[(at.x + margin, at.y)];
                frame.buffer_mut()[at] = cell.clone();
            }
        })
        .unwrap();
        let cursor = (cursor.x.saturating_sub(margin), cursor.y);
        text.backend_mut().set_cursor_position(cursor).unwrap();
        text
    }

    /// Draws `app` in a pane of `width` cells, margins and all.
    pub(super) fn render_pane(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        render_pane_after(app, (width, height), Duration::ZERO)
    }

    pub(super) fn render_pane_after(
        app: &mut App,
        size: (u16, u16),
        waited: Duration,
    ) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, test_fs::now() + waited))
            .unwrap();
        terminal
    }

    pub(super) fn app_with_config(tree: Tree, text: &str) -> App {
        app_with_glyphs(tree, GlyphSet::Text, text)
    }

    pub(super) fn app_with_glyphs(tree: Tree, glyphs: GlyphSet, text: &str) -> App {
        let mut app = App::new(tree, glyphs, test_fs::sections(text));
        app.set_version(test_fs::VERSION);
        app
    }

    /// The signs `set` has of its own.
    pub(crate) fn built_in_signs(set: GlyphSet) -> Signs<'static> {
        static NO_TOOLS: LazyLock<ToolSigns> = LazyLock::new(ToolSigns::default);

        Signs::new(&NO_TOOLS, set.glyphs())
    }

    /// The grounds and inks on Van Helsing, a dark theme.
    pub(crate) fn van_helsing_shades() -> Shades {
        Shades::new(&TerminalColours {
            foreground: [0xf8, 0xf8, 0xf2],
            background: [0x0b, 0x0d, 0x0f],
            slots: [
                [0x22, 0x21, 0x2c],
                [0xff, 0x95, 0x80],
                [0x8a, 0xff, 0x80],
                [0xff, 0xff, 0x80],
                [0x95, 0x80, 0xff],
                [0xff, 0x80, 0xbf],
                [0x80, 0xff, 0xea],
                [0xf8, 0xf8, 0xf2],
                [0x70, 0x8c, 0xa9],
                [0xff, 0xaa, 0x99],
                [0xa2, 0xff, 0x99],
                [0xff, 0xff, 0x99],
                [0xaa, 0x99, 0xff],
                [0xff, 0x99, 0xcc],
                [0x99, 0xff, 0xee],
                [0xff, 0xff, 0xff],
            ],
        })
    }

    /// The grounds and inks on Alucard, a light theme.
    pub(super) fn alucard_shades() -> Shades {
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

    /// The rows of `terminal` on [`van_helsing_shades`]' band at column `x`.
    pub(super) fn band_rows(terminal: &Terminal<TestBackend>, x: u16) -> Vec<u16> {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .filter(|&y| buffer[(x, y)].bg == Color::Rgb(0x23, 0x24, 0x26))
            .collect()
    }

    pub(super) fn press(app: &mut App, keys: &str) {
        if keys.is_empty() {
            return;
        }

        let sequence: KeySequence = keys.parse().unwrap();
        for key in sequence.events() {
            flow_for_input(app, &Event::Key(key), &test_fs::fixture_fs());
        }
    }

    pub(super) const SPACING_ON: &str = "[palette]\nspacing = true\n";

    /// The fixture app after `keys`.
    pub(super) fn typed(keys: &str) -> App {
        let mut app = app(test_fs::fixture());
        press(&mut app, keys);
        app
    }

    fn app(tree: Tree) -> App {
        app_with_config(tree, "")
    }

    #[test]
    fn a_wide_panes_page_goes_beside_the_tree_unless_it_is_set_below() {
        let area = Rect::new(0, 0, 100, 20);
        let beside = [Rect::new(0, 0, 40, 20), Rect::new(40, 0, 60, 20)];
        let below = [Rect::new(0, 0, 100, 10), Rect::new(0, 10, 100, 10)];

        for (position, expected) in [
            (PreviewPosition::Auto, beside),
            (PreviewPosition::Beside, beside),
            (PreviewPosition::Below, below),
        ] {
            assert_eq!(split(area, position), expected, "{position:?}");
        }
    }

    #[test]
    fn draws_a_page_beside_a_wide_tree() {
        let mut app = typed("7j<CR>");
        app.take_preview_request();

        let terminal = render_pane(&mut app, 120, 12);

        insta::assert_snapshot!(terminal.backend());
    }

    /// The fixture app following `ses_a`, whose feed holds one edit, after `keys`.
    pub(super) fn app_with_an_edit(keys: &str) -> App {
        let mut app = with_an_edit(app(test_fs::fixture()));
        press(&mut app, keys);
        app
    }

    /// `app`, once the agent has edited README.md.
    pub(super) fn with_an_edit(mut app: App) -> App {
        let fs = test_fs::fixture_fs();
        let edit = Activity {
            tool: "edit".into(),
            paths: vec![Path::new(test_fs::ROOT).join("README.md")],
            at: 1_699_999_000_000,
            ..test_fs::activity("1", Kind::Write, Phase::Succeeded)
        };
        let target = Target {
            directory: PathBuf::from(test_fs::ROOT),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
            at: 0,
        };
        for followed in [Followed::Target(target), Followed::Activity(vec![edit])] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        app
    }

    #[test]
    fn draws_a_calls_page_beside_a_wide_tree() {
        let mut app = app_with_an_edit("<C-w>j<Space>");

        let terminal = render_pane(&mut app, 100, 16);

        insta::assert_snapshot!(terminal.backend());
    }

    /// Lands a diff of `count` lines, `line 1` on, for the view that waits on one.
    pub(super) fn land_diff(app: &mut App, count: usize) {
        let job = app.take_preview_request().expect("a request");
        let lines = (1..=count).map(|n| PatchLine {
            kind: LineKind::Added,
            number: NonZeroUsize::new(n),
            text: Line::from(format!("line {n}")),
            source: None,
        });
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            content: Arc::new(Content::Diff {
                patch: Patch {
                    lines: lines.collect(),
                    ..Patch::default()
                },
                truncated: false,
            }),
        };
        flow_for_event(app, AppEvent::Previewed(done), &test_fs::fixture_fs());
    }

    #[test]
    fn the_pages_cursor_row_is_on_the_band_and_keeps_its_lines_tint() {
        let shades = van_helsing_shades();
        let mut app = app_with_an_edit("d");
        land_diff(&mut app, 3);
        render_pane(&mut app, 100, 16);
        press(&mut app, "j");
        app.set_shades(&shades);

        let terminal = render_pane(&mut app, 100, 16);

        // A column of the page, beside the tree: its three added lines, under the border.
        let buffer = terminal.backend().buffer();
        let drawn = [3, 4, 5].map(|y| buffer[(60, y)].bg);
        let added = [Ground::Plain, Ground::Band, Ground::Plain].map(|step| {
            let style = shades.over(Ground::Added, step, Color::Reset);
            style.unwrap().bg.unwrap()
        });
        assert_eq!(drawn, added);
        assert_eq!(
            [3, 4, 5].map(|y| buffer[(41, y)].bg),
            added,
            "past the border"
        );
    }

    #[test]
    fn every_row_can_be_reached_in_a_short_pane() {
        let mut app = app_with_an_edit("<C-w>j<Space>");
        land_diff(&mut app, 30);

        let mut screens = String::new();
        for _ in 0..40 {
            let terminal = render_sized(&mut app, 80, 24);
            screens.push_str(&terminal.backend().to_string());
            press(&mut app, "<C-e>");
        }

        for row in ["tool ", "agent ", "changes since", "line 1 ", "line 30 "] {
            assert!(screens.contains(row), "{row}");
        }
    }

    #[test]
    fn the_wheel_over_a_calls_page_scrolls_it_and_not_the_file_it_hides() {
        let mut app = app_with_an_edit("G");
        render_pane(&mut app, 100, 16);
        for open in ["d", "<C-w>j<Space>"] {
            press(&mut app, open);
            render_pane(&mut app, 100, 16);
            land_diff(&mut app, 50);
        }
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 80,
            row: 4,
            modifiers: KeyModifiers::NONE,
        };
        let turn_wheel = |app: &mut App| {
            render_pane(app, 100, 16);
            flow_for_mouse(app, wheel, &test_fs::fixture_fs(), test_fs::now())
        };

        assert_eq!(turn_wheel(&mut app), Flow::Redraw);
        assert_eq!(app.page_offset(), 1);

        press(&mut app, "<Esc>");
        render_pane(&mut app, 100, 16);
        assert_eq!(app.page_offset(), 0);
    }

    /// Shows a 40×40 picture, red over blue, on a page of `app` and draws it.
    fn render_two_tone_picture(app: &mut App) -> Terminal<TestBackend> {
        land_two_tone_picture(app, "");

        render_pane(app, 120, 12)
    }

    /// Opens the page of a 40×40 red-over-blue picture, pressing `keys` while it decodes.
    fn land_two_tone_picture(app: &mut App, keys: &str) {
        let fs = test_fs::fixture_fs();
        press(app, "7j<CR>");
        let job = app.take_preview_request().expect("a request");
        if !keys.is_empty() {
            press(app, keys);
        }
        let image = RgbImage::from_fn(40, 40, |_, y| {
            if y < 20 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let picture = Picture {
            image: DynamicImage::ImageRgb8(image),
            width: 40,
            height: 40,
        };
        let done = PreviewDone {
            path: job.path,
            kind: PreviewKind::File,
            content: Arc::new(Content::Picture(picture)),
        };
        flow_for_event(app, AppEvent::Previewed(done), &fs);
    }

    /// Whether a Kitty picture that landed under the overlay `open` opens is sent once `close`
    /// closes it.
    fn sends_kitty_picture_after_overlay(open: &str, close: &str) -> bool {
        let mut app = app(test_fs::fixture());
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        app.set_image_picker(picker);
        land_two_tone_picture(&mut app, open);
        // Fills the picker `zi` opens; any other overlay drops it.
        let ranking = Ranking {
            root: app.root().to_path_buf(),
            folders: vec![Place {
                path: "/tmp".into(),
                kind: PlaceKind::Folder,
                label: "/tmp".to_owned(),
            }],
        };
        flow_for_event(&mut app, AppEvent::Ranked(ranking), &test_fs::fixture_fs());
        render_pane(&mut app, 120, 12);

        press(&mut app, close);
        let terminal = render_pane(&mut app, 120, 12);

        let cells = terminal.backend().buffer().content();
        cells.iter().any(|cell| cell.symbol().contains("\u{1b}_G"))
    }

    #[test]
    fn draws_a_picture_in_halfblocks() {
        let mut app = app(test_fs::fixture());

        let terminal = render_two_tone_picture(&mut app);

        let cells = terminal.backend().buffer().content();
        assert!(
            cells
                .iter()
                .any(|cell| cell.symbol() == "▀" && cell.fg == Color::Rgb(255, 0, 0))
        );
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_a_picture_with_kitty_placeholders() {
        let mut app = app(test_fs::fixture());
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        app.set_image_picker(picker);

        let terminal = render_two_tone_picture(&mut app);

        let cells = terminal.backend().buffer().content();
        assert!(
            cells
                .iter()
                .any(|cell| cell.symbol().contains('\u{10EEEE}'))
        );
    }

    #[test]
    fn sends_a_kitty_picture_that_landed_under_help_once_help_closes() {
        assert!(sends_kitty_picture_after_overlay("?", "?"));
    }

    #[test]
    fn sends_a_kitty_picture_that_landed_under_the_jump_picker_once_it_closes() {
        assert!(sends_kitty_picture_after_overlay("zi", "<Esc>"));
    }

    #[test]
    fn sends_a_kitty_picture_that_landed_under_the_grep_palette_once_it_closes() {
        assert!(sends_kitty_picture_after_overlay("g/", "<Esc>"));
    }

    #[test]
    fn draws_the_four_regions() {
        let terminal = render(&mut typed("A"));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_menu_button_on_the_cursors_row_after_a_swipe() {
        let mut app = app(test_fs::fixture());
        render(&mut app);
        touch::tests::swipe(&mut app, (20, 2), 5);

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_tapped_row_lights_up_until_the_tap_acts() {
        let mut app = app(test_fs::fixture());
        app.set_shades(&van_helsing_shades());
        render(&mut app);
        touch::tests::swipe(&mut app, (20, 2), 5);
        let ground_of = |app: &mut App| render(app).backend().buffer()[(20, 6)].bg;
        let lit = |ground| van_helsing_shades().on(ground, Color::Reset).unwrap().bg;
        let before = ground_of(&mut app);

        touch::tests::touch_at(&mut app, (20, 8), 0);

        assert_eq!(Some(ground_of(&mut app)), lit(Ground::Picked));
        app.finish_tap(
            test_fs::now() + Duration::from_secs(1),
            &test_fs::fixture_fs(),
        );
        assert_eq!(ground_of(&mut app), before);
    }

    #[test]
    fn draws_the_tree_partway_through_a_glide() {
        let mut app = app(test_fs::fixture());
        render(&mut app);
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        press(&mut app, "G");
        app.advance(test_fs::now(), &test_fs::fixture_fs());

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn drawing_sizes_the_scroll_to_the_tree_area() {
        let mut app = app(test_fs::fixture());
        let go_to_bottom = Event::Key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));

        render(&mut app);
        flow_for_input(&mut app, &go_to_bottom, &MemFs::default());

        // 12 rows less the header and the footer.
        assert_eq!(app.offset(), app.rows().len() - 10);
    }

    /// Two minutes before the tests' `now`.
    const AT: u64 = 1_699_999_880_000;

    fn read(phase: Phase) -> Followed {
        Followed::Activity(vec![Activity {
            paths: vec![Path::new(test_fs::ROOT).join("README.md")],
            at: AT,
            ..test_fs::activity("call_1", Kind::Read, phase)
        }])
    }

    /// The trimmed tree row of `README.md`: the first line naming it, above the feed and
    /// skipping the symlink that points at it.
    fn readme_row(app: &mut App) -> String {
        render_sized(app, 64, 30)
            .backend()
            .to_string()
            .lines()
            .find(|line| line.contains("README.md") && !line.contains("->"))
            .unwrap()
            .trim_matches('"')
            .trim_end()
            .to_owned()
    }

    #[test]
    fn i_shows_and_hides_the_details_columns() {
        let mut app = app(test_fs::fixture());
        let shows_details = |row: &str| ["5.1K", "2y"].map(|detail| row.contains(detail));

        let hidden = readme_row(&mut app);
        assert_eq!(shows_details(&hidden), [false, false], "{hidden:?}");

        press(&mut app, "I");
        let shown = readme_row(&mut app);
        assert_eq!(shows_details(&shown), [true, true], "{shown:?}");

        press(&mut app, "I");
        assert_eq!(readme_row(&mut app), hidden);
    }

    #[test]
    fn i_never_restores_a_column_the_config_leaves_out() {
        let mut app = app_with_config(
            test_fs::fixture(),
            "[tree]\ncolumns = [\"size\", \"git\"]\n",
        );
        let shows_details = |row: &str| ["5.1K", "2y"].map(|detail| row.contains(detail));

        for (keys, expected) in [
            ("", [false, false]),
            ("I", [true, false]),
            ("I", [false, false]),
        ] {
            press(&mut app, keys);

            let row = readme_row(&mut app);
            assert_eq!(shows_details(&row), expected, "after {keys:?}: {row:?}");
        }
    }

    #[test]
    fn badges_switch_with_focus_and_come_back() {
        let mut app = app(test_fs::fixture());
        let follow = |app: &mut App, followed| {
            flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
        };
        let readme = Path::new(test_fs::ROOT).join("README.md");

        follow(&mut app, session(Some("ses_a")));
        follow(
            &mut app,
            Followed::Activity(vec![Activity {
                paths: vec![readme.clone()],
                write_kind: Some(agent_filetree_core::WriteKind::Modified),
                at: AT,
                ..test_fs::activity("call_1", Kind::Write, Phase::Succeeded)
            }]),
        );
        let row = readme_row(&mut app);
        assert!(row.ends_with(" E"), "{row:?}");

        follow(&mut app, session(Some("ses_b")));
        follow(
            &mut app,
            Followed::Activity(vec![Activity {
                session_id: "ses_b".into(),
                root_session_id: "ses_b".into(),
                paths: vec![readme],
                at: AT,
                ..test_fs::activity("call_2", Kind::Read, Phase::Succeeded)
            }]),
        );
        assert!(readme_row(&mut app).ends_with(" R"));

        follow(&mut app, session(Some("ses_a")));
        assert!(readme_row(&mut app).ends_with(" E"));
    }

    #[test]
    fn an_unlisted_kinds_badges_and_ghost_rows_stay_off_the_tree() {
        let write = |id: &str, name: &str, write_kind| Activity {
            paths: vec![Path::new(test_fs::ROOT).join(name)],
            write_kind: Some(write_kind),
            at: AT,
            ..test_fs::activity(id, Kind::Write, Phase::Succeeded)
        };

        for (config, shown) in [("", true), ("[activity]\nkinds = [\"read\"]\n", false)] {
            let mut app = app_with_config(test_fs::fixture(), config);
            let calls = Followed::Activity(vec![
                write("1", "README.md", agent_filetree_core::WriteKind::Modified),
                write("2", "gone.rs", agent_filetree_core::WriteKind::Deleted),
            ]);
            for followed in [session(Some("ses_a")), calls] {
                flow_for_event(
                    &mut app,
                    AppEvent::Followed(followed),
                    &test_fs::fixture_fs(),
                );
            }

            let row = readme_row(&mut app);
            assert_eq!(row.ends_with(" E"), shown, "{config:?}: {row:?}");
            let has_ghost = app
                .rows()
                .iter()
                .any(|row| app.tree().path(row.id).ends_with("gone.rs"));
            assert_eq!(has_ghost, shown, "{config:?}");
        }
    }

    #[test]
    fn a_file_read_and_then_edited_keeps_its_eye_where_only_reads_show() {
        use ratatui::buffer::Cell;

        let call = |id: &str, kind, write_kind| Activity {
            paths: ["README.md", "docs/config.md"]
                .map(|name| Path::new(test_fs::ROOT).join(name))
                .into(),
            write_kind,
            at: AT,
            ..test_fs::activity(id, kind, Phase::Succeeded)
        };
        let mut app = app_with_config(test_fs::fixture(), "[activity]\nkinds = [\"read\"]\n");
        let edited = Some(agent_filetree_core::WriteKind::Modified);
        let calls = vec![call("1", Kind::Read, None), call("2", Kind::Write, edited)];
        for followed in [session(Some("ses_a")), Followed::Activity(calls)] {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }

        let terminal = render_sized(&mut app, 64, 30);
        let buffer = terminal.backend().buffer();
        let rows: Vec<&[Cell]> = buffer.content.chunks(64).collect();
        let text_of = |row: &[Cell]| row.iter().map(Cell::symbol).collect::<String>();
        for name in [" README.md ", " docs "] {
            let row = rows
                .iter()
                .find(|row| text_of(row).contains(name) && !text_of(row).contains("->"))
                .unwrap();
            let text = text_of(row);

            assert!(text.trim_end().ends_with(" R"), "{text:?}");
            assert!(row.iter().all(|cell| cell.fg != Color::Yellow), "{text:?}");
        }
    }

    #[test]
    fn a_started_call_and_its_success_draw_one_line() {
        let mut app = typed("A");
        let events = [
            session(Some("ses_a")),
            read(Phase::Started),
            read(Phase::Succeeded),
        ];
        for followed in events {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }

        let terminal = render_at(&mut app, 64);

        assert_eq!(app.shown_family().unwrap().feed.len(), 1);
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_touch_reveals_its_file_and_lights_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app(test_fs::fixture());
        let touch = Followed::Activity(vec![Activity {
            paths: vec![Path::new(test_fs::ROOT).join("docs/config.md")],
            at: test_fs::NOW_MS - 500,
            ..test_fs::activity("call_1", Kind::Read, Phase::Started)
        }]);
        for followed in [session(Some("ses_a")), touch] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        render_at(&mut app, 64);

        app.advance(test_fs::now(), &fs);
        let terminal = render_at(&mut app, 64);

        insta::assert_snapshot!(terminal.backend());
        let buffer = terminal.backend().buffer();
        let width = usize::from(buffer.area.width);
        let row = buffer
            .content
            .chunks(width)
            .find(|line| {
                line.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
                    .contains("config.md")
            })
            .unwrap();
        assert!(
            row.iter()
                .any(|cell| cell.fg == theme::call_color(Some(agent_filetree_core::Badge::Read)))
        );
    }

    #[test]
    fn a_folder_the_agent_opens_lights_up_and_its_file_slides_out_of_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app(test_fs::fixture());
        app.set_shades(&van_helsing_shades());
        render_sized(&mut app, 60, 24);
        app.advance(test_fs::now(), &fs);
        let read = Followed::Activity(vec![Activity {
            paths: vec![Path::new(test_fs::ROOT).join("docs/config.md")],
            at: test_fs::NOW_MS,
            ..test_fs::activity("call_1", Kind::Read, Phase::Started)
        }]);
        for followed in [session(Some("ses_a")), read] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        // Where the file's name starts, and the colour of the folder's.
        let mut look = |ms| {
            let waited = Duration::from_millis(ms);
            app.advance(test_fs::now() + waited, &fs);
            let terminal = render_after(&mut app, (60, 24), waited);
            let start = |name: &str| {
                let rows = (0..24).map(|y| (y, row_text(&terminal, y)));
                let mut found = rows.filter_map(|(y, row)| Some((row.find(name)?, y)));
                found.next().unwrap()
            };
            let (x, y) = start("docs");
            let buffer = terminal.backend().buffer();
            (
                start("config.md").0,
                buffer[(u16::try_from(x).unwrap(), y)].fg,
            )
        };
        let [(first, lit), (last, at_rest)] = [look(0), look(400)];

        assert!(first < last, "{first} {last}");
        assert_ne!(lit, at_rest);
    }

    #[test]
    fn a_row_counts_a_running_call_with_the_shimmer_off() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config(test_fs::fixture(), "[shimmer]\nenabled = false\n");
        let touch = Followed::Activity(vec![Activity {
            paths: vec![Path::new(test_fs::ROOT).join("README.md")],
            at: test_fs::NOW_MS - 14_000,
            ..test_fs::activity("call_1", Kind::Read, Phase::Started)
        }]);
        for followed in [session(Some("ses_a")), touch] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        press(&mut app, "f");
        app.advance(test_fs::now(), &fs);

        let terminal = render_sized(&mut app, 40, 24);

        let rows: Vec<String> = (0..24).map(|y| row_text(&terminal, y)).collect();
        let readme = rows.iter().find(|row| row.contains(". README.md"));
        assert!(readme.is_some_and(|row| row.contains(" 14s")), "{rows:?}");
    }

    /// How the name of `file` looks `ms` after a commit of AGENTS.md and README.md.
    fn look_after_commit(file: &str, ms: u64) -> Vec<(Color, Modifier)> {
        let fs = test_fs::fixture_fs();
        let mut app = app(test_fs::fixture());
        let files = ["AGENTS.md", "README.md"];
        let commit = Followed::Activity(vec![Activity {
            git_action: Some(GitAction::Commit),
            paths: files.map(|file| Path::new(test_fs::ROOT).join(file)).into(),
            at: test_fs::NOW_MS - ms,
            ..test_fs::activity("call_1", Kind::Git, Phase::Succeeded)
        }]);
        for followed in [session(Some("ses_a")), commit] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        app.set_viewport(20);
        app.advance(test_fs::now(), &fs);

        let terminal = render_sized(&mut app, 40, 24);
        let row = (0..24).find(|&y| row_text(&terminal, y)[2..].starts_with(file));
        let buffer = terminal.backend().buffer();
        let name = 2..u16::try_from(file.len() + 2).unwrap();
        name.map(|x| &buffer[(x, row.unwrap())])
            .map(|cell| (cell.fg, cell.modifier))
            .collect()
    }

    #[test]
    fn a_commits_light_crosses_each_name_120_ms_after_the_one_above() {
        let resting = look_after_commit("README.md", 10_000);

        assert_eq!(look_after_commit("README.md", 300), resting);
        for ms in [400, 600, 800] {
            let above = look_after_commit("AGENTS.md", ms);
            assert_ne!(above, resting, "{ms} ms");
            assert_eq!(look_after_commit("README.md", ms + 120), above, "{ms} ms");
        }
    }

    fn git_push(phase: Phase, reason: Option<&str>) -> Followed {
        Followed::Activity(vec![Activity {
            git_action: Some(GitAction::Push),
            commands: vec!["git push origin main".into()],
            reason: reason.map(Into::into),
            at: AT,
            ..test_fs::activity("call_git", Kind::Git, phase)
        }])
    }

    fn session(id: Option<&str>) -> Followed {
        Followed::Target(Target {
            directory: PathBuf::from(test_fs::ROOT),
            session: id.map(|id| SessionIds {
                id: id.into(),
                root: id.into(),
            }),
            at: 0,
        })
    }

    /// The cells of row `y`, trailing blanks included.
    pub(super) fn row_text(terminal: &Terminal<TestBackend>, y: u16) -> String {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    /// Sends one event of `kind` over the cell of text at `column` and `row`.
    pub(super) fn mouse_at(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> Flow {
        pane_mouse_at(app, kind, column + MARGIN.horizontal, row)
    }

    /// Presses and releases the left button on the cell of text `at`, `millis` after the fixture's
    /// now.
    pub(super) fn click_at(app: &mut App, (column, row): (u16, u16), millis: u64) -> Flow {
        mouse::tests::click_at(app, (column + MARGIN.horizontal, row), millis)
    }

    /// Moves the pointer to the cell of text `at`, with no button held.
    pub(super) fn move_to(app: &mut App, (column, row): (u16, u16)) -> Flow {
        mouse_at(app, MouseEventKind::Moved, column, row)
    }

    /// Sends one event of `kind` over the pane's cell at `column` and `row`.
    fn pane_mouse_at(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> Flow {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        flow_for_mouse(app, event, &test_fs::fixture_fs(), test_fs::now())
    }

    /// How many cells of `terminal` draw their text or their fill in `colour`.
    fn cells_in(terminal: &Terminal<TestBackend>, colour: Color) -> usize {
        let cells = terminal.backend().buffer().content();
        cells
            .iter()
            .filter(|cell| cell.fg == colour || cell.bg == colour)
            .count()
    }

    #[test]
    fn a_palette_override_replaces_its_slot_in_every_cell() {
        let palette_config = "[theme.palette]\ncyan = \"#010203\"\nbright_black = \"#040506\"\n";
        let slots = [Color::Cyan, Color::DarkGray];
        let overrides = [Color::Rgb(1, 2, 3), Color::Rgb(4, 5, 6)];

        // The keys on the sheet are cyan.
        for (config, drawn, absent) in [("", slots, overrides), (palette_config, overrides, slots)]
        {
            let mut app = app_with_config(test_fs::fixture(), config);
            press(&mut app, "?");

            let terminal = render_at(&mut app, 84);

            for colour in drawn {
                assert!(cells_in(&terminal, colour) > 0, "no {colour:?}");
            }
            for colour in absent {
                assert_eq!(cells_in(&terminal, colour), 0, "{colour:?}");
            }
        }
    }

    #[test]
    fn the_cursor_lies_on_the_fainter_ground_while_the_pane_is_out_of_focus() {
        let fs = test_fs::fixture_fs();
        let mut app = typed("");
        app.set_shades(&van_helsing_shades());
        let cursor_row = |app: &mut App| {
            // The first letter of the name, past its icon and a blank.
            let cell = render_at(app, 84).backend().buffer()[(2, 1)].clone();
            (cell.bg, cell.modifier.contains(Modifier::BOLD))
        };
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));
        assert_eq!(cursor_row(&mut app), (band, true));

        for (event, flow, expected) in [
            (Event::FocusLost, Flow::Redraw, (hover, false)),
            (Event::FocusLost, Flow::Continue, (hover, false)),
            (Event::FocusGained, Flow::Redraw, (band, true)),
        ] {
            assert_eq!(flow_for_input(&mut app, &event, &fs), flow, "{event:?}");
            assert_eq!(cursor_row(&mut app), expected, "{event:?}");
        }
    }

    #[test]
    fn only_the_region_with_the_keys_has_its_cursor_on_the_band() {
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));
        let grounds = |app: &mut App, ground| -> Vec<u16> {
            let terminal = render_sized(app, 34, 24);
            let buffer = terminal.backend().buffer();
            (0..24).filter(|&y| buffer[(33, y)].bg == ground).collect()
        };
        let mut app = app_with_an_edit("A");
        app.set_shades(&van_helsing_shades());
        assert_eq!(grounds(&mut app, band), [3]);

        press(&mut app, "<C-w>j");
        assert_eq!(grounds(&mut app, hover), [3], "the tree's");
        assert_eq!(grounds(&mut app, band), [16], "the activity's");

        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), 20, 4);
        assert_eq!(grounds(&mut app, band), [4, 16], "a press in the tree");
    }

    #[test]
    fn the_row_under_the_pointer_lies_on_the_hover_ground() {
        let mut app = typed("");
        app.set_shades(&van_helsing_shades());
        render_at(&mut app, 84);

        let flow = mouse_at(&mut app, MouseEventKind::Moved, 30, 3);

        let terminal = render_at(&mut app, 84);
        let buffer = terminal.backend().buffer();
        let hovered: Vec<u16> = (0..buffer.area.height)
            .filter(|&y| buffer[(0, y)].bg == Color::Rgb(0x1c, 0x1d, 0x1f))
            .collect();
        assert_eq!((flow, hovered), (Flow::Redraw, vec![3]));
        assert_eq!(band_rows(&terminal, 0), [1], "the cursor keeps its band");
    }

    /// The first and last cells of row `y`, each as its symbol, its text colour, what it lies on and
    /// whether it is in reverse video.
    fn margins(terminal: &Terminal<TestBackend>, y: u16) -> [(String, Color, Color, bool); 2] {
        let buffer = terminal.backend().buffer();
        [0, buffer.area.width - 1].map(|x| {
            let cell = &buffer[(x, y)];
            let is_reversed = cell.modifier.contains(Modifier::REVERSED);
            (cell.symbol().to_owned(), cell.fg, cell.bg, is_reversed)
        })
    }

    /// The margins of a row on `ground`: a glyph fills the ground's part of the last cell, and the
    /// blank part of the first, which is in reverse video.
    fn part_margins(app: &App, ground: Color) -> [(String, Color, Color, bool); 2] {
        let glyphs = app.glyphs();
        [(glyphs.ground_start, true), (glyphs.ground_end, false)]
            .map(|(part, is_reversed)| (part.to_owned(), ground, Color::Reset, is_reversed))
    }

    #[test]
    fn a_ground_ends_three_quarters_of_a_cell_past_the_text_at_each_side() {
        let blank = (" ".to_owned(), Color::Reset, Color::Reset, false);
        let (hover, band) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x23, 0x24, 0x26));
        for glyphs in [GlyphSet::Nerd, GlyphSet::Plain] {
            let mut app = app_with_glyphs(test_fs::fixture(), glyphs, "");
            app.set_shades(&van_helsing_shades());
            render_pane(&mut app, 34, 12);
            mouse_at(&mut app, MouseEventKind::Moved, 20, 3);

            let terminal = render_pane(&mut app, 34, 12);

            assert_eq!(margins(&terminal, 1), part_margins(&app, band));
            assert_eq!(margins(&terminal, 2), [blank.clone(), blank.clone()]);
            assert_eq!(margins(&terminal, 3), part_margins(&app, hover));
        }
    }

    #[test]
    fn a_ground_fills_the_whole_margins_where_no_glyph_fills_a_part_of_one() {
        let mut app = typed("");
        let whole = |colour, is_reversed| (" ".to_owned(), Color::Reset, colour, is_reversed);

        let reversed = render_pane(&mut app, 34, 12);
        assert_eq!(
            margins(&reversed, 1),
            [(); 2].map(|()| whole(Color::Reset, true))
        );
        assert_eq!(
            margins(&reversed, 2),
            [(); 2].map(|()| whole(Color::Reset, false))
        );

        app.set_shades(&van_helsing_shades());
        let coloured = render_pane(&mut app, 34, 12);
        let band = Color::Rgb(0x23, 0x24, 0x26);
        assert_eq!(margins(&coloured, 1), [(); 2].map(|()| whole(band, false)));
    }

    #[test]
    fn a_lit_button_reaches_the_edge_of_its_row() {
        let menu = van_helsing_shades().on(Ground::Menu, Color::Reset);
        let menu = menu.unwrap().bg.unwrap();
        for (keys, row, is_row_lit) in [("", 3, true), ("G<CR>", 0, false)] {
            let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
            app.set_shades(&van_helsing_shades());
            press(&mut app, keys);
            render_pane(&mut app, 34, 12);
            locate(&mut app);
            render_pane(&mut app, 34, 12);

            pane_mouse_at(&mut app, MouseEventKind::Moved, 33, row);
            let terminal = render_pane(&mut app, 34, 12);

            let edge = ("▊".to_owned(), menu, Color::Reset, false);
            assert_eq!(margins(&terminal, row)[1], edge, "{keys}");
            assert_eq!(shapes(&app).contains(&round(row, row)), is_row_lit);
        }
    }

    #[test]
    fn a_margin_belongs_to_the_row_beside_it() {
        for (width, column) in [(34, 0), (34, 33), (120, 0)] {
            let mut app = typed("");
            render_pane(&mut app, width, 12);

            pane_mouse_at(&mut app, MouseEventKind::Moved, column, 3);

            assert_eq!(app.hovered_row(), Some(2), "column {column} of {width}");
        }
    }

    #[test]
    fn a_page_beside_the_tree_leaves_each_its_margins() {
        let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
        app.set_shades(&van_helsing_shades());
        render_pane(&mut app, 100, 12);
        press(&mut app, "7j<CR>");

        let terminal = render_pane(&mut app, 100, 12);

        let buffer = terminal.backend().buffer();
        let cursor = (0..12).find(|&y| buffer[(0, y)].symbol() == app.glyphs().ground_start);
        let y = cursor.expect("the cursor's row");
        assert_eq!(buffer[(39, y)].symbol(), "▊");
        assert_eq!(buffer[(40, y)].symbol(), app.glyphs().border.vertical_left);

        pane_mouse_at(&mut app, MouseEventKind::Moved, 39, y);
        assert_eq!(
            app.hovered_row(),
            Some(app.cursor()),
            "the tree's right margin"
        );
        assert_eq!(buffer[(99, y)].symbol(), app.glyphs().border.vertical_right);
    }

    /// A round ground from row `first` to row `last` of a pane 34 columns wide.
    pub(super) fn round(first: u16, last: u16) -> Rounded {
        Rounded::rows(Rect::new(1, first, 32, last + 1 - first), Ground::Plain)
    }

    /// The round ground of a menu's picked item on row `y` of the same pane.
    pub(super) fn pill(y: u16) -> Rounded {
        Rounded {
            sides: Sides::Flush,
            ..Rounded::rows(Rect::new(1, y, 32, 1), Ground::Menu)
        }
    }

    /// The round grounds of the last frame, without their room in the rows beside them.
    pub(super) fn shapes(app: &App) -> Vec<Rounded> {
        let bare = |ground: &Rounded| Rounded {
            above: None,
            below: None,
            ..*ground
        };
        app.rounded().iter().map(bare).collect()
    }

    /// What each round ground of the last frame draws in above it and below it.
    fn room(app: &App) -> Vec<[Option<theme::Rgb>; 2]> {
        let shades = app.shades();
        let colour = |(step, tint)| shades.colour(step, tint).expect("known colours");
        app.rounded()
            .iter()
            .map(|ground| [ground.above, ground.below].map(|layers| layers.map(colour)))
            .collect()
    }

    /// The fixture app in a pane 34 columns wide, drawn before `keys` and after.
    fn drawn(keys: &str) -> App {
        let mut app = typed("");
        app.set_shades(&van_helsing_shades());
        render_pane(&mut app, 34, 16);
        press(&mut app, keys);
        render_pane(&mut app, 34, 16);
        app
    }

    #[test]
    fn the_cursors_row_and_the_pointers_beside_it_are_round_each_on_its_own() {
        let mut app = drawn("");
        assert_eq!(shapes(&app), [round(1, 1)]);

        pane_mouse_at(&mut app, MouseEventKind::Moved, 20, 2);
        render_pane(&mut app, 34, 16);

        assert_eq!(shapes(&app), [round(1, 1), round(2, 2)]);
    }

    #[test]
    fn a_lit_row_has_room_above_and_below_unless_another_lit_row_is_there() {
        let mut app = drawn("");
        let [band, hover] =
            [Ground::Band, Ground::Hover].map(|ground| app.shades().colour(Ground::Plain, ground));
        assert_eq!(room(&app), [[band, band]]);

        for (pointed, expected) in [
            (2, [[band, None], [None, hover]]),
            (3, [[band, band], [hover, hover]]),
        ] {
            pane_mouse_at(&mut app, MouseEventKind::Moved, 20, pointed);
            render_pane(&mut app, 34, 16);
            assert_eq!(room(&app), expected, "the pointer on row {pointed}");
        }
    }

    #[test]
    fn an_open_menu_and_its_row_each_have_room_in_their_own_ground() {
        let mut app = drawn("m");
        render_pane_after(&mut app, (34, 16), Duration::from_secs(1));

        let [open, menu] =
            [Ground::Open, Ground::Menu].map(|ground| app.shades().colour(Ground::Plain, ground));
        assert_eq!(
            room(&app),
            [[open, menu], [None, None]],
            "the card, then the pill"
        );
    }

    #[test]
    fn a_row_keeps_its_ends_and_corners_in_every_frame_of_a_light() {
        // One starts at the pane's left edge, and the other reaches its right one too.
        let names = ["AGENTS.md", "a-file-name-longer-than-thirty-cells.txt"];
        for (name, shades, (keys, ground)) in names
            .into_iter()
            .flat_map(|name| [van_helsing_shades(), alucard_shades()].map(|shades| (name, shades)))
            .flat_map(|(name, shades)| {
                [("", Ground::Band), ("m", Ground::Open)].map(|menu| (name, shades, menu))
            })
        {
            let ground = Color::from(shades.colour(Ground::Plain, ground).unwrap());
            let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
            app.set_shades(&shades);
            let ends = part_margins(&app, ground);
            let touch = Followed::Activity(vec![Activity {
                paths: vec![Path::new(test_fs::ROOT).join(name)],
                at: test_fs::NOW_MS,
                ..test_fs::activity("call_1", Kind::Write, Phase::Started)
            }]);
            for followed in [session(Some("ses_a")), touch] {
                flow_for_event(
                    &mut app,
                    AppEvent::Followed(followed),
                    &test_fs::fixture_fs(),
                );
            }
            let terminal = render_pane(&mut app, 34, 16);
            let y = (0..16).find(|&y| row_text(&terminal, y).contains(&name[..9]));
            let y = y.expect("the file's row");
            press(&mut app, &format!("{}j{keys}", y - 2));

            for ms in (0..2_000).step_by(33) {
                let terminal = render_pane_after(&mut app, (34, 16), Duration::from_millis(ms));

                let context = format!("{name} on {ground:?} at {ms} ms");
                assert_eq!(margins(&terminal, y), ends, "{context}");
                let on_row = |shape: &&Rounded| shape.cells.contains((1, y).into());
                assert_eq!(app.rounded().iter().filter(on_row).count(), 1, "{context}");
            }
        }
    }

    #[test]
    fn marks_in_a_row_are_one_ground() {
        let app = drawn("vjvjvj");

        assert_eq!(shapes(&app), [round(1, 3), round(4, 4)]);
    }

    #[test]
    fn a_menu_over_marks_leaves_what_shows_of_them_round() {
        let app = drawn("vjvjvj2km");

        assert_eq!(shapes(&app), [round(1, 1), round(2, 3), pill(3)]);
    }

    #[test]
    fn a_peek_leaves_its_rows_ground_round_on_its_own() {
        let mut app = drawn("7jl");
        let job = app.take_preview_request().expect("a request");
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            content: Arc::new(Content::Text {
                lines: vec![Line::raw("one")],
                truncated: None,
            }),
        };
        flow_for_event(&mut app, AppEvent::Previewed(done), &test_fs::fixture_fs());

        render_pane(&mut app, 34, 16);

        assert_eq!(shapes(&app), [round(8, 8)]);
    }

    #[test]
    fn a_corner_is_round_only_where_a_ground_ends() {
        for (width, keys) in ["", "jm", "Gm", "vjvjvj2km", "?", "A<C-w>j"]
            .into_iter()
            .flat_map(|keys| [34, 90].map(|width| (width, keys)))
        {
            let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
            app.set_shades(&van_helsing_shades());
            render_pane(&mut app, width, 24);
            press(&mut app, keys);

            let terminal = render_pane(&mut app, width, 24);

            let buffer = terminal.backend().buffer();
            let parts = [app.glyphs().ground_start, app.glyphs().ground_end];
            assert!(!app.rounded().is_empty(), "{keys} at {width}");
            for cells in app.rounded().iter().map(|ground| ground.cells) {
                for y in [cells.y, cells.bottom() - 1] {
                    let ends = [cells.x - 1, cells.right()].map(|x| buffer[(x, y)].symbol());
                    assert_eq!(ends, parts, "{keys} at {width}: {cells:?}");
                }
            }
        }
    }

    #[test]
    fn a_pages_cursor_is_cut_from_its_own_lines_tint() {
        let mut app = app_with_an_edit("d");
        land_diff(&mut app, 3);
        app.set_shades(&van_helsing_shades());
        render_pane(&mut app, 34, 16);
        press(&mut app, "j");

        render_pane(&mut app, 34, 16);

        let [cursor] = app.rounded() else {
            panic!("{:?}", app.rounded())
        };
        assert_eq!((cursor.cells.height, cursor.outside), (1, Ground::Added));
        let layers = Some((Ground::Band, Ground::Added));
        assert_eq!([cursor.above, cursor.below], [layers; 2]);
    }

    #[test]
    fn a_palette_covers_the_round_grounds_under_it() {
        let app = drawn("?");

        assert_eq!(shapes(&app), [round(4, 4)], "the sheet's own cursor");
    }

    /// The app on `config` with the `g/` palette full of hits.
    fn app_with_full_hits(config: &str) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        press(&mut app, "g/x<CR>");
        let hit = Hit {
            path: Path::new(test_fs::ROOT).join("README.md"),
            line: NonZeroUsize::MIN,
            snippet: "x".to_owned(),
        };
        let grepped = Grepped {
            generation: app.take_grep_job().unwrap().generation,
            progress: Progress::Done(Ok(Hits {
                tool: Tool::Rg,
                hits: vec![hit; LIMIT],
                more: true,
            })),
        };
        flow_for_event(&mut app, AppEvent::Grepped(grepped), &test_fs::fixture_fs());
        app
    }

    /// The app on `config` with ten folders in the `zi` palette.
    fn app_with_ten_folders(config: &str) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        press(&mut app, "zi");
        let ranking = Ranking {
            root: app.root().to_path_buf(),
            folders: (0..10)
                .map(|n| Place {
                    path: PathBuf::from(format!("/work/{n}")),
                    kind: PlaceKind::Folder,
                    label: format!("/work/{n}"),
                })
                .collect(),
        };
        flow_for_event(&mut app, AppEvent::Ranked(ranking), &test_fs::fixture_fs());
        app
    }

    #[test]
    fn a_spaced_palette_scrolls_its_last_result_into_view() {
        let mut help = app_with_config(test_fs::fixture(), SPACING_ON);
        press(&mut help, "?G");
        let mut jump = app_with_ten_folders(SPACING_ON);
        press(&mut jump, &"<Down>".repeat(9));

        for (mut app, last) in [(help, " quit "), (jump, " 9  /work ")] {
            let terminal = render_sized(&mut app, 60, 12);

            let bottom_row = row_text(&terminal, 10);
            assert!(bottom_row.contains(last), "{bottom_row:?}");
        }
    }

    #[test]
    fn a_spaced_grep_palette_scrolls_its_last_hit_to_above_the_notice() {
        let mut app = app_with_full_hits(SPACING_ON);
        app.set_shades(&van_helsing_shades());
        press(&mut app, "G");

        let terminal = render_sized(&mut app, 60, 12);

        let bottom_row = row_text(&terminal, 10);
        assert!(bottom_row.contains("only the first"), "{bottom_row:?}");
        assert_eq!(band_rows(&terminal, 0), [9]);
    }

    #[test]
    fn a_spaced_grep_palette_four_rows_tall_shows_hits_above_its_notice() {
        let mut app = app_with_full_hits(SPACING_ON);

        // The header and the footer take the other two rows.
        let terminal = render_sized(&mut app, 60, 6);

        let rows = [2, 3, 4].map(|y| row_text(&terminal, y));
        assert!(rows[0].contains("README.md"), "{rows:?}");
        assert!(rows[1].starts_with("  1  x"), "{rows:?}");
        assert!(rows[2].contains("only the first"), "{rows:?}");
    }

    #[test]
    fn every_list_draws_in_a_pane_of_any_size() {
        let typed = |keys: &str| {
            let mut app = app_with_config(test_fs::fixture(), "");
            press(&mut app, keys);
            app
        };
        let draw_at_every_size = |mut app: App| {
            for width in [1, 2, 3, 5, 8, 13, 21, 34] {
                for height in 1..=8 {
                    render_sized(&mut app, width, height);
                }
            }
        };

        for keys in ["?", "/readme", "g/readme"] {
            draw_at_every_size(typed(keys));
        }
        draw_at_every_size(app_with_full_hits(""));
        draw_at_every_size(app_with_ten_folders(""));
    }

    #[test]
    fn a_spaced_palettes_results_start_under_its_second_blank_row() {
        for (mut app, first) in [
            (app_with_full_hits(SPACING_ON), "README.md"),
            (app_with_ten_folders(SPACING_ON), " 0  /work "),
        ] {
            let terminal = render_sized(&mut app, 60, 12);

            let blank = " ".repeat(60);
            assert_eq!([1, 3].map(|y| row_text(&terminal, y)), [&*blank, &*blank]);
            let first_row = row_text(&terminal, 4);
            assert!(first_row.contains(first), "{first_row:?}");
        }
    }

    #[test]
    fn a_palette_in_a_short_pane_leaves_the_header_and_takes_the_clicks_under_it() {
        type Open = fn() -> App;
        let palettes: [(&str, Open); 3] = [
            ("?", || typed("?")),
            ("g/", || app_with_full_hits("")),
            ("zi", || app_with_ten_folders("")),
        ];

        for (name, open) in palettes {
            for height in 2..=12 {
                let mut app = open();
                let header = |app: &mut App| row_text(&render_sized(app, 60, height), 0);

                assert_eq!(
                    header(&mut app),
                    header(&mut typed("")),
                    "{name} at {height}"
                );
                // The header and the footer leave a palette nothing in a shorter pane.
                if height < 3 {
                    continue;
                }
                let press = MouseEventKind::Down(MouseButton::Left);
                let flow = mouse_at(&mut app, press, 20, 1);
                assert_eq!(flow, Flow::Continue, "{name} at {height}");
            }
        }
    }

    /// Has the agent read `docs/config.md`, which opens the folders above it, then `README.md`.
    pub(super) fn auto_reveal(app: &mut App) {
        let fs = test_fs::fixture_fs();
        let read = |file: &str, at| Activity {
            paths: vec![Path::new(test_fs::ROOT).join(file)],
            at,
            ..test_fs::activity(file, Kind::Read, Phase::Succeeded)
        };
        let touches = Followed::Activity(vec![
            read("docs/config.md", test_fs::NOW_MS - 500),
            read("README.md", test_fs::NOW_MS - 400),
        ]);
        for followed in [session(Some("ses_a")), touches] {
            flow_for_event(app, AppEvent::Followed(followed), &fs);
        }
        app.advance(test_fs::now(), &fs);
    }

    /// The fixture app after a read that puts it in a repo on `head`. It tracks `origin/main` when
    /// it has counts.
    pub(super) fn in_repo(head: Head, ahead_behind: Option<(u64, u64)>, dirty: usize) -> App {
        let branch = Branch {
            head,
            upstream: ahead_behind.map(|_| "origin/main".into()),
            ahead_behind,
            dirty,
        };
        on_branch(branch, "")
    }

    /// The fixture app with `config`, after a read that puts it in a repo on `branch`.
    pub(super) fn on_branch(branch: Branch, config: &str) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        let read = GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: Some(Repo {
                branch,
                statuses: HashMap::from([(PathBuf::from("modified.rs"), GitStatus::Modified)]),
                line_counts: HashMap::from([(
                    PathBuf::from("modified.rs"),
                    LineCounts {
                        added: 12,
                        deleted: 3,
                    },
                )]),
                since: None,
                tracked_ignored: HashSet::new(),
            }),
        };
        flow_for_event(&mut app, AppEvent::GitRead(read), &test_fs::fixture_fs());
        app
    }

    /// Follows a session whose only call is a push.
    pub(super) fn follow_a_push(app: &mut App, phase: Phase, reason: Option<&str>) {
        for followed in [session(Some("ses_a")), git_push(phase, reason)] {
            flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
        }
    }

    /// An app with `config` whose tree is on a new root, `crates/core` of the fixture.
    fn on_a_new_root(config: &str) -> App {
        let mut app = app_with_config(test_fs::fixture(), config);
        app.set_shades(&van_helsing_shades());
        let core = Path::new(test_fs::ROOT).join("crates/core");
        let shown = AppEvent::Followed(test_fs::shows("ses_a", core));
        flow_for_event(&mut app, shown, &test_fs::fixture_fs());
        app
    }

    /// The colour of the first letter of each of the tree's two rows, `waited` after the tree first
    /// drew on its new root. The tree starts on row 2, under the header and the root's path.
    fn name_colours_after(app: &mut App, waited: Duration) -> [Color; 2] {
        let terminal = render_after(app, (30, 12), waited);
        [2, 3].map(|y| terminal.backend().buffer()[(2, y)].fg)
    }

    #[test]
    fn a_tree_on_a_new_root_comes_up_out_of_its_ground_from_the_top_down() {
        let mut app = on_a_new_root("");

        let [first, _] = name_colours_after(&mut app, Duration::ZERO);
        let [above, below] = name_colours_after(&mut app, theme::TREE_ARRIVES / 4);
        let at_rest = name_colours_after(&mut app, theme::TREE_ARRIVES);

        let brightness = |colour: Color| match colour {
            Color::Rgb(red, green, blue) => u16::from(red) + u16::from(green) + u16::from(blue),
            _ => u16::MAX,
        };
        assert!(brightness(first) < brightness(above), "{first} {above}");
        assert!(brightness(below) < brightness(above), "{below} {above}");
        assert_eq!(at_rest[1], Color::Reset);
    }

    #[test]
    fn a_new_root_asks_for_frames_only_while_its_tree_comes_up() {
        let after = |waited| test_fs::now() + waited;
        let known = van_helsing_shades();
        for (config, shades, animates) in [
            ("", known, true),
            ("[shimmer]\nenabled = false", known, false),
            // The terminal's colours are unknown.
            ("", Shades::default(), false),
        ] {
            let mut app = on_a_new_root(config);
            app.set_shades(&shades);
            render_sized(&mut app, 30, 12);

            let case = format!("{config:?}, animates: {animates}");
            let half_way = theme::TREE_ARRIVES / 2;
            assert_eq!(app.is_animating(after(half_way)), animates, "{case}");
            assert!(!app.is_animating(after(theme::TREE_ARRIVES)), "{case}");
        }
    }

    /// Terminals are sent every cell that changes between frames.
    #[test]
    fn a_new_tree_leaves_its_blank_cells_as_they_are() {
        let mut app = on_a_new_root("");

        let first = render_after(&mut app, (30, 12), Duration::ZERO);
        let at_rest = render_after(&mut app, (30, 12), theme::TREE_ARRIVES);

        let cells = |terminal: &Terminal<TestBackend>| terminal.backend().buffer().content.clone();
        for (first, at_rest) in cells(&first).iter().zip(&cells(&at_rest)) {
            if at_rest.symbol() == " " {
                assert_eq!(first, at_rest);
            }
        }
    }

    #[test]
    fn a_new_tree_draws_at_rest_while_motion_is_off() {
        let mut app = on_a_new_root("[shimmer]\nenabled = false");

        let first = name_colours_after(&mut app, Duration::ZERO);

        assert_eq!(first, name_colours_after(&mut app, theme::TREE_ARRIVES));
    }

    #[test]
    fn outside_a_repo_the_git_column_hides() {
        let mut app = app(test_fs::fixture());
        let read = GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: None,
        };
        flow_for_event(&mut app, AppEvent::GitRead(read), &test_fs::fixture_fs());

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }
}

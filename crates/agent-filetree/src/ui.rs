//! Rendering the companion's regions.

mod command;
mod corner;
mod excerpt;
mod feed;
mod footer;
mod grep;
mod ground;
mod header;
mod help;
mod inspect;
mod jump;
mod lanes;
mod look;
mod menu;
mod palette;
mod pointer;
mod preview_view;
mod search;
mod toggles;
mod tree_view;

pub(crate) use feed::shown_paths;
pub(crate) use tree_view::{ICON_WIDTH, indent};

use std::ffi::OsStr;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::preview::PreviewPosition;
use agent_filetree::theme::{Glyphs, Ground, SlotOverrides};
use agent_filetree_core::Family;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui_image::{FilterType, Resize, StatefulImage};

use crate::app::{App, ColourOutput, ColumnChoice, Region, Target};
use crate::ui::feed::{FeedView, LineContext};
use crate::ui::inspect::InspectView;
use crate::ui::preview_view::PreviewView;
use crate::ui::tree_view::TreeView;

/// The fewest rows a pane has for the blank ones that set the header and the feed apart.
const TALL: u16 = 24;

/// Draws every region of the companion; `now` dates the ages they show.
///
/// - The header (the project and its branch, or the toggles under the pointer), the tree (with its
///   git columns only in a repo and its badge column while a family shows), the activity feed while
///   it is open, and the footer (the help key and the counts, a notice or the name search, then the
///   corner). A pane of `TALL` rows sets the header and the feed apart with a blank row each.
/// - The preview beside or below the tree while it shows, a loaded picture drawn into its body;
///   inspect in the preview's place while it is open.
/// - During a look, all of the above but the preview in the tree's own column, and the preview over
///   the rest of the frame, with the agent's status under it.
/// - The keys sheet, the `g/` palette or the jump picker, when open, over everything between the
///   header and the footer, or the open menu beside its row.
/// - The header's hint, over whatever is on the row under it, while the pointer is on the header.
///
/// `[theme.palette]` replaces its slots' colours last, so nothing drawn escapes it.
///
/// Records the page sizes scrolling needs with `App::set_viewport`, `App::set_feed_viewport`,
/// `App::set_preview_viewport`, `App::set_inspect_viewport`, `App::set_help_viewport`,
/// `App::set_grep_viewport` and `App::set_jump_viewport`, the areas the wheel scrolls with
/// `App::set_areas`, and every row and control drawn with `App::place_target`, so a click and the
/// pointer know what they hit.
pub fn draw(frame: &mut Frame, app: &mut App, now: SystemTime) {
    let look = app.look_areas(frame.area());
    let pane = look.map_or(frame.area(), |look| look.tree);
    let is_tall = pane.height >= TALL;
    let [header, air, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(is_tall)),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(pane);
    let feed_rows = app
        .feed_rows(air.height + body.height)
        .min(body.height.saturating_sub(1));
    let [tree, feed] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(feed_rows)]).areas(body);

    app.clear_targets();
    header::draw(frame, app, header);

    let beside_tree = |app: &App| match look {
        Some(look) => [tree, look.preview],
        None => split(tree, app.preview_position()),
    };
    let (tree, preview) = if app.inspected().is_some() {
        let [tree, inspect] = beside_tree(app);
        draw_inspect(frame, app, inspect, now);
        (tree, Some(inspect))
    } else if app.is_preview_visible() && (look.is_some() || !app.is_look_across_window()) {
        let [tree, preview] = beside_tree(app);
        draw_preview(frame, app, preview);
        (tree, Some(preview))
    } else {
        // Also in the frame between a look's pane narrowing and the resize that closes the look.
        (tree, None)
    };

    app.set_viewport(usize::from(tree.height));
    app.set_areas(tree, preview);
    header::draw_folder(frame, app, air);
    draw_tree(frame, app, tree, now);
    draw_feed(frame, app, feed, now);
    if let Some(look) = look.filter(|_| app.is_look_open()) {
        look::draw_line(frame, app, look.line);
    }

    footer::draw(frame, app, footer, now);
    draw_palette(frame, app, air.union(body));
    menu::draw(frame, app, tree, body);

    if let Some((cells, ground)) = app.lit_key() {
        ground::lay_control(frame.buffer_mut(), cells, &app.shades(), ground);
    }

    // After the tree and the palettes, which may already have drawn on this row.
    if let Some(below) = air.rows().chain(body.rows()).next() {
        header::draw_hint(frame, app, below, now);
    }

    match app.colour_output() {
        ColourOutput::Colours => override_slots(frame.buffer_mut(), app.slot_overrides()),
        ColourOutput::None => drop_colours(frame.buffer_mut()),
    }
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
    palette.render(areas, frame.buffer_mut());
    for (cells, target) in targets {
        app.place_target(cells, target);
    }
}

fn line_context(app: &App, now: SystemTime) -> LineContext<'_> {
    LineContext {
        root: app.root(),
        glyphs: app.glyphs(),
        shades: app.shades(),
        now,
    }
}

/// Draws the tree in `area`, with the shown family's badges, shimmer and denied edits, and the
/// root's guard locks.
fn draw_tree(frame: &mut Frame, app: &App, area: Rect, now: SystemTime) {
    let family = app.shown_family();
    let badges = app.shown_badges();
    let cursor = app.shown_cursor();

    frame.render_widget(
        TreeView {
            tree: app.tree(),
            rows: app.rows(),
            offset: app.offset(),
            cursor,
            hovered: app.hovered_row(),
            glyphs: app.glyphs(),
            now,
            matcher: app.search().matcher(),
            marks: app.marks(),
            repo: app.repo(),
            badges: badges.as_deref(),
            denied: family.map(|family| &family.denied),
            turn_start: family.and_then(Family::turn_start),
            columns: app.columns(),
            says_age: app.allows(ColumnChoice::Modified),
            long_file_lines: app.long_file_lines(),
            guards: app.guards(),
            flash: app.flashed(now),
            touches: app.shown_touches(),
            ripples: app.is_shimmer_on(),
            cascades: app.cascades(),
            shades: app.shades(),
            cursor_ground: app.tree_cursor_ground(),
        },
        area,
    );

    if let Some(cells) = app.pressed_icon() {
        ground::lay(frame.buffer_mut(), cells, &app.shades(), Ground::Band);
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
            is_active: app.is_feed_active(),
            cursor: app.shown_feed_cursor(),
            hovered: app.hovered_feed_line(),
            is_rule_lit: app.is_feed_rule_lit(),
            cursor_ground: app.cursor_ground(),
        },
        area,
    );
}

/// How a picture fits the preview: shrunk to fit, never enlarged, smoothed.
const PICTURE_RESIZE: Resize = Resize::Fit(Some(FilterType::Triangle));

/// Draws the preview in `area` and a loaded picture into its body, recording the body's size
/// with `App::set_preview_viewport` and `App::set_preview_width`.
fn draw_preview(frame: &mut Frame, app: &mut App, area: Rect) {
    let body = preview_view::body(area);
    app.set_preview_viewport(usize::from(body.height));
    app.set_preview_width(body.width);

    let active = app.active_region() == Region::Preview;
    frame.render_widget(
        PreviewView {
            name: app
                .preview_path()
                .and_then(Path::file_name)
                .map_or_default(printable),
            content: app.preview_content(),
            drawing: app.preview_drawing(),
            offset: app.preview_offset(),
            cursor: active.then(|| app.preview_cursor()),
            glyphs: app.glyphs(),
            kind: app.preview_kind(),
            shades: app.shades(),
            cursor_ground: app.cursor_ground(),
        },
        area,
    );

    // Kitty sends a picture once, into its first cell; an overlay drawn over that cell would
    // swallow it, so the picture waits until no overlay is open. The header's hint covers only the
    // frame's top border.
    if !app.is_palette_shown()
        && let Some(image) = app.preview_image()
    {
        // ponytail: resize and encode run here, on the loop, over at most 1024×1024 pixels;
        // move them to ratatui-image's ThreadProtocol if a draw ever hitches.
        frame.render_stateful_widget(
            StatefulImage::default().resize(PICTURE_RESIZE),
            preview_view::body(area),
            image,
        );
    }
}

/// Draws inspect in `area`, when it is open, recording the width its diff is drawn to with
/// `App::set_preview_width` and the rows it scrolls over with `App::set_inspect_viewport`.
fn draw_inspect(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    let body = preview_view::body(area);
    app.set_preview_width(body.width);

    let (Some(line), Some(diff)) = (app.inspected(), app.inspect_diff()) else {
        return;
    };
    let context = line_context(app, now);
    let details = inspect::details(line, context, app.time_zone(), usize::from(body.width));
    let rows = inspect::row_count(&details, &inspect::under_rule(&diff, context));
    app.set_inspect_viewport(usize::from(body.height), rows);

    let (Some(line), Some(diff)) = (app.inspected(), app.inspect_diff()) else {
        return;
    };
    let view = InspectView {
        line,
        context: line_context(app, now),
        details,
        diff,
        offset: app.inspect_offset(),
    };
    frame.render_widget(view, area);
}

/// The narrowest tree region `Auto` puts the preview, or inspect in its place, beside rather
/// than below.
const BESIDE_MIN_WIDTH: u16 = 100;

/// Splits the tree's region into the tree and the preview's place, beside or below per
/// `position`.
fn split(area: Rect, position: PreviewPosition) -> [Rect; 2] {
    let beside = match position {
        PreviewPosition::Auto => area.width >= BESIDE_MIN_WIDTH,
        PreviewPosition::Beside => true,
        PreviewPosition::Below => false,
    };

    if beside {
        Layout::horizontal([Constraint::Percentage(40), Constraint::Fill(1)]).areas(area)
    } else {
        Layout::vertical([Constraint::Percentage(50), Constraint::Fill(1)]).areas(area)
    }
}

/// `text`, or its longest start that fits `room` columns with `ellipsis` after it.
pub(super) fn cut_end(text: &str, room: usize, ellipsis: &str) -> String {
    if Span::raw(text).width() <= room {
        return text.to_owned();
    }
    let Some(room) = room.checked_sub(Span::raw(ellipsis).width()) else {
        return String::new();
    };

    let end = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .take_while(|&end| Span::raw(&text[..end]).width() <= room)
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

fn saturate(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::tree::GitStatus;

    use agent_filetree::grep::{Grepped, Hit, Hits, LIMIT, Progress, Tool};
    use agent_filetree::keymap::KeySequence;
    use agent_filetree::preview::PreviewPosition;
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::theme::{self, GlyphSet, Shades, TerminalColours};
    use agent_filetree::tree::Tree;
    use agent_filetree_core::{Activity, GitAction, Kind, Phase};
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use agent_filetree::preview::{Content, Outcome, Picture, PreviewDone, PreviewKind};
    use image::{DynamicImage, Rgb, RgbImage};
    use ratatui::style::{Color, Modifier};
    use ratatui::text::Line;
    use ratatui_image::picker::{Picker, ProtocolType};

    use super::{draw, split};
    use agent_filetree::follow::{Followed, SessionIds, Target};

    use crate::app::{App, AppEvent, Flow, flow_for_event, flow_for_input, flow_for_mouse};
    use crate::test_fs::{self, MemFs};

    pub(super) fn render(app: &mut App) -> Terminal<TestBackend> {
        render_at(app, 40)
    }

    fn render_at(app: &mut App, width: u16) -> Terminal<TestBackend> {
        render_sized(app, width, 12)
    }

    pub(super) fn render_sized(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, test_fs::now()))
            .unwrap();
        terminal
    }

    pub(super) fn app_with_config(tree: Tree, text: &str) -> App {
        app_with_glyphs(tree, GlyphSet::Text, text)
    }

    pub(super) fn app_with_glyphs(tree: Tree, glyphs: GlyphSet, text: &str) -> App {
        App::new(tree, glyphs, test_fs::sections(text))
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

    /// The rows of `terminal` on [`van_helsing_shades`] at column `x`.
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
    fn the_preview_goes_beside_a_wide_tree_and_below_a_narrow_one() {
        let cases = [
            (
                PreviewPosition::Auto,
                99,
                [Rect::new(0, 0, 99, 10), Rect::new(0, 10, 99, 10)],
            ),
            (
                PreviewPosition::Auto,
                100,
                [Rect::new(0, 0, 40, 20), Rect::new(40, 0, 60, 20)],
            ),
            (
                PreviewPosition::Below,
                120,
                [Rect::new(0, 0, 120, 10), Rect::new(0, 10, 120, 10)],
            ),
            (
                PreviewPosition::Beside,
                40,
                [Rect::new(0, 0, 16, 20), Rect::new(16, 0, 24, 20)],
            ),
        ];

        for (position, width, expected) in cases {
            assert_eq!(
                split(Rect::new(0, 0, width, 20), position),
                expected,
                "{position:?} at {width}"
            );
        }
    }

    #[test]
    fn draws_the_preview_beside_the_tree() {
        let mut app = app(test_fs::fixture());
        let toggle = Event::Key(KeyEvent::new(KeyCode::Char('P'), KeyModifiers::NONE));
        flow_for_input(&mut app, &toggle, &MemFs::default());
        app.take_preview_request();

        let terminal = render_at(&mut app, 120);

        insta::assert_snapshot!(terminal.backend());
    }

    /// The fixture app following `ses_a`, whose feed holds one edit, after `keys`.
    pub(super) fn app_with_an_edit(keys: &str) -> App {
        let mut app = app(test_fs::fixture());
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
        press(&mut app, keys);
        app
    }

    #[test]
    fn draws_inspect_in_the_previews_place() {
        let mut app = app_with_an_edit("<C-w>j<Space>");

        let terminal = render_sized(&mut app, 100, 16);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn inspects_diff_draws_at_the_resized_width() {
        let mut app = app_with_an_edit("d<C-w>j<Space>");
        let job = app.take_preview_request().expect("a request");
        assert_eq!(job.path, Path::new(test_fs::ROOT).join("README.md"));

        // Beside the tree, inspect gets 60 % of the columns, two of them its border.
        render_sized(&mut app, 100, 16);
        assert_eq!(job.width.load(Ordering::Relaxed), 58);
        render_sized(&mut app, 200, 16);
        assert_eq!(job.width.load(Ordering::Relaxed), 118);
    }

    /// Lands a diff of `count` lines, `line 1` on, for the view that waits on one.
    fn land_diff(app: &mut App, count: usize) {
        let job = app.take_preview_request().expect("a request");
        let lines = (1..=count).map(|n| Line::from(format!("line {n}")));
        let done = PreviewDone {
            path: job.path,
            kind: job.kind,
            outcome: Outcome::Loaded(Arc::new(Content::Diff {
                lines: lines.collect(),
                truncated: false,
                pager_failed: None,
            })),
        };
        flow_for_event(app, AppEvent::Previewed(done), &test_fs::fixture_fs());
    }

    #[test]
    fn the_previews_cursor_row_is_on_the_band() {
        let mut app = app_with_an_edit("Pd");
        land_diff(&mut app, 3);
        press(&mut app, "<Tab>j");
        app.set_shades(van_helsing_shades());

        let terminal = render_sized(&mut app, 100, 16);

        // A column of the preview, beside the tree: its second line, under the border.
        assert_eq!(band_rows(&terminal, 60), [3]);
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

        for row in ["tool ", "agent ", "diff now", "line 1 ", "line 30 "] {
            assert!(screens.contains(row), "{row}");
        }
        let end = render_sized(&mut app, 80, 24).backend().to_string();
        assert!(end.contains("line 30 "), "{end}");
        assert!(!end.contains("more row"), "{end}");
    }

    #[test]
    fn the_wheel_over_inspect_scrolls_it_and_not_the_preview_it_hides() {
        let mut app = app_with_an_edit("Pd");
        land_diff(&mut app, 50);
        press(&mut app, "<C-w>j<Space>");
        land_diff(&mut app, 50);
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 80,
            row: 4,
            modifiers: KeyModifiers::NONE,
        };
        let turn_wheel = |app: &mut App| {
            render_sized(app, 100, 16);
            flow_for_mouse(app, wheel, &test_fs::fixture_fs(), test_fs::now())
        };

        assert_eq!(turn_wheel(&mut app), Flow::Redraw);
        assert_eq!((app.inspect_offset(), app.preview_offset()), (3, 0));

        press(&mut app, "<Esc>");
        assert_eq!(turn_wheel(&mut app), Flow::Redraw);
        assert_eq!(app.preview_offset(), 3);
    }

    /// Shows a 40×40 picture, red over blue, in the preview of `app` and draws it.
    fn render_two_tone_picture(app: &mut App) -> Terminal<TestBackend> {
        land_two_tone_picture(app, "");

        render_at(app, 120)
    }

    /// Previews a 40×40 red-over-blue picture, pressing `keys` while it decodes.
    fn land_two_tone_picture(app: &mut App, keys: &str) {
        let fs = test_fs::fixture_fs();
        press(app, "P7j");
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
            outcome: Outcome::Loaded(Arc::new(Content::Picture(picture))),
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
        render_at(&mut app, 120);

        press(&mut app, close);
        let terminal = render_at(&mut app, 120);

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
        assert!(row.starts_with('E'), "{row:?}");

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
        assert!(readme_row(&mut app).starts_with('R'));

        follow(&mut app, session(Some("ses_a")));
        assert!(readme_row(&mut app).starts_with('E'));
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
            assert_eq!(row.starts_with('E'), shown, "{config:?}: {row:?}");
            let has_ghost = app
                .rows()
                .iter()
                .any(|row| app.tree().path(row.id).ends_with("gone.rs"));
            assert_eq!(has_ghost, shown, "{config:?}");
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
                .any(|cell| cell.fg == theme::ripple_color(Some(agent_filetree_core::Badge::Read)))
        );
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
        app.set_viewport(8);
        app.advance(test_fs::now(), &fs);

        let terminal = render(&mut app);

        let rows: Vec<String> = (0..12).map(|y| row_text(&terminal, y)).collect();
        let readme = rows.iter().find(|row| row.contains(". README.md"));
        assert!(readme.is_some_and(|row| row.contains(" 14s")), "{rows:?}");
    }

    /// How the icon and name of `file` look `ms` after a commit of AGENTS.md and README.md.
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
        let row = (0..24).find(|&y| row_text(&terminal, y).starts_with(&format!("C {file}")));
        let buffer = terminal.backend().buffer();
        let width = u16::try_from(file.len() + 2).unwrap();
        (0..width)
            .map(|x| &buffer[(x, row.unwrap())])
            .map(|cell| (cell.fg, cell.modifier))
            .collect()
    }

    #[test]
    fn a_commits_light_crosses_each_name_120_ms_after_the_one_above() {
        let resting = look_after_commit("README.md", 10_000);

        assert_eq!(look_after_commit("README.md", 119), resting);
        for ms in [150, 500, 900] {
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

    pub(super) fn mouse_at(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> Flow {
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
        app.set_shades(van_helsing_shades());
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
        app.set_shades(van_helsing_shades());
        assert_eq!(grounds(&mut app, band), [2]);

        press(&mut app, "<C-w>j");
        assert_eq!(grounds(&mut app, hover), [2], "the tree's");
        assert_eq!(grounds(&mut app, band), [16], "the activity's");

        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), 20, 4);
        assert_eq!(grounds(&mut app, band), [4, 16], "a press in the tree");
    }

    #[test]
    fn the_row_under_the_pointer_lies_on_the_hover_ground() {
        let mut app = typed("");
        app.set_shades(van_helsing_shades());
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
        app.set_shades(van_helsing_shades());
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

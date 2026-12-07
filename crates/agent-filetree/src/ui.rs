//! Rendering the companion's regions.

mod feed;
mod grep;
mod help;
mod jump;
mod preview_view;
mod search;
mod tree_view;

pub use tree_view::diff_line;

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::num::NonZeroU16;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::config::Section;
use agent_filetree::git_status::{Branch, Head};
use agent_filetree::keymap::Keymap;
use agent_filetree::opencode::{ConnectionState, TESTED_VERSION};
use agent_filetree::preview::PreviewPosition;
use agent_filetree::theme::{self, Glyphs};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph};
use ratatui_image::{FilterType, Resize, StatefulImage};
use serde::Deserialize;

use crate::app::{self, App, MAX_MARKS, Notice, Region};
use crate::ui::feed::{FeedView, Focus};
use crate::ui::grep::GrepList;
use crate::ui::help::Help;
use crate::ui::preview_view::PreviewView;
use crate::ui::search::PromptLine;
use crate::ui::tree_view::TreeView;

/// `[feed]`: the activity feed's rows.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    pub height: NonZeroU16,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            height: const { NonZeroU16::new(5).expect("5 is nonzero") },
        }
    }
}

impl Section for Feed {
    const NAME: &'static str = "feed";
}

/// Draws the header, the branch row while the root is in a repo, the tree (with its git
/// columns only in a repo), activity feed (the shown family's calls, while the feed shows) and
/// footer (the `g/` or `/` line while a search is active, with the terminal cursor in its open
/// prompt, else the agent's last git command, else the key hint), the hits list below the tree
/// while it shows, and the jump picker then the help overlay over them when open; `now` dates
/// the tree's ages. Records the tree area's height with `App::set_viewport` and the feed's line
/// rows with `App::set_feed_viewport`, so scrolling knows the page size. Draws the preview
/// beside or below the tree when it shows, recording its height with
/// `App::set_preview_viewport`, and draws a loaded picture into the preview's body. Records the
/// tree area, less the list, and the preview's area with `App::set_areas`, so clicks and the
/// wheel know what they hit.
pub fn draw(frame: &mut Frame, app: &mut App, now: SystemTime) {
    let [header, branch, tree, feed, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(app.repo().is_some())),
        Constraint::Fill(1),
        Constraint::Length(if app.is_feed_shown() {
            app.feed_height().get()
        } else {
            0
        }),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, app, header);
    if let Some(repo) = app.repo() {
        frame.render_widget(branch_line(app.glyphs(), &repo.branch), branch);
    }

    let tree = if app.grep().is_list_open() {
        let [tree, list] =
            Layout::vertical([Constraint::Fill(1), Constraint::Percentage(40)]).areas(tree);
        draw_grep_list(frame, app, list);
        tree
    } else {
        tree
    };
    let (tree, preview) = if app.is_preview_visible() {
        let [tree, preview] = split(tree, app.preview_position());
        draw_preview(frame, app, preview);
        (tree, Some(preview))
    } else {
        (tree, None)
    };

    app.set_viewport(usize::from(tree.height));
    app.set_areas(tree, preview);
    frame.render_widget(
        TreeView {
            tree: app.tree(),
            rows: app.rows(),
            offset: app.offset(),
            cursor: app.cursor(),
            glyphs: app.glyphs(),
            now,
            matcher: app.search().matcher(),
            marks: app.marks(),
            repo: app.repo(),
        },
        tree,
    );
    draw_feed(frame, app, feed, now);

    let footer = match status_line(app.marks().len(), app.notice()) {
        Some(status) => {
            let width = u16::try_from(status.width()).unwrap_or(u16::MAX);
            let [left, right] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(footer);
            frame.render_widget(status.right_aligned(), right);
            left
        }
        None => footer,
    };
    let search_open = app.search().prompt().is_open();
    if app.grep().is_active() && !search_open {
        let line = PromptLine {
            sigil: "g/",
            prompt: app.grep().prompt(),
            status: grep::grep_status(app.grep(), app.glyphs()),
        };
        if let Some(cursor) = line.cursor(footer) {
            frame.set_cursor_position(cursor);
        }
        frame.render_widget(line, footer);
    } else if search_open || app.search().is_active() {
        let line = PromptLine {
            sigil: "/",
            prompt: app.search().prompt(),
            status: search::search_status(app.search(), app.glyphs()),
        };
        if let Some(cursor) = line.cursor(footer) {
            frame.set_cursor_position(cursor);
        }
        frame.render_widget(line, footer);
    } else {
        frame.render_widget(Paragraph::new(idle_footer(app, now, footer.width)), footer);
    }

    if let Some(jump) = app.jump() {
        frame.render_widget(
            jump::JumpPicker {
                jump,
                glyphs: app.glyphs(),
            },
            frame.area(),
        );
    }
    if app.is_help_open() {
        frame.render_widget(
            Help {
                keymap: app.keymap(),
                glyphs: app.glyphs(),
            },
            frame.area(),
        );
    }
}

/// The footer's left side with no prompt open: the agent's last git command, else the key
/// hint.
fn idle_footer(app: &App, now: SystemTime, width: u16) -> Line<'static> {
    let git = app.shown_family().and_then(|family| {
        feed::git_status(
            &family.feed,
            app.root(),
            app.glyphs(),
            now,
            usize::from(width),
        )
    });

    git.unwrap_or_else(|| key_hint(app.keymap()).into())
}

/// Draws the shown family's feed in `area`, or its empty state before any activity, recording
/// how many lines it shows with `App::set_feed_viewport`.
fn draw_feed(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    app.set_feed_viewport(usize::from(area.height.saturating_sub(1)));
    let none = VecDeque::new();
    let family = app.shown_family();
    frame.render_widget(
        FeedView {
            lines: family.map_or(&none, |family| &family.feed),
            root: app.root(),
            glyphs: app.glyphs(),
            now,
            truncated: family.is_some_and(|family| family.truncated),
            focus: app.is_feed_focused().then(|| Focus {
                offset: app.feed_offset(),
                cursor: app.feed_cursor(),
            }),
        },
        area,
    );
}

/// Draws the content search's hits list in `area`, recording how many hits it shows with
/// `App::set_grep_viewport`.
fn draw_grep_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(list) = app.grep().list() else {
        return;
    };
    let rows = grep::hit_rows(list, area);
    app.set_grep_viewport(rows);

    let Some(list) = app.grep().list() else {
        return;
    };
    let widget = GrepList {
        list,
        root: app.root(),
        glyphs: app.glyphs(),
    };
    frame.render_widget(widget, area);
}

/// How a picture fits the preview: shrunk to fit, never enlarged, smoothed.
const PICTURE_RESIZE: Resize = Resize::Fit(Some(FilterType::Triangle));

/// Draws the preview in `area` and a loaded picture into its body, recording the body's height
/// with `App::set_preview_viewport`.
fn draw_preview(frame: &mut Frame, app: &mut App, area: Rect) {
    app.set_preview_viewport(usize::from(preview_view::body(area).height));

    let active = app.active_region() == Region::Preview;
    frame.render_widget(
        PreviewView {
            name: app
                .preview_path()
                .and_then(Path::file_name)
                .map_or_default(printable),
            content: app.preview_content(),
            offset: app.preview_offset(),
            cursor: active.then(|| app.preview_cursor()),
            glyphs: app.glyphs(),
        },
        area,
    );

    // Kitty sends a picture once, into its first cell; an overlay drawn over that cell would
    // swallow it, so the picture waits until no overlay is open.
    if !app.is_help_open()
        && app.jump().is_none()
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

/// The narrowest tree region `Auto` puts the preview beside rather than below.
const BESIDE_MIN_WIDTH: u16 = 100;

/// Splits the tree's region into the tree and the preview, beside or below per `position`.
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

/// The root's name, then the session and connection right-aligned; those give way first when
/// the line is too narrow for both.
fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    // tests/it/lifecycle.rs waits for this name as its first-frame signal.
    let name = root_name(app.root());
    let labels = header_labels(app.glyphs(), app.session(), app.connection());

    let width = u16::try_from(labels.width()).unwrap_or(u16::MAX);
    let fits = usize::from(area.width) > Span::raw(name.as_str()).width() + labels.width();
    if fits && width > 0 {
        let [left, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(area);
        frame.render_widget(labels.right_aligned(), right);
        frame.render_widget(Paragraph::new(name), left);
    } else {
        frame.render_widget(Paragraph::new(name), area);
    }
}

/// The session's short id (or `no session`) and the connection state, muted; an untested
/// `OpenCode` version draws in the warning colour with `untested` after it. Empty, session
/// included, until the first connection state arrives.
fn header_labels(
    glyphs: &Glyphs,
    session: Option<&str>,
    connection: Option<&ConnectionState>,
) -> Line<'static> {
    let Some(connection) = connection else {
        return Line::default();
    };

    let session = session.map_or_else(|| "no session".to_owned(), short_id);
    let mut spans = vec![Span::styled(session, theme::MUTED), Span::raw("  ")];
    match connection {
        ConnectionState::Connected { version } => {
            let version = printable(OsStr::new(version));
            spans.push(Span::styled(
                format!("connected {} OpenCode ", glyphs.separator),
                theme::MUTED,
            ));
            if version == TESTED_VERSION {
                spans.push(Span::styled(version, theme::MUTED));
            } else {
                spans.push(Span::styled(format!("{version} untested"), theme::WARNING));
            }
        }
        ConnectionState::Reconnecting => {
            spans.push(Span::styled("reconnecting", theme::MUTED));
        }
        ConnectionState::NoService => {
            spans.push(Span::styled("no OpenCode service", theme::MUTED));
        }
    }

    Line::from(spans)
}

/// The branch name, or the detached marker and short commit; then commits ahead and behind
/// the upstream and the count of changed entries, each left out when zero.
fn branch_line(glyphs: &Glyphs, branch: &Branch) -> Line<'static> {
    let (mark, name) = match &branch.head {
        Head::Branch(name) => (glyphs.branch, name),
        Head::Detached(commit) => (glyphs.detached, commit),
    };
    let mut spans = vec![Span::styled(
        format!("{mark} {}", printable(OsStr::new(name))),
        theme::BRANCH,
    )];

    let (ahead, behind) = branch.ahead_behind.unwrap_or_default();
    for (glyph, count) in [(glyphs.ahead, ahead), (glyphs.behind, behind)] {
        if count > 0 {
            spans.push(Span::styled(format!(" {glyph}{count}"), theme::MUTED));
        }
    }
    if branch.dirty > 0 {
        spans.push(Span::styled(
            format!(" {} ", glyphs.separator),
            theme::MUTED,
        ));
        spans.push(Span::styled(
            format!("{} changed", branch.dirty),
            theme::BRANCH_DIRTY,
        ));
    }

    Line::from(spans)
}

/// A session id's last 8 characters, printable.
fn short_id(id: &str) -> String {
    let id = printable(OsStr::new(id));
    let skip = id.chars().count().saturating_sub(8);
    id.chars().skip(skip).collect()
}

/// The footer's right-hand status: the mark count, shaded like marked rows, then the notice;
/// `None` when there is neither.
fn status_line(marked: usize, notice: Option<Notice>) -> Option<Line<'static>> {
    let mut spans = Vec::new();
    if marked > 0 {
        spans.push(Span::styled(format!(" {marked} marked "), theme::MARKED));
    }
    match notice {
        Some(Notice::MarkLimit) => spans.push(Span::styled(
            format!(" at most {MAX_MARKS} marks"),
            theme::ERROR,
        )),
        Some(Notice::Copied(1)) => spans.push(Span::styled(" copied 1 path", theme::MUTED)),
        Some(Notice::Copied(n)) => {
            spans.push(Span::styled(format!(" copied {n} paths"), theme::MUTED));
        }
        None => {}
    }

    (!spans.is_empty()).then(|| Line::from(spans))
}

/// The help and quit actions' first keys and names, leaving out one with no key.
fn key_hint(keymap: &Keymap) -> String {
    [&app::HELP, &app::QUIT]
        .into_iter()
        .filter_map(|action| {
            let key = keymap.keys(action).first()?;
            Some(format!("{key} {}", action.name))
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// The root's final component (the whole path for `/`), printable.
fn root_name(root: &Path) -> String {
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

/// A `width` x `height` box centred in `area` and clipped to it.
fn overlay_area(area: Rect, width: usize, height: usize) -> Rect {
    area.centered(
        Constraint::Length(saturate(width)),
        Constraint::Length(saturate(height)),
    )
}

/// The overlays' bordered frame: `title` on top, `hint` right-aligned at the bottom.
fn overlay_block<'a>(glyphs: &Glyphs, title: &'a str, hint: &'a str) -> Block<'a> {
    Block::bordered()
        .border_set(glyphs.border)
        .border_style(theme::MUTED)
        .padding(Padding::horizontal(1))
        .title(title)
        .title_bottom(Line::from(hint).right_aligned())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::tree::GitStatus;

    use agent_filetree::config::Config;
    use agent_filetree::keymap::{KeySequence, Keymap};
    use agent_filetree::launch::Editor;
    use agent_filetree::preview::{Preview, PreviewPosition};
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::tree::{SortOrder, Tree};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    use std::sync::Arc;

    use agent_filetree::preview::{Content, Picture, PreviewDone};
    use image::{DynamicImage, Rgb, RgbImage};
    use ratatui::style::Color;
    use ratatui_image::picker::{Picker, ProtocolType};

    use super::{
        ConnectionState, Feed, TESTED_VERSION, draw, header_labels, root_name, split, status_line,
        theme,
    };
    use agent_filetree::opencode::{Followed, SessionIds, Target};

    use crate::app::{App, AppEvent, Notice, Sections, actions, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs};

    pub(super) fn render(app: &mut App) -> Terminal<TestBackend> {
        render_at(app, 40)
    }

    fn render_at(app: &mut App, width: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, test_fs::now()))
            .unwrap();
        terminal
    }

    pub(super) fn app_with_config(tree: Tree, text: &str) -> App {
        let keymap = Keymap::load(&mut Config::new(text), &actions()).unwrap();
        App::new(
            tree,
            GlyphSet::Text,
            Sections {
                keymap,
                feed: Feed::default(),
                preview: Preview::default(),
                editor: Editor::default(),
            },
        )
    }

    pub(super) fn press(app: &mut App, keys: &str) {
        let sequence: KeySequence = keys.parse().unwrap();
        for key in sequence.events() {
            flow_for_input(app, &Event::Key(key), &test_fs::fixture_fs());
        }
    }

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
    fn draws_the_four_regions() {
        let terminal = render(&mut app(test_fs::fixture()));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_mark_count_and_a_notice_in_the_footer() {
        let fs = test_fs::flat_fs(101);
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
        let mut app = app(tree);
        for code in "V100J".chars().map(KeyCode::Char) {
            flow_for_input(
                &mut app,
                &Event::Key(KeyEvent::new(code, KeyModifiers::NONE)),
                &fs,
            );
        }

        let terminal = render_at(&mut app, 48);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn the_footer_counts_the_paths_a_yank_copied() {
        let text = |n| status_line(0, Some(Notice::Copied(n))).unwrap().to_string();

        assert_eq!(text(1).trim(), "copied 1 path");
        assert_eq!(text(3).trim(), "copied 3 paths");
    }

    #[test]
    fn drawing_sizes_the_scroll_to_the_tree_area() {
        let mut app = app(test_fs::fixture());
        let go_to_bottom = Event::Key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));

        render(&mut app);
        flow_for_input(&mut app, &go_to_bottom, &MemFs::default());

        // 12 rows less the header, the default 5-row feed and the footer.
        assert_eq!(app.offset(), app.rows().len() - 5);
    }

    #[test]
    fn footer_shows_the_remapped_quit_key() {
        let terminal = render(&mut app_with_config(
            test_fs::fixture(),
            "[keymap]\nquit = [\"x\"]\n",
        ));

        let text = terminal.backend().to_string();
        assert!(text.contains("x quit"), "{text}");
        assert!(!text.contains("q quit"), "{text}");
    }

    #[test]
    fn footer_leaves_out_an_unbound_help_key() {
        let terminal = render(&mut app_with_config(
            test_fs::fixture(),
            "[keymap]\nhelp = []\n",
        ));

        let footer = terminal.backend().to_string();
        let footer = footer.lines().last().unwrap();
        assert!(footer.contains("q quit"), "{footer}");
        assert!(!footer.contains("help"), "{footer}");
    }

    #[test]
    fn header_drops_control_characters_from_the_root_name() {
        let root = PathBuf::from("/work/evil\u{1b}[2Jname");
        let tree = Tree::new(&root, SortOrder::default(), &MemFs::default()).unwrap();

        let terminal = render(&mut app(tree));

        let text = terminal.backend().to_string();
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(text.contains("evil[2Jname"), "{text}");
    }

    /// The fixture app after `events`, drawn 64 columns wide.
    fn render_followed(events: Vec<Followed>) -> Terminal<TestBackend> {
        let mut app = app(test_fs::fixture());
        for followed in events {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }
        render_at(&mut app, 64)
    }

    fn read(phase: agent_filetree_core::Phase) -> Followed {
        Followed::Activity(vec![agent_filetree_core::Activity {
            agent: agent_filetree_core::Agent::Opencode,
            session_id: "ses_a".into(),
            root_session_id: "ses_a".into(),
            parent_session_id: None,
            agent_id: None,
            agent_type: None,
            call_id: "call_1".into(),
            tool: "read".into(),
            kind: agent_filetree_core::Kind::Read,
            write_kind: None,
            git_action: None,
            commit: None,
            paths: vec![Path::new(test_fs::ROOT).join("README.md")],
            location: PathBuf::from(test_fs::ROOT),
            commands: Vec::new(),
            phase,
            reason: None,
            error: None,
            truncated: None,
            at: 1_699_999_880_000,
        }])
    }

    #[test]
    fn a_started_call_and_its_success_draw_one_line() {
        let mut app = app(test_fs::fixture());
        let events = [
            session(Some("ses_a")),
            read(agent_filetree_core::Phase::Started),
            read(agent_filetree_core::Phase::Succeeded),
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

    fn git(phase: agent_filetree_core::Phase, reason: Option<&str>) -> Followed {
        let Followed::Activity(mut calls) = read(phase) else {
            unreachable!("read is an Activity");
        };
        let call = &mut calls[0];
        call.call_id = "call_git".into();
        call.tool = "bash".into();
        call.kind = agent_filetree_core::Kind::Git;
        call.git_action = Some(agent_filetree_core::GitAction::Push);
        call.paths = Vec::new();
        call.commands = vec!["git push origin main".into()];
        call.reason = reason.map(Into::into);
        Followed::Activity(calls)
    }

    #[test]
    fn footer_shows_the_last_git_command() {
        let terminal = render_followed(vec![
            session(Some("ses_a")),
            git(agent_filetree_core::Phase::Succeeded, None),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn footer_shows_a_denied_git_command_with_its_reason() {
        let terminal = render_followed(vec![
            session(Some("ses_a")),
            git(
                agent_filetree_core::Phase::Denied,
                Some("pushes need approval"),
            ),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_prompt_line_takes_the_footer_from_the_git_status() {
        let mut app = app(test_fs::fixture());
        let fs = test_fs::fixture_fs();
        for followed in [
            session(Some("ses_a")),
            git(agent_filetree_core::Phase::Succeeded, None),
        ] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        flow_for_input(
            &mut app,
            &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
            &fs,
        );

        let terminal = render_at(&mut app, 64);

        let text = terminal.backend().to_string();
        let footer = text.lines().last().unwrap();
        assert!(footer.starts_with("\"/"), "{footer}");
        assert!(!footer.contains("git push"), "{footer}");
    }

    fn connected(version: &str) -> Followed {
        Followed::Connection(ConnectionState::Connected {
            version: version.into(),
        })
    }

    fn session(id: Option<&str>) -> Followed {
        Followed::Target(Target {
            directory: PathBuf::from(test_fs::ROOT),
            session: id.map(|id| SessionIds {
                id: id.into(),
                root: id.into(),
            }),
        })
    }

    #[test]
    fn header_shows_connected_and_the_session() {
        let terminal = render_followed(vec![
            connected(TESTED_VERSION),
            session(Some("ses_0123456789abcdef")),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn header_warns_about_an_untested_version() {
        let terminal = render_followed(vec![connected("2.5.0"), session(Some("ses_abc"))]);

        let warned = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .any(|cell| cell.symbol() == "5" && cell.style().fg == theme::WARNING.fg);
        assert!(warned);
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn header_shows_reconnecting() {
        let terminal = render_followed(vec![
            Followed::Connection(ConnectionState::Reconnecting),
            session(Some("ses_0123456789abcdef")),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn header_shows_no_service_and_no_session() {
        let terminal = render_followed(vec![
            Followed::Connection(ConnectionState::NoService),
            session(None),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_narrow_header_keeps_only_the_root_name() {
        let mut app = app(test_fs::fixture());
        flow_for_event(
            &mut app,
            AppEvent::Followed(connected(TESTED_VERSION)),
            &test_fs::fixture_fs(),
        );

        let terminal = render_at(&mut app, 40);

        let text = terminal.backend().to_string();
        let header = text.lines().next().unwrap();
        assert_eq!(header.trim_matches('"').trim_end(), "agent-filetree");
    }

    #[test]
    fn a_narrow_header_keeps_a_wide_root_name_whole() {
        let root = PathBuf::from("/work/日本語のプロジェクト名前です");
        let tree = Tree::new(&root, SortOrder::default(), &MemFs::default()).unwrap();
        let mut app = app(tree);
        flow_for_event(
            &mut app,
            AppEvent::Followed(connected(TESTED_VERSION)),
            &test_fs::fixture_fs(),
        );

        let terminal = render_at(&mut app, 64);

        let text = terminal.backend().to_string();
        let header = text.lines().next().unwrap();
        assert!(header.contains("で"), "{header}");
        assert!(!header.contains("connected"), "{header}");
    }

    #[test]
    fn the_header_separator_comes_from_the_glyph_set() {
        let connection = ConnectionState::Connected {
            version: TESTED_VERSION.into(),
        };
        let separator = |set: GlyphSet| {
            header_labels(set.glyphs(), None, Some(&connection))
                .spans
                .iter()
                .map(|span| span.content.to_string())
                .collect::<String>()
                .contains(&format!("connected {} OpenCode", set.glyphs().separator))
        };

        assert_eq!(GlyphSet::Text.glyphs().separator, "-");
        assert_eq!(GlyphSet::Plain.glyphs().separator, "\u{b7}");
        assert!(
            [GlyphSet::Nerd, GlyphSet::Plain, GlyphSet::Text]
                .into_iter()
                .all(separator)
        );
    }

    #[test]
    fn root_name_drops_c0_and_c1_control_characters() {
        assert_eq!(
            root_name(Path::new("/work/evil\u{1b}[2Jname")),
            "evil[2Jname"
        );
        assert_eq!(root_name(Path::new("/work/evil\u{9b}2Jname")), "evil2Jname");
    }

    /// The fixture app after a read that puts it in a repo on `head`.
    fn in_repo(head: Head, ahead_behind: Option<(u64, u64)>, dirty: usize) -> App {
        let mut app = app(test_fs::fixture());
        let read = GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: Some(Repo {
                branch: Branch {
                    head,
                    ahead_behind,
                    dirty,
                },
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

    #[test]
    fn branch_row_shows_ahead_behind_and_the_dirty_count() {
        let mut app = in_repo(Head::Branch("main".into()), Some((2, 1)), 3);

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    #[test]
    fn branch_row_shows_a_detached_head() {
        let mut app = in_repo(Head::Detached("1a2b3c4".into()), None, 0);

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    #[test]
    fn branch_row_shows_a_clean_branch_without_an_upstream() {
        let mut app = in_repo(Head::Branch("feature/x\u{1b}[2J".into()), None, 0);

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    #[test]
    fn outside_a_repo_the_branch_row_and_git_column_hide() {
        let mut app = app(test_fs::fixture());
        let read = GitRead {
            root: PathBuf::from(test_fs::ROOT),
            repo: None,
        };
        flow_for_event(&mut app, AppEvent::GitRead(read), &test_fs::fixture_fs());

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    #[test]
    fn root_name_of_the_filesystem_root_is_a_slash() {
        assert_eq!(root_name(Path::new("/")), "/");
    }
}

//! Rendering the companion's regions.

mod excerpt;
mod feed;
mod grep;
mod ground;
mod help;
mod inspect;
mod jump;
mod lanes;
mod menu;
mod palette;
mod pointer;
mod preview_view;
mod search;
mod toggles;
mod tree_view;

pub(crate) use feed::shown_paths;
pub use tree_view::diff_line;

use std::ffi::OsStr;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::follow::ConnectionState;
use agent_filetree::git_status::{Branch, Head};
use agent_filetree::guards::{Change, GuardError};
use agent_filetree::keymap::Keymap;
use agent_filetree::opencode::{ContextError, TESTED_VERSION};
use agent_filetree::pane_paste::PasteError;
use agent_filetree::preview::PreviewPosition;
use agent_filetree::theme::{self, Glyphs, Ground, SlotOverrides};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui_image::{FilterType, Resize, StatefulImage};

use crate::app::{self, App, MAX_MARKS, Notice, Region, Target};
use crate::ui::feed::{FeedCursor, FeedView, LineContext};
use crate::ui::inspect::InspectView;
use crate::ui::preview_view::PreviewView;
use crate::ui::search::PromptLine;
use crate::ui::tree_view::TreeView;

/// Draws every region of the companion; `now` dates the ages they show.
///
/// - The title row (the root's name, the toggles, then the session and connection), the branch row
///   while the root is in a repo (ending with the agent's last git call), the tree (with its git
///   columns only in a repo and its badge column while a family shows), the activity feed (the
///   shown family's calls, while the feed shows) and the footer: the `/` line while a name search
///   is active, with the terminal cursor in its open prompt, else the key hint, if it is on.
/// - The preview beside or below the tree while it shows, a loaded picture drawn into its body;
///   inspect in the preview's place while it is open.
/// - The keys sheet, the `g/` palette or the jump picker, when open, over everything between the
///   branch row and the footer, or the open menu beside its row.
/// - The hovered toggle's tip, over whatever is on the row under the title row.
///
/// `[theme.palette]` replaces its slots' colours last, so nothing drawn escapes it.
///
/// Records the page sizes scrolling needs with `App::set_viewport`, `App::set_feed_viewport`,
/// `App::set_preview_viewport`, `App::set_inspect_viewport`, `App::set_help_viewport`,
/// `App::set_grep_viewport` and `App::set_jump_viewport`, the areas the wheel scrolls with
/// `App::set_areas`, and every row and control drawn with `App::place_target`, so a click and the
/// pointer know what they hit.
pub fn draw(frame: &mut Frame, app: &mut App, now: SystemTime) {
    let [title_row, branch, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(app.repo().is_some())),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let [tree, feed] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(app.feed_rows(body.height)),
    ])
    .areas(body);

    app.clear_targets();
    draw_title_row(frame, app, title_row);
    draw_branch_row(frame, app, branch, now);

    let (tree, preview) = if app.inspected().is_some() {
        let [tree, inspect] = split(tree, app.preview_position());
        draw_inspect(frame, app, inspect, now);
        (tree, Some(inspect))
    } else if app.is_preview_visible() {
        let [tree, preview] = split(tree, app.preview_position());
        draw_preview(frame, app, preview);
        (tree, Some(preview))
    } else {
        (tree, None)
    };

    app.set_viewport(usize::from(tree.height));
    app.set_areas(tree, preview);
    draw_tree(frame, app, tree, now);
    draw_feed(frame, app, feed, now);

    // A `/` prompt shows only while the user types a search, and a notice answers their last key.
    let is_pointing = app.notice().is_none()
        && !app.search().is_active()
        && !app.is_help_open()
        && pointer::draw(frame, app, right_of_hint(footer), now);
    let status = help::footer(app)
        .filter(|_| app.notice().is_none())
        .or_else(|| status_line(Counts::of(app), app.notice()));
    let footer = match status.filter(|_| !is_pointing) {
        Some(status) => {
            let width = u16::try_from(status.width()).unwrap_or(u16::MAX);
            let [left, right] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(width)]).areas(footer);
            frame.render_widget(status.right_aligned(), right);
            left
        }
        None => footer,
    };
    if app.search().is_active() {
        let line = PromptLine {
            sigil: "/",
            hint: Span::raw(""),
            prompt: app.search().prompt(),
            status: search::search_status(app),
        };
        if let Some(cursor) = line.cursor(footer) {
            frame.set_cursor_position(cursor);
        }
        let targets = line.targets(footer);
        frame.render_widget(line, footer);
        for (cells, target) in targets {
            app.place_target(cells, target);
        }
    } else if app.is_key_hint_shown() {
        frame.render_widget(Paragraph::new(key_hint(app.keymap())), footer);
    }

    draw_palette(frame, app, body);
    menu::draw(frame, app, tree, body);

    if let Some((cells, ground)) = app.lit_key() {
        ground::lay(frame.buffer_mut(), cells, &app.shades(), ground);
    }

    // After the tree and the palettes, because outside a repo they have already drawn on this row.
    if let Some(row) = branch.rows().chain(body.rows()).next() {
        toggles::draw_tip(frame, app, row);
    }

    override_slots(frame.buffer_mut(), app.slot_overrides());
}

/// The footer past its key hint and the blanks after it.
fn right_of_hint(footer: Rect) -> Rect {
    let [_, right] = Layout::horizontal([Constraint::Length(3), Constraint::Fill(1)]).areas(footer);
    right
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

/// Draws the open palette over `area`, `?`, else `g/`, else the jump picker, with the terminal
/// cursor in its focused filter line, recording how many results each shows with
/// `App::set_help_viewport`, `App::set_grep_viewport` and `App::set_jump_viewport`.
fn draw_palette(frame: &mut Frame, app: &mut App, area: Rect) {
    let areas = palette::areas(area, app.palette_gap());
    let list_rows = usize::from(areas.list.height);
    app.set_help_viewport(list_rows);
    app.set_grep_viewport(grep::hit_rows(app, areas.list));
    app.set_jump_viewport(list_rows);

    let items = app.palette_items();
    if app.is_list_shown() {
        app.cover_targets(area);
    }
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
        now,
    }
}

/// Draws the tree in `area`, with the shown family's badges and shimmer, the root's guard locks and
/// any denied edit's flash.
fn draw_tree(frame: &mut Frame, app: &App, area: Rect, now: SystemTime) {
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
            columns: app.columns(),
            long_file_lines: app.long_file_lines(),
            guards: app.guards(),
            flash: app.flashed(now),
            touches: app.touches(),
            shades: app.shades(),
            cursor_ground: app.cursor_ground(),
        },
        area,
    );

    if let Some(cells) = app.pressed_icon() {
        ground::lay(frame.buffer_mut(), cells, &app.shades(), Ground::Band);
    }
}

/// Draws the shown family's feed in `area`, or its empty state when no line shows, recording how
/// many lines it shows with `App::set_feed_viewport`.
fn draw_feed(frame: &mut Frame, app: &mut App, area: Rect, now: SystemTime) {
    app.set_feed_viewport(usize::from(area.height.saturating_sub(1)));
    frame.render_widget(
        FeedView {
            family: app.shown_family(),
            filter: app.feed_filter(),
            context: line_context(app, now),
            cursor: app.is_feed_active().then(|| FeedCursor {
                offset: app.feed_offset(),
                cursor: app.feed_cursor(),
            }),
            shades: app.shades(),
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
    // swallow it, so the picture waits until no overlay is open. The hovered toggle's tip covers
    // only the frame's top border.
    if !app.is_palette_open()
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
    let rows = inspect::row_count(&details, &inspect::under_rule(&diff, context.glyphs));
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

/// The blank cells between the root's name and the toggles.
const TOGGLE_GAP: u16 = 2;

/// The root's name, the toggles, then the session and connection right-aligned; those are left
/// out whole when they don't fit, and then the name is cut to keep the toggles. The hovered toggle
/// is marked as a cursor row is. Places the toggles with `App::place_toggles`.
fn draw_title_row(frame: &mut Frame, app: &mut App, area: Rect) {
    // tests/it/lifecycle.rs waits for this name as its first-frame signal.
    let name = Span::raw(root_name(app.root()));
    let strip = toggles::strip(app);
    let strip_width = saturate(strip.width());
    let name_room = area.width.saturating_sub(TOGGLE_GAP + strip_width);
    let [name_area, _, strip_area, labels_area] = Layout::horizontal([
        Constraint::Length(saturate(name.width()).min(name_room)),
        Constraint::Length(TOGGLE_GAP),
        Constraint::Length(strip_width),
        Constraint::Fill(1),
    ])
    .areas(area);

    draw_cut(frame, name, app.glyphs(), name_area);

    frame.render_widget(strip, strip_area);
    app.place_toggles(strip_area);

    let labels = title_row_labels(app.glyphs(), app.session(), app.connection());
    if labels.width() <= usize::from(labels_area.width) {
        frame.render_widget(labels.right_aligned(), labels_area);
    }

    if let Some((_, cells)) = app.hovered_toggle() {
        ground::lay(frame.buffer_mut(), cells, &app.shades(), Ground::Band);
    }
}

/// Draws `text` in `area`, its last cell the ellipsis when the text is too wide.
fn draw_cut(frame: &mut Frame, text: Span, glyphs: &Glyphs, area: Rect) {
    if text.width() <= usize::from(area.width) {
        frame.render_widget(text, area);
        return;
    }

    // One cell short, so the ellipsis never covers half of a two-cell character.
    let [cut_text_area, ellipsis_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    frame.render_widget(text, cut_text_area);
    frame.render_widget(glyphs.ellipsis, ellipsis_area);
}

/// The session's short id (or `no session`) and the followed agent's connection state,
/// muted; an untested `OpenCode` version draws in the warning colour with `untested` after
/// it. Empty, session included, until the first connection state arrives.
fn title_row_labels(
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
        ConnectionState::Tailing => {
            spans.push(Span::styled(
                format!("following {} Claude Code", glyphs.separator),
                theme::MUTED,
            ));
        }
        ConnectionState::NoSessionFile => {
            spans.push(Span::styled(
                format!("waiting {} Claude Code", glyphs.separator),
                theme::MUTED,
            ));
        }
    }

    Line::from(spans)
}

/// Draws the root's branch, naming its upstream when that is on, then the shown family's newest
/// git call; nothing outside a repo. In a narrow row the upstream has first claim on the room,
/// and each of the two is left out whole when it does not fit.
fn draw_branch_row(frame: &mut Frame, app: &App, area: Rect, now: SystemTime) {
    let Some(repo) = app.repo() else {
        return;
    };
    let width = usize::from(area.width);
    let mut row = branch_line(app.glyphs(), &repo.branch, app.shown_upstream());
    if row.width() > width {
        row = branch_line(app.glyphs(), &repo.branch, None);
    }

    let git_call = app
        .shown_family()
        .and_then(|family| feed::last_git_call(&family.feed, app.glyphs(), now));
    if let Some(git_call) = git_call
        && row.width() + git_call.width() <= width
    {
        row.extend(git_call);
    }

    frame.render_widget(row, area);
}

/// The branch name, or the detached marker and short commit, then `upstream`, if given; then
/// commits ahead and behind the upstream and the count of changed entries, each left out when
/// zero.
fn branch_line(glyphs: &Glyphs, branch: &Branch, upstream: Option<&str>) -> Line<'static> {
    let (mark, name) = match &branch.head {
        Head::Branch(name) => (glyphs.branch, name),
        Head::Detached(commit) => (glyphs.detached, commit),
    };
    let mut spans = vec![Span::styled(
        format!("{mark} {}", printable(OsStr::new(name))),
        theme::BRANCH,
    )];

    if let Some(upstream) = upstream {
        spans.push(Span::styled(
            format!(" {}", printable(OsStr::new(upstream))),
            theme::MUTED,
        ));
    }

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

/// The counts the footer shows.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    marked: usize,
    guarded: usize,
    /// Files the shown family's edits wrote outside its project.
    outside: usize,
    /// Files attached as context to the focused session; `None` without one.
    attached: Option<usize>,
}

impl Counts {
    fn of(app: &App) -> Self {
        Self {
            marked: app.marks().len(),
            guarded: app.guards().map_or(0, |guards| guards.paths.len()),
            outside: app.outside_writes(),
            attached: app.attached_files(),
        }
    }
}

/// The mark count, shaded like marked rows, the guard count, the files written outside the
/// project, then the files attached as context, leaving out those with nothing to count.
fn count_spans(counts: Counts) -> Vec<Span<'static>> {
    let Counts {
        marked,
        guarded,
        outside,
        attached,
    } = counts;
    let mut spans = Vec::new();
    if marked > 0 {
        spans.push(Span::styled(format!(" {marked} marked "), theme::MARKED));
    }
    if guarded > 0 {
        spans.push(Span::styled(format!(" {guarded} guarded"), theme::GUARDED));
    }
    if outside > 0 {
        spans.push(Span::raw(format!(" {outside} outside")));
    }
    match attached {
        Some(1) => spans.push(Span::styled(" context: 1 file", theme::MUTED)),
        Some(n) => spans.push(Span::styled(format!(" context: {n} files"), theme::MUTED)),
        None => {}
    }

    spans
}

/// The footer's right-hand status: the counts, then the notice; `None` when there is none of them.
fn status_line(counts: Counts, notice: Option<Notice>) -> Option<Line<'static>> {
    let mut spans = count_spans(counts);
    let not_updated =
        |why: &str| Span::styled(format!(" context not updated: {why}"), theme::ERROR);
    match notice {
        Some(Notice::NoSession) => {
            spans.push(Span::styled(" no session to send context to", theme::ERROR));
        }
        Some(Notice::ContextFailed(ContextError::NoService)) => {
            spans.push(not_updated("OpenCode isn't running"));
        }
        Some(Notice::ContextFailed(ContextError::Unreachable)) => {
            spans.push(not_updated("can't reach OpenCode"));
        }
        Some(Notice::ContextFailed(ContextError::Status(code))) => {
            spans.push(not_updated(&format!("OpenCode answered {code}")));
        }
        Some(Notice::ContextFailed(ContextError::Write)) => {
            spans.push(not_updated("can't write the context file"));
        }
        Some(Notice::PasteFailed(error)) => {
            let text = match error {
                PasteError::NoPane => " path not added: no agent pane attached",
                PasteError::NotInRex => " path not added: it needs Rex",
                PasteError::UnsafeName => " path not added: unsafe character in a name",
                PasteError::NotSent => " path not added: Rex couldn't send it",
            };
            spans.push(Span::styled(text, theme::ERROR));
        }
        Some(Notice::MarkLimit) => spans.push(Span::styled(
            format!(" at most {MAX_MARKS} marks"),
            theme::ERROR,
        )),
        Some(Notice::Copied(1)) => spans.push(Span::styled(" copied 1 path", theme::MUTED)),
        Some(Notice::Copied(n)) => {
            spans.push(Span::styled(format!(" copied {n} paths"), theme::MUTED));
        }
        Some(Notice::GuardsChanged(Change::Guarded(n))) => {
            spans.push(Span::styled(
                format!(" guarded {}", paths(n)),
                theme::GUARDED,
            ));
        }
        Some(Notice::GuardsChanged(Change::Unguarded(n))) => {
            spans.push(Span::styled(
                format!(" unguarded {}", paths(n)),
                theme::MUTED,
            ));
        }
        Some(Notice::NothingToGuard) => spans.push(Span::styled(
            " guards not changed: nothing here to guard",
            theme::ERROR,
        )),
        Some(Notice::GuardFailed(error)) => {
            let text = match error {
                GuardError::Invalid => " guards not changed: the guard file is invalid",
                GuardError::Unavailable => " guards not changed: can't read them here",
                GuardError::NotSaved => " guards not saved",
            };
            spans.push(Span::styled(text, theme::ERROR));
        }
        Some(Notice::AutoCollapse(true)) => {
            spans.push(Span::styled(" auto-collapse on", theme::MUTED));
        }
        Some(Notice::AutoCollapse(false)) => {
            spans.push(Span::styled(" auto-collapse off", theme::MUTED));
        }
        Some(Notice::FollowAgent(true)) => {
            spans.push(Span::styled(" following the agent", theme::MUTED));
        }
        Some(Notice::FollowAgent(false)) => {
            spans.push(Span::styled(" not following the agent", theme::MUTED));
        }
        Some(Notice::WroteOutside) => spans.push(Span::raw(" wrote outside the project")),
        Some(Notice::Dotfiles(true)) => {
            spans.push(Span::styled(" dotfiles shown", theme::MUTED));
        }
        Some(Notice::Dotfiles(false)) => {
            spans.push(Span::styled(" dotfiles hidden", theme::MUTED));
        }
        Some(Notice::NoAgentFile) => {
            spans.push(Span::styled("no agent file here", theme::MUTED));
        }
        Some(Notice::HiddenName) => spans.push(Span::styled(
            " not in the tree: its name is hidden",
            theme::ERROR,
        )),
        None => {}
    }

    (!spans.is_empty()).then(|| Line::from(spans))
}

/// `n` paths, as "1 path" or "n paths".
fn paths(n: usize) -> String {
    if n == 1 {
        "1 path".to_owned()
    } else {
        format!("{n} paths")
    }
}

/// The help action's first key, or nothing when it has none.
fn key_hint(keymap: &Keymap) -> String {
    keymap
        .keys(&app::HELP)
        .first()
        .map_or_default(ToString::to_string)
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    use agent_filetree::git_status::{Branch, GitRead, Head, LineCounts, Repo};
    use agent_filetree::tree::GitStatus;

    use agent_filetree::grep::{Grepped, Hit, Hits, LIMIT, Progress, Tool};
    use agent_filetree::keymap::KeySequence;
    use agent_filetree::preview::PreviewPosition;
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::theme::{GlyphSet, Shades, TerminalColours};
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree_core::{Activity, GitAction, Kind, Phase};
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use agent_filetree::preview::{Content, Outcome, Picture, PreviewDone, PreviewKind};
    use image::{DynamicImage, Rgb, RgbImage};
    use ratatui::style::{Color, Modifier};
    use ratatui::text::Line;
    use ratatui_image::picker::{Picker, ProtocolType};

    use super::{
        ConnectionState, Counts, Span, TESTED_VERSION, branch_line, draw, root_name, split,
        status_line, theme, title_row_labels,
    };
    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::guards::{Change, GuardError, Guards};
    use agent_filetree::opencode::{ContextDone, ContextError};
    use agent_filetree::pane_paste::PasteError;
    use agent_filetree_core::GuardPath;

    use crate::app::{
        App, AppEvent, Flow, Notice, Toggle, flow_for_event, flow_for_input, flow_for_mouse,
    };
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
        App::new(tree, glyphs, crate::load_config(text).unwrap())
    }

    /// The grounds and inks on Van Helsing, a dark theme.
    pub(super) fn van_helsing_shades() -> Shades {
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
    fn app_with_an_edit(keys: &str) -> App {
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
    fn the_feeds_cursor_row_is_on_the_band() {
        let mut app = app_with_an_edit("<C-w>j");
        app.set_shades(van_helsing_shades());

        let terminal = render_sized(&mut app, 60, 12);

        // The tree's cursor row, then the feed's one line, under its title rule.
        assert_eq!(band_rows(&terminal, 0), [1, 7]);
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
        let text = |n| {
            status_line(Counts::default(), Some(Notice::Copied(n)))
                .unwrap()
                .to_string()
        };

        assert_eq!(text(1).trim(), "copied 1 path");
        assert_eq!(text(3).trim(), "copied 3 paths");
    }

    #[test]
    fn the_footer_counts_the_guarded_paths() {
        let text = |guarded| {
            status_line(
                Counts {
                    guarded,
                    ..Counts::default()
                },
                None,
            )
            .unwrap()
            .to_string()
        };

        assert_eq!(text(1).trim(), "1 guarded");
        assert_eq!(text(3).trim(), "3 guarded");
    }

    #[test]
    fn the_footer_says_what_a_guard_toggle_did() {
        let text = |notice| {
            status_line(Counts::default(), Some(notice))
                .unwrap()
                .to_string()
        };

        assert_eq!(
            text(Notice::GuardsChanged(Change::Guarded(1))).trim(),
            "guarded 1 path"
        );
        assert_eq!(
            text(Notice::GuardsChanged(Change::Guarded(2))).trim(),
            "guarded 2 paths"
        );
        assert_eq!(
            text(Notice::GuardsChanged(Change::Unguarded(1))).trim(),
            "unguarded 1 path"
        );
        assert_eq!(
            text(Notice::GuardFailed(GuardError::Invalid)).trim(),
            "guards not changed: the guard file is invalid"
        );
        assert_eq!(
            text(Notice::GuardFailed(GuardError::Unavailable)).trim(),
            "guards not changed: can't read them here"
        );
        assert_eq!(
            text(Notice::GuardFailed(GuardError::NotSaved)).trim(),
            "guards not saved"
        );
        assert_eq!(
            text(Notice::NothingToGuard).trim(),
            "guards not changed: nothing here to guard"
        );
    }

    #[test]
    fn draws_the_guard_count_in_the_footer() {
        let fs = test_fs::fixture_fs();
        let mut app = app(test_fs::fixture());
        app.guards_opened(Ok(Guards {
            dir: PathBuf::from(test_fs::ROOT),
            prefix: PathBuf::new(),
            file: PathBuf::from("/state/g.json"),
            paths: ["README.md", "crates"]
                .map(|p| GuardPath::try_from(p.to_owned()).unwrap())
                .into(),
            case: agent_filetree::guards::paths::PathCase::Sensitive,
        }));
        flow_for_input(
            &mut app,
            &Event::Key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE)),
            &fs,
        );

        let terminal = render_at(&mut app, 48);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn the_footer_counts_outside_files_between_the_guards_and_the_context() {
        let text = |outside| {
            status_line(
                Counts {
                    guarded: 3,
                    outside,
                    attached: Some(4),
                    ..Counts::default()
                },
                None,
            )
            .unwrap()
            .to_string()
        };

        assert_eq!(text(0).trim(), "3 guarded context: 4 files");
        assert_eq!(text(1).trim(), "3 guarded 1 outside context: 4 files");
        assert_eq!(text(2).trim(), "3 guarded 2 outside context: 4 files");
    }

    #[test]
    fn draws_the_outside_count_and_the_first_writes_notice_in_the_footer() {
        let fs = test_fs::fixture_fs();
        let mut app = app(test_fs::fixture());
        let write = Activity {
            paths: vec![PathBuf::from("/elsewhere/notes.md")],
            at: test_fs::NOW_MS,
            ..test_fs::activity("call_1", Kind::Write, Phase::Succeeded)
        };
        for followed in [
            test_fs::shows("ses_a", test_fs::ROOT),
            Followed::Activity(vec![write]),
        ] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }

        let terminal = render_at(&mut app, 48);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn the_footer_says_whether_auto_collapse_is_on() {
        let text = |on| {
            status_line(Counts::default(), Some(Notice::AutoCollapse(on)))
                .unwrap()
                .to_string()
        };

        assert_eq!(text(true).trim(), "auto-collapse on");
        assert_eq!(text(false).trim(), "auto-collapse off");
    }

    #[test]
    fn the_footer_says_whether_the_tree_follows_the_agent() {
        let text = |on| {
            status_line(Counts::default(), Some(Notice::FollowAgent(on)))
                .unwrap()
                .to_string()
        };

        assert_eq!(text(true).trim(), "following the agent");
        assert_eq!(text(false).trim(), "not following the agent");
    }

    #[test]
    fn the_footer_says_what_the_tree_hides() {
        for (notice, text) in [
            (Notice::Dotfiles(true), "dotfiles shown"),
            (Notice::Dotfiles(false), "dotfiles hidden"),
            (Notice::HiddenName, "not in the tree: its name is hidden"),
        ] {
            let line = status_line(Counts::default(), Some(notice)).unwrap_or_default();

            assert_eq!(line.to_string().trim(), text);
        }
    }

    #[test]
    fn the_footer_counts_the_files_attached_as_context() {
        let text = |n| {
            status_line(
                Counts {
                    attached: Some(n),
                    ..Counts::default()
                },
                None,
            )
            .unwrap()
            .to_string()
        };

        assert_eq!(text(1).trim(), "context: 1 file");
        assert_eq!(text(3).trim(), "context: 3 files");
    }

    #[test]
    fn the_footer_says_why_context_did_not_reach_the_agent() {
        let text = |notice| {
            status_line(Counts::default(), Some(notice))
                .unwrap()
                .to_string()
        };

        assert_eq!(
            text(Notice::NoSession).trim(),
            "no session to send context to"
        );
        assert_eq!(
            text(Notice::ContextFailed(ContextError::NoService)).trim(),
            "context not updated: OpenCode isn't running"
        );
        assert_eq!(
            text(Notice::ContextFailed(ContextError::Unreachable)).trim(),
            "context not updated: can't reach OpenCode"
        );
        assert_eq!(
            text(Notice::ContextFailed(ContextError::Status(404))).trim(),
            "context not updated: OpenCode answered 404"
        );
        assert_eq!(
            text(Notice::ContextFailed(ContextError::Write)).trim(),
            "context not updated: can't write the context file"
        );
    }

    #[test]
    fn the_footer_says_why_no_path_reached_the_prompt() {
        for (error, text) in [
            (PasteError::NoPane, "path not added: no agent pane attached"),
            (PasteError::NotInRex, "path not added: it needs Rex"),
            (
                PasteError::UnsafeName,
                "path not added: unsafe character in a name",
            ),
            (PasteError::NotSent, "path not added: Rex couldn't send it"),
        ] {
            let line = status_line(Counts::default(), Some(Notice::PasteFailed(error))).unwrap();

            assert_eq!(line.to_string().trim(), text);
        }
    }

    #[test]
    fn draws_the_attached_context_in_the_footer() {
        let fs = test_fs::flat_fs(3);
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
        let mut app = app(tree);
        let target = Target {
            directory: PathBuf::from("/w"),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
            at: 0,
        };
        flow_for_event(&mut app, AppEvent::Followed(Followed::Target(target)), &fs);
        flow_for_event(
            &mut app,
            AppEvent::Context(ContextDone::Attached {
                session: "ses_a".into(),
                files: 3,
            }),
            &fs,
        );

        let terminal = render_at(&mut app, 48);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn drawing_sizes_the_scroll_to_the_tree_area() {
        let mut app = app(test_fs::fixture());
        let go_to_bottom = Event::Key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));

        render(&mut app);
        flow_for_input(&mut app, &go_to_bottom, &MemFs::default());

        // 12 rows less the title row, the default 5-row feed and the footer.
        assert_eq!(app.offset(), app.rows().len() - 5);
    }

    #[test]
    fn the_footer_hints_only_the_help_key() {
        for (config, hint) in [
            ("", "?"),
            ("[keymap]\nhelp = [\"W\"]\n", "W"),
            ("[keymap]\nhelp = []\n", ""),
        ] {
            let mut app = app_with_config(test_fs::fixture(), config);

            assert_eq!(footer_text(&mut app), hint, "{config:?}");
        }
    }

    #[test]
    fn hints_off_leaves_the_footer_without_the_help_key() {
        let mut app = app_with_config(test_fs::fixture(), "[footer]\nkey_hint = false\n");
        assert_eq!(footer_text(&mut app), "");

        press(&mut app, "/");
        assert!(footer_text(&mut app).starts_with('/'));

        press(&mut app, "<Esc>?");
        assert!(app.is_help_open());
    }

    /// The trimmed footer of `app`, drawn 40 columns wide.
    fn footer_text(app: &mut App) -> String {
        row_text(&render(app), 11).trim().to_owned()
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
        render_followed_at(events, 64)
    }

    /// The fixture app after `events`, drawn `width` columns wide.
    fn render_followed_at(events: Vec<Followed>, width: u16) -> Terminal<TestBackend> {
        let mut app = app(test_fs::fixture());
        for followed in events {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }
        render_at(&mut app, width)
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
    fn i_hides_and_shows_the_details_columns() {
        let mut app = app(test_fs::fixture());
        let shows_details = |row: &str| ["5.1K", "2y"].map(|detail| row.contains(detail));

        let shown = readme_row(&mut app);
        assert_eq!(shows_details(&shown), [true, true], "{shown:?}");

        press(&mut app, "I");
        let hidden = readme_row(&mut app);
        assert_eq!(shows_details(&hidden), [false, false], "{hidden:?}");

        press(&mut app, "I");
        assert_eq!(readme_row(&mut app), shown);
    }

    #[test]
    fn i_never_restores_a_column_the_config_leaves_out() {
        let mut app = app_with_config(
            test_fs::fixture(),
            "[tree]\ncolumns = [\"size\", \"git\"]\n",
        );
        let shows_details = |row: &str| ["5.1K", "2y"].map(|detail| row.contains(detail));

        for (keys, expected) in [
            ("", [true, false]),
            ("I", [false, false]),
            ("I", [true, false]),
        ] {
            press(&mut app, keys);

            let row = readme_row(&mut app);
            assert_eq!(shows_details(&row), expected, "after {keys:?}: {row:?}");
        }
    }

    #[test]
    fn a_file_over_the_long_limit_shows_its_lines_in_red() {
        let muted = theme::MUTED.fg.unwrap();
        let cases = [
            ("long_file_lines = 99", "Cargo.toml", "100", Color::Red),
            ("long_file_lines = 100", "Cargo.toml", "100", muted),
            ("long_file_lines = \"off\"", "Cargo.toml", "100", muted),
            ("", "Cargo.toml", "100", muted),
            ("long_file_lines = 99", "- core", "1.2k", muted),
            ("long_file_lines = 99", "lib.rs", ".", muted),
            ("long_file_lines = 99", "ignored.log", "100", muted),
        ];

        for (setting, name, lines, colour) in cases {
            let mut app = app_with_config(test_fs::fixture(), &format!("[tree]\n{setting}\n"));
            let terminal = render_sized(&mut app, 80, 30);
            let buffer = terminal.backend().buffer();
            let text = |y, columns: std::ops::Range<u16>| -> String {
                columns.map(|x| buffer[(x, y)].symbol()).collect()
            };
            let y = (0..30).find(|&y| text(y, 0..80).contains(name)).unwrap();

            // The Lines column's five cells, before Modified's gap and four.
            assert_eq!(text(y, 70..75).trim(), lines, "{name} with {setting:?}");
            assert_eq!(buffer[(74, y)].fg, colour, "{name} with {setting:?}");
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
        assert!(row.ends_with('E'), "{row:?}");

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
        assert!(readme_row(&mut app).ends_with('R'));

        follow(&mut app, session(Some("ses_a")));
        assert!(readme_row(&mut app).ends_with('E'));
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
            assert_eq!(row.ends_with('E'), shown, "{config:?}: {row:?}");
            let has_ghost = app
                .rows()
                .iter()
                .any(|row| app.tree().path(row.id).ends_with("gone.rs"));
            assert_eq!(has_ghost, shown, "{config:?}");
        }
    }

    #[test]
    fn a_started_call_and_its_success_draw_one_line() {
        let mut app = app(test_fs::fixture());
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

    fn git_push(phase: Phase, reason: Option<&str>) -> Followed {
        Followed::Activity(vec![Activity {
            git_action: Some(GitAction::Push),
            commands: vec!["git push origin main".into()],
            reason: reason.map(Into::into),
            at: AT,
            ..test_fs::activity("call_git", Kind::Git, phase)
        }])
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
            at: 0,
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
        let events = vec![connected("2.5.0"), session(Some("ses_abc"))];
        let terminal = render_followed_at(events, 84);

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

    fn header_text(connection: &ConnectionState) -> String {
        title_row_labels(GlyphSet::Plain.glyphs(), None, Some(connection))
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn header_shows_claude_code_tailing() {
        assert!(header_text(&ConnectionState::Tailing).contains("Claude Code"));
        let terminal = render_followed(vec![
            Followed::Connection(ConnectionState::Tailing),
            session(Some("ses_0123456789abcdef")),
        ]);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn header_shows_claude_code_without_a_session_file() {
        assert!(header_text(&ConnectionState::NoSessionFile).contains("Claude Code"));
        let terminal = render_followed(vec![
            Followed::Connection(ConnectionState::NoSessionFile),
            session(None),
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
    fn the_title_row_at_each_width() {
        let mut app = app(test_fs::fixture());
        for followed in [
            connected(TESTED_VERSION),
            session(Some("ses_0123456789abcdef")),
        ] {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }

        for (name, width) in [
            ("title_row_at_30", 30),
            ("title_row_at_48", 48),
            ("title_row_at_84", 84),
        ] {
            insta::assert_snapshot!(name, render_sized(&mut app, width, 4).backend());
        }
    }

    #[test]
    fn a_long_root_name_is_cut_and_the_toggles_stay() {
        for (root, row) in [
            (
                "/work/a-root-name-that-is-forty-cells-long-xxx",
                "a-root-name-tha~  N + a p F I ",
            ),
            (
                "/work/日本語のプロジェクト名前です",
                "日 本 語 の プ ロ ジ  ~  N + a p F I ",
            ),
        ] {
            let tree = Tree::new(Path::new(root), SortOrder::default(), &MemFs::default()).unwrap();

            let terminal = render_at(&mut app(tree), 30);

            assert_eq!(title_row(&terminal), row);
        }
    }

    /// The title row's cells, trailing blanks included.
    fn title_row(terminal: &Terminal<TestBackend>) -> String {
        row_text(terminal, 0)
    }

    /// The cells of row `y`, trailing blanks included.
    pub(super) fn row_text(terminal: &Terminal<TestBackend>, y: u16) -> String {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    /// Clicks the cell the fixture app's title row draws `toggle`'s glyph in.
    fn click_toggle(app: &mut App, toggle: Toggle) {
        click_under_toggle(app, toggle, 0);
    }

    /// Clicks `row` in the column the fixture app's title row draws `toggle`'s glyph in.
    fn click_under_toggle(app: &mut App, toggle: Toggle, row: u16) -> Flow {
        mouse_under_toggle(app, MouseEventKind::Down(MouseButton::Left), toggle, row);
        mouse_under_toggle(app, MouseEventKind::Up(MouseButton::Left), toggle, row)
    }

    /// Moves the pointer onto the cell the fixture app's title row draws `toggle`'s glyph in. The
    /// app must have been drawn once, which is when it learns where its toggles are.
    fn hover_toggle(app: &mut App, toggle: Toggle) -> Flow {
        mouse_under_toggle(app, MouseEventKind::Moved, toggle, 0)
    }

    /// Sends `kind` at `row` in the column the fixture app's title row draws `toggle`'s glyph in.
    fn mouse_under_toggle(app: &mut App, kind: MouseEventKind, toggle: Toggle, row: u16) -> Flow {
        let index = Toggle::ALL.iter().position(|&t| t == toggle).unwrap();
        let column = 16 + Toggle::CELLS * u16::try_from(index).unwrap();
        mouse_at(app, kind, column, row)
    }

    fn mouse_at(app: &mut App, kind: MouseEventKind, column: u16, row: u16) -> Flow {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        flow_for_mouse(app, event, &test_fs::fixture_fs(), test_fs::now())
    }

    #[test]
    fn a_tip_takes_the_row_under_the_title_row() {
        let on_main = || in_repo(Head::Branch("main".into()), None, 0);
        for (name, mut app, width) in [
            ("tip_in_a_repo_at_48", on_main(), 48),
            ("tip_in_a_repo_at_84", on_main(), 84),
            ("tip_outside_a_repo_at_48", typed(""), 48),
            ("tip_outside_a_repo_at_84", typed(""), 84),
        ] {
            render_sized(&mut app, width, 5);
            hover_toggle(&mut app, Toggle::AutoCollapse);

            insta::assert_snapshot!(name, render_sized(&mut app, width, 5).backend());
        }
    }

    #[test]
    fn a_tip_wider_than_the_pane_is_cut() {
        let mut app = typed("");
        render_at(&mut app, 30);
        hover_toggle(&mut app, Toggle::AutoCollapse);

        assert_eq!(
            row_text(&render_at(&mut app, 30), 1),
            "close folders the agent opene~"
        );
    }

    #[test]
    fn the_hovered_toggle_draws_on_the_band_or_in_reverse_video() {
        let mut app = typed("");
        render_at(&mut app, 84);
        hover_toggle(&mut app, Toggle::Folds);

        let terminal = render_at(&mut app, 84);
        let buffer = terminal.backend().buffer();
        let reversed: Vec<u16> = (0..84)
            .filter(|&x| buffer[(x, 0)].modifier.contains(Modifier::REVERSED))
            .collect();
        assert_eq!(reversed, [18, 19]);

        app.set_shades(van_helsing_shades());
        let terminal = render_at(&mut app, 84);
        let on_band: Vec<u16> = (0..84)
            .filter(|&x| band_rows(&terminal, x).contains(&0))
            .collect();
        assert_eq!(on_band, [18, 19]);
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

        // A marked row's fill is cyan, and so are the keys on the sheet.
        for keys in ["v", "?"] {
            for (config, drawn, absent) in
                [("", slots, overrides), (palette_config, overrides, slots)]
            {
                let mut app = app_with_config(test_fs::fixture(), config);
                press(&mut app, keys);

                let terminal = render_at(&mut app, 84);

                for colour in drawn {
                    assert!(cells_in(&terminal, colour) > 0, "{keys}: no {colour:?}");
                }
                for colour in absent {
                    assert_eq!(cells_in(&terminal, colour), 0, "{keys}: {colour:?}");
                }
            }
        }
    }

    #[test]
    fn a_click_rewords_the_tip_in_place() {
        let mut app = typed("");
        render_at(&mut app, 84);
        hover_toggle(&mut app, Toggle::Sort);
        let indent = " ".repeat(16);
        assert_eq!(
            row_text(&render_at(&mut app, 84), 1).trim_end(),
            format!("{indent}sort: name -> git (og)")
        );

        click_toggle(&mut app, Toggle::Sort);

        assert_eq!(
            row_text(&render_at(&mut app, 84), 1).trim_end(),
            format!("{indent}sort: git -> modified (om)")
        );
    }

    #[test]
    fn an_auto_reveal_rewords_the_folds_tip() {
        let mut app = typed("zMzA");
        render_at(&mut app, 84);
        hover_toggle(&mut app, Toggle::Folds);
        assert_eq!(
            row_text(&render_at(&mut app, 84), 1).trim(),
            "expand every folder (zR)"
        );

        auto_reveal(&mut app);

        assert_eq!(
            row_text(&render_at(&mut app, 84), 1).trim(),
            "collapse every folder (zM)"
        );
    }

    #[test]
    fn a_tip_clears_when_the_pointer_leaves_and_on_any_key() {
        type Clear = fn(&mut App) -> Flow;
        fn press_key(app: &mut App, code: KeyCode) -> Flow {
            let key = Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
            flow_for_input(app, &key, &test_fs::fixture_fs())
        }
        let clears: [(&str, Clear); 3] = [
            ("leaving", |app| {
                mouse_under_toggle(app, MouseEventKind::Moved, Toggle::Folds, 3)
            }),
            ("j", |app| press_key(app, KeyCode::Char('j'))),
            ("F12", |app| press_key(app, KeyCode::F(12))),
        ];

        for (name, clear) in clears {
            assert_clears_tip(name, clear);
        }

        let mut app = typed("");
        render_at(&mut app, 84);
        assert_eq!(press_key(&mut app, KeyCode::F(12)), Flow::Continue);
    }

    #[test]
    fn a_tip_clears_when_the_pane_loses_focus() {
        let lose_focus =
            |app: &mut App| flow_for_input(app, &Event::FocusLost, &test_fs::fixture_fs());

        assert_clears_tip("focus loss", lose_focus);
    }

    #[test]
    fn the_cursor_lies_on_the_fainter_ground_while_the_pane_is_out_of_focus() {
        let fs = test_fs::fixture_fs();
        let mut app = typed("");
        app.set_shades(van_helsing_shades());
        let cursor_row = |app: &mut App| {
            let cell = render_at(app, 84).backend().buffer()[(0, 1)].clone();
            (cell.bg, cell.modifier.contains(Modifier::BOLD))
        };
        let (hover, band) = (Color::Rgb(0x17, 0x19, 0x1a), Color::Rgb(0x23, 0x24, 0x26));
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
    fn the_row_under_the_pointer_lies_on_the_hover_ground() {
        let mut app = typed("");
        app.set_shades(van_helsing_shades());
        render_at(&mut app, 84);

        let flow = mouse_at(&mut app, MouseEventKind::Moved, 30, 3);

        let terminal = render_at(&mut app, 84);
        let buffer = terminal.backend().buffer();
        let hovered: Vec<u16> = (0..buffer.area.height)
            .filter(|&y| buffer[(0, y)].bg == Color::Rgb(0x17, 0x19, 0x1a))
            .collect();
        assert_eq!((flow, hovered), (Flow::Redraw, vec![3]));
        assert_eq!(band_rows(&terminal, 0), [1], "the cursor keeps its band");
    }

    /// Asserts that `clear` takes a shown tip away and brings back the branch row it covered.
    #[track_caller]
    fn assert_clears_tip(name: &str, clear: impl Fn(&mut App) -> Flow) {
        let mut app = in_repo(Head::Branch("main".into()), None, 0);
        let branch_row = row_text(&render_at(&mut app, 84), 1);
        hover_toggle(&mut app, Toggle::Folds);
        assert_ne!(row_text(&render_at(&mut app, 84), 1), branch_row, "{name}");

        assert_eq!(clear(&mut app), Flow::Redraw, "{name}");

        assert_eq!(row_text(&render_at(&mut app, 84), 1), branch_row, "{name}");
    }

    #[test]
    fn a_tip_shows_over_every_prompt_and_palette() {
        for opening_keys in ["?", "/", "g/", "g/x<CR>", "zi"] {
            let mut app = typed(opening_keys);
            render_at(&mut app, 84);
            hover_toggle(&mut app, Toggle::Sort);

            assert_eq!(
                row_text(&render_at(&mut app, 84), 1).trim(),
                "sort: name -> git (og)",
                "{opening_keys}"
            );
        }
    }

    #[test]
    fn a_tip_draws_in_a_pane_of_any_size() {
        for mut app in [in_repo(Head::Branch("main".into()), None, 0), typed("")] {
            for (width, height) in (1..=40).flat_map(|w| (1..=5).map(move |h| (w, h))) {
                render_sized(&mut app, width, height);

                // The strip moves and is clipped as the pane narrows, so try every column.
                for column in 0..width {
                    if mouse_at(&mut app, MouseEventKind::Moved, column, 0) == Flow::Redraw {
                        render_sized(&mut app, width, height);
                    }
                }
            }
        }
    }

    /// Asserts that a click on `toggle` and a press of `key` take two apps from `start` to
    /// the same screen.
    fn assert_click_matches_key(start: impl Fn() -> App, toggle: Toggle, key: &str) {
        let [mut clicked, mut pressed] = [start(), start()];
        render_at(&mut clicked, 84);
        render_at(&mut pressed, 84);

        click_toggle(&mut clicked, toggle);
        // Onto the footer, so the click's tip goes.
        mouse_at(&mut clicked, MouseEventKind::Moved, 0, 11);
        press(&mut pressed, key);

        assert_eq!(
            render_at(&mut clicked, 84).backend().buffer(),
            render_at(&mut pressed, 84).backend().buffer(),
            "{toggle:?} against {key}"
        );
    }

    #[test]
    fn a_click_on_a_toggle_does_what_its_key_does() {
        let cases = [
            ("", Toggle::Sort, "og"),
            ("og", Toggle::Sort, "om"),
            ("om", Toggle::Sort, "on"),
            ("", Toggle::Folds, "zM"),
            ("zM", Toggle::Folds, "zR"),
            ("", Toggle::AutoCollapse, "zA"),
            ("zA", Toggle::AutoCollapse, "zA"),
            ("", Toggle::Preview, "P"),
            ("P", Toggle::Preview, "P"),
            ("", Toggle::Feed, "F"),
            ("F", Toggle::Feed, "F"),
            ("", Toggle::Details, "I"),
            ("I", Toggle::Details, "I"),
        ];

        for (setup, toggle, key) in cases {
            assert_click_matches_key(|| typed(setup), toggle, key);
        }
    }

    #[test]
    fn a_preview_click_over_inspect_does_what_p_does() {
        assert_click_matches_key(|| app_with_an_edit("<C-w>j<Space>"), Toggle::Preview, "P");
    }

    #[test]
    fn a_toggle_click_works_under_every_prompt_and_list_and_leaves_it_open() {
        type IsOpen = fn(&App) -> bool;
        let overlays: [(&str, IsOpen); 5] = [
            ("?", App::is_help_open),
            ("/", |app| app.search().prompt().is_open()),
            ("g/", |app| app.grep().prompt().is_open()),
            ("g/x<CR>", |app| app.grep().is_list_open()),
            ("zi", |app| app.jump().is_some()),
        ];
        let toggles = [
            (Toggle::Sort, "og"),
            (Toggle::Folds, "zM"),
            (Toggle::AutoCollapse, "zA"),
            (Toggle::Preview, "P"),
            (Toggle::Feed, "F"),
            (Toggle::Details, "I"),
        ];

        for (opening_keys, is_open) in overlays {
            for (toggle, key) in toggles {
                let mut clicked = typed(opening_keys);
                render_at(&mut clicked, 84);
                click_toggle(&mut clicked, toggle);

                assert!(is_open(&clicked), "{toggle:?} closed {opening_keys}");
                assert_eq!(
                    title_row(&render_at(&mut clicked, 84)),
                    title_row(&render_at(&mut typed(key), 84)),
                    "{toggle:?} under {opening_keys}"
                );
            }
        }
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

        // The title row and the footer take the other two rows.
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
    fn a_palette_in_a_short_pane_leaves_the_title_row_and_takes_the_clicks_under_it() {
        type Open = fn() -> App;
        let palettes: [(&str, Open); 3] = [
            ("?", || typed("?")),
            ("g/", || app_with_full_hits("")),
            ("zi", || app_with_ten_folders("")),
        ];

        for (name, open) in palettes {
            for height in 2..=12 {
                let mut app = open();
                let title_without_palette = title_row(&render_sized(&mut typed(""), 60, height));

                let title_with_palette = title_row(&render_sized(&mut app, 60, height));

                assert_eq!(
                    title_with_palette, title_without_palette,
                    "{name} at {height}"
                );
                // The title row and the footer leave a palette nothing in a shorter pane.
                if height < 3 {
                    continue;
                }
                for toggle in Toggle::ALL {
                    let flow = click_under_toggle(&mut app, toggle, 1);
                    assert_eq!(flow, Flow::Continue, "{name} at {height}, {toggle:?}");
                }
            }
        }
    }

    /// Has the agent read `docs/config.md`, which opens the folders above it, then `README.md`.
    fn auto_reveal(app: &mut App) {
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

    #[test]
    fn the_folds_toggle_follows_an_auto_reveal_and_an_auto_collapse() {
        let mut app = typed("zMzA");
        let folds_glyph = |app: &mut App| title_row(&render_at(app, 84)).chars().nth(18);
        assert_eq!(folds_glyph(&mut app), Some('+'));

        auto_reveal(&mut app);
        assert_eq!(folds_glyph(&mut app), Some('-'));

        let fs = test_fs::fixture_fs();
        app.advance(test_fs::now() + Duration::from_secs(60), &fs);
        assert_eq!(folds_glyph(&mut app), Some('+'));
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
            title_row_labels(set.glyphs(), None, Some(&connection))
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

    /// The fixture app after a read that puts it in a repo on `head`. It tracks `origin/main` when
    /// it has counts, so the snapshots also show that the row doesn't name an upstream by default.
    fn in_repo(head: Head, ahead_behind: Option<(u64, u64)>, dirty: usize) -> App {
        let branch = Branch {
            head,
            upstream: ahead_behind.map(|_| "origin/main".into()),
            ahead_behind,
            dirty,
        };
        on_branch(branch, "")
    }

    /// The fixture app with `config`, after a read that puts it in a repo on `branch`.
    fn on_branch(branch: Branch, config: &str) -> App {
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

    #[test]
    fn in_a_repo_a_feed_taller_than_the_pane_leaves_the_branch_and_a_tree_row() {
        let mut app = in_repo(Head::Branch("main".into()), None, 0);
        app.set_viewport(28);
        press(&mut app, "20<C-w>+");

        assert_branch_row_then(&mut app, ".git");
    }

    #[test]
    fn in_a_repo_the_help_palette_sits_under_the_branch_row() {
        let mut app = in_repo(Head::Branch("main".into()), None, 0);
        press(&mut app, "?/fold");

        assert_branch_row_then(&mut app, "/fold");
    }

    /// Asserts that `main`'s branch row shows, with `below` on the row under it.
    #[track_caller]
    fn assert_branch_row_then(app: &mut App, below: &str) {
        let text = render(app).backend().to_string();

        let rows: Vec<&str> = text.lines().collect();
        assert!(rows[1].contains("main"), "{text}");
        assert!(rows[2].contains(below), "{text}");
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

    /// The fixture app on a changed `main`, following a session whose only call is a push.
    fn in_repo_after_a_push(phase: Phase, reason: Option<&str>) -> App {
        let mut app = in_repo(Head::Branch("main".into()), Some((2, 1)), 3);
        follow_a_push(&mut app, phase, reason);
        app
    }

    /// Follows a session whose only call is a push.
    fn follow_a_push(app: &mut App, phase: Phase, reason: Option<&str>) {
        for followed in [session(Some("ses_a")), git_push(phase, reason)] {
            flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
        }
    }

    /// The fixture app with `[branch_row] upstream` on, on a changed `main` that tracks
    /// `upstream`.
    fn naming_upstream(upstream: &str) -> App {
        let branch = Branch {
            head: Head::Branch("main".into()),
            upstream: Some(upstream.into()),
            ahead_behind: Some((2, 1)),
            dirty: 3,
        };
        on_branch(branch, "[branch_row]\nupstream = true\n")
    }

    /// The trimmed branch row of `app`, drawn `width` columns wide.
    fn branch_row_text(app: &mut App, width: u16) -> String {
        row_text(&render_at(app, width), 1).trim_end().to_owned()
    }

    #[test]
    fn the_branch_row_names_the_upstream() {
        let mut app = naming_upstream("origin/main");

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    /// The drawn screen can't show this: ratatui drops control characters as it draws.
    #[test]
    fn the_upstreams_name_is_inert() {
        let app = naming_upstream("origin/\u{1b}[2Jmain");
        let branch = &app.repo().unwrap().branch;

        let line = branch_line(app.glyphs(), branch, app.shown_upstream());

        assert_eq!(line.spans[1], Span::styled(" origin/[2Jmain", theme::MUTED));
    }

    #[test]
    fn the_upstream_takes_the_branch_rows_room_before_the_git_call() {
        let mut app = naming_upstream("origin/main");
        follow_a_push(&mut app, Phase::Succeeded, None);

        for (width, row) in [
            (54, "git main origin/main ^2 v1 - 3 changed - pushed 2m ago"),
            (53, "git main origin/main ^2 v1 - 3 changed"),
            (38, "git main origin/main ^2 v1 - 3 changed"),
            (37, "git main ^2 v1 - 3 changed"),
        ] {
            assert_eq!(branch_row_text(&mut app, width), row, "{width}");
        }

        let mut app = naming_upstream(&format!("origin/{}", "x".repeat(33)));
        follow_a_push(&mut app, Phase::Succeeded, None);
        assert_eq!(
            branch_row_text(&mut app, 50),
            "git main ^2 v1 - 3 changed - pushed 2m ago"
        );
    }

    #[test]
    fn the_branch_row_ends_with_the_newest_git_call() {
        let mut app = in_repo_after_a_push(Phase::Succeeded, None);

        insta::assert_snapshot!(render_at(&mut app, 60).backend());
    }

    #[test]
    fn the_branch_row_shows_a_denied_push_in_red() {
        let mut app = in_repo_after_a_push(Phase::Denied, Some("pushes need approval"));

        let terminal = render_at(&mut app, 60);

        let buffer = terminal.backend().buffer();
        let branch_row = &buffer.content()[60..120];
        let red: String = branch_row
            .iter()
            .filter(|cell| cell.style().fg == theme::ERROR.fg)
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert_eq!(red, "denied");
        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_narrow_branch_row_drops_the_git_call_whole() {
        let mut app = in_repo_after_a_push(Phase::Succeeded, None);

        assert_eq!(
            branch_row_text(&mut app, 42),
            "git main ^2 v1 - 3 changed - pushed 2m ago"
        );
        assert_eq!(branch_row_text(&mut app, 41), "git main ^2 v1 - 3 changed");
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

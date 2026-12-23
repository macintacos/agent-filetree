//! Clicks, drags, the wheel and the pointer's moves: what a mouse event does to the header's
//! toggles, the tree, the preview, inspect and the feed.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use agent_filetree::keymap::{Action, Fired};
use agent_filetree::tree::Fs;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::preview::Region;
use super::view::Direction;
use super::{App, Flow, Toggle, clearing_notice, dispatch};

/// Something on screen that the pointer can rest on and a click can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The header, under its toggles while they show.
    Header,
    Toggle(Toggle),
    /// The footer's corner, which opens and closes the feed.
    Corner,
    /// A control that does what the action's key does.
    Key(&'static Action),
    /// The tree's row at this index.
    Row(usize),
    /// The open feed, which shows where no line lies over it.
    Feed,
    /// The rule above the feed, which a drag moves.
    FeedRule,
    /// The line at this index of those the feed shows.
    FeedLine(usize),
}

/// What clicks, the wheel and hovering need from earlier frames and mouse events.
#[derive(Debug, Default)]
pub(super) struct Mouse {
    /// The tree area the last frame drew, which clicks and the wheel hit-test.
    tree: Rect,
    /// The area the last frame drew the preview in, or inspect in its place, when either showed.
    preview: Option<Rect>,
    /// Every control and row the last frame drew, a later one lying over those before it.
    targets: Vec<(Rect, Target)>,
    /// Where the pointer last moved to; `None` until it moves again after a key press or a focus
    /// loss.
    pointer: Option<Position>,
    /// When the last mouse event came.
    moved_at: Option<SystemTime>,
    /// The last plain click's row path and time; a second click on it within
    /// `DOUBLE_CLICK` opens it.
    last_click: Option<(PathBuf, Instant)>,
}

impl Mouse {
    /// The region drawn at `at`, if any.
    fn region_at(&self, at: Position) -> Option<Region> {
        if self.preview.is_some_and(|area| area.contains(at)) {
            Some(Region::Preview)
        } else if self.tree.contains(at) {
            Some(Region::Tree)
        } else {
            None
        }
    }

    /// The target drawn at `at`, if any, and the cells it was drawn in.
    fn target_at(&self, at: Position) -> Option<(Target, Rect)> {
        let (area, target) = self.targets.iter().rfind(|(area, _)| area.contains(at))?;
        Some((*target, *area))
    }

    /// The target the pointer rests on, if any, and the cells it was drawn in.
    fn hovered(&self) -> Option<(Target, Rect)> {
        self.target_at(self.pointer?)
    }
}

/// The longest gap between two clicks on one row that opens it.
pub(super) const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// How many rows one turn of the wheel scrolls.
const WHEEL_ROWS: usize = 3;
/// How long a control of the header or the footer counts as hovered after the last mouse event,
/// because a pointer that leaves the pane says nothing.
const HOVER_FOR: Duration = Duration::from_secs(3);

/// A move, with or without a button held, hovers the target under the pointer, and a left click
/// on a header toggle or a drawn key does what the key does, whatever is open over the tree. A left click on a
/// tree row moves the cursor there (Ctrl toggles its mark, Shift extends the range to it, and a
/// second click within `DOUBLE_CLICK` opens it), and one on a feed line moves the feed's cursor
/// there. A drag that starts on the feed's rule moves it. The wheel scrolls the region under the
/// pointer.
/// Anything else, and everything but a move or a toggle click while a search prompt or a palette
/// is open, is ignored. A click or a wheel turn also clears the notice; `now` times
/// double-clicks.
pub fn flow_for_mouse(app: &mut App, event: MouseEvent, fs: &impl Fs, now: Instant) -> Flow {
    let at = Position::new(event.column, event.row);
    match event.kind {
        MouseEventKind::Drag(_) => {
            let pointer_flow = app.move_pointer(Some(at));
            return app.drag_feed_rule(at.y).unwrap_or(pointer_flow);
        }
        MouseEventKind::Moved => {
            // A release outside the pane is never reported, but no button is down by now.
            let release_flow = app.release_feed_rule();
            let pointer_flow = app.move_pointer(Some(at));
            return if release_flow == Flow::Redraw {
                release_flow
            } else {
                pointer_flow
            };
        }
        MouseEventKind::Up(_) => return app.release_feed_rule(),
        _ => {}
    }

    if event.kind == MouseEventKind::Down(MouseButton::Left) {
        let pressed = match app.mouse.target_at(at) {
            Some((Target::Toggle(toggle), _)) => Some(toggle.action(app)),
            Some((Target::Key(action), _)) => Some(action),
            Some((Target::Header, _)) => return app.move_pointer(Some(at)),
            Some((Target::Corner, _)) => {
                return clearing_notice(app, |app| {
                    app.toggle_feed();
                    Flow::Redraw
                });
            }
            _ => None,
        };
        if let Some(action) = pressed {
            let fired = Fired {
                action,
                count: None,
            };
            return clearing_notice(app, |app| dispatch(app, &fired, fs));
        }
    }

    if app.search.prompt().is_open() || app.is_palette_open() {
        return Flow::Continue;
    }

    match event.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            clearing_notice(app, |app| match app.mouse.target_at(at) {
                Some((Target::Row(index), _)) => app.click(index, event.modifiers, now, fs),
                Some((Target::FeedLine(index), _)) => app.click_feed_line(index, now, fs),
                Some((Target::FeedRule, _)) => app.hold_feed_rule(),
                _ => Flow::Continue,
            })
        }
        MouseEventKind::ScrollDown => clearing_notice(app, |app| app.wheel(at, Direction::Down)),
        MouseEventKind::ScrollUp => clearing_notice(app, |app| app.wheel(at, Direction::Up)),
        _ => Flow::Continue,
    }
}

impl App {
    /// Forgets the last frame's targets, for the next frame to place its own.
    pub fn clear_targets(&mut self) {
        self.mouse.targets.clear();
    }

    /// Records that `target` was drawn in `area`, over any target already there.
    pub fn place_target(&mut self, area: Rect, target: Target) {
        self.mouse.targets.push((area, target));
    }

    /// Drops every target that something was just drawn over in `area`.
    pub fn cover_targets(&mut self, area: Rect) {
        self.mouse
            .targets
            .retain(|(target_area, _)| !target_area.intersects(area));
    }

    /// Records the areas the tree and the preview, or inspect in its place, were drawn in, and
    /// places a target on each of the tree's rows on screen.
    pub fn set_areas(&mut self, tree: Rect, preview: Option<Rect>) {
        self.mouse.tree = tree;
        self.mouse.preview = preview;
        for (index, area) in (self.offset()..self.rows.len()).zip(tree.rows()) {
            self.place_target(area, Target::Row(index));
        }
    }

    /// Places a target on each header toggle, drawn side by side in `strip`, which a narrow
    /// pane clips.
    pub fn place_toggles(&mut self, strip: Rect) {
        for (x, toggle) in (strip.x..)
            .step_by(usize::from(Toggle::CELLS))
            .zip(Toggle::ALL)
        {
            let cells = Rect::new(x, strip.y, Toggle::CELLS, strip.height).intersection(strip);
            self.place_target(cells, Target::Toggle(toggle));
        }
    }

    /// Whether the pointer rests on the header, its toggles included.
    pub fn is_header_hovered(&self) -> bool {
        matches!(
            self.mouse.hovered(),
            Some((Target::Header | Target::Toggle(_), _))
        )
    }

    /// What the pointer rests on, if anything.
    pub(super) fn hovered_target(&self) -> Option<Target> {
        self.mouse.hovered().map(|(target, _)| target)
    }

    /// Whether the pointer rests on `target`.
    pub fn is_hovered(&self, target: Target) -> bool {
        self.hovered_target() == Some(target)
    }

    /// Whether the pointer rests on something that is not a row of a list, and so changes under
    /// it.
    fn is_control_hovered(&self) -> bool {
        match self.hovered_target() {
            Some(
                Target::Header
                | Target::Toggle(_)
                | Target::Corner
                | Target::Key(_)
                | Target::FeedRule,
            ) => true,
            Some(Target::Row(_) | Target::Feed | Target::FeedLine(_)) | None => false,
        }
    }

    pub(super) fn note_mouse(&mut self, now: SystemTime) {
        self.mouse.moved_at = Some(now);
    }

    /// How long until a pointer resting on a control stops counting as there.
    pub(super) fn next_hover_end(&self, now: SystemTime) -> Option<Duration> {
        let moved_at = self.mouse.moved_at.filter(|_| self.is_control_hovered())?;
        let rested = now.duration_since(moved_at).unwrap_or_default();

        Some(HOVER_FOR.saturating_sub(rested))
    }

    /// Forgets a pointer that has rested on a control for `HOVER_FOR`.
    pub(super) fn end_hover(&mut self, now: SystemTime) {
        if self.next_hover_end(now) == Some(Duration::ZERO) {
            self.mouse.pointer = None;
        }
    }

    /// The header toggle the pointer rests on, if any, and the cells the last frame drew it in.
    pub fn hovered_toggle(&self) -> Option<(Toggle, Rect)> {
        match self.mouse.hovered()? {
            (Target::Toggle(toggle), cells) => Some((toggle, cells)),
            _ => None,
        }
    }

    /// The cells of the drawn key the pointer rests on, if any.
    pub fn hovered_key(&self) -> Option<Rect> {
        match self.mouse.hovered()? {
            (Target::Key(_), cells) => Some(cells),
            _ => None,
        }
    }

    /// The index of the tree row the pointer rests on, if any.
    pub fn hovered_row(&self) -> Option<usize> {
        match self.mouse.hovered()? {
            (Target::Row(index), _) => Some(index),
            _ => None,
        }
    }

    /// Puts the pointer at `to`, or nowhere, redrawing only when that changes the hovered target.
    pub(super) fn move_pointer(&mut self, to: Option<Position>) -> Flow {
        let before = self.mouse.hovered();
        self.mouse.pointer = to;

        if self.mouse.hovered() == before {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    fn click(&mut self, row: usize, modifiers: KeyModifiers, now: Instant, fs: &impl Fs) -> Flow {
        self.leave_preview();
        self.leave_feed();
        if modifiers.contains(KeyModifiers::CONTROL) {
            self.toggle_mark_at(row);
        } else if modifiers.contains(KeyModifiers::SHIFT) {
            self.extend_marks_to(row);
        } else {
            self.plain_click(row, now, fs);
        }

        Flow::Redraw
    }

    /// Moves the cursor to `row`, opening it when this is a double-click.
    fn plain_click(&mut self, row: usize, now: Instant, fs: &impl Fs) {
        let path = self.row_path(row);
        let is_double_click =
            self.mouse
                .last_click
                .as_ref()
                .is_some_and(|(last_path, clicked_at)| {
                    Some(last_path) == path.as_ref()
                        && now.duration_since(*clicked_at) <= DOUBLE_CLICK
                });
        self.marks.drop_range();
        self.view.move_to(row, self.rows.len());
        if is_double_click {
            self.open(fs);
            self.mouse.last_click = None;
        } else {
            self.mouse.last_click = path.map(|path| (path, now));
        }
    }

    fn wheel(&mut self, at: Position, direction: Direction) -> Flow {
        if let Some((Target::Feed | Target::FeedRule | Target::FeedLine(_), _)) =
            self.mouse.target_at(at)
        {
            return self.wheel_feed(direction, WHEEL_ROWS);
        }
        let Some(region) = self.mouse.region_at(at) else {
            return Flow::Continue;
        };
        let (view, len) = self.region_view(region);
        view.scroll(direction, WHEEL_ROWS, len);
        Flow::Redraw
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use agent_filetree::preview::{Content, Outcome, PreviewDone, PreviewKind};
    use agent_filetree::tree::Kind;
    use crossterm::event::Event;
    use ratatui::text::Line;

    use super::*;
    use agent_filetree::tree::{SortOrder, Tree};

    use crate::app::tests::{app, app_with_tree, feed, marked, summary};
    use crate::app::{Notice, flow_for_input};
    use crate::test_fs;

    const TREE: Rect = Rect::new(0, 1, 40, 5);

    fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers,
        }
    }

    fn click(row: u16, modifiers: KeyModifiers) -> MouseEvent {
        mouse(MouseEventKind::Down(MouseButton::Left), 2, row, modifiers)
    }

    /// The fixture app, five tree rows tall, drawn at `TREE` with no preview.
    fn mouse_app() -> App {
        let mut app = app();
        app.set_viewport(5);
        app.set_areas(TREE, None);
        app
    }

    /// An app over `fs`'s `/w`, five tree rows tall, drawn at `TREE` with no preview.
    fn flat_mouse_app(fs: &test_fs::MemFs) -> App {
        let mut app = app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap());
        app.set_viewport(5);
        app.set_areas(TREE, None);
        app
    }

    /// Places the tree's rows at `TREE` again, as the frame after a scroll does.
    fn draw_rows(app: &mut App) {
        app.clear_targets();
        app.set_areas(TREE, None);
    }

    fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    #[test]
    fn a_click_moves_the_cursor_to_the_row() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        let flow = flow_for_mouse(&mut app, click(3, KeyModifiers::NONE), &fs, t0);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn a_click_outside_the_rows_does_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        let outside = mouse(
            MouseEventKind::Down(MouseButton::Left),
            50,
            3,
            KeyModifiers::NONE,
        );
        assert_eq!(flow_for_mouse(&mut app, outside, &fs, t0), Flow::Continue);
        assert_eq!(
            flow_for_mouse(&mut app, click(0, KeyModifiers::NONE), &fs, t0),
            Flow::Continue
        );

        app.set_viewport(20);
        app.set_areas(Rect::new(0, 1, 40, 20), None);
        let rows = u16::try_from(app.rows().len()).unwrap();
        let below = click(1 + rows, KeyModifiers::NONE);
        assert_eq!(flow_for_mouse(&mut app, below, &fs, t0), Flow::Continue);
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn ctrl_click_toggles_a_mark() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, t0);
        assert_eq!(marked(&app), [2]);
        assert_eq!(app.cursor(), 2);

        let later = t0 + Duration::from_millis(100);
        flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, later);
        assert!(app.marks().is_empty());
    }

    #[test]
    fn shift_click_marks_the_range_from_the_last_click() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        flow_for_mouse(&mut app, click(2, KeyModifiers::NONE), &fs, t0);
        let later = t0 + Duration::from_millis(1000);
        flow_for_mouse(&mut app, click(5, KeyModifiers::SHIFT), &fs, later);

        assert_eq!(marked(&app), [1, 2, 3, 4]);
        assert_eq!(app.cursor(), 4);
    }

    #[test]
    fn a_double_click_opens_the_row() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();
        let soon = t0 + Duration::from_millis(300);

        let mut folder = mouse_app();
        feed(&mut folder, "6j", &fs);
        draw_rows(&mut folder);
        let rows = folder.rows().len();
        flow_for_mouse(&mut folder, click(5, KeyModifiers::NONE), &fs, t0);
        flow_for_mouse(&mut folder, click(5, KeyModifiers::NONE), &fs, soon);
        assert_eq!(folder.rows().len(), rows + 1);

        let mut file = mouse_app();
        feed(&mut file, "7j", &fs);
        draw_rows(&mut file);
        flow_for_mouse(&mut file, click(5, KeyModifiers::NONE), &fs, t0);
        let flow = flow_for_mouse(&mut file, click(5, KeyModifiers::NONE), &fs, soon);
        assert_eq!(
            summary(&file, &flow),
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 preview active",
        );
    }

    #[test]
    fn slow_or_separate_clicks_do_not_open() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();

        let mut slow = mouse_app();
        feed(&mut slow, "7j", &fs);
        draw_rows(&mut slow);
        flow_for_mouse(&mut slow, click(5, KeyModifiers::NONE), &fs, t0);
        let late = t0 + Duration::from_millis(600);
        flow_for_mouse(&mut slow, click(5, KeyModifiers::NONE), &fs, late);
        assert!(!slow.is_preview_visible());

        let mut separate = mouse_app();
        feed(&mut separate, "7j", &fs);
        flow_for_mouse(&mut separate, click(4, KeyModifiers::NONE), &fs, t0);
        let soon = t0 + Duration::from_millis(100);
        flow_for_mouse(&mut separate, click(5, KeyModifiers::NONE), &fs, soon);
        assert!(!separate.is_preview_visible());
        assert_ne!(
            separate
                .tree()
                .node(separate.rows()[separate.cursor()].id)
                .kind(),
            &Kind::Dir
        );
    }

    #[test]
    fn a_click_on_another_row_after_navigating_up_does_not_open_it() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();
        let soon = t0 + Duration::from_millis(100);

        flow_for_mouse(&mut app, click(1, KeyModifiers::NONE), &fs, t0);
        feed(&mut app, "-", &fs);
        let rows = app.rows().len();
        flow_for_mouse(&mut app, click(1, KeyModifiers::NONE), &fs, soon);

        assert_eq!(app.rows().len(), rows);
        assert!(!app.is_preview_visible());
    }

    #[test]
    fn ctrl_click_past_the_cap_shows_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V99Jj", &fs);
        assert_eq!(app.marks().len(), 100);
        draw_rows(&mut app);

        // The viewport has followed the cursor to the unmarked row 100, drawn last.
        flow_for_mouse(
            &mut app,
            click(5, KeyModifiers::CONTROL),
            &fs,
            Instant::now(),
        );

        assert_eq!(app.marks().len(), 100);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));
    }

    #[test]
    fn a_click_clears_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V100J", &fs);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));

        flow_for_mouse(&mut app, click(2, KeyModifiers::NONE), &fs, Instant::now());

        assert_eq!(app.notice(), None);
    }

    #[test]
    fn a_move_and_a_focus_loss_keep_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V100J", &fs);

        let moved = mouse(MouseEventKind::Moved, 2, 2, KeyModifiers::NONE);
        flow_for_mouse(&mut app, moved, &fs, Instant::now());
        assert_eq!(app.notice(), Some(Notice::MarkLimit), "after a move");

        flow_for_input(&mut app, &Event::FocusLost, &fs);
        assert_eq!(app.notice(), Some(Notice::MarkLimit), "after a focus loss");
    }

    #[test]
    fn ctrl_click_returns_the_keys_to_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        feed(&mut app, "7jP", &fs);
        app.take_preview_request();
        feed(&mut app, "<Tab>", &fs);
        assert_eq!(app.active_region(), Region::Preview);

        flow_for_mouse(
            &mut app,
            click(2, KeyModifiers::CONTROL),
            &fs,
            Instant::now(),
        );

        assert_eq!(app.active_region(), Region::Tree);
    }

    #[test]
    fn the_wheel_scrolls_the_region_under_it() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();
        feed(&mut app, "P7j", &fs);
        app.take_preview_request();
        app.apply_preview(PreviewDone {
            path: cursor_path(&app),
            kind: PreviewKind::File,
            outcome: Outcome::Loaded(Arc::new(Content::Text {
                lines: (1..=100).map(|n| Line::from(n.to_string())).collect(),
                truncated: None,
            })),
        });
        app.set_preview_viewport(5);
        app.set_areas(TREE, Some(Rect::new(40, 1, 40, 5)));

        let over_preview = mouse(MouseEventKind::ScrollDown, 45, 2, KeyModifiers::NONE);
        assert_eq!(
            flow_for_mouse(&mut app, over_preview, &fs, t0),
            Flow::Redraw
        );
        assert_eq!((app.preview_offset(), app.offset()), (3, 3));

        let over_tree = mouse(MouseEventKind::ScrollUp, 2, 2, KeyModifiers::NONE);
        assert_eq!(flow_for_mouse(&mut app, over_tree, &fs, t0), Flow::Redraw);
        assert_eq!((app.preview_offset(), app.offset()), (3, 0));
    }

    #[test]
    fn a_move_or_another_button_leaves_the_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        for kind in [
            MouseEventKind::Moved,
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Down(MouseButton::Right),
        ] {
            let event = mouse(kind, 2, 3, KeyModifiers::NONE);
            flow_for_mouse(&mut app, event, &fs, t0);
            assert_eq!(app.cursor(), 0, "{kind:?}");
        }
    }

    #[test]
    fn a_move_redraws_only_when_it_reaches_another_row() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();

        for (column, row, flow, hovered) in [
            (2, 2, Flow::Redraw, Some(1)),
            (30, 2, Flow::Continue, Some(1)),
            (30, 3, Flow::Redraw, Some(2)),
            (30, 6, Flow::Redraw, None),
        ] {
            let event = mouse(MouseEventKind::Moved, column, row, KeyModifiers::NONE);

            let actual = flow_for_mouse(&mut app, event, &fs, Instant::now());

            assert_eq!(actual, flow, "at {column}, {row}");
            assert_eq!(app.hovered_row(), hovered, "at {column}, {row}");
        }
    }

    #[test]
    fn what_is_drawn_over_a_row_hides_it_from_the_pointer() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let onto_row = mouse(MouseEventKind::Moved, 2, 2, KeyModifiers::NONE);
        flow_for_mouse(&mut app, onto_row, &fs, Instant::now());

        app.cover_targets(Rect::new(0, 2, 40, 1));

        assert_eq!(app.hovered_row(), None);
        let below = mouse(MouseEventKind::Moved, 2, 3, KeyModifiers::NONE);
        flow_for_mouse(&mut app, below, &fs, Instant::now());
        assert_eq!(app.hovered_row(), Some(2));
    }

    const STRIP: Rect = Rect::new(16, 0, 15, 1);

    /// What each header toggle shows, in [`Toggle::ALL`]'s order.
    fn toggle_states(app: &App) -> (SortOrder, [bool; 4]) {
        (
            app.tree().sort(),
            [
                app.tree().has_open_folder(),
                app.is_auto_collapse_on(),
                app.is_preview_visible(),
                app.are_details_shown(),
            ],
        )
    }

    #[test]
    fn a_move_redraws_only_when_the_hovered_toggle_changes() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        app.place_toggles(STRIP);
        let before = toggle_states(&app);
        let sort = Some((Toggle::Sort, Rect::new(16, 0, 3, 1)));
        let folds = Some((Toggle::Folds, Rect::new(19, 0, 3, 1)));
        let details = Some((Toggle::Details, Rect::new(28, 0, 3, 1)));

        for (column, row, expected_flow, hovered) in [
            (15, 0, Flow::Continue, None),
            (16, 0, Flow::Redraw, sort),
            (18, 0, Flow::Continue, sort),
            (19, 0, Flow::Redraw, folds),
            (30, 0, Flow::Redraw, details),
            (31, 0, Flow::Redraw, None),
            (16, 6, Flow::Continue, None),
        ] {
            let event = mouse(MouseEventKind::Moved, column, row, KeyModifiers::NONE);

            let actual = flow_for_mouse(&mut app, event, &fs, Instant::now());

            assert_eq!(actual, expected_flow, "at {column}, {row}");
            assert_eq!(app.hovered_toggle(), hovered, "at {column}, {row}");
            assert_eq!(toggle_states(&app), before, "at {column}, {row}");
        }
    }

    #[test]
    fn a_move_with_a_button_held_moves_the_hover() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        app.place_toggles(STRIP);
        let onto_sort = mouse(MouseEventKind::Moved, 16, 0, KeyModifiers::NONE);
        flow_for_mouse(&mut app, onto_sort, &fs, Instant::now());

        for (column, row, hovered) in [
            (19, 0, Some((Toggle::Folds, Rect::new(19, 0, 3, 1)))),
            (18, 1, None),
        ] {
            let drag = MouseEventKind::Drag(MouseButton::Left);
            let event = mouse(drag, column, row, KeyModifiers::NONE);

            let flow = flow_for_mouse(&mut app, event, &fs, Instant::now());

            assert_eq!(flow, Flow::Redraw, "at {column}, {row}");
            assert_eq!(app.hovered_toggle(), hovered, "at {column}, {row}");
        }
    }

    #[test]
    fn the_hovered_toggle_follows_the_strip_under_a_resting_pointer() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        app.place_toggles(STRIP);
        let onto_folds = mouse(MouseEventKind::Moved, 19, 0, KeyModifiers::NONE);
        flow_for_mouse(&mut app, onto_folds, &fs, Instant::now());

        for (strip, hovered) in [
            (STRIP, (Toggle::Folds, Rect::new(19, 0, 3, 1))),
            (
                Rect::new(19, 0, 15, 1),
                (Toggle::Sort, Rect::new(19, 0, 3, 1)),
            ),
            (
                Rect::new(19, 0, 1, 1),
                (Toggle::Sort, Rect::new(19, 0, 1, 1)),
            ),
        ] {
            app.place_toggles(strip);

            assert_eq!(app.hovered_toggle(), Some(hovered), "strip at {strip}");
        }
    }

    #[test]
    fn only_a_left_press_on_a_toggle_runs_it() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();
        let mut app = mouse_app();
        app.place_toggles(STRIP);
        let before = toggle_states(&app);
        let left = MouseEventKind::Down(MouseButton::Left);

        let presses_beside_strip = [STRIP.x - 1, STRIP.right()].map(|column| (left, column));
        let other_events_on_strip = STRIP.columns().flat_map(|cell| {
            [
                MouseEventKind::Up(MouseButton::Left),
                MouseEventKind::Down(MouseButton::Right),
                MouseEventKind::ScrollDown,
                MouseEventKind::ScrollUp,
            ]
            .map(|kind| (kind, cell.x))
        });
        for (kind, column) in presses_beside_strip
            .into_iter()
            .chain(other_events_on_strip)
        {
            let event = mouse(kind, column, 0, KeyModifiers::NONE);
            let flow = flow_for_mouse(&mut app, event, &fs, t0);
            assert_eq!(flow, Flow::Continue, "{kind:?} at {column}");
            assert_eq!(toggle_states(&app), before, "{kind:?} at {column}");
        }

        let blank_after_sort = mouse(left, STRIP.x + 1, 0, KeyModifiers::NONE);
        assert_eq!(
            flow_for_mouse(&mut app, blank_after_sort, &fs, t0),
            Flow::Redraw
        );
        assert_eq!(app.tree().sort(), SortOrder::GitStatus);
    }

    #[test]
    fn the_tree_ignores_the_mouse_while_help_the_prompt_or_the_jump_picker_is_open() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();

        for keys in ["?", "/", "zi"] {
            let mut app = mouse_app();
            feed(&mut app, keys, &fs);
            let flow = flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, t0);
            assert_eq!(flow, Flow::Continue);
            assert_eq!(app.cursor(), 0);
            assert!(app.marks().is_empty());
        }
    }

    #[test]
    fn the_tree_ignores_the_mouse_while_the_grep_prompt_or_list_shows() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();
        let events = [
            click(3, KeyModifiers::NONE),
            mouse(MouseEventKind::ScrollDown, 2, 2, KeyModifiers::NONE),
        ];

        for keys in ["g/a", "g/a<CR>"] {
            for event in events {
                let mut app = mouse_app();
                feed(&mut app, keys, &fs);

                let flow = flow_for_mouse(&mut app, event, &fs, t0);

                assert_eq!(flow, Flow::Continue, "{keys}");
                assert_eq!((app.cursor(), app.offset()), (0, 0), "{keys}");
                assert_eq!(app.active_region(), Region::Tree, "{keys}");
            }
        }
    }
}

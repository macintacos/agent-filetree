//! The tree's scroll and its cursor gliding to where a jump or the agent's work sent them, and the
//! tree or a page slowing to where the wheel sent it.

use std::num::NonZeroUsize;
use std::ops::Add;
use std::time::{Duration, SystemTime};

use agent_filetree::theme::{self, AGENT_SCROLLS, GLIDES};
use agent_filetree::tree::RowKey;

use super::App;
use super::frame_clock::FrameClock;
use super::row_lines::RowLines;
use super::view::Direction;

/// How far into its way the first frame is, so that a jump or a turn of the wheel shows as soon as
/// it is made.
const HEAD_START: Duration = Duration::from_millis(16);

/// The motion from what the last frame showed to where the view rests.
#[derive(Debug, Default)]
pub(super) struct Glide {
    /// What the view rested on at the last frame; `None` before the first and on a new root.
    rest: Option<Rest>,
    /// How far from its rest it set out.
    from: Distance,
    clock: FrameClock,
    /// How long it takes.
    takes: Duration,
    /// How far from its rest the frame being drawn shows it.
    to_go: Distance,
    /// The wheel's part of that. A page keeps its own `Coast`.
    pub(super) coast_of_tree: Coast,
}

/// A view's way to where the wheel has scrolled it.
#[derive(Debug, Default, Clone)]
pub(super) struct Coast {
    /// How many rows below its rest the last frame drew the view, or above it when negative.
    to_go: f64,
    /// How many rows the wheel has scrolled it up since that frame, or down when negative.
    turned: i32,
    /// The view's first row as the wheel last left it. Any other means that something else has
    /// moved the view.
    rest: usize,
    drawn_at: Option<SystemTime>,
}

impl Coast {
    /// Adds a turn of the wheel that took the view's first row from `from` to `to`.
    pub(super) fn turn(&mut self, from: usize, to: usize) {
        let turned = from.cast_signed() - to.cast_signed();
        self.turned += i32::try_from(turned).unwrap_or(0);
        self.rest = to;
    }

    /// Works out how many rows from `offset`, its rest, the frame at `now` draws the view: at most
    /// `height`, a screen. A view that something besides the wheel has moved shows at its rest.
    fn advance(&mut self, offset: usize, height: NonZeroUsize, now: SystemTime) {
        if offset != self.rest {
            *self = Self::default();
            return;
        }

        let since = self.drawn_at.and_then(|at| now.duration_since(at).ok());
        let left = since.map_or(0.0, |since| theme::coasted(self.to_go, since));
        let turned = theme::coasted(f64::from(self.turned), HEAD_START);
        let screen = u32::try_from(height.get()).map_or(f64::MAX, f64::from);
        self.to_go = (left + turned).clamp(-screen, screen);
        self.turned = 0;
        self.drawn_at = Some(now);
    }

    /// `to_go` in whole rows.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a part of a row can't be drawn"
    )]
    pub(super) fn rows_to_go(&self) -> isize {
        self.to_go as isize
    }
}

/// The rows a view rests on, by key, because rows can come and go above them.
#[derive(Debug, Clone, Copy)]
struct Rest {
    top: RowKey,
    /// How many lines of the block under `top` have scrolled off with it.
    past_top: usize,
    cursor: RowKey,
}

/// How many lines the view shows below where it rests, or above it when negative.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Distance {
    /// The first line shown.
    scroll: isize,
    /// The cursor's line on screen.
    cursor: isize,
}

impl Distance {
    /// Whether it is no more than a single step, which shows at once.
    fn is_step(self) -> bool {
        self.scroll.abs() <= 1 && self.cursor.abs() <= 1
    }

    /// What is left of it once a glide is `gone` thousandths of the way.
    fn after(self, gone: u64) -> Self {
        let left = isize::try_from(1000 - gone.min(1000)).unwrap_or(0);

        Self {
            scroll: self.scroll * left / 1000,
            cursor: self.cursor * left / 1000,
        }
    }
}

impl Add for Distance {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            scroll: self.scroll + other.scroll,
            cursor: self.cursor + other.cursor,
        }
    }
}

impl Glide {
    fn to_go_at(&self, now: SystemTime) -> Distance {
        self.clock
            .age(now, self.takes)
            .map_or(Distance::default(), |age| {
                self.from.after(theme::glided(age, self.takes))
            })
    }
}

impl App {
    /// Works out how far from its rest the frame at `now` draws the tree, setting out anew when a
    /// jump has moved it since the last frame, and how far from its own it draws the page.
    pub(super) fn glide(&mut self, now: SystemTime) {
        let last_to_go = self.glide.coast_of_tree.rows_to_go();
        let to_go = self.glide.to_go_at(now) + self.tree_coast();
        if let Some(moved) = self.distance_since_last_frame() {
            let height = self.view.height().get().cast_signed();
            let from = Distance {
                scroll: (to_go.scroll + moved.scroll).clamp(-height, height),
                cursor: (to_go.cursor + moved.cursor).clamp(-height, height),
            };
            self.start_glide(from, GLIDES, now);
        }

        self.coast(now);
        self.glide.to_go = self.glide.to_go_at(now) + self.tree_coast();
        self.glide.rest = self.rest();

        // The user's own hand brings these rows under the pointer, so they light up there.
        if self.glide.coast_of_tree.rows_to_go() != last_to_go {
            self.rest_pointer();
        }
    }

    /// Glides from where the view is drawn to where it rests now, after the agent's work scrolled it
    /// from `rested_at`. The cursor stays on its row all the way.
    pub(super) fn glide_from(&mut self, rested_at: usize, now: SystemTime) {
        if self.glide.rest.is_none() || !self.is_shimmer_on() {
            return;
        }

        let to_go = self.glide.to_go_at(now) + self.tree_coast();
        let moved = rested_at.cast_signed() - self.offset().cast_signed();
        let height = self.view.height().get().cast_signed();
        let scroll = (to_go.scroll + moved).clamp(-height, height);
        let from = Distance {
            scroll,
            cursor: -scroll,
        };
        self.start_glide(from, AGENT_SCROLLS, now);
        self.keep_rest();
    }

    fn start_glide(&mut self, from: Distance, takes: Duration, now: SystemTime) {
        self.glide.clock = FrameClock::started_at(now - HEAD_START);
        self.glide.from = from;
        self.glide.takes = takes;
        self.glide.coast_of_tree = Coast::default();
    }

    /// Works out how far from their rests the wheel has the frame at `now` draw the tree and the
    /// page.
    fn coast(&mut self, now: SystemTime) {
        if !self.is_shimmer_on() {
            self.glide.coast_of_tree = Coast::default();
            self.shown_page_mut().coast = Coast::default();
            return;
        }

        let (offset, height) = (self.offset(), self.view.height());
        self.glide.coast_of_tree.advance(offset, height, now);

        let page = self.shown_page_mut();
        let (offset, height) = (page.view.offset(), page.view.height());
        page.coast.advance(offset, height, now);
    }

    /// Scrolls on by the rows the wheel has yet to show, after a row was held where it is drawn.
    pub(super) fn carry_coast(&mut self) {
        let rows = self.glide.coast_of_tree.rows_to_go();
        if rows != 0 {
            let direction = if rows < 0 {
                Direction::Down
            } else {
                Direction::Up
            };
            self.view
                .wheel(direction, rows.unsigned_abs(), self.tree_lines());
        }

        self.glide.coast_of_tree.rest = self.offset();
    }

    /// How far from its rest the wheel has the frame being drawn show the tree, whose cursor stays
    /// on its row.
    fn tree_coast(&self) -> Distance {
        let scroll = self.glide.coast_of_tree.rows_to_go();

        Distance {
            scroll,
            cursor: -scroll,
        }
    }

    /// Whether the last frame drew the tree or the page short of its rest, which is what arms the
    /// glide tick. Never off screen.
    pub fn is_gliding(&self) -> bool {
        let is_short_of_rest =
            self.glide.to_go != Distance::default() || self.page().coast.rows_to_go() != 0;

        self.is_shown() && is_short_of_rest
    }

    /// Whether something has moved the view since the last frame in a way that glides.
    pub(super) fn has_jumped(&self) -> bool {
        self.distance_since_last_frame().is_some()
    }

    /// Takes where the view is now as its rest, so that what just moved it starts no glide.
    pub(super) fn keep_rest(&mut self) {
        if self.glide.rest.is_some() {
            self.glide.rest = self.rest();
        }
    }

    /// Scrolls so that `row` shows on the view's line `line`, and returns whether the lines leave
    /// room for that.
    pub(super) fn hold_row(&mut self, row: usize, line: usize) -> bool {
        let lines = self.tree_lines();
        self.view.hold(row, line, lines);

        lines.line_of(row) == self.offset() + line
    }

    /// [`App::hold_row`] for a row that goes before the cursor's, which it leaves where that puts it,
    /// with its peek cut off or off screen.
    pub(super) fn scroll_row_to(&mut self, row: usize, line: usize) -> bool {
        let lines = self.tree_lines();
        let (from, to) = (self.offset(), lines.line_of(row).saturating_sub(line));
        let direction = if to < from {
            Direction::Up
        } else {
            Direction::Down
        };
        self.view.wheel(direction, to.abs_diff(from), lines);

        lines.line_of(row) == self.offset() + line
    }

    /// The first of [`App::drawn_lines`] that the frame being drawn shows.
    pub fn drawn_offset(&self) -> usize {
        self.offset()
            .saturating_add_signed(self.glide.to_go.scroll)
            .saturating_sub(self.lines_to_unfold_above())
    }

    /// [`App::drawn_offset`] as it will be once a glide under way has ended.
    pub(super) fn offset_after_glide(&self) -> usize {
        let to_glide = self.glide.to_go.scroll - self.glide.coast_of_tree.rows_to_go();

        self.drawn_offset().saturating_add_signed(-to_glide)
    }

    /// The row the frame being drawn has the cursor on.
    pub fn drawn_cursor(&self) -> usize {
        let cursor = self.shown_cursor();
        if self.glide.to_go == Distance::default() {
            return cursor;
        }

        let lines = self.tree_lines();
        let line = (lines.line_of(cursor))
            .saturating_add_signed(self.glide.to_go.scroll + self.glide.to_go.cursor);
        lines.row_to(line)
    }

    /// How far the view has moved from where the last frame rested; `None` when that starts no
    /// glide: the wheel moved it, it moved no more than a step, a row it rested on is gone, or
    /// motion is off.
    fn distance_since_last_frame(&self) -> Option<Distance> {
        if self.view.is_wheeled() || !self.is_shimmer_on() {
            return None;
        }
        let rest = self.glide.rest?;
        let lines = self.tree_lines();
        let height = self.view.height().get();

        let old_offset = lines.line_of(self.row_with(rest.top)?) + rest.past_top;
        let old_cursor = self.row_with(rest.cursor)?;
        let old_line = lines.line_of(old_cursor);
        let was_on_screen = (old_offset..old_offset + height).contains(&old_line);
        // Counted in rows, because a peek's lines can lie between the two.
        if was_on_screen && old_cursor.abs_diff(self.shown_cursor()) == 1 {
            return None;
        }

        let old_screen_line = old_line.saturating_sub(old_offset).min(height - 1);
        let new_screen_line = line_on_screen(lines, self.shown_cursor(), self.offset());
        let distance = Distance {
            scroll: old_offset.cast_signed() - self.offset().cast_signed(),
            // An open menu lies beside its row from its first frame.
            cursor: if self.menu.is_some() {
                0
            } else {
                old_screen_line.cast_signed() - new_screen_line.cast_signed()
            },
        };

        (!distance.is_step()).then_some(distance)
    }

    fn rest(&self) -> Option<Rest> {
        let lines = self.tree_lines();
        let top_row = lines.row_to(self.offset());

        Some(Rest {
            top: self.rows.get(top_row)?.key(),
            past_top: self.offset().saturating_sub(lines.line_of(top_row)),
            cursor: self.rows.get(self.shown_cursor())?.key(),
        })
    }
}

/// The line on screen that `row` is on, in a view whose first line is `offset`.
fn line_on_screen(lines: RowLines, row: usize, offset: usize) -> usize {
    lines.line_of(row).saturating_sub(offset)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::rex::Device;
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree::watch::Changes;
    use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::mouse::tests::{app_with_page_beside, click_at, wheel_at};
    use crate::app::preview::tests::done;
    use crate::app::tests::{app_with_tree, feed};
    use crate::app::touch::tests::swipe;
    use crate::app::{AppEvent, Cause, flow_for_event, flow_for_mouse};
    use crate::{test_fs, ui};

    const HEIGHT: usize = 10;
    const FRAME: Duration = Duration::from_millis(16);

    /// Forty files, ten of them on screen, drawn once with the cursor on the first.
    fn app() -> App {
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &test_fs::flat_fs(40));
        let mut app = app_with_tree(tree.unwrap());
        app.set_viewport(HEIGHT);
        app.set_areas(Rect::new(0, 0, 40, 10), None);
        app.glide(test_fs::now());
        app
    }

    fn press(app: &mut App, keys: &str) {
        feed(app, keys, &test_fs::flat_fs(40));
    }

    /// Long after every glide that sets out at the fixture's now.
    fn later() -> SystemTime {
        test_fs::now() + 20 * GLIDES
    }

    /// Lets a glide run out.
    fn settle(app: &mut App) {
        app.glide(test_fs::now());
        app.glide(test_fs::now() + GLIDES);
    }

    /// `app` at rest with the cursor on its 21st file, whose peek is open.
    fn app_with_peek() -> App {
        let mut app = app();
        press(&mut app, "20jl");
        let job = app.take_preview_request().unwrap();
        app.apply_preview(done(job.path, 100));
        settle(&mut app);
        assert!(app.peek_row().is_some());
        app
    }

    /// Adds six files between the second and the third, as another program does.
    fn add_files_after_the_second(app: &mut App) {
        add_files(app, "f001");
    }

    /// Adds six files under the one named `above`.
    fn add_files(app: &mut App, above: &str) {
        let mut fs = test_fs::flat_fs(40);
        let added = (0..6).map(|n| test_fs::file(&format!("{above}-{n}"), 1, 1));
        fs.dirs.get_mut(Path::new("/w")).unwrap().extend(added);
        let changes = Changes {
            paths: [PathBuf::from(format!("/w/{above}-0"))].into(),
            ..Changes::default()
        };
        flow_for_event(app, AppEvent::Changed(changes), &fs);
    }

    /// Draws `app`'s frame at `now` in a pane `height` rows tall, two of them not the tree's.
    fn draw_frame(app: &mut App, height: u16, now: SystemTime) -> Terminal<TestBackend> {
        app.advance(now, &test_fs::flat_fs(40));
        let mut terminal = Terminal::new(TestBackend::new(42, height)).unwrap();
        terminal.draw(|frame| ui::draw(frame, app, now)).unwrap();
        terminal
    }

    /// The first line and the cursor's line on screen that each frame shows, from `after` its
    /// first.
    fn frames(app: &mut App, after: Duration) -> Vec<(usize, usize)> {
        (0..=10)
            .map(|frame| {
                app.glide(test_fs::now() + after + FRAME * frame);
                (app.drawn_offset(), app.drawn_cursor() - app.drawn_offset())
            })
            .collect()
    }

    #[test]
    fn a_jump_slows_into_place_from_its_first_frame() {
        let mut app = app();

        press(&mut app, "G");
        let frames = frames(&mut app, Duration::ZERO);

        let offsets: Vec<_> = frames.iter().map(|frame| frame.0).collect();
        assert!(offsets.is_sorted(), "{offsets:?}");
        assert!((21..30).contains(&offsets[0]), "{offsets:?}");
        assert_eq!(offsets[10], 30);
        let steps: Vec<_> = offsets.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(steps.iter().all(|&step| step <= 3), "{steps:?}");
        assert!(!app.is_gliding());
    }

    #[test]
    fn the_cursor_crosses_the_screen_to_where_it_went() {
        let mut app = app();

        press(&mut app, "8j");
        let frames = frames(&mut app, Duration::ZERO);

        let lines: Vec<_> = frames.iter().map(|frame| frame.1).collect();
        assert!(lines.is_sorted() && (1..8).contains(&lines[0]), "{lines:?}");
        assert_eq!(lines[10], 8);
        assert!(frames.iter().all(|frame| frame.0 == 0), "{frames:?}");
    }

    #[test]
    fn a_page_scrolls_under_a_cursor_that_stays_on_its_line() {
        let mut app = app();
        press(&mut app, "4j");
        app.glide(test_fs::now());
        let start = GLIDES;
        app.glide(test_fs::now() + start);

        press(&mut app, "<C-d>");
        let frames = frames(&mut app, start);

        assert!(frames.iter().all(|frame| frame.1 == 4), "{frames:?}");
        assert!((1..5).contains(&frames[0].0), "{frames:?}");
        assert_eq!(frames[10].0, 5);
    }

    #[test]
    fn a_single_step_shows_at_once() {
        for keys in ["j", "9jj"] {
            let mut app = app();
            press(&mut app, keys);
            app.glide(test_fs::now());
            app.glide(test_fs::now() + GLIDES);
            press(&mut app, "j");
            app.glide(test_fs::now() + GLIDES);

            assert_eq!(app.drawn_offset(), app.offset(), "after {keys}j");
            assert_eq!(app.drawn_cursor(), app.cursor(), "after {keys}j");
            assert!(!app.is_gliding(), "after {keys}j");
        }
    }

    #[test]
    fn a_fast_scroll_slows_to_its_rest() {
        let mut app = app();

        turn_wheel(&mut app, 10);
        let offsets: Vec<_> = (0..=15)
            .map(|frame| {
                app.glide(test_fs::now() + FRAME * frame);
                app.drawn_offset()
            })
            .collect();

        assert_eq!(app.offset(), 10);
        assert!((1..5).contains(&offsets[0]), "{offsets:?}");
        let steps: Vec<_> = offsets.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(steps.iter().all(|&step| step <= 2), "{offsets:?}");
        assert!((7..10).contains(&offsets[8]), "{offsets:?}");
        assert_eq!(offsets[15], 10);
        assert!(!app.is_gliding());
    }

    #[test]
    fn a_flick_trails_by_a_screen_at_most() {
        let mut app = app();

        turn_wheel(&mut app, 30);
        app.glide(test_fs::now());

        assert_eq!(app.drawn_offset(), 30 - HEIGHT);
    }

    #[test]
    fn a_slow_scroll_shows_each_row_at_once() {
        let mut app = app();

        for turn in 1..=5 {
            turn_wheel(&mut app, 1);
            app.glide(test_fs::now() + 12 * FRAME * turn);

            assert_eq!(app.drawn_offset(), app.offset(), "turn {turn}");
            assert!(!app.is_gliding(), "turn {turn}");
        }
    }

    #[test]
    fn a_fast_scroll_carries_the_cursor_with_its_row() {
        let mut app = app();
        press(&mut app, "8j");
        settle(&mut app);

        turn_wheel(&mut app, 6);
        app.glide(later());

        assert!(app.is_gliding());
        assert_eq!(app.drawn_cursor(), app.cursor());
    }

    #[test]
    fn the_hover_follows_the_rows_a_fast_scroll_brings() {
        let mut app = app();
        draw_frame(&mut app, 12, test_fs::now());
        mouse(&mut app, MouseEventKind::Moved, 6);
        let hovered_line = |app: &App| app.hovered_row().map(|row| row - app.drawn_offset());
        let before = hovered_line(&app);
        assert!(before.is_some());

        turn_wheel(&mut app, 10);

        for frame in 1..=15 {
            draw_frame(&mut app, 12, test_fs::now() + FRAME * frame);
            assert_eq!(hovered_line(&app), before, "frame {frame}");
        }
        assert_eq!(app.drawn_offset(), 10);
    }

    #[test]
    fn a_fast_scroll_carries_on_as_the_rows_are_refreshed() {
        let same_rows = |app: &mut App| app.refresh_rows(Cause::User(app.cursor_node()));
        let above = |app: &mut App| add_files(app, "f001");
        let below = |app: &mut App| add_files(app, "f039");
        for (case, refresh, rest) in [
            ("same rows", &same_rows as &dyn Fn(&mut App), 10),
            ("files above the pointer", &above, 16),
            ("files below it", &below, 10),
        ] {
            for is_drawn in [true, false] {
                let mut app = app();
                mouse(&mut app, MouseEventKind::Moved, 6);
                turn_wheel(&mut app, 10);
                if is_drawn {
                    app.glide(test_fs::now());
                }
                let pointed = |app: &App| app.rows()[app.row_under_pointer().unwrap()].id;
                let before = pointed(&app);

                refresh(&mut app);

                assert_eq!(pointed(&app), before, "{case}, {is_drawn}");
                app.glide(test_fs::now() + FRAME);
                assert!(app.is_gliding(), "{case}, {is_drawn}");
                app.glide(test_fs::now() + 20 * FRAME);
                assert_eq!(app.drawn_offset(), rest, "{case}, {is_drawn}");
            }
        }
    }

    #[test]
    fn a_jump_during_a_fast_scroll_gets_where_it_goes_as_the_rows_are_refreshed() {
        let mut app = app();
        turn_wheel(&mut app, 10);
        app.glide(test_fs::now());
        press(&mut app, "G");
        mouse(&mut app, MouseEventKind::Moved, 6);

        app.refresh_rows(Cause::User(app.cursor_node()));

        app.glide(test_fs::now() + FRAME);
        app.glide(later());
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (30, 39));
    }

    #[test]
    fn a_page_the_wheel_drags_the_cursor_of_keeps_it_at_the_edge_that_is_drawn() {
        let mut app = app_with_page_beside();
        let mut now = later();
        for (turn, line) in [
            (MouseEventKind::ScrollDown, 0),
            (MouseEventKind::ScrollUp, 4),
        ] {
            for _ in 0..10 {
                wheel_at(&mut app, (45, 2), turn);
            }

            for frame in 0..=20 {
                app.glide(now + FRAME * frame);
                let lit = app.drawn_page_cursor_rows().start;
                assert_eq!(lit - app.drawn_page_offset(), line, "{turn:?}, {frame}");
            }
            assert_eq!(app.drawn_page_cursor_rows(), app.page_cursor_rows());
            now += 40 * FRAME;
        }
    }

    #[test]
    fn a_page_cursor_the_wheel_does_not_reach_stays_on_its_row() {
        let mut app = app_with_page_beside();
        press(&mut app, "4j");

        for _ in 0..3 {
            wheel_at(&mut app, (45, 2), MouseEventKind::ScrollDown);
        }
        app.glide(later());

        assert!(app.drawn_page_offset() < app.page_offset());
        assert_eq!(app.drawn_page_cursor_rows(), 4..5);
    }

    #[test]
    fn the_next_files_page_shows_from_its_first_row_after_a_flick_to_the_top_of_the_last() {
        let mut app = app_with_page_beside();
        for turn in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
            for _ in 0..10 {
                wheel_at(&mut app, (45, 2), turn);
            }
            app.glide(later());
        }
        assert_eq!(app.page_offset(), 0);
        assert_ne!(app.drawn_page_offset(), 0);

        press(&mut app, "<Esc>j<CR>");
        let job = app.take_preview_request().unwrap();
        app.apply_preview(done(job.path, 100));
        app.lay_out_page(40, 5);
        app.glide(later() + FRAME);

        assert_eq!(app.drawn_page_offset(), 0);
        assert!(!app.is_gliding());
    }

    #[test]
    fn a_jump_during_a_fast_scroll_sets_out_from_where_the_tree_is() {
        let mut app = app();
        turn_wheel(&mut app, 10);
        app.glide(test_fs::now());
        let before = app.drawn_offset();

        press(&mut app, "gg");
        app.glide(test_fs::now());

        assert!((1..=before).contains(&app.drawn_offset()), "from {before}");
        app.glide(later());
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (0, 0));
    }

    #[test]
    fn a_fast_scroll_of_a_page_slows_to_its_rest_unless_a_finger_makes_it() {
        for device in [Device::Computer, Device::Touchscreen] {
            let mut app = app_with_page_beside();
            app.device_found(device);
            app.glide(test_fs::now());

            for _ in 0..10 {
                wheel_at(&mut app, (45, 2), MouseEventKind::ScrollDown);
            }
            app.glide(later());

            let is_by_mouse = device == Device::Computer;
            assert_eq!(app.page_offset(), 10);
            assert_eq!(app.drawn_page_offset() < 10, is_by_mouse, "{device:?}");
            assert_eq!(app.is_gliding(), is_by_mouse, "{device:?}");
            app.glide(later() + 20 * FRAME);
            assert_eq!(app.drawn_page_offset(), 10, "{device:?}");
            assert!(!app.is_gliding(), "{device:?}");
        }
    }

    #[test]
    fn a_key_in_a_page_acts_at_once_during_a_fast_scroll() {
        let mut app = app_with_page_beside();
        for _ in 0..10 {
            wheel_at(&mut app, (45, 2), MouseEventKind::ScrollDown);
        }
        app.glide(later());

        press(&mut app, "G");
        app.glide(later() + FRAME);

        assert_eq!(app.drawn_page_offset(), app.page_offset());
    }

    #[test]
    fn a_jump_during_a_glide_sets_out_from_where_the_tree_is() {
        let mut app = app();
        press(&mut app, "G");
        app.glide(test_fs::now());
        app.glide(test_fs::now() + 2 * FRAME);
        let before = app.drawn_offset();

        press(&mut app, "gg");
        app.glide(test_fs::now() + 2 * FRAME);

        assert!(app.drawn_offset() < before && app.drawn_offset() > 0);
        app.glide(test_fs::now() + 2 * FRAME + GLIDES);
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (0, 0));
    }

    #[test]
    fn a_second_half_page_carries_on_from_the_first() {
        let mut app = app();
        press(&mut app, "<C-d>");
        app.glide(test_fs::now());
        let before = app.drawn_offset();

        press(&mut app, "<C-d>");
        app.glide(test_fs::now());

        let drawn = app.drawn_offset();
        assert!((before..=before + 3).contains(&drawn), "{before}, {drawn}");
    }

    #[test]
    fn a_step_past_an_open_peek_shows_at_once() {
        for (keys, step) in [("", "j"), ("j", "k")] {
            let mut app = app_with_peek();
            if !keys.is_empty() {
                press(&mut app, keys);
            }
            settle(&mut app);

            press(&mut app, step);
            app.glide(later());

            assert!(!app.is_gliding(), "{step}");
            assert_eq!(app.drawn_offset(), app.offset(), "{step}");
            assert_eq!(app.drawn_cursor(), app.cursor(), "{step}");
        }
    }

    #[test]
    fn a_swipe_of_many_rows_between_two_frames_shows_at_once() {
        let mut app = app();
        settle(&mut app);

        swipe(&mut app, (20, 1), 9);
        swipe(&mut app, (20, 1), 9);
        app.glide(later());

        assert!(!app.is_gliding());
        assert_eq!(app.drawn_cursor(), 16);
    }

    #[test]
    fn a_step_during_a_glide_leaves_it_to_finish() {
        let mut app = app();
        press(&mut app, "G");
        app.glide(test_fs::now());
        let before = app.drawn_offset();

        press(&mut app, "k");
        app.glide(test_fs::now() + FRAME);

        assert!(app.is_gliding());
        assert!((before..30).contains(&app.drawn_offset()));
        app.glide(later());
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (30, 38));
    }

    #[test]
    fn a_step_glides_back_to_a_cursor_the_wheel_left_off_screen() {
        let mut app = app();
        turn_wheel(&mut app, 15);
        app.glide(test_fs::now());
        app.glide(test_fs::now() + 10 * GLIDES);

        press(&mut app, "j");
        app.glide(later());

        assert!(app.is_gliding());
        assert!(app.drawn_offset() > app.offset());
    }

    #[test]
    fn a_press_during_a_glide_goes_to_the_row_drawn_there() {
        let mut app = app();
        press(&mut app, "G");
        let terminal = draw_frame(&mut app, 12, test_fs::now());
        assert_ne!(app.drawn_offset(), app.offset());

        click_at(&mut app, (20, 4), 0);

        let drawn = terminal.backend().to_string();
        let row = drawn.lines().nth(4).unwrap();
        let clicked = app.tree().node(app.rows()[app.cursor()].id).name();
        assert!(
            row.contains(clicked.to_str().unwrap()),
            "{clicked:?}: {row}"
        );
    }

    #[test]
    fn a_new_height_shows_at_once() {
        let mut app = app();
        press(&mut app, "G");
        settle(&mut app);
        draw_frame(&mut app, 12, later());

        draw_frame(&mut app, 8, later());
        assert_eq!(app.offset(), 34);
        draw_frame(&mut app, 8, later());

        assert_eq!(app.drawn_offset(), 34);
        assert!(!app.is_gliding());
    }

    #[test]
    fn the_cursor_stays_on_its_line_as_files_come_above_it_wherever_the_pointer_rests() {
        for pointed in [0, 6] {
            let mut app = app();
            press(&mut app, "5j");
            settle(&mut app);
            mouse(&mut app, MouseEventKind::Moved, pointed);

            add_files_after_the_second(&mut app);

            let frames = frames(&mut app, GLIDES);
            assert!(
                frames.iter().all(|&frame| frame == (6, 5)),
                "{pointed}: {frames:?}"
            );
        }
    }

    #[test]
    fn the_cursor_stays_on_its_line_as_a_peek_above_it_folds() {
        let mut app = app_with_peek();
        press(&mut app, "jj");
        settle(&mut app);
        let line = |app: &App| app.tree_lines().line_of(app.drawn_cursor()) - app.drawn_offset();
        let before = line(&app);

        app.fold_peek();

        for frame in 0..=10 {
            app.glide(later() + FRAME * frame);
            assert_eq!(line(&app), before, "frame {frame}");
        }
    }

    #[test]
    fn a_jump_glides_when_a_peek_folds_in_the_same_frame() {
        let mut app = app_with_peek();

        press(&mut app, "G");
        app.fold_peek();
        app.glide(later());

        assert!(app.drawn_offset() < app.offset());
    }

    #[test]
    fn a_jump_glides_when_rows_are_held_in_the_same_frame() {
        let point_and_add = |app: &mut App| {
            mouse(app, MouseEventKind::Moved, 6);
            add_files_after_the_second(app);
        };
        let jump = |app: &mut App| press(app, "G");
        for steps in [
            [&point_and_add as &dyn Fn(&mut App), &jump],
            [&jump, &point_and_add],
        ] {
            let mut app = app();
            press(&mut app, "5j");
            settle(&mut app);

            for step in steps {
                step(&mut app);
            }
            app.glide(later());

            assert!(app.drawn_offset() < app.offset());
        }
    }

    #[test]
    fn nothing_glides_with_motion_off() {
        let mut app = app();
        app.sections.shimmer.enabled = false;

        turn_wheel(&mut app, 10);
        app.glide(test_fs::now());
        assert_eq!(app.drawn_offset(), 10);

        press(&mut app, "G");
        app.glide(test_fs::now());
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (30, 39));
        assert!(!app.is_gliding());
    }

    /// Turns the wheel down `turns` times between two frames.
    fn turn_wheel(app: &mut App, turns: usize) {
        for _ in 0..turns {
            mouse(app, MouseEventKind::ScrollDown, 5);
        }
    }

    fn mouse(app: &mut App, kind: MouseEventKind, row: u16) {
        let event = MouseEvent {
            kind,
            column: 5,
            row,
            modifiers: KeyModifiers::NONE,
        };
        flow_for_mouse(app, event, &test_fs::flat_fs(40), test_fs::now());
    }
}

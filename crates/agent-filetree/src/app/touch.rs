//! A finger's taps and swipes: telling them from a mouse's clicks and turns of the wheel, and what
//! they do to the tree and to a row's menu.
//!
//! A tap comes as a click, and a swipe as turns of the wheel. A row is too thin to hit with a
//! fingertip, so a swipe over the tree moves its cursor, and a tap anywhere there acts on the
//! cursor's row; a second tap opens that row's menu. While it is open, a swipe moves its cursor, a
//! tap anywhere runs the item under that, and a second tap closes it. Each tap waits `DOUBLE_TAP`
//! for a second before it acts. A swipe scrolls only what it started on, whatever it crosses.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::rex::Device;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyModifiers, MouseEventKind};
use ratatui::layout::{Margin, Position};

use super::menu::Opener;
use super::mouse::{Scrolled, Target};
use super::preview::Region;
use super::view::Direction;
use super::{App, Flow};

/// How long a tap waits to see whether a second makes it a double tap. A thumb's two came 200 ms
/// apart, and every single tap acts this much later.
const DOUBLE_TAP: Duration = Duration::from_millis(250);
/// How many rows show past the cursor as a finger moves it, so that the user sees what comes.
const SWIPE_CONTEXT: usize = 3;
/// How many cells a fingertip covers to each side of the one it is on, and above and below it.
const FINGERTIP: Margin = Margin::new(3, 1);
/// How long a thumb can stay still in the middle of a swipe; one stopped for 1.7 s. A turn that
/// comes later starts another.
const SWIPE_PAUSE: Duration = Duration::from_secs(2);
/// The longest gap between two turns of a thumb fast enough to skip rows, which came 31 ms apart. A
/// thumb takes longer to land somewhere else and cross a row there.
const SKIPPING_GAP: Duration = Duration::from_millis(50);

/// What tells a finger from a mouse, and one tap from the next.
#[derive(Debug, Default)]
pub(super) struct TouchInput {
    /// The cell the last move or drag reported, not its `text_cell`, which a new layout changes.
    reached: Option<Position>,
    /// What the last press, turn of the wheel or move came from.
    pointing: Pointing,
    /// What Rex last said the pane is used on.
    device: Device,
    question: DeviceQuestion,
    waiting: Option<WaitingTap>,
    swipe: Option<Swipe>,
}

/// The swipe that the last turn of the wheel was part of. Rex reports neither where a finger lands
/// nor that it lifts, so where and when the next turn comes tell whether it is part of it too.
#[derive(Debug, Clone, Copy)]
struct Swipe {
    /// The first cell it came to where something scrolls. A cell, because a key can open a list or
    /// a page there before the swipe ends.
    from: Position,
    /// The cell its last turn came at.
    last_cell: Position,
    /// When its last turn came.
    when: SystemTime,
}

impl Swipe {
    /// Whether a turn at `at` comes from the finger that made this swipe, still down, or from its
    /// flick.
    fn goes_on(&self, at: Position, now: SystemTime) -> bool {
        let gap = now.duration_since(self.when).unwrap_or_default();
        let is_under_fingertip = self.last_cell.x.abs_diff(at.x) <= FINGERTIP.horizontal
            && self.last_cell.y.abs_diff(at.y) <= FINGERTIP.vertical;

        gap <= SKIPPING_GAP || (is_under_fingertip && gap <= SWIPE_PAUSE)
    }
}

/// What a press or a turn of the wheel came from. A finger's comes on a touchscreen with no move to
/// its cell first. One from an iPad's trackpad or mouse looks the same, because Rex's app reports no
/// moves of the pointer while no button is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pointing {
    #[default]
    Mouse,
    Finger,
}

/// Where asking Rex what the pane is used on stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DeviceQuestion {
    #[default]
    Due,
    Asked,
    /// Asked before something that may change the answer, so due again once it comes.
    AskedTooSoon,
    Answered,
}

/// A finger's tap on the tree or a row's menu, which waits `DOUBLE_TAP` for a second.
#[derive(Debug)]
struct WaitingTap {
    on: Tapped,
    /// The cursor's row, which the tap is for.
    path: PathBuf,
    at: SystemTime,
}

/// What a tap that waits is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tapped {
    Row,
    Peek,
    MenuButton,
    /// The open menu's item at this index.
    Item(usize),
}

impl App {
    /// Tells a finger from a mouse as an event of `kind` comes at `at`. What comes from a computer
    /// with no move before it may be the first touch since the user went to their phone, so it asks
    /// Rex again, once for each cell a mouse at rest is on. Anything but a turn of the wheel means
    /// that a finger has lifted since its last swipe.
    pub(super) fn note_pointing(&mut self, kind: MouseEventKind, at: Position) {
        if !matches!(kind, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp) {
            self.touch.swipe = None;
        }

        self.touch.pointing = match kind {
            MouseEventKind::Up(_) => return,
            MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                self.touch.reached = Some(at);
                Pointing::Mouse
            }
            _ if self.touch.reached == Some(at) => Pointing::Mouse,
            _ if self.touch.device == Device::Touchscreen => Pointing::Finger,
            _ => {
                self.ask_device();
                self.touch.reached = Some(at);
                Pointing::Mouse
            }
        };
    }

    /// Whether the last press, turn of the wheel or move was a finger's, or the pane is on a
    /// touchscreen and none has come yet.
    pub(super) fn is_by_finger(&self) -> bool {
        self.touch.pointing == Pointing::Finger
    }

    /// Whether the pane is on a phone or a tablet, whose controls show without a pointer on them.
    pub fn is_on_touchscreen(&self) -> bool {
        self.touch.device == Device::Touchscreen
    }

    /// The cell that a finger at `at` means: the nearest one of a small control that the fingertip
    /// covers, unless it is on something with a tap of its own.
    pub(super) fn touched_cell(&self, at: Position) -> Position {
        if !self.is_by_finger() || self.menu.is_some() || self.is_palette_open() {
            return at;
        }

        self.nearest_control(at, FINGERTIP).unwrap_or(at)
    }

    /// Has Rex asked what the pane is used on, once more when it has yet to answer.
    pub(super) fn ask_device(&mut self) {
        if !self.is_in_rex() {
            return;
        }

        self.touch.question = match self.touch.question {
            DeviceQuestion::Due | DeviceQuestion::Answered => DeviceQuestion::Due,
            DeviceQuestion::Asked | DeviceQuestion::AskedTooSoon => DeviceQuestion::AskedTooSoon,
        };
    }

    /// Whether to ask Rex now what the pane is used on; the answer goes to `device_found`.
    pub fn take_device_question(&mut self) -> bool {
        let is_due = self.touch.question == DeviceQuestion::Due;
        if is_due {
            self.touch.question = DeviceQuestion::Asked;
        }

        is_due
    }

    /// Takes in what Rex says the pane is used on. Another device than before starts with no pointer
    /// in the pane, and a touchscreen as if a finger had just left it.
    pub(super) fn device_found(&mut self, device: Device) -> Flow {
        let is_due_again = self.touch.question == DeviceQuestion::AskedTooSoon;
        self.touch.question = if is_due_again {
            DeviceQuestion::Due
        } else {
            DeviceQuestion::Answered
        };

        let has_changed = self.touch.device != device;
        if has_changed {
            self.touch.device = device;
            self.touch.reached = None;
            self.touch.pointing = match device {
                Device::Computer => Pointing::Mouse,
                Device::Touchscreen => Pointing::Finger,
            };
            self.forget_pointer();
        }

        // A due question goes to Rex as the next frame is drawn.
        if has_changed || is_due_again {
            Flow::Redraw
        } else {
            Flow::Continue
        }
    }

    /// How many of a row's last cells press its menu's button. For a mouse that is a fact's last
    /// one too, because a lone glyph is hard to hit. A fingertip covers about six on a phone.
    pub(super) fn menu_button_cells(&self) -> u16 {
        match self.touch.pointing {
            Pointing::Mouse => 3,
            Pointing::Finger => 6,
        }
    }

    /// What the user means to press where `target` is: a finger on the tree means the row its swipes
    /// put the cursor on.
    pub(super) fn aimed_at(&self, target: Target) -> Target {
        if !self.is_by_finger() {
            return target;
        }

        let is_on_another_rows_peek = || self.peek_row().is_some_and(|row| row != self.cursor());
        match target {
            Target::Row(_) | Target::Fold(_) => Target::Row(self.cursor()),
            Target::Tree if !self.rows.is_empty() => Target::Row(self.cursor()),
            Target::Peek | Target::Expander if is_on_another_rows_peek() => {
                Target::Row(self.cursor())
            }
            _ => target,
        }
    }

    /// Moves the cursor of the open menu or of the tree by a row, or scrolls what else the swipe
    /// that comes to `at` started on.
    pub(super) fn swipe(&mut self, at: Position, direction: Direction, now: SystemTime) -> Flow {
        let pointer_flow = self.move_pointer(None);
        if let Some(menu) = &self.menu {
            self.point_menu_at(swiped(menu.cursor(), direction));
            return Flow::Redraw;
        }

        match self.scrolled_by_swipe(at, now) {
            Some(Scrolled::Region(Region::Tree)) => {
                self.give_to_user();
                self.take_keys_to_tree();
                let row = swiped(self.cursor(), direction);
                self.view.move_near(row, SWIPE_CONTEXT, self.tree_lines());
                self.keep_rest();

                Flow::Redraw
            }
            Some(scrolled) => pointer_flow.max(self.scroll(scrolled, direction)),
            None => pointer_flow,
        }
    }

    /// What the swipe that comes to `at` scrolls: what is where it started.
    fn scrolled_by_swipe(&mut self, at: Position, now: SystemTime) -> Option<Scrolled> {
        let ongoing = self.touch.swipe.filter(|swipe| swipe.goes_on(at, now));
        let from = ongoing.map_or(at, |swipe| swipe.from);
        let scrolled = self.scrolled_at(from);
        self.touch.swipe = scrolled.map(|_| Swipe {
            from,
            last_cell: at,
            when: now,
        });

        scrolled
    }

    /// Has a tap on the tree or a row's menu wait for a second, which opens the menu, or closes it,
    /// wherever it lands. A tap on anything else clicks it.
    pub(super) fn tap(&mut self, target: Target, fs: &impl Fs, now: SystemTime) -> Flow {
        // The loop may not have got to a tap whose time is up.
        let last_flow = self.finish_tap(now, fs);
        if self.touch.waiting.take().is_some() {
            self.flip_menu();
            return Flow::Redraw;
        }

        let on = match target {
            Target::Row(_) => Tapped::Row,
            Target::Peek => Tapped::Peek,
            Target::MenuButton(_) => Tapped::MenuButton,
            Target::Item(index) if self.menu.is_some() => Tapped::Item(index),
            _ => return last_flow.max(self.click_target(target, KeyModifiers::NONE, fs, now)),
        };
        if !matches!(on, Tapped::Item(_)) {
            self.give_to_user();
            self.take_keys_to_tree();
            self.view.move_to(self.cursor(), self.tree_lines());
        }
        self.touch.waiting =
            (self.row_or_folder_path(self.cursor())).map(|path| WaitingTap { on, path, at: now });

        Flow::Redraw
    }

    /// How long a tap still waits at `now` for a second, if one does.
    pub(super) fn next_tap_end(&self, now: SystemTime) -> Option<Duration> {
        let tap = self.touch.waiting.as_ref()?;
        let waited = now.duration_since(tap.at).unwrap_or_default();

        Some(DOUBLE_TAP.saturating_sub(waited))
    }

    /// Does what a tap asks once no second can follow it.
    pub fn finish_tap(&mut self, now: SystemTime, fs: &impl Fs) -> Flow {
        if self.next_tap_end(now) != Some(Duration::ZERO) {
            return Flow::Continue;
        }
        let flow = self.act_on_tap(fs);
        self.note_selection();

        flow
    }

    /// Does what the waiting tap asks, unless its row is no longer the cursor's.
    pub(super) fn act_on_tap(&mut self, fs: &impl Fs) -> Flow {
        let Some(tap) = self.touch.waiting.take() else {
            return Flow::Continue;
        };
        if self.row_or_folder_path(self.cursor()).as_ref() != Some(&tap.path) {
            return Flow::Redraw;
        }

        match tap.on {
            Tapped::Row => {
                self.marks.drop_range();
                self.flip_cursors_row(fs);
            }
            Tapped::Peek => {
                self.enter_page();
            }
            Tapped::MenuButton => self.flip_menu(),
            Tapped::Item(index) => return self.run_item(index, fs).max(Flow::Redraw),
        }

        Flow::Redraw
    }

    /// Whether a tap waits for a second.
    pub fn is_tap_waiting(&self) -> bool {
        self.touch.waiting.is_some()
    }

    /// Opens the menu of the cursor's row, or closes it.
    fn flip_menu(&mut self) {
        if self.menu.take().is_none() {
            self.open_menu(self.cursor(), Opener::Tap);
        }
    }

    /// Opens or closes the cursor's folder, or its file's peek.
    fn flip_cursors_row(&mut self, fs: &impl Fs) {
        let is_folder = self
            .cursor_node()
            .is_some_and(|id| self.tree.node(id).kind() == &Kind::Dir);
        if is_folder {
            self.flip_fold(self.cursor(), fs);
        } else {
            self.flip_peek(fs);
        }
    }
}

/// The row a finger moves the cursor to from `cursor` as it crosses one. It scrolls up as it goes
/// down, and the cursor goes the finger's way.
fn swiped(cursor: usize, direction: Direction) -> usize {
    match direction {
        Direction::Up => cursor.saturating_add(1),
        Direction::Down => cursor.saturating_sub(1),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use agent_filetree::rex::News;
    use agent_filetree::watch::Changes;
    use crossterm::event::Event;
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::mouse::tests::{
        CRATES, NAME, PRESS, RELEASE, TREE, after, app_with_page_beside, click_at, draw_rows,
        flat_mouse_app, load_and_draw, mouse_app, move_to, send, send_over, tall_app,
    };
    use crate::app::tests::{feed, is_open};
    use crate::app::{AppEvent, CursorState, flow_for_event, flow_for_input, look};
    use crate::test_fs;

    /// Touches `at` with a finger and lets go, on the phone the pane is on.
    pub(crate) fn touch_at(app: &mut App, at: (u16, u16), millis: u64) -> Flow {
        app.device_found(Device::Touchscreen);
        send(app, PRESS, at, millis);
        send(app, RELEASE, at, millis)
    }

    /// Taps `at` once, and lets the time for a second tap pass.
    pub(crate) fn tap_at(app: &mut App, at: (u16, u16), millis: u64) -> Flow {
        touch_at(app, at, millis);
        app.finish_tap(after(millis) + DOUBLE_TAP, &test_fs::fixture_fs())
    }

    /// Taps `at` twice, as fast as a finger does.
    pub(crate) fn double_tap_at(app: &mut App, at: (u16, u16), millis: u64) {
        touch_at(app, at, millis);
        touch_at(app, at, millis + 200);
    }

    /// Swipes a thumb from `from` to the row `to`, as Rex's iPhone app reports it: one turn of the
    /// wheel for each row it crosses, up as the thumb goes down. All come at the fixture's now, so
    /// a second call goes on with the first swipe: use `swipe_after` for another.
    pub(crate) fn swipe(app: &mut App, from: (u16, u16), to: u16) {
        swipe_after(app, from, to, 0);
    }

    /// `swipe`, `millis` after the fixture's now.
    fn swipe_after(app: &mut App, (column, from): (u16, u16), to: u16, millis: u64) {
        app.device_found(Device::Touchscreen);
        if to > from {
            for row in from + 1..=to {
                send(app, MouseEventKind::ScrollUp, (column, row), millis);
            }
        } else {
            for row in (to..from).rev() {
                send(app, MouseEventKind::ScrollDown, (column, row), millis);
            }
        }
    }

    /// Sends the turns of a thumb that goes up over cells, each with the milliseconds after the
    /// fixture's now that it came at.
    fn thumb_up_over(app: &mut App, turns: &[((u16, u16), u64)]) {
        app.device_found(Device::Touchscreen);
        for &(at, millis) in turns {
            send(app, MouseEventKind::ScrollDown, at, millis);
        }
    }

    #[test]
    fn a_swipe_scrolls_the_page_it_is_on_and_one_on_the_tree_takes_the_keys_there() {
        let mut app = app_with_page_beside();
        let before = app.cursor();

        swipe(&mut app, (45, 5), 1);

        assert_eq!((app.page_offset(), app.cursor()), (4, before));
        assert_eq!(app.active_region(), Region::Page);

        swipe_after(&mut app, (NAME, 2), 3, 1_000);
        assert_eq!(app.cursor(), before + 1);
        assert_eq!(app.active_region(), Region::Tree);
    }

    #[test]
    fn a_swipe_scrolls_what_it_started_on_wherever_the_thumb_goes() {
        let into_page = [((36, 5), 0), ((39, 4), 100), ((42, 3), 200), ((45, 2), 300)];
        let mut app = app_with_page_beside();
        assert_eq!(app.cursor(), 7);
        thumb_up_over(&mut app, &into_page);
        assert_eq!(app.cursor(), 3);

        let into_tree = [((45, 5), 0), ((42, 4), 100), ((39, 3), 200), ((36, 2), 300)];
        let mut app = app_with_page_beside();
        thumb_up_over(&mut app, &into_tree);
        assert_eq!((app.page_offset(), app.cursor()), (4, 7));
    }

    #[test]
    fn a_flick_runs_on_in_what_it_started_on() {
        let mut app = app_with_page_beside();

        let over_page = (42, 2);
        let slowing = [40, 900, 1_900, 3_000].map(|millis| (over_page, millis));
        thumb_up_over(&mut app, &[((39, 3), 0)]);
        thumb_up_over(&mut app, &slowing);

        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn a_thumb_that_only_stops_goes_on_with_its_swipe_and_one_that_lifts_starts_another() {
        for (over_page, gap, is_another) in [
            ((42, 2), 1_700, false),
            ((42, 2), 5_000, true),
            ((60, 2), 300, true),
            ((42, 1), 300, true),
            // Only a fast thumb gets this far between two turns.
            ((45, 1), 30, false),
            ((45, 1), 300, true),
        ] {
            let mut app = app_with_page_beside();

            thumb_up_over(&mut app, &[((39, 3), 0), (over_page, gap)]);

            // The first turn took the tree's cursor from row 7 to row 6.
            let expected = if is_another { 6 } else { 5 };
            assert_eq!(app.cursor(), expected, "at {over_page:?} after {gap} ms");
        }
    }

    #[test]
    fn a_thumb_that_taps_starts_another_swipe() {
        let mut app = app_with_page_beside();

        thumb_up_over(&mut app, &[((39, 3), 0)]);
        touch_at(&mut app, (42, 3), 200);
        thumb_up_over(&mut app, &[((42, 2), 400)]);

        assert_eq!(app.cursor(), 6);
    }

    #[test]
    fn a_swipe_from_what_does_not_scroll_takes_the_first_thing_that_does() {
        let mut app = app_with_page_beside();
        let below_tree = (NAME, 6);
        assert_eq!(app.scrolled_at(below_tree.into()), None);

        thumb_up_over(
            &mut app,
            &[(below_tree, 0), ((NAME, 5), 100), ((NAME, 4), 200)],
        );

        assert_eq!(app.cursor(), 5);
    }

    #[test]
    fn a_swipe_moves_the_cursor_a_row_for_each_the_thumb_crosses_and_shows_the_rows_ahead() {
        let mut app = mouse_app();

        swipe(&mut app, (NAME, 2), 5);
        assert_eq!((app.cursor(), app.offset()), (3, 1));

        swipe(&mut app, (NAME, 5), 4);
        assert_eq!((app.cursor(), app.offset()), (2, 0));

        swipe(&mut app, (NAME, 5), 1);
        assert_eq!((app.cursor(), app.offset()), (0, 0));
    }

    #[test]
    fn a_tap_anywhere_on_the_tree_acts_on_the_cursors_row() {
        for at in [(NAME, 2), (NAME, 5), (0, 3), (2, 4)] {
            let mut app = mouse_app();
            swipe(&mut app, (NAME, 2), 3);
            draw_rows(&mut app);

            tap_at(&mut app, at, 0);

            assert!(!is_open(&app, "crates"), "{at:?}");
            assert_eq!(app.cursor(), 1, "{at:?}");
        }
    }

    #[test]
    fn a_tap_that_opens_a_long_folder_leaves_it_where_it_is_on_screen() {
        let mut fs = test_fs::flat_fs(20);
        let files = fs.dirs[Path::new("/w")].clone();
        fs.dirs.insert(PathBuf::from("/w/long"), files);
        let listing = fs.dirs.get_mut(Path::new("/w")).unwrap();
        listing.push(test_fs::dir("long", 1));
        let mut app = flat_mouse_app(&fs);
        load_and_draw(&mut app);
        app.device_found(Device::Touchscreen);

        for kind in [PRESS, RELEASE] {
            send_over(&mut app, kind, (NAME, 15), 0, &fs);
        }
        app.finish_tap(after(0) + DOUBLE_TAP, &fs);

        assert!(is_open(&app, "long"));
        assert_eq!((app.cursor(), app.offset()), (0, 0));
    }

    #[test]
    fn a_tap_brings_back_a_cursor_the_mouses_wheel_left_off_screen() {
        let mut app = mouse_app();
        move_to(&mut app, (NAME, 3));
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert_eq!((app.cursor(), app.offset()), (0, 1));
        draw_rows(&mut app);

        tap_at(&mut app, (NAME, 5), 0);

        assert_eq!((app.cursor(), app.offset()), (0, 0));
    }

    #[test]
    fn a_tap_below_the_last_row_acts_on_the_cursors_row() {
        let mut app = flat_mouse_app(&test_fs::flat_fs(2));

        tap_at(&mut app, (NAME, 5), 0);

        assert!(app.is_peek_on_cursor());
    }

    /// The fixture app at `TALL` on a phone, its cursor on row 7, its first file, whose peek is
    /// open under line 8.
    fn app_with_tapped_file() -> App {
        let mut app = tall_app();
        swipe(&mut app, (NAME, 1), 8);
        tap_at(&mut app, (NAME, 1), 0);
        load_and_draw(&mut app);
        assert!(app.is_peek_on_cursor());
        app
    }

    #[test]
    fn a_tap_on_the_cursors_peek_opens_its_page_and_one_on_another_rows_does_not() {
        for (rows_back, opens) in [(0, true), (1, false)] {
            let mut app = app_with_tapped_file();
            swipe(&mut app, (NAME, 8), 8 - rows_back);
            load_and_draw(&mut app);

            tap_at(&mut app, (NAME, 10), 1_000);

            assert_eq!(app.active_region() == Region::Page, opens, "{rows_back}");
            assert_eq!(app.cursor(), 7 - usize::from(rows_back));
        }
    }

    #[test]
    fn a_tap_waits_for_a_second_and_then_acts() {
        let mut app = mouse_app();
        swipe(&mut app, (NAME, 2), 3);

        touch_at(&mut app, (NAME, 5), 0);
        assert!(is_open(&app, "crates"));
        assert_eq!(app.tree_cursor_state(), CursorState::Tapped, "seen at once");
        let step = Duration::from_millis(1);
        let end = after(0) + DOUBLE_TAP;
        assert_eq!(app.next_wake(end - step), Some(step));

        app.finish_tap(end - step, &test_fs::fixture_fs());
        assert!(is_open(&app, "crates"), "too soon");

        app.finish_tap(end, &test_fs::fixture_fs());
        assert!(!is_open(&app, "crates"));
        assert_eq!(app.tree_cursor_state(), CursorState::Keys);
        assert_eq!(app.next_wake(end), None);
    }

    #[test]
    fn a_double_tap_opens_the_menu_and_does_nothing_to_its_row() {
        for second in [(NAME, 5), (NAME, 4), (0, 3)] {
            let mut app = mouse_app();
            swipe(&mut app, (NAME, 2), 3);

            touch_at(&mut app, (NAME, 5), 0);
            touch_at(&mut app, second, 200);
            app.finish_tap(after(1_000), &test_fs::fixture_fs());

            assert!(app.menu().is_some(), "{second:?}");
            assert!(is_open(&app, "crates"), "{second:?}");
            assert_eq!(app.cursor(), 1, "{second:?}");
        }
    }

    #[test]
    fn two_taps_too_far_apart_each_act() {
        let mut app = mouse_app();
        swipe(&mut app, (NAME, 2), 3);

        // The second comes before the loop has got to the first.
        touch_at(&mut app, (NAME, 5), 0);
        let too_late = u64::try_from(DOUBLE_TAP.as_millis()).unwrap() + 1;
        touch_at(&mut app, (NAME, 5), too_late);
        assert!(app.menu().is_none());
        assert!(!is_open(&app, "crates"));

        app.finish_tap(after(1_000), &test_fs::fixture_fs());
        assert!(is_open(&app, "crates"));
    }

    #[test]
    fn a_tap_acts_at_once_when_a_swipe_or_a_key_follows_it() {
        for by_key in [false, true] {
            let mut app = mouse_app();
            swipe(&mut app, (NAME, 2), 3);
            touch_at(&mut app, (NAME, 5), 0);

            if by_key {
                feed(&mut app, "j", &test_fs::fixture_fs());
            } else {
                swipe(&mut app, (NAME, 2), 3);
            }

            assert!(!is_open(&app, "crates"), "{by_key}");
            assert_eq!(app.cursor(), 2, "{by_key}");
        }
    }

    #[test]
    fn a_tap_whose_row_has_gone_does_nothing() {
        let mut app = mouse_app();
        swipe(&mut app, (NAME, 2), 3);
        touch_at(&mut app, (NAME, 5), 0);

        let mut fs = test_fs::fixture_fs();
        let root = fs.dirs.get_mut(Path::new(test_fs::ROOT)).unwrap();
        root.retain(|entry| entry.name != "crates");
        let changes = Changes {
            paths: [Path::new(test_fs::ROOT).join("crates")].into(),
            ..Changes::default()
        };
        flow_for_event(&mut app, AppEvent::Changed(changes), &fs);
        let rows = app.rows().len();
        app.finish_tap(after(0) + DOUBLE_TAP, &fs);

        assert_eq!(app.rows().len(), rows);
        assert!(!app.is_peek_on_cursor());
    }

    #[test]
    fn what_a_tap_did_shows_when_what_follows_it_changes_nothing_else() {
        let nowhere = (0, 0);
        for by_key in [true, false] {
            let mut app = mouse_app();
            swipe(&mut app, (NAME, 2), 3);
            double_tap_at(&mut app, (NAME, 5), 0);
            touch_at(&mut app, nowhere, 1_000);

            let flow = if by_key {
                feed(&mut app, "<F5>", &test_fs::fixture_fs())
            } else {
                send(&mut app, MouseEventKind::ScrollUp, nowhere, 1_100)
            };

            assert!(app.menu().is_none(), "{by_key}");
            assert_eq!(flow, Flow::Redraw, "{by_key}");
        }
    }

    #[test]
    fn a_double_tap_on_a_peek_opens_the_menu_and_not_the_page() {
        let mut app = app_with_tapped_file();

        double_tap_at(&mut app, (NAME, 10), 1_000);

        assert!(app.menu().is_some());
        assert!(app.is_peek_on_cursor());
        assert_eq!(app.active_region(), Region::Tree);
    }

    #[test]
    fn a_finger_on_the_cell_a_mouse_stopped_at_before_is_still_a_finger() {
        let mut app = mouse_app();
        move_to(&mut app, (NAME, 4));

        swipe(&mut app, (NAME, 2), 5);
        assert_eq!((app.cursor(), app.offset()), (3, 1));

        draw_rows(&mut app);
        tap_at(&mut app, (NAME, 4), 0);
        assert_eq!(app.cursor(), 3);
    }

    #[test]
    fn a_pane_back_on_a_computer_shows_no_button_until_the_mouse_moves() {
        let mut app = mouse_app();
        tap_at(&mut app, (NAME, 3), 0);
        draw_rows(&mut app);
        assert!(app.menu_button().is_some());

        assert_eq!(hear(&mut app, Device::Computer), Flow::Redraw);

        assert_eq!(app.menu_button(), None);
    }

    /// Has Rex answer that the pane is on `device`.
    fn hear(app: &mut App, device: Device) -> Flow {
        let answer = AppEvent::Rex(News::Device(device));
        flow_for_event(app, answer, &test_fs::fixture_fs())
    }

    #[test]
    fn a_question_that_comes_up_before_the_answer_to_the_last_is_asked_after_it() {
        let mut app = mouse_app();
        look::tests::place_beside_the_agent(&mut app);
        assert!(app.take_device_question());

        flow_for_input(&mut app, &Event::FocusGained, &test_fs::fixture_fs());
        assert!(!app.take_device_question(), "until Rex answers");

        // The loop asks Rex only as it draws.
        assert_eq!(hear(&mut app, Device::Computer), Flow::Redraw);
        assert!(app.take_device_question());

        hear(&mut app, Device::Computer);
        assert!(!app.take_device_question());
    }

    #[test]
    fn a_pointer_that_reports_its_moves_is_a_mouse_on_a_touchscreen_too() {
        let mut app = mouse_app();
        app.device_found(Device::Touchscreen);

        move_to(&mut app, (NAME, 3));
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert_eq!((app.cursor(), app.offset()), (0, 1));
        draw_rows(&mut app);
        move_to(&mut app, (NAME, 5));
        click_at(&mut app, (NAME, 5), 0);

        assert_eq!(app.cursor(), 5);
    }

    #[test]
    fn a_press_or_a_wheel_no_move_led_to_asks_rex_what_the_pane_is_on_until_it_is_a_phone() {
        let mut app = mouse_app();
        look::tests::place_beside_the_agent(&mut app);
        assert!(app.take_device_question(), "at the start");
        app.device_found(Device::Computer);
        move_to(&mut app, CRATES);
        send(&mut app, MouseEventKind::ScrollDown, CRATES, 0);
        assert!(!app.take_device_question());

        click_at(&mut app, (NAME, 3), 0);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert!(app.take_device_question());
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert!(!app.take_device_question(), "until Rex answers");

        app.device_found(Device::Computer);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert!(!app.take_device_question(), "once for a pointer at rest");
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 0);
        assert!(app.take_device_question());

        app.device_found(Device::Touchscreen);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 5), 0);
        assert!(!app.take_device_question());
    }

    #[test]
    fn a_new_size_or_a_gained_focus_asks_rex_what_the_pane_is_on() {
        for event in [Event::Resize(40, 20), Event::FocusGained] {
            let mut app = mouse_app();
            look::tests::place_beside_the_agent(&mut app);
            app.device_found(Device::Computer);

            flow_for_input(&mut app, &event, &test_fs::fixture_fs());

            assert!(app.take_device_question(), "{event:?}");
        }
    }

    #[test]
    fn a_swipe_leaves_no_row_lit() {
        let mut app = mouse_app();
        tap_at(&mut app, (NAME, 5), 0);
        assert_eq!(app.hovered_row(), Some(0));

        swipe(&mut app, (NAME, 3), 5);
        app.note_shift(after(20));
        draw_rows(&mut app);

        assert_eq!(app.hovered_row(), None);
    }

    #[test]
    fn a_mouse_at_rest_stays_one_when_its_cell_becomes_a_margin() {
        let mut app = mouse_app();
        app.device_found(Device::Touchscreen);
        send(&mut app, MouseEventKind::Moved, (31, 3), 0);

        app.set_areas(Rect { width: 31, ..TREE }, None);
        send(&mut app, MouseEventKind::ScrollDown, (31, 3), 10);

        assert_eq!((app.cursor(), app.offset()), (0, 1));
    }
}

//! A finger's taps and swipes: telling them from a mouse's clicks and turns of the wheel, and what
//! they do to the tree and to a row's menu.
//!
//! A tap comes as a click, and a swipe as turns of the wheel. A row is too thin to hit with a
//! fingertip, so a swipe over the tree moves its cursor, and a tap anywhere there acts on the
//! cursor's row; a second tap opens that row's menu. While it is open, a swipe moves its cursor, a
//! tap anywhere runs the item under that, and a second tap closes it. Each tap waits `DOUBLE_TAP`
//! for a second before it acts. A swipe scrolls only what it started on, whatever it crosses.

use std::mem;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::rex::Device;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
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
/// The longest gap between two turns that a slow thumb's next row still explains; one's came 273 ms
/// apart.
const CROSSING_GAP: Duration = Duration::from_millis(300);
/// The longest a finger's release comes after its press, which Rex sends together once the finger
/// lifts. The quickest click of an iPad's mouse took 51 ms.
pub const TAP_SPAN: Duration = Duration::from_millis(25);

/// What tells a finger from a mouse, and one tap from the next.
#[derive(Debug, Default)]
pub(super) struct TouchInput {
    /// The cell the last move reported, or the last drag on a computer, not its `text_cell`, which a
    /// new layout changes.
    reached: Option<Position>,
    /// What the last press, turn of the wheel or move came from.
    pointing: Pointing,
    /// Whether the left press about to come has not been released yet.
    is_press_held: bool,
    /// Whether the last mouse event but drags and releases was a mouse's press that may have brought
    /// the pane to another device, whose size is still to come.
    is_first_press: bool,
    /// The last turn of the wheel on a touchscreen.
    last_turn: Option<Turn>,
    /// What Rex last said the pane is used on.
    device: Device,
    question: DeviceQuestion,
    waiting: Option<WaitingTap>,
    swipe: Option<Swipe>,
}

/// A turn of the wheel.
#[derive(Debug, Clone, Copy)]
struct Turn {
    at: Position,
    when: SystemTime,
    direction: Direction,
    /// Whether the turn before it was crossed to it.
    is_crossing: bool,
}

impl Turn {
    /// Whether a turn at `at` can come from a finger that made this turn too: what is under a finger
    /// goes with it, while a mouse's pointer stays where it is.
    fn is_crossed_to(self, at: Position, direction: Direction, now: SystemTime) -> bool {
        let gap = now.duration_since(self.when).unwrap_or_default();
        let goes_with_rows = match direction {
            Direction::Down => at.y < self.at.y,
            Direction::Up => at.y > self.at.y,
        };

        goes_with_rows && direction == self.direction && gap <= CROSSING_GAP
    }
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

/// What a press or a turn of the wheel came from. On a computer, a mouse's move to the cell comes
/// first. Rex's iPad app reports no moves of a mouse while no button is held, so on a touchscreen
/// the press or the turn itself says which it is.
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
    /// that a finger has lifted since its last swipe. On a touchscreen, a press `hold_press`
    /// announced is a mouse's, and `turned_by` judges a turn.
    pub(super) fn note_pointing(&mut self, kind: MouseEventKind, at: Position, now: SystemTime) {
        let is_press_held = mem::take(&mut self.touch.is_press_held);
        if !matches!(kind, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp) {
            self.touch.swipe = None;
            self.touch.last_turn = None;
        }
        if !matches!(kind, MouseEventKind::Up(_) | MouseEventKind::Drag(_)) {
            let is_mouses_press = match kind {
                MouseEventKind::Down(MouseButton::Left) => is_press_held,
                MouseEventKind::Down(_) => true,
                _ => false,
            };
            self.touch.is_first_press = is_mouses_press && self.may_be_first_touch(at);
        }

        self.touch.pointing = match kind {
            MouseEventKind::Up(_) => return,
            // No move away from its last cell follows, so a finger's tap there would pass for a click.
            MouseEventKind::Drag(_) if self.is_on_touchscreen() => Pointing::Mouse,
            MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                self.touch.reached = Some(at);
                Pointing::Mouse
            }
            _ if self.touch.reached == Some(at) => Pointing::Mouse,
            MouseEventKind::Down(MouseButton::Left)
                if self.is_on_touchscreen() && !is_press_held =>
            {
                Pointing::Finger
            }
            // A finger holds no press, and has no other button.
            MouseEventKind::Down(_) if self.is_on_touchscreen() => Pointing::Mouse,
            MouseEventKind::ScrollDown if self.is_on_touchscreen() => {
                self.turned_by(at, Direction::Down, now)
            }
            MouseEventKind::ScrollUp if self.is_on_touchscreen() => {
                self.turned_by(at, Direction::Up, now)
            }
            _ if self.is_on_touchscreen() => return,
            _ => {
                self.ask_device();
                self.touch.reached = Some(at);
                Pointing::Mouse
            }
        };
    }

    /// Whether a press or a turn of the wheel at `at` may be the first touch from another device
    /// since Rex said the pane is on a computer, whose mouse reports a move there first.
    fn may_be_first_touch(&self, at: Position) -> bool {
        self.is_in_rex() && !self.is_on_touchscreen() && self.touch.reached != Some(at)
    }

    /// Whether only the time until its release tells what a left press at `at` comes from.
    pub fn is_press_timed(&self, at: Position) -> bool {
        self.is_on_touchscreen() || self.may_be_first_touch(at)
    }

    /// What made the turn at `at` on a touchscreen: what the last press came from, until two turns in
    /// a row go on to another row as a finger's do. A mouse can drift over one row's edge mid-scroll.
    fn turned_by(&mut self, at: Position, direction: Direction, now: SystemTime) -> Pointing {
        let last = self.touch.last_turn;
        let is_crossing = last.is_some_and(|last| last.is_crossed_to(at, direction, now));
        self.touch.last_turn = Some(Turn {
            at,
            when: now,
            direction,
            is_crossing,
        });

        if is_crossing && last.is_some_and(|last| last.is_crossing) {
            Pointing::Finger
        } else {
            self.touch.pointing
        }
    }

    /// Notes that the left press about to come is still held `TAP_SPAN` after it, as only a mouse's
    /// is.
    pub fn hold_press(&mut self) {
        self.touch.is_press_held = true;
    }

    /// Whether the last press, turn of the wheel or move was a finger's, or none has come since
    /// `start_on` started the pane on a touchscreen.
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
    /// in the pane, and a touchscreen as if a finger had just left it, unless a mouse's press there
    /// led to the answer.
    pub(super) fn device_found(&mut self, device: Device) -> Flow {
        let is_due_again = self.touch.question == DeviceQuestion::AskedTooSoon;
        self.touch.question = if is_due_again {
            DeviceQuestion::Due
        } else {
            DeviceQuestion::Answered
        };

        let has_changed = self.touch.device != device;
        if has_changed && device == Device::Touchscreen && self.touch.is_first_press {
            self.touch.device = device;
            self.touch.reached = None;
        } else if has_changed {
            self.start_on(device);
        }

        // A due question goes to Rex as the next frame is drawn.
        if has_changed || is_due_again {
            Flow::Redraw
        } else {
            Flow::Continue
        }
    }

    /// Takes in a new size of the pane that the look did not ask for. The user's phone may have given
    /// it after their tablet: Rex says only that both have a touchscreen, so a mouse on it is taken
    /// for gone, with its press. The first size after the press that took the pane from a computer is
    /// the tablet's own.
    pub(super) fn note_new_size(&mut self) {
        if !self.is_on_touchscreen() || mem::take(&mut self.touch.is_first_press) {
            return;
        }

        if !self.is_by_finger() {
            self.drop_press();
            self.start_on(Device::Touchscreen);
        }
    }

    /// Starts on `device` with no pointer in the pane, and on a touchscreen as if a finger had just
    /// left it.
    fn start_on(&mut self, device: Device) {
        self.touch.device = device;
        self.touch.reached = None;
        self.touch.last_turn = None;
        self.touch.is_first_press = false;
        self.touch.pointing = match device {
            Device::Computer => Pointing::Mouse,
            Device::Touchscreen => Pointing::Finger,
        };
        self.forget_pointer();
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
    use crossterm::event::{Event, MouseButton};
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

    /// Clicks `at` with a mouse on a tablet, whose pointer reports no moves.
    pub(in crate::app) fn click_on_tablet(app: &mut App, at: (u16, u16), millis: u64) {
        app.device_found(Device::Touchscreen);
        app.hold_press();
        click_at(app, at, millis);
    }

    #[test]
    fn a_click_on_a_touchscreen_goes_to_what_is_under_the_pointer_and_a_tap_to_the_cursors_row() {
        let mut app = mouse_app();

        click_on_tablet(&mut app, (NAME, 5), 0);
        assert_eq!(app.cursor(), 4);

        draw_rows(&mut app);
        tap_at(&mut app, (NAME, 2), 1_000);
        assert_eq!(app.cursor(), 4);
    }

    #[test]
    fn a_right_click_on_a_touchscreen_opens_the_menu_of_the_row_under_it() {
        let mut app = mouse_app();
        app.device_found(Device::Touchscreen);

        let right = MouseEventKind::Down(MouseButton::Right);
        send(&mut app, right, (NAME, 5), 0);

        assert!(app.menu().is_some());
        assert_eq!(app.cursor(), 4);
    }

    #[test]
    fn the_wheel_on_a_touchscreen_is_a_mouses_after_a_click_until_its_turns_follow_a_finger() {
        /// The kind, the row and the milliseconds of each turn.
        type Turns<'a> = &'a [(MouseEventKind, u16, u64)];

        let (down, up) = (MouseEventKind::ScrollDown, MouseEventKind::ScrollUp);
        let cases: [(Turns, bool); 10] = [
            // The pointer stays put, or goes against the rows.
            (&[(down, 4, 0), (down, 4, 10), (down, 4, 20)], false),
            (&[(down, 2, 0), (down, 3, 10), (down, 4, 20)], false),
            (&[(up, 4, 0), (up, 3, 10), (up, 2, 20)], false),
            // It drifts over a row's edge as the wheel turns, once or now and then.
            (&[(down, 4, 0), (down, 3, 100), (down, 3, 200)], false),
            (
                &[(down, 4, 0), (down, 3, 100), (down, 3, 200), (down, 2, 300)],
                false,
            ),
            (&[(down, 4, 0), (down, 3, 100), (up, 4, 200)], false),
            // It moves between two turns.
            (&[(down, 5, 0), (down, 4, 100), (down, 3, 1_000)], false),
            // What a finger is on stays under it, which two turns do not tell yet.
            (&[(down, 4, 0), (down, 3, 270)], false),
            (&[(down, 4, 0), (down, 3, 270), (down, 2, 540)], true),
            (&[(up, 2, 0), (up, 3, 270), (up, 4, 540)], true),
        ];
        for (turns, is_finger) in cases {
            let mut app = mouse_app();
            click_on_tablet(&mut app, (NAME, 5), 0);
            let clicked = app.cursor();

            for &(kind, row, millis) in turns {
                send(&mut app, kind, (NAME, row), 1_000 + millis);
            }

            assert_eq!(app.cursor() != clicked, is_finger, "{turns:?}");
        }
    }

    #[test]
    fn turns_on_either_side_of_a_click_are_not_one_swipe() {
        let mut app = mouse_app();
        click_on_tablet(&mut app, (NAME, 5), 0);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 5), 1_000);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 1_100);

        click_on_tablet(&mut app, (NAME, 4), 1_150);
        let clicked = app.cursor();
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 1_200);

        assert_eq!(app.cursor(), clicked);
    }

    #[test]
    fn a_tap_where_a_mouses_drag_ended_acts_on_the_cursors_row() {
        let mut app = mouse_app();
        app.device_found(Device::Touchscreen);
        app.hold_press();
        send(&mut app, PRESS, (NAME, 2), 0);
        send(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            (NAME, 5),
            100,
        );
        send(&mut app, RELEASE, (NAME, 5), 200);
        tap_at(&mut app, (NAME, 2), 1_000);
        swipe_after(&mut app, (NAME, 4), 2, 3_000);
        draw_rows(&mut app);
        let swiped_to = app.cursor();
        assert_ne!(swiped_to, app.offset() + 4, "the row under the tap");

        tap_at(&mut app, (NAME, 5), 8_000);

        assert_eq!(app.cursor(), swiped_to);
    }

    #[test]
    fn the_wheel_lights_the_row_under_a_mouse_whose_moves_a_touchscreen_leaves_out() {
        let mut app = mouse_app();
        click_on_tablet(&mut app, (NAME, 5), 0);

        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 1_000);
        draw_rows(&mut app);

        assert_eq!((app.offset(), app.hovered_row()), (1, Some(3)));
    }

    #[test]
    fn a_new_size_on_a_touchscreen_starts_with_a_finger() {
        let mut app = mouse_app();
        click_on_tablet(&mut app, (NAME, 5), 0);

        // The user went from their tablet to their phone.
        flow_for_input(&mut app, &Event::Resize(40, 20), &test_fs::fixture_fs());
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 1_000);

        assert_eq!(app.cursor(), 3);
    }

    #[test]
    fn a_new_size_calls_off_a_mouses_press() {
        let mut app = mouse_app();
        app.device_found(Device::Touchscreen);
        app.hold_press();
        send(&mut app, PRESS, (NAME, 5), 0);

        flow_for_input(&mut app, &Event::Resize(40, 20), &test_fs::fixture_fs());
        send(&mut app, RELEASE, (NAME, 5), 100);

        assert!(!app.is_tap_waiting());
        assert_eq!(app.cursor(), 0);
    }

    const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
    const RIGHT_PRESS: MouseEventKind = MouseEventKind::Down(MouseButton::Right);

    /// Puts the pane in Rex, which has answered that it is on a computer.
    pub(crate) fn start_on_computer(app: &mut App) {
        look::tests::place_beside_the_agent(app);
        hear(app, Device::Computer);
    }

    /// Gives the pane a new size and draws its rows.
    fn resize(app: &mut App) {
        flow_for_input(app, &Event::Resize(40, 20), &test_fs::fixture_fs());
        draw_rows(app);
    }

    /// What a mouse's `gesture`, the first input from a tablet since a computer, leaves in each
    /// order that Rex's answer and the tablet's size can come in after its press.
    fn takeovers_by(gesture: &[(MouseEventKind, (u16, u16))]) -> Vec<(String, App)> {
        let mut takeovers = Vec::new();
        for answer_after in 0..gesture.len() {
            for resize_after in 0..gesture.len() {
                for is_size_first in [false, true] {
                    if is_size_first && answer_after != resize_after {
                        continue;
                    }
                    let mut app = mouse_app();
                    start_on_computer(&mut app);

                    for (index, (&(kind, at), millis)) in
                        gesture.iter().zip((0..).step_by(100)).enumerate()
                    {
                        if kind == PRESS {
                            app.hold_press();
                        }
                        send(&mut app, kind, at, millis);
                        if is_size_first && index == resize_after {
                            resize(&mut app);
                        }
                        if index == answer_after {
                            hear(&mut app, Device::Touchscreen);
                        }
                        if !is_size_first && index == resize_after {
                            resize(&mut app);
                        }
                    }

                    let order = format!(
                        "answer after {answer_after}, size after {resize_after}, size first: {is_size_first}"
                    );
                    takeovers.push((order, app));
                }
            }
        }

        takeovers
    }

    #[test]
    fn a_mouses_click_that_takes_the_pane_from_a_computer_goes_to_its_row_and_the_wheel_leaves_it()
    {
        for (order, mut app) in takeovers_by(&[(PRESS, (NAME, 5)), (RELEASE, (NAME, 5))]) {
            assert_eq!(app.cursor(), 4, "{order}");
            assert!(!app.is_tap_waiting(), "{order}");

            send(&mut app, MouseEventKind::ScrollDown, (NAME, 5), 1_000);

            assert_eq!(app.cursor(), 4, "{order}");
        }
    }

    #[test]
    fn a_right_click_that_takes_the_pane_from_a_computer_opens_its_rows_menu_for_a_mouse() {
        let release = MouseEventKind::Up(MouseButton::Right);
        for (order, mut app) in takeovers_by(&[(RIGHT_PRESS, (NAME, 5)), (release, (NAME, 5))]) {
            assert_eq!(app.cursor(), 4, "{order}");
            let item = app.menu().expect(&order).cursor();

            send(&mut app, MouseEventKind::ScrollUp, (NAME, 5), 1_000);

            assert_eq!(app.menu().expect(&order).cursor(), item, "{order}");
        }
    }

    #[test]
    fn a_drag_that_takes_the_pane_from_a_computer_marks_the_rows_it_crosses() {
        let gesture = [(PRESS, (NAME, 2)), (DRAG, (NAME, 5)), (RELEASE, (NAME, 5))];
        for (order, mut app) in takeovers_by(&gesture) {
            assert_eq!((app.marks().len(), app.cursor()), (4, 4), "{order}");

            send(&mut app, MouseEventKind::ScrollDown, (NAME, 5), 1_000);

            assert_eq!(app.cursor(), 4, "{order}");
        }
    }

    #[test]
    fn a_tap_that_takes_the_pane_from_a_computer_is_a_fingers() {
        for is_size_first in [false, true] {
            let mut app = mouse_app();
            start_on_computer(&mut app);

            click_at(&mut app, (NAME, 5), 0);
            if is_size_first {
                resize(&mut app);
            }
            hear(&mut app, Device::Touchscreen);
            if !is_size_first {
                resize(&mut app);
            }
            assert_eq!(app.cursor(), 4, "a click until Rex answers");

            for (row, millis) in [(4, 1_000), (3, 1_100)] {
                send(&mut app, MouseEventKind::ScrollDown, (NAME, row), millis);
            }
            assert_eq!(app.cursor(), 2, "{is_size_first}");

            draw_rows(&mut app);
            click_at(&mut app, (NAME, 5), 2_000);
            assert!(app.is_tap_waiting(), "{is_size_first}");
            assert_eq!(app.cursor(), 2, "{is_size_first}");
        }
    }

    #[test]
    fn a_swipe_long_after_a_mouses_click_on_a_computer_is_a_fingers() {
        let mut app = mouse_app();
        start_on_computer(&mut app);
        app.hold_press();
        click_at(&mut app, (NAME, 5), 0);
        let clicked = app.cursor();

        send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 60_000);
        hear(&mut app, Device::Touchscreen);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 60_100);

        assert_eq!(app.cursor(), clicked - 1);
    }

    #[test]
    fn only_the_size_that_comes_with_the_takeover_leaves_the_mouse_a_mouse() {
        for has_turned in [false, true] {
            let click = [(PRESS, (NAME, 5)), (RELEASE, (NAME, 5))];
            for (order, mut app) in takeovers_by(&click) {
                if has_turned {
                    send(&mut app, MouseEventKind::ScrollDown, (NAME, 5), 1_000);
                } else {
                    resize(&mut app);
                }

                // The user went from their tablet to their phone.
                resize(&mut app);
                send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 2_000);

                assert_eq!(app.cursor(), 3, "{has_turned}, {order}");
            }
        }
    }
}

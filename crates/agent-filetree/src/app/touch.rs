//! A finger's taps and swipes: telling them from a mouse's clicks and turns of the wheel, and what
//! they do to the tree and to a row's menu.
//!
//! A tap comes as a click, and a swipe as turns of the wheel. A row is too thin to hit with a
//! fingertip, so a swipe over the tree moves its cursor, and a tap anywhere there acts on the
//! cursor's row; a second tap opens that row's menu, where they do the same to its items.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::rex::Device;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyModifiers, MouseEventKind};
use ratatui::layout::Position;

use super::menu::{Menu, Opener};
use super::mouse::{Scrolled, Target};
use super::preview::Region;
use super::view::Direction;
use super::{App, Flow};

/// The longest time between two taps that pairs them. Shorter than two clicks', because a tap can
/// follow another soon without being its second: one opens a file's peek, and the next its page.
const DOUBLE_TAP: Duration = Duration::from_millis(350);
/// How many rows show past the cursor as a finger moves it, so that the user sees what comes.
const SWIPE_CONTEXT: usize = 3;
/// How many rows a turn of the wheel scrolls a page, a list or the feed for a finger. Rex on a
/// phone sends one for each row a finger crosses, so this keeps what the finger is on under it.
const SWIPE_ROWS: usize = 1;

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
    last_tap: Option<LastTap>,
}

/// What a press or a turn of the wheel came from. A finger's comes on a touchscreen with no move to
/// its cell first. A mouse or a trackpad there reports one.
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

/// The last tap of a finger on the tree, which a second within `DOUBLE_TAP` undoes to open the
/// row's menu.
#[derive(Debug)]
struct LastTap {
    /// The cursor's row.
    path: PathBuf,
    did: Tapped,
    at: SystemTime,
}

/// What a tap did, for a second one to undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tapped {
    /// Opened or closed the cursor's folder, or its file's peek.
    FlippedRow,
    OpenedPage,
    OpenedMenu,
}

impl App {
    /// Tells a finger from a mouse as an event of `kind` comes at `at`. What comes from a computer
    /// with no move before it may be the first touch since the user went to their phone, so it asks
    /// Rex again, once for each cell a mouse at rest is on.
    pub(super) fn note_pointing(&mut self, kind: MouseEventKind, at: Position) {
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

    /// Whether the last press, turn of the wheel or move was a finger's.
    pub(super) fn is_by_finger(&self) -> bool {
        self.touch.pointing == Pointing::Finger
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

    /// Takes in what Rex says the pane is used on. Another device than before starts with no finger
    /// down and no pointer in the pane.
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
            self.touch.pointing = Pointing::Mouse;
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

    /// What the user means to press where `target` is: a finger on the tree or a row's menu means
    /// the row or the item its swipes put the cursor on.
    pub(super) fn aimed_at(&self, target: Target) -> Target {
        if !self.is_by_finger() {
            return target;
        }

        let is_on_another_rows_peek = || self.peek_row().is_some_and(|row| row != self.cursor());
        match target {
            Target::Item(index) => Target::Item(self.menu().map_or(index, Menu::cursor)),
            Target::Row(_) | Target::Fold(_) => Target::Row(self.cursor()),
            Target::Tree if !self.rows.is_empty() => Target::Row(self.cursor()),
            Target::Peek | Target::Expander if is_on_another_rows_peek() => {
                Target::Row(self.cursor())
            }
            _ => target,
        }
    }

    /// Moves the cursor of the open menu or of the tree at `at` by a row, or scrolls what else is
    /// there.
    pub(super) fn swipe(&mut self, at: Position, direction: Direction) -> Flow {
        let pointer_flow = self.move_pointer(None);
        if let Some(menu) = &self.menu {
            self.point_menu_at(swiped(menu.cursor(), direction));
            return Flow::Redraw;
        }

        match self.scrolled_at(at) {
            Some(Scrolled::Region(Region::Tree)) => {
                self.give_to_user();
                self.take_keys_to_tree();
                let row = swiped(self.cursor(), direction);
                self.view.move_near(row, SWIPE_CONTEXT, self.tree_lines());
                self.keep_rest();

                Flow::Redraw
            }
            Some(scrolled) => pointer_flow.max(self.scroll(scrolled, direction, SWIPE_ROWS)),
            None => pointer_flow,
        }
    }

    /// Opens or closes the cursor's row for a tap on it, and opens its menu for the second of a
    /// pair, undoing the first. A tap on anything else clicks it.
    pub(super) fn tap(&mut self, target: Target, fs: &impl Fs, now: SystemTime) -> Flow {
        if let Some(did) = self.take_first_tap(target, now) {
            self.undo_tap(did, fs);
            self.open_menu(self.cursor(), Opener::Tap);
            return Flow::Redraw;
        }

        let path = self.row_path(self.cursor());
        let did = match target {
            Target::Row(_) => {
                self.give_to_user();
                self.take_keys_to_tree();
                self.marks.drop_range();
                self.view.move_to(self.cursor(), self.tree_lines());
                self.flip_cursors_row(fs);
                // A kept peek doesn't fold, so the tap goes on to its page.
                if self.active_region() == Region::Page {
                    Tapped::OpenedPage
                } else {
                    Tapped::FlippedRow
                }
            }
            Target::Peek => {
                self.click_target(target, KeyModifiers::NONE, fs, now);
                Tapped::OpenedPage
            }
            Target::MenuButton(row) => {
                self.give_to_user();
                self.take_keys_to_tree();
                self.open_menu(row, Opener::Tap);
                Tapped::OpenedMenu
            }
            _ => return self.click_target(target, KeyModifiers::NONE, fs, now),
        };
        self.touch.last_tap = path.map(|path| LastTap { path, did, at: now });

        Flow::Redraw
    }

    /// Forgets the last tap, and returns what it did when a tap on `target` at `now` is its second.
    fn take_first_tap(&mut self, target: Target, now: SystemTime) -> Option<Tapped> {
        let first = self.touch.last_tap.take()?;
        // What the first tap did can put any of these under the finger.
        let is_on_its_row = matches!(
            target,
            Target::Row(_)
                | Target::MenuButton(_)
                | Target::Peek
                | Target::Expander
                | Target::Page
                | Target::PageHeader
                | Target::PageRow(_)
        ) && self.row_path(self.cursor()).as_ref() == Some(&first.path);

        (is_on_its_row && first.pairs_with_one_at(now)).then_some(first.did)
    }

    fn undo_tap(&mut self, did: Tapped, fs: &impl Fs) {
        match did {
            Tapped::FlippedRow => self.flip_cursors_row(fs),
            Tapped::OpenedPage => {
                self.leave_page();
            }
            Tapped::OpenedMenu => {}
        }
    }

    /// Whether a press at `now` is the second of a double tap whose first opened the menu, which it
    /// leaves open.
    pub(super) fn is_second_tap_on_menu(&self, now: SystemTime) -> bool {
        let is_paired = self
            .touch
            .last_tap
            .as_ref()
            .is_some_and(|last| last.did == Tapped::OpenedMenu && last.pairs_with_one_at(now));

        self.is_by_finger() && self.menu.is_some() && is_paired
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

impl LastTap {
    fn pairs_with_one_at(&self, now: SystemTime) -> bool {
        now.duration_since(self.at)
            .is_ok_and(|since| since <= DOUBLE_TAP)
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
    use crossterm::event::Event;
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::mouse::tests::{
        CRATES, NAME, PRESS, RELEASE, TALL, TREE, after, app_with_page_beside, click_at, draw_rows,
        flat_mouse_app, load_and_draw, mouse_app, move_to, send, send_over, tall_app,
    };
    use crate::app::tests::{feed, is_open};
    use crate::app::{AppEvent, flow_for_event, flow_for_input, look};
    use crate::test_fs;

    /// Taps `at` with a finger, on the phone the pane is on.
    pub(crate) fn tap_at(app: &mut App, at: (u16, u16), millis: u64) -> Flow {
        app.device_found(Device::Touchscreen);
        send(app, PRESS, at, millis);
        send(app, RELEASE, at, millis)
    }

    /// Swipes a thumb from `from` to the row `to`, as Rex's iPhone app reports it: one turn of the
    /// wheel for each row it crosses, up as the thumb goes down.
    pub(crate) fn swipe(app: &mut App, (column, from): (u16, u16), to: u16) {
        app.device_found(Device::Touchscreen);
        if to > from {
            for row in from + 1..=to {
                send(app, MouseEventKind::ScrollUp, (column, row), 0);
            }
        } else {
            for row in (to..from).rev() {
                send(app, MouseEventKind::ScrollDown, (column, row), 0);
            }
        }
    }

    #[test]
    fn a_swipe_scrolls_the_page_it_is_on_and_one_on_the_tree_takes_the_keys_there() {
        let mut app = app_with_page_beside();
        let before = app.cursor();

        swipe(&mut app, (45, 5), 1);

        assert_eq!((app.page_offset(), app.cursor()), (4, before));
        assert_eq!(app.active_region(), Region::Page);

        swipe(&mut app, (NAME, 2), 3);
        assert_eq!(app.cursor(), before + 1);
        assert_eq!(app.active_region(), Region::Tree);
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

        assert!(is_open(&app, "long"));
        assert_eq!((app.cursor(), app.offset()), (0, 0));
    }

    #[test]
    fn a_tap_brings_back_a_cursor_the_mouses_wheel_left_off_screen() {
        let mut app = mouse_app();
        move_to(&mut app, (NAME, 3));
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
        assert_eq!((app.cursor(), app.offset()), (0, 3));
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
    fn a_double_tap_undoes_its_first_tap_and_opens_the_menu() {
        for (row, second, is_pair) in [(5, 200, true), (4, 200, true), (5, 351, false)] {
            let mut app = mouse_app();
            swipe(&mut app, (NAME, 2), 3);

            tap_at(&mut app, (NAME, 5), 0);
            assert!(!is_open(&app, "crates"));
            app.note_shift(after(20));
            draw_rows(&mut app);
            tap_at(&mut app, (NAME, row), second);

            assert!(is_open(&app, "crates"), "{row} {second}");
            assert_eq!(app.menu().is_some(), is_pair, "{row} {second}");
            assert_eq!(app.cursor(), 1, "{row} {second}");
        }
    }

    #[test]
    fn a_double_tap_whose_first_opened_a_peek_leaves_it_folded() {
        let mut app = tall_app();
        swipe(&mut app, (NAME, 1), 8);

        tap_at(&mut app, (NAME, 9), 0);
        load_and_draw(&mut app);
        // The peek the first tap opened is under the finger by now.
        tap_at(&mut app, (NAME, 9), 200);

        assert!(app.menu().is_some());
        assert!(!app.is_peek_on_cursor());
    }

    #[test]
    fn a_double_tap_on_a_peek_opens_the_menu_and_not_the_page() {
        let mut app = app_with_tapped_file();

        tap_at(&mut app, (NAME, 10), 1_000);
        assert_eq!(app.active_region(), Region::Page);
        app.clear_targets();
        app.set_areas(Rect::ZERO, Some(TALL));
        tap_at(&mut app, (NAME, 10), 1_200);

        assert!(app.menu().is_some());
        assert_eq!(app.active_region(), Region::Tree);
    }

    #[test]
    fn a_double_tap_under_a_kept_peek_opens_the_menu_and_not_the_page() {
        let mut app = app_with_tapped_file();
        feed(&mut app, "P", &test_fs::fixture_fs());
        load_and_draw(&mut app);

        tap_at(&mut app, (NAME, 8), 1_000);
        assert_eq!(app.active_region(), Region::Page);
        app.clear_targets();
        app.set_areas(Rect::ZERO, Some(TALL));
        tap_at(&mut app, (NAME, 8), 1_200);

        assert!(app.menu().is_some());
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
        assert_eq!((app.cursor(), app.offset()), (0, 3));
        draw_rows(&mut app);
        move_to(&mut app, (NAME, 5));
        click_at(&mut app, (NAME, 5), 0);

        assert_eq!(app.cursor(), 7);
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

        assert_eq!(app.offset(), 3);
    }
}

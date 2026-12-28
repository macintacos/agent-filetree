//! The menu of what can be done with the row under the cursor.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::keymap::{Action, Fired};
use agent_filetree::launch::Os;
use agent_filetree::theme::MENU_OPENS;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyCode, KeyEvent};

use super::context::SEND_CONTEXT;
use super::frame_clock::FrameClock;
use super::insert_path::INSERT_PATH;
use super::launch::{EDIT, QUICK_LOOK, SHELL};
use super::look::LOOK;
use super::navigate::{CLOSE_NODE, OPEN, OPEN_PAGE};
use super::palette::{Lines, List, Pressed};
use super::view::View;
use super::yank::YANK_RELATIVE;
use super::{App, Flow, Region, Target, dispatch};

pub const MENU: Action = Action {
    name: "menu",
    default_keys: &["m"],
    description: "menu for this row",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&MENU];

/// The open menu, and the view over its items.
#[derive(Debug)]
pub struct Menu {
    path: PathBuf,
    items: Vec<MenuItem>,
    view: View,
    opener: Opener,
    /// Times its opening.
    clock: FrameClock,
}

/// What opened a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Opener {
    /// A mouse's click on the button on its row.
    Button,
    /// A finger: a tap on that button, or a double tap on the tree.
    Tap,
    /// A right-click or the key, which work on every row at once.
    Shortcut,
}

/// Whether a right-click or the key has opened a menu in this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Shortcuts {
    #[default]
    Untried,
    Used,
}

/// The button at a row's right end, which opens the row's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuButton {
    Resting,
    /// Under the pointer, or with its menu open.
    Lit,
}

/// An action as the menu words it for the row.
#[derive(Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub action: &'static Action,
    pub label: String,
}

/// Performs `action` when it is this module's.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &MENU {
        return None;
    }
    app.leave_feed();
    app.open_menu(app.cursor(), Opener::Shortcut);

    Some(Flow::Redraw)
}

/// Takes `key` while the menu is open: `<CR>` runs the item under its cursor and an item's own key
/// runs that item, the Move keys move, and `<Esc>` or the keys that open the menu, quit and list
/// the keys close it.
pub(super) fn type_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    let Some(menu) = &mut app.menu else {
        return Flow::Continue;
    };
    if key.code == KeyCode::Enter {
        let index = menu.cursor();
        return app.run_item(index, fs);
    }

    let mut list = List::new(&mut menu.view, Lines::All(menu.items.len()));
    match list.press(&app.sections.keymap, &mut app.pending, key) {
        Pressed::Moved => {}
        Pressed::Close => app.menu = None,
        Pressed::Fired(fired) if fired.action == &MENU => app.menu = None,
        Pressed::Fired(fired) => {
            let index = menu
                .items
                .iter()
                .position(|item| item.action == fired.action);
            return index.map_or(Flow::Continue, |index| app.run_item(index, fs));
        }
        Pressed::Filter | Pressed::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

impl Menu {
    /// The path of the row it is for.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    /// The cursor's index into the items.
    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }
}

impl App {
    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    /// Records how many items the menu shows, scrolling so its cursor stays on screen.
    pub fn set_menu_viewport(&mut self, rows: usize) {
        if let Some(menu) = &mut self.menu {
            menu.view.set_height(rows, menu.items.len());
        }
    }

    /// Puts the cursor on `row` and opens the menu for it.
    pub(super) fn open_menu(&mut self, row: usize, opener: Opener) {
        if opener == Opener::Shortcut {
            self.menu_shortcuts = Shortcuts::Used;
        }
        self.view.move_to(row, self.tree_lines());
        self.menu = self.row_or_folder_path(self.cursor()).map(|path| Menu {
            path,
            items: self.menu_items(),
            view: View::new(),
            opener,
            clock: FrameClock::default(),
        });
    }

    /// The row that shows the button for its menu, if any: the one whose menu is open, unless a
    /// right-click or the key opened it, else `menu_button_row`'s, unless a drag passes over it.
    pub fn menu_button(&self) -> Option<(usize, MenuButton)> {
        if let Some(menu) = &self.menu {
            return (menu.opener != Opener::Shortcut).then(|| (self.cursor(), MenuButton::Lit));
        }

        let row = self.menu_button_row().filter(|_| !self.is_dragging())?;
        let button = if self.is_hovered(Target::MenuButton(row)) {
            MenuButton::Lit
        } else {
            MenuButton::Resting
        };

        Some((row, button))
    }

    /// Whether a finger opened the menu.
    pub fn is_menu_by_finger(&self) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.opener == Opener::Tap)
    }

    /// Whether to name the quicker ways to open a menu: a mouse opened this one with its button,
    /// and the user has used no other way yet.
    pub fn hints_at_menu_shortcuts(&self) -> bool {
        let is_opened_by_button = self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.opener == Opener::Button);

        is_opened_by_button && self.menu_shortcuts == Shortcuts::Untried
    }

    /// How long the menu has been opening, at most `MENU_OPENS`, which is all of it at once while
    /// motion is off. The first frame that draws a menu starts its clock.
    pub fn time_menu(&mut self, now: SystemTime) -> Duration {
        if let Some(menu) = &mut self.menu {
            menu.clock.start(now);
        }

        self.menu_age(now).unwrap_or(MENU_OPENS)
    }

    /// Whether the menu is still opening.
    pub(super) fn is_menu_opening(&self, now: SystemTime) -> bool {
        self.menu_age(now).is_some()
    }

    /// `None` until the menu has drawn, once it is open, and while motion is off.
    fn menu_age(&self, now: SystemTime) -> Option<Duration> {
        let age = self.menu.as_ref()?.clock.age(now, MENU_OPENS)?;

        self.is_shimmer_on().then_some(age)
    }

    /// Closes the menu once the cursor is no longer on the row it is for.
    pub(super) fn close_stale_menu(&mut self) {
        let path = self.row_or_folder_path(self.cursor());
        self.menu = self
            .menu
            .take()
            .filter(|menu| Some(&menu.path) == path.as_ref());
    }

    /// Puts the menu's cursor on the item at `index`.
    pub(super) fn point_menu_at(&mut self, index: usize) {
        if let Some(menu) = &mut self.menu {
            menu.view.move_to(index, menu.items.len());
        }
    }

    /// Closes the menu and does what the key of the item at `index` does.
    pub(super) fn run_item(&mut self, index: usize, fs: &impl Fs) -> Flow {
        let action = self
            .menu
            .take()
            .and_then(|menu| menu.items.get(index).map(|item| item.action));
        if let Some(action) = action {
            let fired = Fired {
                action,
                count: None,
            };
            dispatch(self, &fired, fs);
        }

        Flow::Redraw
    }

    /// What the menu offers for the cursor's row, or for every marked row where the action takes
    /// the marks.
    fn menu_items(&self) -> Vec<MenuItem> {
        let Some(row) = self.rows.get(self.cursor()) else {
            return Vec::new();
        };
        let node = self.tree.node(row.id);
        let is_across_window = self.is_look_across_window();
        let (open, open_label) = match node.kind() {
            _ if self.active_region() == Region::Page && is_across_window => {
                (&CLOSE_NODE, "go back")
            }
            _ if self.active_region() == Region::Page => (&CLOSE_NODE, "close the page"),
            Kind::Dir if self.tree.shows_whole(row.id) => (&CLOSE_NODE, "close"),
            Kind::Dir if node.is_expanded() => (&OPEN, "show the rest"),
            Kind::Dir => (&OPEN, "open"),
            Kind::File | Kind::Symlink { .. } => (&OPEN_PAGE, "open the page"),
        };

        let marked = match self.marks.len() {
            0 => String::new(),
            count => format!(" {count}"),
        };
        let copy = match self.marks.len() {
            0 => "copy path".to_owned(),
            1 => "copy 1 path".to_owned(),
            count => format!("copy {count} paths"),
        };
        let look = if is_across_window {
            "put the panes back"
        } else {
            "the whole window"
        };

        let is_file = !row.is_ghost() && node.kind() != &Kind::Dir;
        let has_path = !self.marks.is_empty() || row.entry().is_some();
        [
            Some((open, open_label.to_owned())),
            is_file.then(|| (&EDIT, "edit".to_owned())),
            is_file.then(|| (&LOOK, look.to_owned())),
            (!row.is_ghost() && self.os == Os::MacOs)
                .then(|| (&QUICK_LOOK, "Quick Look".to_owned())),
            has_path.then(|| (&SEND_CONTEXT, format!("give{marked} to the agent"))),
            has_path.then(|| (&INSERT_PATH, format!("name{marked} in the prompt"))),
            has_path.then_some((&YANK_RELATIVE, copy)),
            Some((&SHELL, "shell here".to_owned())),
        ]
        .into_iter()
        .flatten()
        .map(|(action, label)| MenuItem { action, label })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::launch::Launch;
    use agent_filetree::rex::Device;
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::Cause;
    use crate::app::mouse::tests::{
        PRESS, RELEASE, after, click_at, draw_rows, mouse_app, move_to, send, wheel_at,
    };
    use crate::app::shimmer::tests::{rest_row, sifted_to};
    use crate::app::tests::{app, feed, is_open, summary};
    use crate::app::touch::tests::{double_tap_at, swipe, tap_at};
    use crate::test_fs::{self, ROOT};

    /// The open menu's labels, the one under its cursor marked; empty when no menu is open.
    fn labels(app: &App) -> Vec<String> {
        let Some(menu) = app.menu() else {
            return Vec::new();
        };

        menu.items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mark = if index == menu.cursor() { "> " } else { "" };
                format!("{mark}{}", item.label)
            })
            .collect()
    }

    #[test]
    fn the_row_for_what_a_folder_leaves_out_offers_a_path_only_from_the_marks() {
        let fs = test_fs::fixture_fs();
        let mut app = sifted_to("crates/core/lib.rs", &fs);
        app.set_os(Os::Linux);
        app.view.move_to(rest_row(&app).unwrap(), app.tree_lines());

        feed(&mut app, "y", &fs);
        assert_eq!(app.take_clipboard(), None);
        feed(&mut app, "m", &fs);
        assert_eq!(labels(&app), ["> show the rest", "shell here"]);

        feed(&mut app, "<Esc>kvjm", &fs);
        assert_eq!(
            labels(&app),
            [
                "> show the rest",
                "give 1 to the agent",
                "name 1 in the prompt",
                "copy 1 path",
                "shell here"
            ]
        );
    }

    #[test]
    fn a_pages_menu_offers_to_close_it() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "G<CR>m", &fs);
        assert_eq!(labels(&app)[0], "> close the page");
        assert!(app.is_page_covering());

        feed(&mut app, "<CR>", &fs);
        assert!(!app.is_page_shown());
    }

    #[test]
    fn it_offers_what_can_be_done_with_the_row() {
        let fs = test_fs::fixture_fs();
        for (keys, expected) in [
            (
                "Gm",
                [
                    "> open the page",
                    "edit",
                    "the whole window",
                    "Quick Look",
                    "give to the agent",
                    "name in the prompt",
                    "copy path",
                    "shell here",
                ]
                .as_slice(),
            ),
            (
                "jm",
                &[
                    "> close",
                    "Quick Look",
                    "give to the agent",
                    "name in the prompt",
                    "copy path",
                    "shell here",
                ],
            ),
            (
                "vjvggm",
                &[
                    "> open",
                    "Quick Look",
                    "give 2 to the agent",
                    "name 2 in the prompt",
                    "copy 2 paths",
                    "shell here",
                ],
            ),
        ] {
            let mut app = app();
            app.set_os(Os::MacOs);
            feed(&mut app, keys, &fs);
            assert_eq!(labels(&app), expected, "{keys}");
        }
    }

    #[test]
    fn quick_look_is_offered_on_macos_alone() {
        for (os, is_offered) in [(Os::MacOs, true), (Os::Linux, false)] {
            let mut app = app();
            app.set_os(os);

            feed(&mut app, "Gm", &test_fs::fixture_fs());

            let labels = labels(&app);
            assert_eq!(
                labels.iter().any(|label| label == "Quick Look"),
                is_offered,
                "{os:?}"
            );
        }
    }

    #[test]
    fn an_items_key_or_enter_on_it_runs_it_and_closes_the_menu() {
        let fs = test_fs::fixture_fs();
        for keys in ["Gmt", "Gm9j<CR>", "GmG<CR>"] {
            let mut app = app();
            feed(&mut app, keys, &fs);

            assert_eq!(
                app.take_launch(),
                Some(Launch::Shell { dir: ROOT.into() }),
                "{keys}"
            );
            assert!(app.menu().is_none(), "{keys}");
        }
    }

    #[test]
    fn a_key_of_no_item_does_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "Gm", &fs);
        let before = summary(&app, &Flow::Continue);

        for keys in ["zi", "/", "H", "h"] {
            let flow = feed(&mut app, keys, &fs);
            assert_eq!(summary(&app, &flow), before, "{keys}");
        }
    }

    #[test]
    fn escape_quit_and_its_own_key_close_it() {
        let fs = test_fs::fixture_fs();
        for keys in ["<Esc>", "q", "m"] {
            let mut app = app();
            feed(&mut app, "Gm", &fs);

            assert_eq!(feed(&mut app, keys, &fs), Flow::Redraw, "{keys}");
            assert!(app.menu().is_none(), "{keys}");
        }
    }

    #[test]
    fn it_closes_when_its_row_goes() {
        let mut fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "Gm", &fs);

        let root = fs.dirs.get_mut(std::path::Path::new(ROOT)).unwrap();
        root.retain(|entry| entry.name != "README.md");
        app.tree.relist(std::path::Path::new(ROOT), &fs).unwrap();
        app.refresh_rows(Cause::User(app.cursor_node()));

        assert!(app.menu().is_none());
    }

    /// The fixture app with its menu opened by a right-click on `crates/core`, and its last item
    /// drawn on the row below.
    fn right_clicked() -> App {
        let mut app = mouse_app();
        app.set_os(Os::MacOs);
        send(&mut app, MouseEventKind::Down(MouseButton::Right), ROW, 0);
        app.place_target(Rect::new(0, ITEM.1, 40, 1), Target::Item(5));
        app
    }

    const ROW: (u16, u16) = (20, 3);
    const ITEM: (u16, u16) = (20, 4);
    /// The button of `crates/core`, its row's last cell.
    const BUTTON: (u16, u16) = (39, 3);

    /// The fixture app with the pointer on `at`, drawn since.
    fn pointing(at: (u16, u16)) -> App {
        let mut app = mouse_app();
        move_to(&mut app, at);
        draw_rows(&mut app);
        app
    }

    #[test]
    fn the_row_under_the_pointer_has_the_button_and_the_cursors_does_not() {
        let mut app = mouse_app();
        assert_eq!(app.menu_button(), None);

        move_to(&mut app, ROW);

        assert_eq!(app.menu_button(), Some((2, MenuButton::Resting)));
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn the_button_takes_the_pointer_three_cells_wide() {
        for (x, button) in [
            (36, MenuButton::Resting),
            (37, MenuButton::Lit),
            (39, MenuButton::Lit),
        ] {
            let mut app = pointing(ROW);

            move_to(&mut app, (x, ROW.1));

            assert_eq!(app.menu_button(), Some((2, button)), "{x}");
            assert_eq!(app.hovered_row(), Some(2), "{x}");
        }
    }

    #[test]
    fn a_touchscreen_has_the_button_on_the_cursors_row_before_any_touch() {
        let mut app = mouse_app();

        app.device_found(Device::Touchscreen);

        assert_eq!(app.menu_button(), Some((0, MenuButton::Resting)));
    }

    /// The fixture app on a phone, its cursor swiped to `ROW`, drawn since.
    fn swiped() -> App {
        let mut app = mouse_app();
        swipe(&mut app, (ROW.0, 1), ROW.1);
        draw_rows(&mut app);
        app
    }

    #[test]
    fn after_a_swipe_the_cursors_row_has_the_button_as_wide_as_a_fingertip() {
        for (x, opens) in [(33, false), (34, true), (39, true)] {
            let mut app = swiped();
            assert_eq!(app.menu_button(), Some((2, MenuButton::Resting)));

            tap_at(&mut app, (x, ROW.1), 0);

            assert_eq!(app.menu().is_some(), opens, "{x}");
            assert_eq!(app.cursor(), 2, "{x}");
        }
    }

    /// `swiped`, with the menu a tap on its button opened and its first item and `last` drawn
    /// below.
    fn tapped_open(last: usize) -> App {
        let mut app = swiped();
        tap_at(&mut app, BUTTON, 0);
        app.place_target(Rect::new(0, ITEM.1, 40, 1), Target::Item(0));
        app.place_target(Rect::new(0, ITEM.1 + 1, 40, 1), Target::Item(last));
        app
    }

    #[test]
    fn a_swipe_moves_the_menus_cursor_an_item_for_each_row_and_not_the_trees() {
        let mut app = tapped_open(1);
        let last = app.menu().unwrap().items().len() - 1;

        swipe(&mut app, ITEM, ITEM.1 + 2);
        assert_eq!(app.menu().unwrap().cursor(), 2);

        swipe(&mut app, (ITEM.0, 5), 4);
        assert_eq!(app.menu().unwrap().cursor(), 1);

        swipe(&mut app, (ITEM.0, 0), 20);
        assert_eq!(app.menu().unwrap().cursor(), last);
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn a_tap_on_any_item_runs_the_one_under_the_menus_cursor() {
        let mut app = tapped_open(4);
        assert_eq!(labels(&app)[0], "> close");

        tap_at(&mut app, (ITEM.0, ITEM.1 + 1), 1_000);

        assert!(app.menu().is_none());
        assert!(!is_open(&app, "crates/core"));
    }

    #[test]
    fn a_double_tap_on_the_button_opens_the_menu_as_a_tap_does() {
        let mut app = swiped();

        double_tap_at(&mut app, BUTTON, 0);

        assert!(app.menu().is_some());
        assert!(is_open(&app, "crates/core"));
    }

    #[test]
    fn a_tap_beside_the_menu_runs_the_item_under_its_cursor_too() {
        for at in [(ITEM.0, 1), (0, 0), (39, 5)] {
            let mut app = tapped_open(1);

            tap_at(&mut app, at, 1_000);

            assert!(app.menu().is_none(), "{at:?}");
            assert!(!is_open(&app, "crates/core"), "{at:?}");
        }
    }

    #[test]
    fn a_finger_that_slips_a_cell_on_the_menu_still_taps_it() {
        let mut app = tapped_open(1);

        send(&mut app, PRESS, ITEM, 1_000);
        send(&mut app, RELEASE, (ITEM.0 + 1, ITEM.1), 1_050);
        app.finish_tap(after(2_000), &test_fs::fixture_fs());

        assert!(app.menu().is_none());
        assert!(!is_open(&app, "crates/core"));
    }

    #[test]
    fn a_double_tap_anywhere_closes_the_menu_and_runs_nothing() {
        for at in [ITEM, (ITEM.0, 1), (0, 0)] {
            let mut app = tapped_open(1);

            double_tap_at(&mut app, at, 1_000);
            app.finish_tap(after(2_000), &test_fs::fixture_fs());

            assert!(app.menu().is_none(), "{at:?}");
            assert!(is_open(&app, "crates/core"), "{at:?}");
        }
    }

    #[test]
    fn a_mouses_wheel_leaves_an_open_menu_and_the_tree_as_they_are() {
        let mut app = right_clicked();

        for turn in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
            wheel_at(&mut app, ROW, turn);

            assert_eq!(app.menu().unwrap().cursor(), 0, "{turn:?}");
            assert_eq!(app.offset(), 0, "{turn:?}");
        }
    }

    #[test]
    fn a_menu_a_tap_opened_names_no_mouse_button_or_key() {
        let mut app = swiped();

        tap_at(&mut app, BUTTON, 0);

        assert!(app.menu().is_some());
        assert!(!app.hints_at_menu_shortcuts());

        move_to(&mut app, ROW);
        assert!(!app.hints_at_menu_shortcuts(), "after a mouse's move");
    }

    #[test]
    fn a_click_on_the_button_opens_its_rows_menu_and_a_second_closes_it() {
        let mut app = pointing(BUTTON);

        click_at(&mut app, BUTTON, 0);
        assert_eq!(app.cursor(), 2);
        assert_eq!(labels(&app)[0], "> close");
        assert_eq!(app.menu_button(), Some((2, MenuButton::Lit)));

        draw_rows(&mut app);
        click_at(&mut app, BUTTON, 100);
        assert!(app.menu().is_none());
        draw_rows(&mut app);
        assert_eq!(app.menu_button(), Some((2, MenuButton::Lit)));
    }

    #[test]
    fn the_button_leaves_the_rest_of_its_row_alone() {
        let mut app = pointing(ROW);

        click_at(&mut app, ROW, 0);

        assert!(app.menu().is_none());
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn no_row_has_the_button_during_a_drag_or_under_a_palette_or_another_ways_menu() {
        let mut dragging = pointing(ROW);
        send(
            &mut dragging,
            MouseEventKind::Down(MouseButton::Left),
            ROW,
            0,
        );
        assert!(dragging.menu_button().is_some(), "a press alone");
        let below = (ROW.0, ROW.1 + 1);
        send(
            &mut dragging,
            MouseEventKind::Drag(MouseButton::Left),
            below,
            10,
        );
        assert_eq!(dragging.menu_button(), None);

        for keys in ["?", "g/", "zi", "m"] {
            let mut app = mouse_app();
            feed(&mut app, keys, &test_fs::fixture_fs());
            move_to(&mut app, ROW);
            assert_eq!(app.menu_button(), None, "{keys}");

            // A tap would run an item of the menu that `m` opens.
            let mut app = mouse_app();
            tap_at(&mut app, ROW, 0);
            feed(&mut app, keys, &test_fs::fixture_fs());
            assert_eq!(app.menu_button(), None, "{keys} after a tap");
        }
        assert_eq!(right_clicked().menu_button(), None, "a right-click");
    }

    #[test]
    fn a_right_click_opens_it_for_the_row_under_the_pointer() {
        let app = right_clicked();

        assert_eq!(app.cursor(), 2);
        assert_eq!(labels(&app)[0], "> close");
    }

    #[test]
    fn the_pointer_takes_its_cursor_along_and_a_click_runs_the_item() {
        let mut app = right_clicked();

        send(&mut app, MouseEventKind::Moved, ITEM, 500);
        assert_eq!(labels(&app)[5], "> shell here");
        click_at(&mut app, ITEM, 600);

        let dir = std::path::Path::new(ROOT).join("crates/core");
        assert_eq!(app.take_launch(), Some(Launch::Shell { dir }));
        assert!(app.menu().is_none());
    }

    #[test]
    fn letting_the_right_button_go_over_an_item_runs_it() {
        let mut app = right_clicked();

        send(
            &mut app,
            MouseEventKind::Drag(MouseButton::Right),
            ITEM,
            500,
        );
        send(&mut app, MouseEventKind::Up(MouseButton::Right), ITEM, 600);

        assert!(app.take_launch().is_some());
    }

    #[test]
    fn a_click_elsewhere_only_closes_it() {
        let mut app = right_clicked();

        click_at(&mut app, (20, 1), 600);

        assert!(app.menu().is_none());
        assert_eq!(app.cursor(), 2);
    }
}

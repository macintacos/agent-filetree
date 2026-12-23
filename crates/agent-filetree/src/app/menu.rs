//! The menu of what can be done with the row under the cursor.

use std::path::{Path, PathBuf};

use agent_filetree::guards::Coverage;
use agent_filetree::keymap::{Action, Fired};
use agent_filetree::launch::Os;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyCode, KeyEvent};

use super::context::SEND_CONTEXT;
use super::guard::TOGGLE_GUARD;
use super::insert_path::INSERT_PATH;
use super::launch::{EDIT, QUICK_LOOK, SHELL};
use super::look::LOOK;
use super::navigate::{CLOSE_NODE, OPEN, OPEN_PAGE};
use super::palette::{Lines, List, Pressed};
use super::view::View;
use super::yank::YANK_RELATIVE;
use super::{App, Flow, Region, dispatch};

pub(super) const MENU: Action = Action {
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
    app.open_menu(app.cursor());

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
    pub(super) fn open_menu(&mut self, row: usize) {
        self.view.move_to(row, self.tree_lines());
        self.menu = self.row_path(self.cursor()).map(|path| Menu {
            path,
            items: self.menu_items(),
            view: View::new(),
        });
    }

    /// Closes the menu once the cursor is no longer on the row it is for.
    pub(super) fn close_stale_menu(&mut self) {
        let path = self.row_path(self.cursor());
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
        let (open, open_label) = match node.kind() {
            _ if self.active_region() == Region::Page => (&CLOSE_NODE, "close the page"),
            Kind::Dir if node.is_expanded() => (&CLOSE_NODE, "close"),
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
        let guard = if self.are_picked_guarded() {
            format!("stop guarding{marked}")
        } else {
            format!("guard{marked} from edits")
        };

        let is_file = !row.ghost && node.kind() != &Kind::Dir;
        [
            Some((open, open_label.to_owned())),
            is_file.then(|| (&EDIT, "edit".to_owned())),
            is_file.then(|| (&LOOK, "the whole window".to_owned())),
            (!row.ghost && self.os == Os::MacOs).then(|| (&QUICK_LOOK, "Quick Look".to_owned())),
            Some((&SEND_CONTEXT, format!("give{marked} to the agent"))),
            Some((&INSERT_PATH, format!("name{marked} in the prompt"))),
            Some((&TOGGLE_GUARD, guard)),
            Some((&YANK_RELATIVE, copy)),
            Some((&SHELL, "shell here".to_owned())),
        ]
        .into_iter()
        .flatten()
        .map(|(action, label)| MenuItem { action, label })
        .collect()
    }

    /// Whether every marked path, or the cursor row's when nothing is marked, has its own guard.
    fn are_picked_guarded(&self) -> bool {
        self.guards().is_some_and(|guards| {
            self.picked_paths()
                .iter()
                .all(|path| guards.coverage(path) == Coverage::Own)
        })
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::launch::Launch;
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::Target;
    use crate::app::mouse::tests::{click_at, mouse_app, send};
    use crate::app::tests::{app, feed, summary};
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
                    "guard from edits",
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
                    "guard from edits",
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
                    "guard 2 from edits",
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
        app.refresh_rows(app.cursor_node());

        assert!(app.menu().is_none());
    }

    /// The fixture app with its menu opened by a right-click on `crates/core`, and its last item
    /// drawn on the row below.
    fn right_clicked() -> App {
        let mut app = mouse_app();
        send(&mut app, MouseEventKind::Down(MouseButton::Right), ROW, 0);
        app.place_target(Rect::new(0, ITEM.1, 40, 1), Target::Item(6));
        app
    }

    const ROW: (u16, u16) = (20, 3);
    const ITEM: (u16, u16) = (20, 4);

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
        assert_eq!(labels(&app)[6], "> shell here");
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

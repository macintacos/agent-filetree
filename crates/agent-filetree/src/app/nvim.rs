//! The user's Neovim, which a look shows in place of the file's page: what it opens, which keys and
//! clicks go to it, and what its own keys have the companion do. It lives on when a look closes,
//! with its unsaved edits, until the companion ends.

use std::path::{Path, PathBuf};

use agent_filetree::keymap::{Action, Fired, KeySequence};
use agent_filetree::nvim::{
    Background, Button, CursorShape, Gesture, Map, Mouse, News, Request, Screen, Spot, Start, Step,
    TreeSide, Wheel, works_inside,
};
use agent_filetree::preview::{Content, PreviewKind};
use agent_filetree::rex::Side;
use agent_filetree::tree::{Fs, Kind};
use agent_filetree::watch::Changes;
use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect, Size};

use super::changed::{NEXT_CHANGE, NEXT_CHANGED, PREV_CHANGE, PREV_CHANGED};
use super::look::{GO_TO_AGENT, LOOK};
use super::page::Landing;
use super::preview::{Region, SWITCH_REGION};
use super::step::Direction;
use super::touched::TOGGLE_TOUCHED;
use super::{App, Flow, clearing_notice, dispatch};

/// The actions whose keys stay the companion's inside Neovim.
const KEPT: [&Action; 8] = [
    &NEXT_CHANGED,
    &PREV_CHANGED,
    &NEXT_CHANGE,
    &PREV_CHANGE,
    &SWITCH_REGION,
    &LOOK,
    &GO_TO_AGENT,
    &TOGGLE_TOUCHED,
];

#[derive(Debug, Default)]
pub(super) struct NvimState {
    stage: Stage,
    /// What to ask of it next, oldest first.
    requests: Vec<Request>,
    /// Where the last frame drew it; `None` when that drew a page or no look.
    area: Option<Rect>,
    /// Whether the frame before drew it.
    was_shown: bool,
    background: Option<Background>,
    /// Whether the page shows in its place until the look closes.
    gives_way: bool,
    /// The button held since a press on it.
    held: Option<Button>,
}

impl NvimState {
    fn running(&self) -> Option<&Running> {
        match &self.stage {
            Stage::Running(running) => Some(running),
            Stage::Ended | Stage::Broken => None,
        }
    }

    fn running_mut(&mut self) -> Option<&mut Running> {
        match &mut self.stage {
            Stage::Running(running) => Some(running),
            Stage::Ended | Stage::Broken => None,
        }
    }
}

#[derive(Debug, Default)]
enum Stage {
    /// None runs.
    #[default]
    Ended,
    Running(Running),
    /// It ended before it showed a file, so pages show in its place from here on.
    Broken,
}

/// What is known of a Neovim until it ends.
#[derive(Debug)]
struct Running {
    has_shown_file: bool,
    /// `None` until it has drawn a file.
    screen: Option<Box<Screen>>,
    /// The file it was last asked for, or that the user went to in it; `None` to ask again.
    file: Option<PathBuf>,
    /// The size it was last told.
    size: Size,
    /// What it was last told of the focus.
    has_focus: bool,
    behind: Behind,
    /// How many files hold unsaved edits.
    unsaved: usize,
}

/// What may have changed since Neovim last read it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Behind {
    /// The files on disk.
    disk: bool,
    /// What git holds of them.
    head: bool,
}

/// Takes in what Neovim told.
pub(super) fn heard(app: &mut App, news: News, fs: &impl Fs) -> Flow {
    match news {
        News::Screen(screen) => {
            // One from before the file shows whatever Neovim starts with.
            if let Some(running) = app.nvim.running_mut().filter(|it| it.has_shown_file) {
                running.screen = Some(screen);
            }
            if app.is_look_open() {
                Flow::Redraw
            } else {
                Flow::Continue
            }
        }
        News::Shows { path, by_user } => {
            if let Some(running) = app.nvim.running_mut() {
                running.has_shown_file = true;
            }
            if by_user && app.is_look_open() {
                app.follow_into(path, fs);
            }
            Flow::Redraw
        }
        News::Action(name) => clearing_notice(app, |app| app.act_for_nvim(&name, fs)),
        News::Unsaved(count) => {
            if let Some(running) = app.nvim.running_mut() {
                running.unsaved = count;
            }
            Flow::Continue
        }
        News::Ended => {
            app.end_nvim();
            Flow::Redraw
        }
    }
}

/// Sends Neovim the key the user typed in it.
pub(super) fn type_key(app: &mut App, key: &KeyEvent) -> Flow {
    app.give_to_user();
    app.nvim.requests.push(Request::Press(*key));

    Flow::Continue
}

/// Sends `text` to Neovim when it has the keys; says whether it does.
pub(super) fn paste(app: &mut App, text: &str) -> bool {
    let has_keys = app.is_nvim_keyed();
    if has_keys {
        app.nvim.requests.push(Request::Paste(text.to_owned()));
    }

    has_keys
}

/// Sends Neovim what the mouse did at `at` on its screen, a press giving it the keys; `None` for what
/// is not its own.
pub(super) fn point(app: &mut App, event: MouseEvent, at: Position) -> Option<Flow> {
    let area = app.shown_nvim_area()?;
    if matches!(event.kind, MouseEventKind::Moved | MouseEventKind::Down(_)) {
        // A release outside the pane is never reported, but no button is down by now.
        app.nvim.held = None;
    }
    let gesture = match event.kind {
        MouseEventKind::Down(button) => Gesture::Press(button_of(button)),
        // One that began on it goes on wherever the pointer is.
        MouseEventKind::Drag(_) => Gesture::Drag(app.nvim.held?),
        MouseEventKind::Up(_) => Gesture::Release(app.nvim.held.take()?),
        MouseEventKind::ScrollUp => Gesture::Wheel(Wheel::Up),
        MouseEventKind::ScrollDown => Gesture::Wheel(Wheel::Down),
        MouseEventKind::ScrollLeft => Gesture::Wheel(Wheel::Left),
        MouseEventKind::ScrollRight => Gesture::Wheel(Wheel::Right),
        MouseEventKind::Moved => return None,
    };
    let is_held = matches!(gesture, Gesture::Drag(_) | Gesture::Release(_));
    if !is_held && (app.is_palette_open() || !area.contains(at)) {
        return None;
    }

    let flow = if let Gesture::Press(button) = gesture {
        app.nvim.held = Some(button);
        clearing_notice(app, App::go_into_nvim)
    } else {
        Flow::Continue
    };
    let at = Position {
        x: at.x.clamp(area.x, area.right() - 1) - area.x,
        y: at.y.clamp(area.y, area.bottom() - 1) - area.y,
    };
    app.nvim.requests.push(Request::Mouse(Mouse {
        gesture,
        modifiers: event.modifiers,
        at,
    }));

    Some(flow)
}

fn button_of(button: MouseButton) -> Button {
    match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
    }
}

impl App {
    /// What to ask of Neovim next, oldest first, handed over once.
    pub fn take_nvim_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.nvim.requests)
    }

    /// Starts a frame, before anything in it is laid out.
    pub(super) fn start_nvim_frame(&mut self) {
        self.nvim.was_shown = self.nvim.area.take().is_some();
    }

    /// Lays Neovim out in `area`, the inside of the look's frame, and has it open the file the page is
    /// of. Goes before the page's own layout, which takes the line the page opens on.
    pub fn lay_out_nvim(&mut self, area: Rect) {
        if area.is_empty() || self.nvim.gives_way || !self.has_file_for_nvim() {
            return;
        }

        if let Some(spot) = self.spot_to_open() {
            if let Some(running) = self.nvim.running_mut() {
                running.file = Some(spot.path.clone());
                self.nvim.requests.push(Request::Open(spot));
            } else {
                self.start_nvim(spot, area.as_size());
            }
        }

        self.update_nvim(area.as_size());
        let has_screen = self.nvim.running().is_some_and(|it| it.screen.is_some());
        self.nvim.area = has_screen.then_some(area);
    }

    /// Neovim's screen, while the frame being drawn shows it.
    pub fn nvim_screen(&self) -> Option<&Screen> {
        let screen = self.nvim.running()?.screen.as_deref();
        screen.filter(|_| self.is_nvim_shown())
    }

    /// Whether Neovim shows in the look.
    pub fn is_nvim_shown(&self) -> bool {
        self.shown_nvim_area().is_some()
    }

    /// Whether what the user types goes to Neovim.
    pub fn is_nvim_keyed(&self) -> bool {
        self.is_nvim_shown()
            && self.active_region() == Region::Page
            && !self.is_feed_active()
            && !self.is_typing_elsewhere()
    }

    /// The shape of the terminal's cursor; `None` for its own.
    pub fn cursor_shape(&self) -> Option<CursorShape> {
        self.nvim_screen()
            .filter(|_| self.is_nvim_keyed())
            .map(|screen| screen.shape)
    }

    /// The key to show for `action`: its first that works where the keys go.
    pub fn key_for(&self, action: &Action) -> Option<&KeySequence> {
        let is_inside = self.is_nvim_keyed();

        self.keymap()
            .keys(action)
            .iter()
            .find(|keys| !is_inside || KEPT.contains(&action) && works_inside(keys))
    }

    /// Notes the terminal's own ground, which Neovim starts with and follows.
    pub(super) fn set_nvim_background(&mut self, background: Background) {
        if self.nvim.background.replace(background) != Some(background)
            && self.nvim.running().is_some()
        {
            self.nvim.requests.push(Request::SetBackground(background));
        }
    }

    /// Has Neovim read again what `changes` can have changed when it next shows; says to draw when it
    /// shows now.
    pub(super) fn note_changes_for_nvim(&mut self, changes: &Changes) -> Flow {
        let Some(running) = self.nvim.running_mut().filter(|_| !changes.quiet) else {
            return Flow::Continue;
        };

        running.behind.disk |= changes.rescan || !changes.paths.is_empty();
        running.behind.head |= changes.git;
        if self.is_nvim_shown() {
            Flow::Redraw
        } else {
            Flow::Continue
        }
    }

    /// Goes to the next change in Neovim, which says when the file has no more; says whether Neovim
    /// shows.
    pub(super) fn step_nvim(&mut self, direction: Direction) -> bool {
        let is_shown = self.is_nvim_shown();
        if is_shown {
            self.nvim.requests.push(Request::Step(match direction {
                Direction::Next => Step::Next,
                Direction::Prev => Step::Prev,
            }));
        }

        is_shown
    }

    /// Puts the page's diff in Neovim's place, or Neovim back in the page's; says whether it did
    /// either.
    pub(super) fn trade_nvim(&mut self) -> bool {
        if self.nvim.gives_way && self.has_file_for_nvim() {
            self.nvim.gives_way = false;
            return true;
        }
        if !self.is_nvim_shown() {
            return false;
        }

        self.nvim.gives_way = true;
        if self.preview_kind() == PreviewKind::File {
            self.toggle_diff();
        }
        true
    }

    /// Whether a page shows where Neovim would.
    pub(super) fn is_nvim_away(&self) -> bool {
        self.nvim.gives_way && self.has_file_for_nvim()
    }

    /// Lets Neovim show again in the next look.
    pub(super) fn end_nvims_look(&mut self) {
        self.nvim.gives_way = false;
        self.nvim.held = None;
    }

    /// Has the next look open its file again at the line it lands on.
    pub(super) fn reopen_in_nvim(&mut self) {
        if let Some(running) = self.nvim.running_mut() {
            running.file = None;
        }
    }

    /// Whether files in Neovim hold unsaved edits.
    pub(super) fn has_unsaved_in_nvim(&self) -> bool {
        self.nvim.running().is_some_and(|it| it.unsaved > 0)
    }

    fn shown_nvim_area(&self) -> Option<Rect> {
        self.nvim
            .area
            .filter(|_| self.is_look_open() && self.inspected().is_none())
    }

    /// Whether the look's file is one for Neovim: text that is still there. While the file loads, what
    /// shows stays.
    fn has_file_for_nvim(&self) -> bool {
        let can_run = self.is_look_open()
            && !matches!(self.nvim.stage, Stage::Broken)
            && self.sections.editor.command.is_nvim()
            && self.inspected().is_none();
        let is_text = match self.preview_content() {
            None => return can_run && self.nvim.was_shown,
            Some(
                Content::Text { .. }
                | Content::Diff { .. }
                | Content::NotARepo
                | Content::NoCommits
                | Content::DiffFailed,
            ) => true,
            Some(
                Content::Binary { .. }
                | Content::Special
                | Content::Unreadable(_)
                | Content::Picture(_)
                | Content::TooLarge(_),
            ) => false,
        };

        can_run && is_text && self.preview_path().is_some_and(|path| self.is_file(path))
    }

    /// Whether `path` is on a row of the tree as a file that is still there.
    fn is_file(&self, path: &Path) -> bool {
        self.row_of(path).is_some_and(|row| {
            let row = &self.rows[row];
            !row.is_ghost() && self.tree.node(row.id).kind() != &Kind::Dir
        })
    }

    /// The loaded file, when Neovim is on another one, or on another line than was asked for.
    fn spot_to_open(&self) -> Option<Spot> {
        self.preview_content()?;
        let path = self.preview_path()?;
        let open = self.nvim.running().and_then(|it| it.file.as_deref());
        let is_open = open == Some(path);
        let landing = self.page_landing();
        if is_open && !matches!(landing, Some(Landing::Line(_))) {
            return None;
        }

        Some(Spot {
            path: path.to_path_buf(),
            line: self.landing_line().or_else(|| self.page_line()),
        })
    }

    fn start_nvim(&mut self, spot: Spot, size: Size) {
        let maps = KEPT.iter().flat_map(|action| {
            let keys = self.keymap().keys(action).iter();
            keys.filter(|keys| works_inside(keys)).map(|keys| Map {
                keys: keys.to_string(),
                action: action.name,
                description: action.description,
            })
        });
        let running = Running {
            has_shown_file: false,
            screen: None,
            file: Some(spot.path.clone()),
            size,
            has_focus: true,
            behind: Behind::default(),
            unsaved: 0,
        };
        let start = Start {
            directory: self.root().to_path_buf(),
            spot,
            size,
            background: self.nvim.background,
            tree_side: match self.look_tree_side() {
                Side::Left => TreeSide::Left,
                Side::Right => TreeSide::Right,
            },
            maps: maps.collect(),
        };

        self.nvim.requests.push(Request::Start(Box::new(start)));
        self.nvim.stage = Stage::Running(running);
    }

    /// Tells Neovim what has changed around it since the last frame.
    fn update_nvim(&mut self, size: Size) {
        let has_focus = self.active_region() == Region::Page && !self.is_focus_elsewhere();
        let Some(running) = self.nvim.running_mut() else {
            return;
        };

        let is_resized = std::mem::replace(&mut running.size, size) != size;
        let is_refocused = std::mem::replace(&mut running.has_focus, has_focus) != has_focus;
        let behind = std::mem::take(&mut running.behind);
        let requests = [
            is_resized.then_some(Request::Resize(size)),
            is_refocused.then_some(Request::Focus(has_focus)),
            behind.disk.then_some(Request::ReadDisk),
            behind.head.then_some(Request::ReadHead),
        ];
        self.nvim.requests.extend(requests.into_iter().flatten());
    }

    /// Gives Neovim the keys.
    fn go_into_nvim(&mut self) -> Flow {
        self.give_to_user();
        self.keep_search();
        self.leave_feed();
        if self.active_region() == Region::Page {
            return Flow::Continue;
        }

        self.enter_page();
        Flow::Redraw
    }

    /// Takes the tree to the file the user went to in Neovim, when the tree can show it.
    fn follow_into(&mut self, path: PathBuf, fs: &impl Fs) {
        if self.preview_path() == Some(&path) || !self.has_place_for(&path) {
            return;
        }
        if self.go_to_path(&path, fs) {
            if let Some(running) = self.nvim.running_mut() {
                running.file = Some(path);
            }
            // Or a frame before the preview does would send Neovim back.
            self.follow_cursor();
        }
    }

    /// Does what one of the companion's keys asked from inside Neovim.
    fn act_for_nvim(&mut self, name: &str, fs: &impl Fs) -> Flow {
        let Some(action) = KEPT.into_iter().find(|action| action.name == name) else {
            return Flow::Continue;
        };
        // Neovim has been through this file's own changes.
        let direction = match action {
            a if a == &NEXT_CHANGE => Direction::Next,
            a if a == &PREV_CHANGE => Direction::Prev,
            _ => {
                let count = None;
                return dispatch(self, &Fired { action, count }, fs);
            }
        };

        self.give_to_user();
        self.reopen_in_nvim();
        self.step_changed_file(direction, fs)
    }

    /// Closes the look of a Neovim that the user quit.
    fn end_nvim(&mut self) {
        let has_shown_file = self.nvim.running().is_some_and(|it| it.has_shown_file);
        self.nvim.stage = if has_shown_file {
            Stage::Ended
        } else {
            Stage::Broken
        };

        if has_shown_file && self.is_look_open() {
            self.close_look();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use crossterm::event::{Event, KeyCode, KeyModifiers};
    use ratatui::buffer::Buffer;

    use super::*;
    use crate::app::look::tests::looking_app;
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::search::SEARCH;
    use crate::app::shimmer::tests::{ended_edit_of, hear, touch};
    use crate::app::tests::{app_with_config, feed};
    use crate::app::{AppEvent, HELP, Notice, flow_for_event, flow_for_input, flow_for_mouse};
    use crate::test_fs::{self, NOW_MS, ROOT};

    const FRAME: Rect = Rect::new(0, 0, 118, 41);
    const INSIDE: Rect = Rect::new(1, 1, 80, 38);

    fn told(app: &mut App, news: News) -> Flow {
        flow_for_event(app, AppEvent::Nvim(news), &test_fs::fixture_fs())
    }

    fn changed(app: &mut App, changes: Changes) {
        flow_for_event(app, AppEvent::Changed(changes), &test_fs::fixture_fs());
    }

    fn shows(name: &str, by_user: bool) -> News {
        News::Shows {
            path: PathBuf::from(ROOT).join(name),
            by_user,
        }
    }

    fn screen() -> News {
        News::Screen(Box::new(Screen {
            cells: Buffer::empty(Rect::new(0, 0, 80, 38)),
            cursor: Some(Position::new(3, 2)),
            shape: CursorShape::Bar,
        }))
    }

    /// Lays out a frame, as the loop's draw does.
    fn frame(app: &mut App) -> bool {
        app.lay_out_look(FRAME);
        app.lay_out_nvim(INSIDE);
        app.lay_out_page(78, 38);
        app.is_nvim_shown()
    }

    /// Answers the file the page waits on with changes on lines 1 and 11, and lays that out.
    fn load(app: &mut App) -> bool {
        // The first gives the page the width its diff waits for.
        frame(app);
        answer(app, diff_of(&["one", "two"]));
        frame(app)
    }

    /// The files asked for among `requests`, with their lines.
    fn opened(requests: &[Request]) -> Vec<(String, Option<usize>)> {
        let spots = requests.iter().filter_map(|request| match request {
            Request::Start(start) => Some(&start.spot),
            Request::Open(spot) => Some(spot),
            _ => None,
        });
        spots
            .map(|spot| {
                let name = spot.path.file_name().unwrap().display().to_string();
                (name, spot.line.map(std::num::NonZeroUsize::get))
            })
            .collect()
    }

    /// A look on modified.rs, one of the two files the agent edited, with Neovim running in it.
    fn editing_app() -> App {
        let mut app = looking_app();
        touch(&mut app, ended_edit_of("modified.rs", NOW_MS));
        hear(&mut app, ended_edit_of("README.md", NOW_MS));
        feed(&mut app, "w", &test_fs::fixture_fs());
        assert!(!load(&mut app));
        assert_eq!(
            opened(&app.take_nvim_requests()),
            [("modified.rs".to_owned(), Some(1))]
        );

        told(&mut app, shows("modified.rs", false));
        assert!(!frame(&mut app), "it has yet to draw the file");
        assert_eq!(told(&mut app, screen()), Flow::Redraw);
        assert!(frame(&mut app));
        app.take_nvim_requests();
        app
    }

    /// [`editing_app`] with the keys in Neovim.
    fn typing_app() -> App {
        let mut app = editing_app();
        feed(&mut app, "<Tab>", &test_fs::fixture_fs());
        assert!(frame(&mut app));
        assert_eq!(app.take_nvim_requests(), [Request::Focus(true)]);
        app
    }

    fn name_under_cursor(app: &App) -> String {
        let path = app.row_path(app.cursor()).unwrap();
        path.file_name().unwrap().display().to_string()
    }

    #[test]
    fn it_starts_with_the_companions_keys_and_the_trees_side() {
        let mut app = looking_app();
        load(&mut app);

        let requests = app.take_nvim_requests();
        let Some(Request::Start(start)) = requests.first() else {
            panic!("{requests:?}");
        };
        let maps: Vec<_> = start.maps.iter().map(|map| map.keys.as_str()).collect();
        assert_eq!(
            maps,
            [
                "]f", "[f", "]c", "[c", "<C-w>w", "<C-w>z", "<C-w>a", "<C-w>t"
            ]
        );
        assert_eq!(start.tree_side, TreeSide::Right);
        assert_eq!(start.size, INSIDE.as_size());
        assert_eq!(start.directory, Path::new(ROOT));
        // The tree has them.
        assert_eq!(requests[1..], [Request::Focus(false)]);
    }

    #[test]
    fn keys_and_pastes_go_to_it_only_while_it_has_them() {
        let fs = test_fs::fixture_fs();
        let mut app = editing_app();
        feed(&mut app, "j", &fs);
        assert_eq!(app.take_nvim_requests(), []);

        let mut app = typing_app();
        feed(&mut app, "q", &fs);
        flow_for_input(&mut app, &Event::Paste("two\nlines".to_owned()), &fs);
        assert_eq!(
            app.take_nvim_requests(),
            [
                Request::Press(KeyEvent::from(KeyCode::Char('q'))),
                Request::Paste("two\nlines".to_owned()),
            ]
        );
        assert_eq!(app.cursor_shape(), Some(CursorShape::Bar));

        told(&mut app, News::Action("switch_region".to_owned()));
        assert_eq!(app.active_region(), Region::Tree);
        assert_eq!(app.cursor_shape(), None);
    }

    #[test]
    fn what_opens_over_it_takes_the_keys_the_pastes_and_the_cursor() {
        let fs = test_fs::fixture_fs();
        for opens in [&HELP, &SEARCH] {
            let mut app = typing_app();
            app.perform(opens, None, &fs);

            assert!(!app.is_nvim_keyed(), "{opens:?}");
            assert_eq!(app.cursor_shape(), None, "{opens:?}");
            flow_for_input(&mut app, &Event::Paste("read".to_owned()), &fs);
            assert_eq!(app.take_nvim_requests(), [], "{opens:?}");
        }
    }

    #[test]
    fn a_key_to_show_inside_it_is_one_it_hands_back() {
        let mut app = typing_app();
        app.sections.keymap = test_fs::sections("[keymap]\nhelp = [\"<C-g>\"]\n").keymap;

        let inside = app.key_for(&TOGGLE_TOUCHED).map(ToString::to_string);
        assert_eq!(inside.as_deref(), Some("<C-w>t"));
        assert_eq!(app.key_for(&HELP), None);

        told(&mut app, News::Action("switch_region".to_owned()));
        assert!(app.key_for(&HELP).is_some());
    }

    #[test]
    fn a_paste_elsewhere_types_its_text() {
        let mut app = app_with_config("");

        feed(&mut app, "/", &test_fs::fixture_fs());
        flow_for_input(
            &mut app,
            &Event::Paste("read".to_owned()),
            &test_fs::fixture_fs(),
        );

        assert_eq!(app.search.prompt().text(), "read");
    }

    #[test]
    fn its_keys_go_to_the_next_file_and_close_the_look() {
        let mut app = typing_app();

        told(&mut app, News::Action("next_changed".to_owned()));
        assert_eq!(name_under_cursor(&app), "README.md");
        assert_eq!(app.active_region(), Region::Page);
        app.take_preview_request();
        assert!(frame(&mut app), "it stays while the next file loads");
        assert_eq!(opened(&app.take_nvim_requests()), []);

        told(&mut app, News::Action("look".to_owned()));
        assert!(!app.is_look_open());
        assert!(!app.is_nvim_keyed());
    }

    #[test]
    fn past_a_files_last_change_the_next_file_opens_at_its_own() {
        for (action, expected) in [("next_change", 1), ("prev_change", 11)] {
            let mut app = typing_app();

            told(&mut app, News::Action(action.to_owned()));
            load(&mut app);

            assert_eq!(
                opened(&app.take_nvim_requests()),
                [("README.md".to_owned(), Some(expected))],
                "{action}"
            );
        }
    }

    #[test]
    fn a_step_in_the_tree_moves_through_its_changes() {
        let mut app = editing_app();

        feed(&mut app, "]c", &test_fs::fixture_fs());

        assert_eq!(app.take_nvim_requests(), [Request::Step(Step::Next)]);
        assert_eq!(name_under_cursor(&app), "modified.rs");
    }

    #[test]
    fn the_tree_follows_a_file_the_user_goes_to_in_it() {
        let mut app = typing_app();

        told(&mut app, shows("README.md", true));
        assert_eq!(name_under_cursor(&app), "README.md");
        load(&mut app);
        assert_eq!(opened(&app.take_nvim_requests()), []);

        // Outside the tree there is nowhere to go.
        let outside = PathBuf::from("/elsewhere/file");
        told(
            &mut app,
            News::Shows {
                path: outside,
                by_user: true,
            },
        );
        assert!(frame(&mut app));
        assert_eq!(name_under_cursor(&app), "README.md");
        assert_eq!(app.take_nvim_requests(), []);
    }

    #[test]
    fn a_file_it_could_not_go_to_is_asked_for_again_only_with_another_key() {
        let mut app = typing_app();

        for _ in 0..2 {
            told(&mut app, News::Action("next_changed".to_owned()));
            load(&mut app);
            let asked = opened(&app.take_nvim_requests());
            assert_eq!(asked, [("README.md".to_owned(), Some(1))]);

            // It says which file it still shows.
            told(&mut app, shows("modified.rs", true));
            assert_eq!(name_under_cursor(&app), "modified.rs");
            assert!(app.preview_path().unwrap().ends_with("modified.rs"));
            frame(&mut app);
            load(&mut app);
            frame(&mut app);
            assert_eq!(opened(&app.take_nvim_requests()), []);
        }
    }

    #[test]
    fn d_trades_it_for_the_diff_and_back() {
        let mut app = editing_app();

        feed(&mut app, "d", &test_fs::fixture_fs());
        assert!(!frame(&mut app));
        assert_eq!(app.preview_kind(), PreviewKind::Diff);

        feed(&mut app, "d", &test_fs::fixture_fs());
        assert!(frame(&mut app));
        assert_eq!(opened(&app.take_nvim_requests()), []);
    }

    fn send(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let now = std::time::SystemTime::UNIX_EPOCH;
        flow_for_mouse(app, event, &test_fs::fixture_fs(), now);
    }

    #[test]
    fn a_press_gives_it_the_keys_and_a_drag_stays_with_it() {
        let mut app = editing_app();

        send(&mut app, MouseEventKind::Down(MouseButton::Left), (5, 4));
        send(&mut app, MouseEventKind::Drag(MouseButton::Left), (100, 4));
        send(&mut app, MouseEventKind::Up(MouseButton::Left), (100, 0));
        send(&mut app, MouseEventKind::ScrollDown, (5, 4));
        send(&mut app, MouseEventKind::ScrollDown, (100, 4));

        assert_eq!(app.active_region(), Region::Page);
        let did: Vec<_> = app
            .take_nvim_requests()
            .into_iter()
            .map(|request| match request {
                Request::Mouse(mouse) => (mouse.gesture, mouse.at.x, mouse.at.y),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            did,
            [
                (Gesture::Press(Button::Left), 4, 3),
                (Gesture::Drag(Button::Left), 79, 3),
                (Gesture::Release(Button::Left), 79, 0),
                (Gesture::Wheel(Wheel::Down), 4, 3),
            ]
        );
    }

    #[test]
    fn a_click_after_a_release_outside_the_pane_is_the_trees_own() {
        let left = MouseButton::Left;
        for next in [MouseEventKind::Moved, MouseEventKind::Down(left)] {
            let mut app = editing_app();
            send(&mut app, MouseEventKind::Down(left), (5, 4));
            app.take_nvim_requests();

            send(&mut app, next, (100, 4));
            send(&mut app, MouseEventKind::Up(left), (100, 4));

            assert_matches!(app.take_nvim_requests()[..], [], "{next:?}");
        }
    }

    #[test]
    fn a_press_on_it_ends_a_search_being_typed() {
        let mut app = editing_app();
        feed(&mut app, "/re", &test_fs::fixture_fs());

        send(&mut app, MouseEventKind::Down(MouseButton::Left), (5, 4));

        assert!(app.is_nvim_keyed());
        assert_eq!(app.search.prompt().text(), "re");
    }

    /// An app whose closed look left a Neovim with an unsaved edit.
    fn unsaved_app(keymap: &str) -> App {
        let mut app = typing_app();
        app.sections.keymap = test_fs::sections(keymap).keymap;
        told(&mut app, News::Unsaved(1));
        told(&mut app, News::Action("look".to_owned()));
        assert_eq!(told(&mut app, screen()), Flow::Continue);
        app.lay_out_look(Rect::new(0, 0, 34, 41));
        app
    }

    #[test]
    fn quitting_goes_past_unsaved_edits_only_right_after_the_warning() {
        let fs = test_fs::fixture_fs();
        let mut app = unsaved_app("");

        for _ in 0..2 {
            assert_eq!(feed(&mut app, "q", &fs), Flow::Redraw);
            assert_eq!(app.notice(), Some(Notice::UnsavedEdits));
            feed(&mut app, "j", &fs);
        }

        assert_eq!(feed(&mut app, "q", &fs), Flow::Redraw);
        assert_eq!(feed(&mut app, "q", &fs), Flow::Quit);
    }

    #[test]
    fn a_quit_of_two_keys_goes_past_the_warning_too() {
        let fs = test_fs::fixture_fs();
        let mut app = unsaved_app("[keymap]\nquit = [\"ZZ\"]\n");

        assert_eq!(feed(&mut app, "ZZ", &fs), Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::UnsavedEdits));
        assert_eq!(feed(&mut app, "ZZ", &fs), Flow::Quit);
    }

    #[test]
    fn quitting_it_closes_the_look_and_the_next_starts_another() {
        let mut app = typing_app();

        told(&mut app, News::Ended);

        assert!(!app.is_look_open());
        assert_matches!(app.nvim.stage, Stage::Ended);
    }

    #[test]
    fn without_one_the_look_keeps_its_page() {
        let mut app = looking_app();
        load(&mut app);
        app.take_nvim_requests();

        told(&mut app, News::Ended);

        assert!(app.is_look_open());
        assert!(!frame(&mut app));
        assert_eq!(app.take_nvim_requests(), []);
    }

    #[test]
    fn it_shows_only_text_that_is_still_there_and_only_for_who_edits_with_it() {
        let mut app = editing_app();
        feed(&mut app, "w", &test_fs::fixture_fs());
        frame(&mut app);
        answer(&mut app, Content::Binary { len: 9 });
        assert!(!frame(&mut app));
        assert_eq!(opened(&app.take_nvim_requests()), []);

        let program = app_with_config("[editor]\ncommand = \"hx\"\n");
        assert!(!program.sections.editor.command.is_nvim());
    }

    #[test]
    fn it_reads_again_only_what_can_have_changed() {
        let none = Changes::default();
        let paths = || [PathBuf::from(ROOT).join("elsewhere.rs")].into();
        for (changes, expected) in [
            (
                Changes {
                    rescan: true,
                    quiet: true,
                    ..none.clone()
                },
                vec![],
            ),
            (
                Changes {
                    rescan: true,
                    ..none.clone()
                },
                vec![Request::ReadDisk],
            ),
            (
                Changes {
                    paths: paths(),
                    ..none.clone()
                },
                vec![Request::ReadDisk],
            ),
            (
                Changes {
                    git: true,
                    ..none.clone()
                },
                vec![Request::ReadHead],
            ),
            (
                Changes {
                    git: true,
                    rescan: true,
                    ..none.clone()
                },
                vec![Request::ReadDisk, Request::ReadHead],
            ),
        ] {
            let mut app = editing_app();

            changed(&mut app, changes.clone());
            frame(&mut app);

            assert_eq!(app.take_nvim_requests(), expected, "{changes:?}");
        }
    }

    #[test]
    fn what_changed_out_of_its_sight_it_reads_when_it_next_shows() {
        let mut app = editing_app();
        feed(&mut app, "d", &test_fs::fixture_fs());
        frame(&mut app);
        app.take_nvim_requests();

        changed(
            &mut app,
            Changes {
                git: true,
                ..Changes::default()
            },
        );
        changed(
            &mut app,
            Changes {
                rescan: true,
                ..Changes::default()
            },
        );
        frame(&mut app);
        assert_eq!(app.take_nvim_requests(), []);

        feed(&mut app, "d", &test_fs::fixture_fs());
        frame(&mut app);
        assert_eq!(
            app.take_nvim_requests(),
            [Request::ReadDisk, Request::ReadHead]
        );
    }

    #[test]
    fn it_hears_of_a_new_ground_once() {
        let mut app = editing_app();

        app.set_nvim_background(Background::Light);
        app.set_nvim_background(Background::Light);

        assert_eq!(
            app.take_nvim_requests(),
            [Request::SetBackground(Background::Light)]
        );
    }
}

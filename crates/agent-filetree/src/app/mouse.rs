//! Clicks, drags, the wheel and the pointer's moves: what a mouse event does to the header's
//! toggles, the tree, the peek, a page and the feed.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::keymap::{Action, Fired};
use agent_filetree::rex::{Device, HostMouse};
use agent_filetree::theme::Ground;
use agent_filetree::tree::{Fs, Kind};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::launch::EDIT;
use super::menu::{Menu, Opener};
use super::navigate::CLOSE_NODE;
use super::preview::Region;
use super::view::Direction;
use super::{App, Flow, LineAt, TOGGLE_FEED, Toggle, clearing_notice, dispatch, prompt};
use crate::ui::{ICON_WIDTH, MARGIN, expander_target, indent, row_end};

/// Something on screen that the pointer can rest on and a click can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The header, under its toggles while they show.
    Header,
    Toggle(Toggle),
    /// The footer's corner, which opens and closes the feed.
    Corner,
    /// Something that does what this action's key does.
    Key(&'static Action),
    /// The tree's area, which shows where no row lies over it.
    Tree,
    /// The tree's row at this index.
    Row(usize),
    /// The icon of the folder on this row, with the indent before it and the blank after it.
    Fold(usize),
    /// The button at the right end of this row, which opens its menu.
    MenuButton(usize),
    /// The item at this index of the open menu, or the line at it of the open palette's list.
    Item(usize),
    /// The open feed, which shows where no line lies over it.
    Feed,
    /// The rule above the feed, which a drag moves.
    FeedRule,
    /// The line at this index of those the feed shows.
    FeedLine(usize),
    /// The corner's words for the call on that line, while the feed is closed.
    CornerCall(usize),
    /// The block under a file's row.
    Peek,
    /// A page's area, which shows where no row lies over it.
    Page,
    /// The top row of a page, which goes back.
    PageHeader,
    /// The row at this index of the page.
    PageRow(usize),
    /// The control that shows the open file across the window, or puts the panes back.
    Expander,
}

impl Target {
    /// The index of the tree row it is on.
    fn row(self) -> Option<usize> {
        match self {
            Target::Row(index) | Target::Fold(index) | Target::MenuButton(index) => Some(index),
            Target::Header
            | Target::Toggle(_)
            | Target::Corner
            | Target::Key(_)
            | Target::Tree
            | Target::Item(_)
            | Target::Feed
            | Target::FeedRule
            | Target::FeedLine(_)
            | Target::Peek
            | Target::Page
            | Target::PageHeader
            | Target::PageRow(_)
            | Target::Expander
            | Target::CornerCall(_) => None,
        }
    }
}

/// What a press or a turn of the wheel came from. A finger is one on a touchscreen that reports no
/// move to its cell first, as a mouse or a trackpad there does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pointing {
    #[default]
    Mouse,
    Finger,
}

impl Pointing {
    /// How many rows one turn of the wheel scrolls a page, a list or the feed. Rex on a phone sends
    /// one turn for each row a finger crosses, so one row keeps what the finger is on under it.
    const fn wheel_rows(self) -> usize {
        match self {
            Pointing::Mouse => 3,
            Pointing::Finger => 1,
        }
    }

    /// How many of a row's last cells press its menu's button. For a mouse that is a fact's last
    /// one too, because a lone glyph is hard to hit. A fingertip covers about six on a phone.
    const fn menu_button_cells(self) -> u16 {
        match self {
            Pointing::Mouse => 3,
            Pointing::Finger => 6,
        }
    }
}

/// Where asking Rex what the pane is used on stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DeviceQuestion {
    #[default]
    Due,
    Asked,
    Answered,
}

/// What clicks, the wheel and hovering need from earlier frames and mouse events.
#[derive(Debug, Default)]
pub(super) struct Mouse {
    /// The pane without its margins, as the last frame drew it.
    text: Rect,
    /// The tree area the last frame drew, which the wheel hit-tests.
    tree: Rect,
    /// The area the last frame drew a page in, when one showed.
    page: Option<Rect>,
    /// Every control and row the last frame drew, a later one lying over those before it.
    targets: Vec<(Rect, Target)>,
    /// Where the pointer last moved to; `None` until it moves again after a key press, a finger's
    /// scroll, a focus loss, or a change that put another row under it.
    pointer: Option<Position>,
    /// When the last mouse event came.
    moved_at: Option<SystemTime>,
    /// The cell the last move or drag reported, not its `text_cell`, which a new layout changes.
    reached: Option<Position>,
    /// What the last press, turn of the wheel or move came from.
    pointing: Pointing,
    /// What Rex last said the pane is used on.
    device: Device,
    device_question: DeviceQuestion,
    /// The last mouse event, whatever has moved under it since.
    seen: Option<Seen>,
    /// This machine's mouse as the input being handled came.
    host: Option<HostMouse>,
    /// What the row or the feed line the pointer came to rest on shows.
    rested_on: Option<Shown>,
    /// The last time the rows or the lines moved under a resting pointer.
    shift: Option<Shift>,
    /// The left press yet to be released.
    press: Option<Press>,
    last_click: Option<LastClick>,
    last_tap: Option<LastTap>,
    /// The key, item or call's words last clicked, until the pointer moves.
    spent: Option<Spent>,
}

/// A mouse event the pane was sent.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// The cell it reported.
    at: Position,
    when: SystemTime,
    /// This machine's mouse then; `None` when another machine's sent the event.
    host: Option<HostMouse>,
    /// Whether the pane has lost the focus since.
    is_before_focus_loss: bool,
}

/// A left press on a target.
#[derive(Debug)]
struct Press {
    target: Target,
    /// The cells the target was drawn in, which the release must be over to click it.
    cells: Rect,
    /// What the row or line the target is on shows, whose index can change before the release.
    shown: Option<Shown>,
    modifiers: KeyModifiers,
    /// Whether a drag from it has marked rows, so its release clicks nothing.
    has_marked: bool,
}

/// What a tree row or a feed line shows, which holds while its index changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    Path(PathBuf),
    /// The call of this ID.
    Call(String),
}

/// Rows or lines that moved under a resting pointer.
#[derive(Debug)]
struct Shift {
    pointer: Position,
    /// What was there.
    shown: Shown,
    at: SystemTime,
}

/// The last plain click on a row or a page's line, which a second one within `DOUBLE_CLICK` pairs
/// with.
#[derive(Debug)]
struct LastClick {
    path: PathBuf,
    /// The screen row it was on.
    y: u16,
    at: SystemTime,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tapped {
    /// Opened or closed the cursor's folder, or its file's peek.
    Row,
    /// Opened the page of the peek.
    Peek,
}

/// A clicked control, whose click can take it away and leave something else in its cells.
#[derive(Debug)]
struct Spent {
    target: Target,
    cells: Rect,
    at: SystemTime,
}

impl Mouse {
    /// The cell of text that `at` counts as: a margin belongs to the row beside it.
    fn text_cell(&self, at: Position) -> Position {
        [self.tree, self.text]
            .into_iter()
            .find(|area| !area.is_empty() && area.outer(MARGIN).contains(at))
            .map_or(at, |area| Position {
                x: at.x.clamp(area.x, area.right() - 1),
                ..at
            })
    }

    /// The region drawn at `at`, if any.
    fn region_at(&self, at: Position) -> Option<Region> {
        if self.page.is_some_and(|area| area.contains(at)) {
            Some(Region::Page)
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

    /// The last click, when it left something other than what it clicked at `at`.
    fn uncovered(&self, at: Position) -> Option<&Spent> {
        let now_there = self.target_at(at).map(|(target, _)| target);
        self.spent
            .as_ref()
            .filter(|spent| spent.cells.contains(at) && now_there != Some(spent.target))
    }
}

/// The longest gap between two clicks on one row that pairs them.
pub(super) const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// The longest gap between two taps that pairs them. Shorter than two clicks', because a tap can
/// follow another soon without being its second: one opens a file's peek, and the next its page.
const DOUBLE_TAP: Duration = Duration::from_millis(350);
/// How many rows show past the cursor as a finger moves it, so that the user sees what comes.
const SWIPE_CONTEXT: usize = 3;
/// How long after the rows or the feed's lines moved under the pointer a press still goes to the
/// one that was there: too short a time to have seen the change and aimed again.
const SHIFT_GRACE: Duration = Duration::from_millis(200);
/// How long the header counts as hovered after the last mouse event: its toggles cover the branch,
/// and a pointer that leaves the pane says nothing.
const HOVER_FOR: Duration = Duration::from_secs(3);
/// The longest this machine's mouse takes to reach the pane as input.
const INPUT_LAG: Duration = Duration::from_millis(250);
/// How far, in points, this machine's pointer can be from where the pane last heard of it and
/// still be on that cell, which it reports only on entering.
const STILL_WITHIN: f64 = 40.0;
/// How long another machine's pointer can rest on something before it clicks it. Past that, a
/// focus is taken for a key's: a pointer that leaves the pane says nothing.
const AIM_FOR: Duration = Duration::from_secs(10);

/// A move, with or without a button held, hovers the target under the pointer; a drag from a tree
/// row marks the rows it crosses, and one from the feed's rule moves it. A left press lights its
/// target, and releasing it over the same cells clicks it. The wheel scrolls the open palette's
/// list, or else the region under the pointer. A right press opens the menu for its row. A click, a
/// drag or the menu on the tree, and a click on the feed, close the search prompt and keep its
/// query. Anything else, and everything on the header, the tree and the feed while a palette is
/// open, is ignored. A press or a wheel turn also clears the notice.
///
/// A finger's tap comes as a click, and its swipe as turns of the wheel. A row is too thin to hit
/// with a fingertip, so a swipe over the tree moves its cursor, and a tap anywhere there acts on
/// the cursor's row; a second tap opens that row's menu, where they do the same to its items.
pub fn flow_for_mouse(app: &mut App, event: MouseEvent, fs: &impl Fs, now: SystemTime) -> Flow {
    let reported = Position::new(event.column, event.row);
    let at = app.mouse.text_cell(reported);
    app.mouse.moved_at = Some(now);
    app.mouse.seen = Some(Seen {
        at: reported,
        when: now,
        host: app.mouse.host.filter(|host| host.used <= INPUT_LAG),
        is_before_focus_loss: false,
    });
    app.note_pointing(event.kind, reported);

    match event.kind {
        MouseEventKind::Moved => {
            // A release outside the pane is never reported, but no button is down by now.
            let had_press = app.mouse.press.take().is_some();
            let release_flow = app.release_feed_rule();
            let pointer_flow = app.move_pointer(Some(at));
            if had_press || release_flow == Flow::Redraw {
                Flow::Redraw
            } else {
                pointer_flow
            }
        }
        MouseEventKind::Drag(_) => app.drag(at),
        MouseEventKind::Down(MouseButton::Left) => {
            clearing_notice(app, |app| app.press(at, event.modifiers, now))
        }
        MouseEventKind::Up(MouseButton::Left) => app.release(at, fs, now),
        MouseEventKind::Down(MouseButton::Right) => {
            clearing_notice(app, |app| app.open_menu_at(at))
        }
        MouseEventKind::Up(MouseButton::Right) => app.release_menu(at, fs),
        _ if app.menu.is_some() && !app.is_by_finger() => Flow::Continue,
        MouseEventKind::ScrollDown => clearing_notice(app, |app| app.wheel(at, Direction::Down)),
        MouseEventKind::ScrollUp => clearing_notice(app, |app| app.wheel(at, Direction::Up)),
        _ => Flow::Continue,
    }
}

impl App {
    /// Tells a finger from a mouse as an event of `kind` comes at `at`. What comes from a computer
    /// with no move before it may be the first touch since the user went to their phone, so it asks
    /// Rex again.
    fn note_pointing(&mut self, kind: MouseEventKind, at: Position) {
        self.mouse.pointing = match kind {
            MouseEventKind::Up(_) => return,
            MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                self.mouse.reached = Some(at);
                Pointing::Mouse
            }
            _ if self.mouse.reached == Some(at) => Pointing::Mouse,
            _ if self.mouse.device == Device::Touchscreen => Pointing::Finger,
            _ => {
                self.ask_device();
                Pointing::Mouse
            }
        };
    }

    /// Has Rex asked what the pane is used on, unless it has yet to answer.
    pub(super) fn ask_device(&mut self) {
        if self.mouse.device_question == DeviceQuestion::Answered && self.is_in_rex() {
            self.mouse.device_question = DeviceQuestion::Due;
        }
    }

    /// Whether to ask Rex now what the pane is used on; the answer goes to `device_found`.
    pub fn take_device_question(&mut self) -> bool {
        let is_due = self.mouse.device_question == DeviceQuestion::Due;
        if is_due {
            self.mouse.device_question = DeviceQuestion::Asked;
        }

        is_due
    }

    /// Takes in what Rex says the pane is used on.
    pub(super) fn device_found(&mut self, device: Device) {
        self.mouse.device_question = DeviceQuestion::Answered;
        self.mouse.device = device;
    }

    /// Records the pane without its margins.
    pub fn set_text_area(&mut self, text: Rect) {
        self.mouse.text = text;
    }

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

    /// Records the areas the tree and a page were drawn in, the tree's empty under a page that
    /// covers it, and places a target on each of the tree's rows on screen, on each folder's icon,
    /// on the peek and on the menu button's cells of `menu_button_row`.
    pub fn set_areas(&mut self, tree: Rect, page: Option<Rect>) {
        self.mouse.tree = tree;
        self.mouse.page = page;
        self.place_target(tree, Target::Tree);
        self.place_target(page.unwrap_or_default(), Target::Page);

        let lines = self.tree_lines();
        for (line, area) in (self.drawn_offset()..lines.len()).zip(tree.rows()) {
            let index = match lines.at(line) {
                Some(LineAt::Row(index)) => index,
                Some(LineAt::Block(row)) => {
                    self.place_target(area, Target::Peek);
                    let is_last = self.peek().is_some_and(|peek| row + 1 == peek.height());
                    if is_last && let Some(control) = expander_target(self, area) {
                        self.place_target(control, Target::Expander);
                    }
                    continue;
                }
                None => break,
            };
            self.place_target(area, Target::Row(index));
            let row = self.rows[index];
            if self.tree.node(row.id).kind() == &Kind::Dir {
                let icon = Rect {
                    width: icon_end(row.depth, tree.width).min(area.width),
                    ..area
                };
                self.place_target(icon, Target::Fold(index));
            }
        }

        if let Some(row) = self.menu_button_row()
            && let Some(line) = lines.line_of(row).checked_sub(self.drawn_offset())
            && let Some(area) = tree.rows().nth(line)
        {
            let button = row_end(area, self.mouse.pointing.menu_button_cells());
            self.place_target(button, Target::MenuButton(row));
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

    /// The target a press at `at` can reach, if any, and the cells it was drawn in: while a
    /// palette or the menu is open, only those drawn over the tree.
    fn reachable_at(&self, at: Position) -> Option<(Target, Rect)> {
        let is_tree_covered = self.is_palette_open();

        self.mouse
            .target_at(at)
            .filter(|(target, _)| {
                !is_tree_covered || matches!(target, Target::Key(_) | Target::Item(_))
            })
            .map(|(target, cells)| (self.aimed_at(target), cells))
    }

    /// What the user means to press where `target` is: a finger on the tree or a row's menu means
    /// the row or the item its swipes put the cursor on.
    fn aimed_at(&self, target: Target) -> Target {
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

    /// The target under the pointer that a press can reach, if any, and the cells it was drawn in;
    /// none that a click just put there, which the user has not pointed at.
    fn hovered(&self) -> Option<(Target, Rect)> {
        let at = self.mouse.pointer?;
        if self.mouse.uncovered(at).is_some() {
            return None;
        }

        self.reachable_at(at)
    }

    /// Whether the pointer rests on the header, its toggles included.
    pub fn is_header_hovered(&self) -> bool {
        matches!(
            self.hovered(),
            Some((Target::Header | Target::Toggle(_), _))
        )
    }

    /// What the pointer rests on, if anything.
    pub(super) fn hovered_target(&self) -> Option<Target> {
        self.hovered().map(|(target, _)| target)
    }

    /// Whether the pointer rests on `target`.
    pub fn is_hovered(&self, target: Target) -> bool {
        self.hovered_target() == Some(target)
    }

    /// How long until a pointer resting on the header stops counting as there; `None` while a
    /// held button says it still is.
    pub(super) fn next_hover_end(&self, now: SystemTime) -> Option<Duration> {
        if self.is_button_down() {
            return None;
        }
        let moved_at = self.mouse.moved_at.filter(|_| self.is_header_hovered())?;
        let rested = now.duration_since(moved_at).unwrap_or_default();

        Some(HOVER_FOR.saturating_sub(rested))
    }

    /// Forgets a pointer that has rested on the header for `HOVER_FOR`.
    pub(super) fn end_hover(&mut self, now: SystemTime) {
        if self.next_hover_end(now) == Some(Duration::ZERO) {
            self.mouse.pointer = None;
        }
    }

    /// The header toggle the pointer rests on, if any, and the cells the last frame drew it in.
    pub fn hovered_toggle(&self) -> Option<(Toggle, Rect)> {
        match self.hovered()? {
            (Target::Toggle(toggle), cells) => Some((toggle, cells)),
            _ => None,
        }
    }

    /// What `target`, under the pointer, lies on: the band while a press holds it, else the
    /// hover's ground.
    pub fn control_ground(&self, target: Target) -> Ground {
        match self.pressed() {
            Some((pressed, _)) if pressed == target => Ground::Band,
            _ => Ground::Hover,
        }
    }

    /// The index of the tree row the pointer rests on, if any.
    pub fn hovered_row(&self) -> Option<usize> {
        self.hovered()?.0.row()
    }

    /// The index of the row whose menu a button opens, if any: the one under the pointer, or after
    /// a finger, which rests on none, the cursor's.
    pub(super) fn menu_button_row(&self) -> Option<usize> {
        let cursor_after_finger = || {
            let is_offered = self.is_by_finger() && !self.is_palette_open();
            (is_offered && !self.rows.is_empty()).then(|| self.cursor())
        };

        self.hovered_row().or_else(cursor_after_finger)
    }

    /// Whether the last press, turn of the wheel or move was a finger's.
    fn is_by_finger(&self) -> bool {
        self.mouse.pointing == Pointing::Finger
    }

    /// The row the cursor comes to rest on: the one a press is moving it to, else its own.
    pub fn shown_cursor(&self) -> usize {
        match self.pressed() {
            Some((Target::Row(index), _)) => index,
            _ => self.cursor(),
        }
    }

    /// Whether a press holds a tree row.
    pub(super) fn is_row_pressed(&self) -> bool {
        matches!(self.pressed(), Some((Target::Row(_), _)))
    }

    /// The feed line to draw the cursor on, if any: the one a press is moving it to, else its own
    /// while the feed holds the keys.
    pub fn shown_feed_cursor(&self) -> Option<usize> {
        match self.pressed() {
            Some((Target::FeedLine(index), _)) => Some(index),
            _ => self.is_feed_active().then(|| self.feed_cursor()),
        }
    }

    /// The cells of the folder icon that a press holds down, if one does.
    pub fn pressed_icon(&self) -> Option<Rect> {
        match self.pressed() {
            Some((Target::Fold(_), cells)) => Some(cells),
            _ => None,
        }
    }

    /// The cells of the control under the pointer that does what a key does or shows a call, and
    /// the ground they lie on.
    pub fn lit_key(&self) -> Option<(Rect, Ground)> {
        let (target, cells) = self.pressed().or_else(|| self.hovered())?;

        matches!(target, Target::Key(_) | Target::CornerCall(_))
            .then(|| (cells, self.control_ground(target)))
    }

    /// The line of the open palette's list under the pointer, counted from the line at `offset`,
    /// and the ground it lies on.
    pub fn lit_item(&self, offset: usize) -> Option<(usize, Ground)> {
        let (index, ground) = match (self.pressed(), self.hovered()?) {
            (Some((Target::Item(index), _)), _) => (index, Ground::Band),
            (_, (Target::Item(index), _)) => (index, Ground::Hover),
            _ => return None,
        };

        Some((index.checked_sub(offset)?, ground))
    }

    /// Records what this machine's mouse says as the next input comes.
    pub fn set_host_mouse(&mut self, host: Option<HostMouse>) {
        self.mouse.host = host;
    }

    /// The press and release of the click that gave the pane the focus at `now`, if one did: Rex
    /// keeps that click, and other terminals send it.
    pub fn focusing_click(&self, now: SystemTime) -> Option<[MouseEvent; 2]> {
        let seen = self.mouse.seen.filter(|_| self.is_in_rex())?;
        let is_click = if let (Some(then), Some(host)) = (seen.host, self.mouse.host) {
            let moved = (host.at.0 - then.at.0).hypot(host.at.1 - then.at.1);
            host.pressed <= INPUT_LAG && moved <= STILL_WITHIN
        } else {
            // Nothing says whether another machine's button went down.
            let rested = now.duration_since(seen.when).unwrap_or_default();
            // The next touch can land anywhere.
            !self.is_by_finger() && !seen.is_before_focus_loss && rested <= AIM_FOR
        };
        tracing::debug!(?seen, host = ?self.mouse.host, is_click, "gained the focus");
        if !is_click {
            return None;
        }

        let event = |kind| MouseEvent {
            kind,
            column: seen.at.x,
            row: seen.at.y,
            modifiers: KeyModifiers::NONE,
        };

        Some([
            event(MouseEventKind::Down(MouseButton::Left)),
            event(MouseEventKind::Up(MouseButton::Left)),
        ])
    }

    /// Takes the pointer away as the focus leaves: it may leave the pane without a word.
    pub(super) fn lose_pointer(&mut self) -> Flow {
        if let Some(seen) = &mut self.mouse.seen {
            seen.is_before_focus_loss = true;
        }
        self.move_pointer(None)
    }

    /// What a release where the pointer is would click, at the index its row has now, and the
    /// cells it was pressed in.
    fn pressed(&self) -> Option<(Target, Rect)> {
        let press = self.mouse.press.as_ref()?;
        let is_on_it = self
            .mouse
            .pointer
            .is_some_and(|at| press.cells.contains(at));
        if press.has_marked || !is_on_it {
            return None;
        }

        let target = match (press.target, &press.shown) {
            (Target::Row(_), Some(Shown::Path(path))) => Target::Row(self.row_of(path)?),
            (Target::Fold(_), Some(Shown::Path(path))) => Target::Fold(self.row_of(path)?),
            (Target::MenuButton(_), Some(Shown::Path(path))) => {
                Target::MenuButton(self.row_of(path)?)
            }
            (Target::FeedLine(_), Some(Shown::Call(id))) => {
                Target::FeedLine(self.feed_line_of(id)?)
            }
            (Target::CornerCall(_), Some(Shown::Call(id))) => {
                Target::CornerCall(self.feed_line_of(id)?)
            }
            (target, _) => target,
        };

        Some((target, press.cells))
    }

    /// Puts the pointer at `to`, or nowhere, redrawing only when that changes the hovered target.
    pub(super) fn move_pointer(&mut self, to: Option<Position>) -> Flow {
        let before = self.hovered();
        if self.mouse.pointer != to {
            self.mouse.spent = None;
        }
        self.mouse.pointer = to;
        self.rest_pointer();
        let hovered = self.hovered();
        if let Some((Target::Item(index), _)) = hovered {
            self.point_menu_at(index);
        }

        if hovered == before {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    pub(super) fn is_button_down(&self) -> bool {
        self.mouse.press.is_some()
    }

    /// Whether a press has become a drag, over the rows it marks or of the feed's rule.
    pub(super) fn is_dragging(&self) -> bool {
        let is_marking = self
            .mouse
            .press
            .as_ref()
            .is_some_and(|press| press.has_marked);

        is_marking || self.is_feed_rule_held()
    }

    /// When the last mouse event came, while the pointer is over the tree.
    pub(super) fn pointer_moved_over_tree(&self) -> Option<SystemTime> {
        self.mouse.moved_at.filter(|_| {
            self.mouse
                .pointer
                .is_some_and(|at| self.mouse.tree.contains(at))
        })
    }

    /// Takes the row or the feed line under the pointer as the one it means to be on.
    fn rest_pointer(&mut self) {
        self.mouse.rested_on = self.shown_under_pointer();
    }

    /// What the tree row or the feed line under the pointer shows, whatever is drawn over it.
    fn shown_under_pointer(&self) -> Option<Shown> {
        let row = self.row_under_pointer().map(Target::Row);
        let line = || {
            let at = self.mouse.pointer?;
            self.feed_line_at(at).map(Target::FeedLine)
        };

        self.shown_by(row.or_else(line)?)
    }

    /// What `target` shows, when it is a tree row or for a call.
    fn shown_by(&self, target: Target) -> Option<Shown> {
        if let Target::FeedLine(index) | Target::CornerCall(index) = target {
            return self.feed_call(index).map(Shown::Call);
        }

        target
            .row()
            .and_then(|row| self.row_path(row))
            .map(Shown::Path)
    }

    /// The index of the tree row under the pointer, whatever is drawn over it.
    pub(super) fn row_under_pointer(&self) -> Option<usize> {
        let at = self
            .mouse
            .pointer
            .filter(|&at| self.mouse.tree.contains(at))?;
        let line = self.drawn_offset() + usize::from(at.y - self.mouse.tree.y);

        match self.tree_lines().at(line)? {
            LineAt::Row(row) => Some(row),
            LineAt::Block(_) => None,
        }
    }

    /// Clears the hover when something besides the pointer and the wheel put another row or feed
    /// line under it, because the user never pointed at that one.
    pub(super) fn note_shift(&mut self, now: SystemTime) {
        if self.mouse.rested_on == self.shown_under_pointer() {
            return;
        }

        let pointer = self.mouse.pointer.take();
        if let (Some(shown), Some(pointer)) = (self.mouse.rested_on.take(), pointer) {
            self.mouse.shift = Some(Shift {
                pointer,
                shown,
                at: now,
            });
        }
    }

    /// Lights the target at `at`, for the release to click.
    fn press(&mut self, at: Position, modifiers: KeyModifiers, now: SystemTime) -> Flow {
        let is_by_finger = self.is_by_finger();
        let shifted = self.mouse.shift.take().filter(|shift| {
            !is_by_finger
                && shift.pointer == at
                && now
                    .duration_since(shift.at)
                    .is_ok_and(|gap| gap <= SHIFT_GRACE)
        });
        self.move_pointer(Some(at));

        let is_second_click = self.mouse.uncovered(at).is_some_and(|spent| {
            now.duration_since(spent.at)
                .is_ok_and(|gap| gap <= DOUBLE_CLICK)
        });
        if is_second_click {
            return Flow::Continue;
        }
        self.mouse.spent = None;

        let reached = self.reachable_at(at);
        let is_on_item = matches!(reached, Some((Target::Item(_), _)));
        let has_closed_menu = !is_on_item && self.menu.take().is_some();
        let Some((target, cells)) = reached else {
            return if has_closed_menu {
                Flow::Redraw
            } else {
                Flow::Continue
            };
        };

        if target == Target::FeedRule {
            return self.hold_feed_rule();
        }

        let shown = self.shown_by(target);
        self.mouse.press = Some(Press {
            target,
            cells,
            shown: shifted
                .map(|shift| shift.shown)
                .filter(|_| shown.is_some())
                .or(shown),
            modifiers,
            has_marked: false,
        });

        Flow::Redraw
    }

    /// Opens the menu for the tree row at `at`, or closes it when there is none.
    fn open_menu_at(&mut self, at: Position) -> Flow {
        let pointer_flow = self.move_pointer(Some(at));
        let had_menu = self.menu.take().is_some();
        if self.is_palette_open() {
            return pointer_flow;
        }

        if let Some(row) = self.hovered_row() {
            self.give_to_user();
            self.take_keys_to_tree();
            self.open_menu(row, Opener::Shortcut);
            Flow::Redraw
        } else if had_menu {
            Flow::Redraw
        } else {
            pointer_flow
        }
    }

    /// Runs the menu's item at `at`, where a press that opened the menu was dragged to.
    fn release_menu(&mut self, at: Position, fs: &impl Fs) -> Flow {
        let pointer_flow = self.move_pointer(Some(at));
        match self.hovered() {
            Some((Target::Item(index), _)) => self.run_item(index, fs),
            _ => pointer_flow,
        }
    }

    /// Clicks the pressed target when `at` is still over it, or lets go of the feed's rule.
    fn release(&mut self, at: Position, fs: &impl Fs, now: SystemTime) -> Flow {
        let pointer_flow = self.move_pointer(Some(at));
        let pressed = self.pressed();
        let Some(press) = self.mouse.press.take() else {
            return pointer_flow.max(self.release_feed_rule());
        };

        if let Some((target, cells)) = pressed {
            let can_leave_another = match target {
                Target::Key(_)
                | Target::Item(_)
                | Target::CornerCall(_)
                | Target::PageHeader
                | Target::Expander => true,
                // A finger's second tap there opens the menu.
                Target::Peek => !self.is_by_finger(),
                _ => false,
            };
            if can_leave_another {
                self.mouse.spent = Some(Spent {
                    target,
                    cells,
                    at: now,
                });
            }
            self.click_target(target, press.modifiers, fs, now)
        } else {
            Flow::Redraw
        }
    }

    /// Does what a click on `target` does.
    fn click_target(
        &mut self,
        target: Target,
        modifiers: KeyModifiers,
        fs: &impl Fs,
        now: SystemTime,
    ) -> Flow {
        if self.is_by_finger() && self.tap_tree(target, fs, now) {
            return Flow::Redraw;
        }

        match target {
            Target::Toggle(toggle) => return self.click_key(toggle.action(self), fs),
            Target::Key(action) if self.is_help_open() => return self.run_from_sheet(action, fs),
            Target::Key(action) => return self.click_key(action, fs),
            Target::Item(index) => return self.click_item(index, fs),
            Target::Corner => return self.click_key(&TOGGLE_FEED, fs),
            Target::FeedLine(index) | Target::CornerCall(index) => {
                self.give_to_user();
                self.keep_search();
                return self.click_feed_line(index, now);
            }
            Target::Peek => {
                self.give_to_user();
                if let Some(row) = self.peeked_row() {
                    self.view.move_to(row, self.tree_lines());
                    self.enter_page();
                }
            }
            Target::PageHeader => {
                self.take_keys_to_page();
                return self.click_key(&CLOSE_NODE, fs);
            }
            Target::PageRow(row) => return self.click_page_row(row, now, fs),
            Target::Expander => {
                self.give_to_user();
                if self.is_look_open() {
                    self.close_look();
                } else {
                    if let Some(row) = self.peek_row() {
                        self.view.move_to(row, self.tree_lines());
                    }
                    self.take_keys_to_page();
                    self.climb();
                }
            }
            // The rule acts on the press, and the others only show where the pointer is.
            Target::Header | Target::Feed | Target::FeedRule | Target::Page => {}
            Target::Tree => {
                self.give_to_user();
                self.take_keys_to_tree();
                self.clear_marks();
            }
            Target::Fold(row) => {
                if self.pair_click(row, now) != Click::SecondOnFolder {
                    self.flip_fold(row, fs);
                }
            }
            Target::MenuButton(row) => {
                self.give_to_user();
                self.take_keys_to_tree();
                let opener = match self.mouse.pointing {
                    Pointing::Mouse => Opener::Button,
                    Pointing::Finger => Opener::Tap,
                };
                self.open_menu(row, opener);
            }
            Target::Row(row) => {
                self.give_to_user();
                self.take_keys_to_tree();
                if modifiers.contains(KeyModifiers::CONTROL) {
                    self.toggle_mark_at(row);
                } else if modifiers.contains(KeyModifiers::SHIFT) {
                    self.extend_marks_to(row);
                } else {
                    self.plain_click(row, fs, now);
                }
            }
        }

        Flow::Redraw
    }

    /// Does what a finger's tap on `target` does where a click does something else, and says whether
    /// it did: a tap on the cursor's row opens or closes it, and the second of a pair opens its menu.
    fn tap_tree(&mut self, target: Target, fs: &impl Fs, now: SystemTime) -> bool {
        let first = self.mouse.last_tap.take().filter(|last| {
            let is_soon = now
                .duration_since(last.at)
                .is_ok_and(|gap| gap <= DOUBLE_TAP);
            is_soon && self.row_path(self.cursor()).as_ref() == Some(&last.path)
        });
        // What the first tap did can put any of these under the finger.
        let is_second = matches!(
            target,
            Target::Row(_)
                | Target::MenuButton(_)
                | Target::Peek
                | Target::Expander
                | Target::Page
                | Target::PageHeader
                | Target::PageRow(_)
        );
        if let Some(first) = first.filter(|_| is_second) {
            match first.did {
                Tapped::Row => self.flip_cursors_row(fs),
                Tapped::Peek => {
                    self.leave_page();
                }
            }
            self.open_menu(self.cursor(), Opener::Tap);
            return true;
        }

        let did = match target {
            Target::Row(_) => Tapped::Row,
            Target::Peek => Tapped::Peek,
            _ => return false,
        };
        self.mouse.last_tap =
            self.row_path(self.cursor())
                .map(|path| LastTap { path, did, at: now });
        if did == Tapped::Row {
            self.give_to_user();
            self.take_keys_to_tree();
            self.marks.drop_range();
            self.flip_cursors_row(fs);
        }

        did == Tapped::Row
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

    /// Opens the peek of the cursor's file, or folds it.
    fn flip_peek(&mut self, fs: &impl Fs) {
        let has_folded = self.is_peek_on_cursor() && self.fold_peek();
        if !has_folded && !self.is_page_shown() {
            self.open(fs);
        }
    }

    /// Does what a press of `action`'s key does.
    fn click_key(&mut self, action: &'static Action, fs: &impl Fs) -> Flow {
        // A prompt's own keys act on it before anything else sees them.
        if let Some(flow) = prompt::perform(self, action) {
            return flow;
        }

        let fired = Fired {
            action,
            count: None,
        };

        dispatch(self, &fired, fs)
    }

    fn take_keys_to_tree(&mut self) {
        self.keep_search();
        self.release_page();
        self.leave_feed();
    }

    /// Takes the keys to the file's page that shows, from the feed under it or the tree beside it.
    fn take_keys_to_page(&mut self) {
        if self.inspected().is_none() && self.is_page_shown() {
            self.leave_feed();
            self.enter_page();
        }
    }

    /// Moves the page's cursor to `row`; the second click on a file's line edits it there.
    fn click_page_row(&mut self, row: usize, now: SystemTime, fs: &impl Fs) -> Flow {
        self.take_keys_to_page();
        let (view, len) = self.page_view();
        view.move_to(row, len);

        let Some(path) = self.preview_path().map(Path::to_path_buf) else {
            return Flow::Redraw;
        };
        let y = self.mouse.pointer.map_or(0, |pointer| pointer.y);
        let is_second = self.mouse.last_click.take().is_some_and(|last| {
            last.path == path
                && last.y == y
                && now
                    .duration_since(last.at)
                    .is_ok_and(|gap| gap <= DOUBLE_CLICK)
        });
        if is_second && self.active_region() == Region::Page {
            return self.click_key(&EDIT, fs);
        }
        self.mouse.last_click = Some(LastClick { path, y, at: now });

        Flow::Redraw
    }

    /// Moves the cursor to `row`, and opens or closes it when it is a folder. A file's first click
    /// opens or folds its peek, and its second opens its page.
    fn plain_click(&mut self, row: usize, fs: &impl Fs, now: SystemTime) {
        self.marks.drop_range();

        match self.pair_click(row, now) {
            Click::SecondOnFolder => {}
            Click::FirstOnFolder => {
                self.view.move_to(row, self.tree_lines());
                self.flip_fold(row, fs);
            }
            Click::FirstOnFile => {
                self.view.move_to(row, self.tree_lines());
                self.flip_peek(fs);
            }
            Click::SecondOnFile(row) => {
                self.view.move_to(row, self.tree_lines());
                self.enter_page();
            }
        }
    }

    /// Tells a click on `row` from the second of a double-click.
    fn pair_click(&mut self, row: usize, now: SystemTime) -> Click {
        let (Some(path), Some(y)) = (
            self.row_path(row),
            self.mouse.pointer.map(|pointer| pointer.y),
        ) else {
            return Click::FirstOnFile;
        };
        let is_folder = |app: &App, path: &Path| {
            app.tree
                .find(path)
                .is_some_and(|id| app.tree.node(id).kind() == &Kind::Dir)
        };

        let last = self.mouse.last_click.take().filter(|last| {
            now.duration_since(last.at)
                .is_ok_and(|gap| gap <= DOUBLE_CLICK)
        });
        // The first click of a pair can move the rows, so its second can land on another one.
        if last
            .as_ref()
            .is_some_and(|last| last.y == y && is_folder(self, &last.path))
        {
            return Click::SecondOnFolder;
        }
        let clicked = last
            .filter(|last| {
                let has_peek =
                    self.peeked_row().is_some() && self.preview_path() == Some(&last.path);
                last.path == path || (last.y == y && has_peek)
            })
            .and_then(|last| self.row_of(&last.path));
        if let Some(row) = clicked {
            return Click::SecondOnFile(row);
        }

        let click = if is_folder(self, &path) {
            Click::FirstOnFolder
        } else {
            Click::FirstOnFile
        };
        self.mouse.last_click = Some(LastClick { path, y, at: now });

        click
    }

    /// Moves the hover to `at`, and the feed's rule when the pointer holds it, or marks the rows
    /// from the pressed one to the one there.
    fn drag(&mut self, at: Position) -> Flow {
        let pointer_flow = self.move_pointer(Some(at));
        if let Some(flow) = self.drag_feed_rule(at.y) {
            return flow;
        }
        let Some(Press {
            shown: Some(Shown::Path(path)),
            has_marked,
            ..
        }) = &self.mouse.press
        else {
            return pointer_flow;
        };
        let has_marked = *has_marked;
        let (Some(start), Some(row)) = (self.row_of(path), self.hovered_row()) else {
            return pointer_flow;
        };
        if row == start && !has_marked {
            return pointer_flow;
        }

        if let Some(press) = &mut self.mouse.press {
            press.has_marked = true;
        }
        if !has_marked {
            self.give_to_user();
            self.take_keys_to_tree();
            self.start_range_at(start);
        }
        self.extend_marks_to(row);

        Flow::Redraw
    }

    /// Scrolls what is at `at`, or moves the cursor of the tree or of the open menu for a finger.
    fn wheel(&mut self, at: Position, direction: Direction) -> Flow {
        let rows = self.mouse.pointing.wheel_rows();
        let is_by_finger = self.is_by_finger();
        let pointer_flow = if is_by_finger {
            self.move_pointer(None)
        } else {
            Flow::Continue
        };

        if let Some(menu) = &self.menu {
            self.point_menu_at(swiped(menu.cursor(), direction));
            return Flow::Redraw;
        }
        if self.is_list_shown() {
            return pointer_flow.max(self.wheel_list(direction, rows));
        }
        if let Some((Target::Feed | Target::FeedRule | Target::FeedLine(_), _)) =
            self.mouse.target_at(at)
        {
            let flow = self.wheel_feed(direction, rows);
            if !is_by_finger {
                self.move_pointer(Some(at));
            }
            return flow;
        }
        let Some(region) = self.mouse.region_at(at) else {
            return pointer_flow;
        };
        self.give_to_user();
        match region {
            Region::Tree if is_by_finger => {
                self.take_keys_to_tree();
                let row = swiped(self.cursor(), direction);
                self.view.move_near(row, SWIPE_CONTEXT, self.tree_lines());
                self.keep_rest();
            }
            Region::Tree => {
                let lines = self.tree_lines();
                self.view.wheel(direction, rows, lines);
            }
            Region::Page => {
                let (view, len) = self.page_view();
                view.scroll(direction, rows, len);
            }
        }
        self.rest_pointer();

        Flow::Redraw
    }

    /// The index of the row showing `path`, if one does.
    pub(super) fn row_of(&self, path: &Path) -> Option<usize> {
        match self.tree.find(path) {
            Some(id) => self.rows.iter().position(|row| row.id == id),
            // A deleted file's row stands outside its folder's listing. Names are compared first,
            // because a commit can hold thousands of deleted files, each looked up here.
            None => self.rows.iter().position(|row| {
                row.ghost
                    && path.file_name() == Some(self.tree.node(row.id).name())
                    && self.tree.path(row.id) == path
            }),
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

/// Where a click falls in a double-click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    FirstOnFolder,
    SecondOnFolder,
    FirstOnFile,
    /// On the file at this row.
    SecondOnFile(usize),
}

/// The column after the icon, and the blank that follows it, of a row at `depth` in a tree `width`
/// cells wide.
fn icon_end(depth: usize, width: u16) -> u16 {
    let depth = u16::try_from(depth).unwrap_or(u16::MAX);
    indent(width)
        .saturating_mul(depth)
        .saturating_add(ICON_WIDTH)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    use agent_filetree::rex::Request;
    use agent_filetree::watch::Changes;
    use agent_filetree_core::{Activity, WriteKind};
    use crossterm::event::Event;

    use super::*;
    use agent_filetree::tree::{SortOrder, Tree};

    use crate::app::preview::tests::{done, launched_edit};
    use crate::app::shimmer::tests::{ended_edit_of, touch};
    use crate::app::tests::{app, app_with_tree, feed, is_open, marked, relative_cursor_path};
    use crate::app::{AppEvent, Notice, flow_for_event, flow_for_input, look};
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

    const PRESS: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
    const RELEASE: MouseEventKind = MouseEventKind::Up(MouseButton::Left);
    const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
    /// A column past every icon in the rows these tests click.
    const NAME: u16 = 20;

    /// Sends one event of `kind` at `column` and `row`, `millis` after the fixture's now.
    pub(in crate::app) fn send(
        app: &mut App,
        kind: MouseEventKind,
        (column, row): (u16, u16),
        millis: u64,
    ) -> Flow {
        let event = mouse(kind, column, row, KeyModifiers::NONE);
        flow_for_mouse(app, event, &test_fs::fixture_fs(), after(millis))
    }

    fn after(millis: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(millis)
    }

    /// Presses and releases the left button on `at`, `millis` after the fixture's now.
    pub(crate) fn click_at(app: &mut App, at: (u16, u16), millis: u64) -> Flow {
        send(app, PRESS, at, millis);
        send(app, RELEASE, at, millis)
    }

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

    /// Moves the pointer to `at`, with no button held.
    pub(crate) fn move_to(app: &mut App, at: (u16, u16)) -> Flow {
        send(app, MouseEventKind::Moved, at, 0)
    }

    /// Turns the wheel once over `at`.
    pub(crate) fn wheel_at(app: &mut App, at: (u16, u16), turn: MouseEventKind) -> Flow {
        send(app, turn, at, 0)
    }

    /// Clicks the name on `row` with `modifiers` held, over `fs`.
    fn click_with(app: &mut App, row: u16, modifiers: KeyModifiers, fs: &impl Fs) -> Flow {
        for kind in [PRESS, RELEASE] {
            let flow = flow_for_mouse(app, mouse(kind, NAME, row, modifiers), fs, test_fs::now());
            if kind == RELEASE {
                return flow;
            }
        }
        unreachable!("the release returns")
    }

    /// The fixture app, five tree rows tall, drawn at `TREE` with no page.
    pub(in crate::app) fn mouse_app() -> App {
        let mut app = app();
        app.set_viewport(5);
        app.set_areas(TREE, None);
        app
    }

    /// An app over `fs`'s `/w`, five tree rows tall, drawn at `TREE` with no page.
    fn flat_mouse_app(fs: &test_fs::MemFs) -> App {
        let mut app = app_with_tree(Tree::new(Path::new("/w"), SortOrder::default(), fs).unwrap());
        app.set_viewport(5);
        app.set_areas(TREE, None);
        app
    }

    /// Places the tree's rows at `TREE` again, as the frame after a scroll does.
    pub(in crate::app) fn draw_rows(app: &mut App) {
        app.clear_targets();
        app.set_areas(TREE, None);
    }

    fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    #[test]
    fn a_click_puts_the_cursor_on_the_file_it_lands_on() {
        let mut app = mouse_app();

        assert_eq!(send(&mut app, PRESS, (NAME, 5), 0), Flow::Redraw);
        assert_eq!((app.cursor(), app.shown_cursor()), (0, 4), "while pressed");
        send(&mut app, RELEASE, (NAME, 5), 80);

        assert_eq!((app.cursor(), app.shown_cursor()), (4, 4));
        assert!(!app.is_page_shown());
    }

    #[test]
    fn a_press_let_go_elsewhere_does_nothing() {
        let mut app = mouse_app();

        send(&mut app, PRESS, (NAME, 5), 0);
        assert_eq!(send(&mut app, RELEASE, (60, 5), 80), Flow::Redraw);

        assert_eq!((app.cursor(), app.shown_cursor()), (0, 0));
    }

    #[test]
    fn a_release_clicks_the_row_that_was_pressed_whatever_its_index_is_now() {
        let mut app = mouse_app();
        send(&mut app, PRESS, (NAME, 5), 0);
        let pressed = app.row_path(4).unwrap();

        add_a_folder_at_the_top(&mut app);
        assert_ne!(app.row_path(4).as_ref(), Some(&pressed));
        send(&mut app, RELEASE, (NAME, 5), 80);

        assert_eq!(cursor_path(&app), pressed);
    }

    #[test]
    fn a_click_outside_the_rows_does_nothing() {
        let mut app = mouse_app();

        for at in [(50, 3), (NAME, 0)] {
            assert_eq!(click_at(&mut app, at, 0), Flow::Continue, "{at:?}");
        }

        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn a_click_on_the_blank_below_the_rows_clears_the_marks() {
        let mut app = mouse_app();
        app.set_viewport(20);
        app.set_areas(Rect::new(0, 1, 40, 20), None);
        feed(&mut app, "jv", &test_fs::fixture_fs());
        let below = 1 + u16::try_from(app.rows().len()).unwrap();

        click_at(&mut app, (NAME, below), 0);

        assert!(app.marks().is_empty());
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn ctrl_click_toggles_a_mark() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();

        click_with(&mut app, 3, KeyModifiers::CONTROL, &fs);
        assert_eq!(marked(&app), [2]);
        assert_eq!(app.cursor(), 2);

        click_with(&mut app, 3, KeyModifiers::CONTROL, &fs);
        assert!(app.marks().is_empty());
    }

    #[test]
    fn shift_click_marks_the_range_from_the_last_click() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();

        click_with(&mut app, 5, KeyModifiers::NONE, &fs);
        click_with(&mut app, 2, KeyModifiers::SHIFT, &fs);

        assert_eq!(marked(&app), [1, 2, 3, 4]);
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn a_drag_marks_the_rows_it_crosses_and_clicks_nothing() {
        let mut app = mouse_app();

        send(&mut app, PRESS, (NAME, 2), 0);
        send(&mut app, DRAG, (NAME + 1, 2), 10);
        assert!(app.marks().is_empty(), "still on the pressed row");
        send(&mut app, DRAG, (NAME, 5), 20);
        assert_eq!(marked(&app), [1, 2, 3, 4]);
        send(&mut app, DRAG, (NAME, 3), 30);
        send(&mut app, RELEASE, (NAME, 3), 40);

        assert_eq!(marked(&app), [1, 2]);
        assert_eq!(app.cursor(), 2);
        assert!(is_open(&app, "crates"));
    }

    #[test]
    fn a_drag_from_a_deleted_files_row_unmarks_the_rows_it_goes_back_over() {
        let mut app = mouse_app();
        let deleted = Activity {
            write_kind: Some(WriteKind::Deleted),
            ..ended_edit_of("gone.rs", test_fs::NOW_MS)
        };
        touch(&mut app, deleted);
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        draw_rows(&mut app);
        let gone = app.cursor();
        assert_eq!(relative_cursor_path(&app), Path::new("gone.rs"));

        send(&mut app, PRESS, (NAME, 5), 0);
        send(&mut app, DRAG, (NAME, 2), 10);
        assert_eq!(marked(&app), [gone - 3, gone - 2, gone - 1, gone]);
        send(&mut app, DRAG, (NAME, 4), 20);

        assert_eq!(marked(&app), [gone - 1, gone]);
    }

    #[test]
    fn a_click_on_a_folders_name_flips_it_and_puts_the_cursor_there() {
        let mut app = mouse_app();
        let was_open = is_open(&app, "crates");

        click_at(&mut app, (NAME, 2), 0);
        assert_eq!(is_open(&app, "crates"), !was_open);
        assert_eq!(relative_cursor_path(&app), Path::new("crates"));

        click_at(&mut app, (NAME, 2), 600);
        assert_eq!(is_open(&app, "crates"), was_open);
    }

    /// The row the pointer is on in the tests of a click that focuses the pane.
    const CRATES: (u16, u16) = (NAME, 2);

    /// This machine's mouse in use, its button last pressed `pressed` milliseconds ago.
    fn host_mouse(pressed: u64, at: (f64, f64)) -> HostMouse {
        HostMouse {
            pressed: Duration::from_millis(pressed),
            used: Duration::ZERO,
            at,
        }
    }

    /// This machine's mouse, untouched while another machine's is in use.
    fn idle_host_mouse() -> HostMouse {
        HostMouse {
            pressed: Duration::from_mins(10),
            used: Duration::from_mins(10),
            at: (0.0, 0.0),
        }
    }

    /// An unfocused pane that Rex shows beside the agent's.
    fn unfocused_app() -> App {
        let mut app = mouse_app();
        look::tests::place_beside_the_agent(&mut app);
        lose_focus(&mut app);
        app
    }

    fn lose_focus(app: &mut App) {
        flow_for_input(app, &Event::FocusLost, &test_fs::fixture_fs());
    }

    /// Whether the pane, gaining the focus `millis` after the fixture's now while this machine's
    /// mouse says `host`, clicks the row it last saw the pointer on.
    fn clicks_on_focus(app: &mut App, host: Option<HostMouse>, millis: u64) -> bool {
        let was_open = is_open(app, "crates");
        app.set_host_mouse(host);
        let click = app.focusing_click(after(millis));

        flow_for_input(app, &Event::FocusGained, &test_fs::fixture_fs());
        for event in click.into_iter().flatten() {
            flow_for_mouse(app, event, &test_fs::fixture_fs(), after(millis));
        }

        is_open(app, "crates") != was_open
    }

    #[test]
    fn a_click_that_focuses_the_pane_clicks_the_row_under_the_pointer() {
        let mut app = unfocused_app();
        app.set_host_mouse(Some(host_mouse(60_000, (500.0, 300.0))));
        move_to(&mut app, CRATES);
        // Rows that slid under the pointer clear the hover, not the place a click lands on.
        app.mouse.pointer = None;

        assert!(clicks_on_focus(
            &mut app,
            Some(host_mouse(20, (504.0, 296.0))),
            60_000
        ));
        assert_eq!(relative_cursor_path(&app), Path::new("crates"));
    }

    #[test]
    fn a_click_that_focuses_the_pane_needs_no_move_since_the_focus_left() {
        let mut app = unfocused_app();
        app.set_host_mouse(Some(host_mouse(60_000, (500.0, 300.0))));
        move_to(&mut app, CRATES);
        lose_focus(&mut app);

        assert!(clicks_on_focus(
            &mut app,
            Some(host_mouse(20, (500.0, 300.0))),
            60_000
        ));
    }

    #[test]
    fn a_key_that_focuses_the_pane_clicks_nothing_under_a_resting_pointer() {
        let mut app = unfocused_app();
        app.set_host_mouse(Some(host_mouse(60_000, (500.0, 300.0))));
        move_to(&mut app, CRATES);

        assert!(!clicks_on_focus(
            &mut app,
            Some(host_mouse(60_000, (500.0, 300.0))),
            100
        ));
    }

    #[test]
    fn a_click_outside_the_pane_that_focuses_it_clicks_nothing_in_it() {
        let mut app = unfocused_app();
        app.set_host_mouse(Some(host_mouse(60_000, (500.0, 300.0))));
        move_to(&mut app, CRATES);

        assert!(!clicks_on_focus(
            &mut app,
            Some(host_mouse(20, (100.0, 300.0))),
            100
        ));
    }

    #[test]
    fn another_machines_pointer_clicks_as_it_focuses_the_pane_it_was_moving_over() {
        for host in [Some(idle_host_mouse()), None] {
            let mut app = unfocused_app();
            app.set_host_mouse(host);
            move_to(&mut app, CRATES);

            assert!(clicks_on_focus(&mut app, host, 5_000), "{host:?}");
        }
    }

    #[test]
    fn another_machines_pointer_counts_as_gone_after_a_while() {
        let mut app = unfocused_app();
        move_to(&mut app, CRATES);

        assert!(!clicks_on_focus(&mut app, Some(idle_host_mouse()), 11_000));
    }

    #[test]
    fn another_machines_pointer_counts_as_gone_once_the_focus_leaves() {
        let mut app = unfocused_app();
        move_to(&mut app, CRATES);
        lose_focus(&mut app);

        assert!(!clicks_on_focus(&mut app, Some(idle_host_mouse()), 100));
    }

    #[test]
    fn a_terminal_other_than_rex_sends_the_click_that_focuses_the_pane_itself() {
        let mut app = mouse_app();
        move_to(&mut app, CRATES);

        assert!(!clicks_on_focus(&mut app, Some(idle_host_mouse()), 100));
    }

    #[test]
    fn a_click_on_a_folders_icon_flips_it_and_leaves_the_cursor() {
        // `crates/core` is one level in, which a wider tree indents by one cell more.
        for (width, column, cursor) in [
            (41, 0, ".git"),
            (41, 2, ".git"),
            (41, 3, "crates/core"),
            (42, 3, ".git"),
            (42, 4, "crates/core"),
        ] {
            let mut app = mouse_app();
            app.clear_targets();
            app.set_areas(Rect { width, ..TREE }, None);
            assert!(is_open(&app, "crates/core"));

            click_at(&mut app, (column, 3), 0);

            assert!(!is_open(&app, "crates/core"), "column {column} of {width}");
            assert_eq!(
                relative_cursor_path(&app),
                Path::new(cursor),
                "column {column} of {width}"
            );
        }
    }

    #[test]
    fn a_press_on_a_folders_icon_lights_the_icon_alone() {
        let mut app = mouse_app();

        send(&mut app, PRESS, (1, 2), 0);

        assert_eq!(app.pressed_icon(), Some(Rect::new(0, 2, 2, 1)));
        assert_eq!(app.shown_cursor(), 0);
    }

    #[test]
    fn a_double_click_on_a_folder_is_one_click() {
        for column in [0, NAME] {
            let mut app = mouse_app();
            let was_open = is_open(&app, "crates");

            click_at(&mut app, (column, 2), 0);
            draw_rows(&mut app);
            click_at(&mut app, (column, 2), 300);

            assert_eq!(is_open(&app, "crates"), !was_open, "column {column}");
        }
    }

    #[test]
    fn the_second_click_of_a_pair_never_reaches_a_row_that_slid_under_it() {
        let tall = Rect::new(0, 1, 40, 16);
        let mut app = mouse_app();
        app.set_viewport(16);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 1), 0);
        app.clear_targets();
        app.set_areas(tall, None);
        assert_eq!(app.offset(), 1);

        // With `crates` closed every row fits, so `.git` comes back to the top.
        click_at(&mut app, (NAME, 1), 1_000);
        app.clear_targets();
        app.set_areas(tall, None);
        assert_eq!(app.offset(), 0);
        click_at(&mut app, (NAME, 1), 1_300);

        assert_eq!(relative_cursor_path(&app), Path::new("crates"));
        assert!(!is_open(&app, ".git"));
    }

    /// Answers what the app waits on with 100 lines, and draws the tree 20 rows tall.
    fn load_and_draw(app: &mut App) {
        if let Some(job) = app.take_preview_request() {
            app.apply_preview(done(job.path, 100));
        }
        app.set_viewport(20);
        app.clear_targets();
        app.set_areas(TALL, None);
    }

    /// Twenty rows of tree at `TREE`'s columns.
    const TALL: Rect = Rect { height: 20, ..TREE };

    /// The fixture app drawn at `TALL`, where row 7, its first file, is on line 8 of the screen.
    fn tall_app() -> App {
        let mut app = app();
        load_and_draw(&mut app);
        app
    }

    #[test]
    fn a_click_on_a_file_opens_its_peek_and_another_folds_it() {
        let mut app = tall_app();

        click_at(&mut app, (NAME, 8), 0);
        load_and_draw(&mut app);
        assert!(app.is_peek_on_cursor());
        assert_eq!((app.cursor(), app.offset()), (7, 0));

        click_at(&mut app, (NAME, 8), 600);
        assert_eq!((app.cursor(), app.peek_row()), (7, None));
    }

    #[test]
    fn a_click_on_a_peek_opens_the_page_with_its_rows_cursor() {
        let mut app = tall_app();
        click_at(&mut app, (NAME, 8), 0);
        load_and_draw(&mut app);
        feed(&mut app, "gg", &test_fs::fixture_fs());

        click_at(&mut app, (NAME, 10), 600);

        assert!(app.is_page_covering());
        assert_eq!(app.cursor(), 7);
    }

    #[test]
    fn a_click_on_the_pages_header_goes_back() {
        let mut app = tall_app();
        feed(&mut app, "7j<CR>", &test_fs::fixture_fs());
        app.clear_targets();
        app.set_areas(Rect::ZERO, Some(TALL));
        app.place_target(Rect::new(0, 0, 40, 1), Target::PageHeader);

        click_at(&mut app, (3, 0), 0);

        assert_eq!((app.active_region(), app.cursor()), (Region::Tree, 7));
    }

    #[test]
    fn a_click_on_a_pages_row_takes_its_cursor_there_and_a_second_edits_that_line() {
        let mut app = tall_app();
        feed(&mut app, "7j<CR>", &test_fs::fixture_fs());
        let job = app.take_preview_request().expect("a request");
        app.apply_preview(done(job.path.clone(), 100));
        app.lay_out_page(40, 20);
        app.clear_targets();
        app.place_target(Rect::new(0, 5, 40, 1), Target::PageRow(4));

        click_at(&mut app, (3, 5), 0);
        assert_eq!(app.page_cursor_rows().start, 4);
        assert_eq!(app.take_rex_requests(), [] as [Request; 0]);

        click_at(&mut app, (3, 5), 300);
        assert_eq!(launched_edit(&mut app), (job.path, NonZeroUsize::new(5)));
    }

    #[test]
    fn a_double_click_on_a_file_opens_its_page_wherever_the_first_click_left_the_row() {
        for (first_peek, loads) in [(None, false), (None, true), (Some(8), true)] {
            let mut app = tall_app();
            if let Some(line) = first_peek {
                click_at(&mut app, (NAME, line), 0);
                load_and_draw(&mut app);
            }
            // The last file's line, under the first one's peek if that is open.
            let y = if first_peek.is_some() { 20 } else { 16 };
            let path = {
                move_to(&mut app, (NAME, y));
                app.row_path(app.hovered_row().unwrap()).unwrap()
            };

            click_at(&mut app, (NAME, y), 1_000);
            if loads {
                load_and_draw(&mut app);
            }
            click_at(&mut app, (NAME, y), 1_300);

            assert_eq!(app.active_region(), Region::Page, "{first_peek:?} {loads}");
            assert_eq!(cursor_path(&app), path, "{first_peek:?} {loads}");
        }
    }

    #[test]
    fn a_click_gives_the_keys_to_the_tree_or_to_the_page_beside_it() {
        let mut app = tall_app();
        app.lay_out_look(Rect::new(0, 0, 110, 40));
        feed(&mut app, "7j<CR>", &test_fs::fixture_fs());
        load_and_draw(&mut app);
        app.lay_out_page(58, 18);
        let page = Rect::new(40, 1, 60, 20);
        app.set_areas(TALL, Some(page));
        app.place_target(page, Target::PageRow(2));

        click_at(&mut app, (NAME, 8), 1_000);
        assert_eq!(app.active_region(), Region::Tree);
        assert!(app.is_page_shown());

        click_at(&mut app, (page.x + 4, 5), 2_000);
        assert_eq!(app.active_region(), Region::Page);
        assert_eq!(app.page_cursor_rows(), 2..3);
    }

    #[test]
    fn slow_or_separate_clicks_open_no_page() {
        for (first, second, millis) in [(8, 8, 600), (9, 8, 100)] {
            let mut app = tall_app();

            click_at(&mut app, (NAME, first), 0);
            click_at(&mut app, (NAME, second), millis);

            assert!(!app.is_page_shown(), "{first}, then {second}");
        }
    }

    #[test]
    fn a_click_on_another_row_after_navigating_up_does_not_open_it() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();

        click_at(&mut app, (NAME, 4), 0);
        feed(&mut app, "-", &fs);
        draw_rows(&mut app);
        let rows = app.rows().len();
        click_at(&mut app, (NAME, 4), 100);

        assert_eq!(app.rows().len(), rows);
        assert!(!app.is_page_shown());
    }

    #[test]
    fn ctrl_click_past_the_cap_shows_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V99Jj", &fs);
        assert_eq!(app.marks().len(), 100);
        draw_rows(&mut app);

        // The viewport has followed the cursor to the unmarked row 100, drawn last.
        click_with(&mut app, 5, KeyModifiers::CONTROL, &fs);

        assert_eq!(app.marks().len(), 100);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));
    }

    #[test]
    fn a_click_clears_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V100J", &fs);
        assert_eq!(app.notice(), Some(Notice::MarkLimit));

        click_with(&mut app, 2, KeyModifiers::NONE, &fs);

        assert_eq!(app.notice(), None);
    }

    #[test]
    fn a_move_and_a_focus_loss_keep_the_notice() {
        let fs = test_fs::flat_fs(101);
        let mut app = flat_mouse_app(&fs);
        feed(&mut app, "V100J", &fs);

        let moved = mouse(MouseEventKind::Moved, 2, 2, KeyModifiers::NONE);
        flow_for_mouse(&mut app, moved, &fs, test_fs::now());
        assert_eq!(app.notice(), Some(Notice::MarkLimit), "after a move");

        flow_for_input(&mut app, &Event::FocusLost, &fs);
        assert_eq!(app.notice(), Some(Notice::MarkLimit), "after a focus loss");
    }

    #[test]
    fn ctrl_click_returns_the_keys_to_the_tree() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        feed(&mut app, "7j<CR>", &fs);
        assert_eq!(app.active_region(), Region::Page);

        click_with(&mut app, 2, KeyModifiers::CONTROL, &fs);

        assert_eq!(app.active_region(), Region::Tree);
    }

    /// The fixture app with its first file's page, five lines tall, drawn beside the tree.
    fn app_with_page_beside() -> App {
        let mut app = mouse_app();
        feed(&mut app, "7j<CR>", &test_fs::fixture_fs());
        app.take_preview_request();
        app.apply_preview(done(cursor_path(&app), 100));
        app.lay_out_page(40, 5);
        app.set_areas(TREE, Some(Rect::new(40, 1, 40, 5)));
        app
    }

    #[test]
    fn the_wheel_scrolls_the_region_under_it() {
        let mut app = app_with_page_beside();

        assert_eq!(
            wheel_at(&mut app, (45, 2), MouseEventKind::ScrollDown),
            Flow::Redraw
        );
        assert_eq!((app.page_offset(), app.offset()), (3, 3));

        assert_eq!(
            wheel_at(&mut app, (2, 2), MouseEventKind::ScrollUp),
            Flow::Redraw
        );
        assert_eq!((app.page_offset(), app.offset()), (3, 0));
    }

    #[test]
    fn the_wheel_leaves_the_trees_cursor_where_it_is() {
        let mut app = mouse_app();

        send(&mut app, MouseEventKind::ScrollDown, (2, 2), 0);
        app.set_viewport(5);

        assert_eq!((app.cursor(), app.offset()), (0, 3));
    }

    #[test]
    fn a_move_or_another_button_leaves_the_cursor() {
        let mut app = mouse_app();

        for kind in [
            MouseEventKind::Moved,
            RELEASE,
            DRAG,
            MouseEventKind::Down(MouseButton::Middle),
        ] {
            send(&mut app, kind, (2, 3), 0);
            assert_eq!(app.cursor(), 0, "{kind:?}");
        }
    }

    /// Adds a folder above every other row, as another program does.
    fn add_a_folder_at_the_top(app: &mut App) {
        let mut fs = test_fs::fixture_fs();
        let root = PathBuf::from(test_fs::ROOT);
        let listing = fs.dirs.get_mut(&root).unwrap();
        listing.push(test_fs::dir(".a", 0));
        let changes = Changes {
            paths: [root.join(".a")].into(),
            ..Changes::default()
        };
        flow_for_event(app, AppEvent::Changed(changes), &fs);
    }

    #[test]
    fn a_row_stays_under_the_pointer_while_rows_come_and_go_above_it() {
        let mut app = mouse_app();
        send(&mut app, MouseEventKind::Moved, (NAME, 4), 0);
        let pointed = app.row_path(app.hovered_row().unwrap());

        add_a_folder_at_the_top(&mut app);
        app.note_shift(after(1_000));
        draw_rows(&mut app);

        assert_eq!(app.row_path(app.hovered_row().unwrap()), pointed);
    }

    #[test]
    fn rows_that_slide_under_the_pointer_clear_the_hover_until_it_moves() {
        let mut app = mouse_app();
        send(&mut app, MouseEventKind::Moved, (NAME, 4), 0);

        app.view.move_to(16, app.rows.len());
        app.note_shift(after(1_000));
        draw_rows(&mut app);
        assert_eq!(app.hovered_row(), None);

        send(&mut app, MouseEventKind::Moved, (NAME + 1, 4), 1_100);
        assert!(app.hovered_row().is_some());
    }

    #[test]
    fn a_row_that_comes_under_a_pointer_on_empty_space_does_not_light() {
        let mut fs = test_fs::flat_fs(2);
        let mut app = flat_mouse_app(&fs);
        send(&mut app, MouseEventKind::Moved, (NAME, 3), 0);

        fs.dirs = test_fs::flat_fs(5).dirs;
        app.tree.relist(Path::new("/w"), &fs).unwrap();
        app.refresh_rows(app.cursor_node());
        app.note_shift(after(1_000));
        draw_rows(&mut app);

        assert_eq!(app.hovered_row(), None);
    }

    #[test]
    fn a_press_just_after_the_rows_slid_goes_to_the_row_that_was_there() {
        for (gap, goes_to_old_row) in [(200, true), (201, false)] {
            let mut app = mouse_app();
            send(&mut app, MouseEventKind::Moved, (NAME, 5), 0);
            let aimed_at = app.row_path(4).unwrap();

            app.view.move_to(16, app.rows.len());
            app.note_shift(after(1_000));
            draw_rows(&mut app);
            click_at(&mut app, (NAME, 5), 1_000 + gap);

            assert_eq!(cursor_path(&app) == aimed_at, goes_to_old_row, "{gap} ms");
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
        assert!(app.take_device_question());

        app.device_found(Device::Touchscreen);
        send(&mut app, MouseEventKind::ScrollDown, (NAME, 3), 0);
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

    #[test]
    fn a_focus_that_follows_a_touch_clicks_nothing() {
        let mut app = unfocused_app();

        swipe(&mut app, CRATES, 1);

        assert!(!clicks_on_focus(&mut app, Some(idle_host_mouse()), 300));
    }

    #[test]
    fn the_wheel_moves_the_hover_to_the_row_it_brings() {
        let mut app = mouse_app();
        send(&mut app, MouseEventKind::Moved, (NAME, 4), 0);

        send(&mut app, MouseEventKind::ScrollDown, (NAME, 4), 10);
        app.note_shift(after(20));
        draw_rows(&mut app);

        assert_eq!(app.hovered_row(), Some(6));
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

            let actual = flow_for_mouse(&mut app, event, &fs, test_fs::now());

            assert_eq!(actual, flow, "at {column}, {row}");
            assert_eq!(app.hovered_row(), hovered, "at {column}, {row}");
        }
    }

    #[test]
    fn what_is_drawn_over_a_row_hides_it_from_the_pointer() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let onto_row = mouse(MouseEventKind::Moved, 2, 2, KeyModifiers::NONE);
        flow_for_mouse(&mut app, onto_row, &fs, test_fs::now());

        app.cover_targets(Rect::new(0, 2, 40, 1));

        assert_eq!(app.hovered_row(), None);
        let below = mouse(MouseEventKind::Moved, 2, 3, KeyModifiers::NONE);
        flow_for_mouse(&mut app, below, &fs, test_fs::now());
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
                app.keeps_peek(),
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

            let actual = flow_for_mouse(&mut app, event, &fs, test_fs::now());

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
        flow_for_mouse(&mut app, onto_sort, &fs, test_fs::now());

        for (column, row, hovered) in [
            (19, 0, Some((Toggle::Folds, Rect::new(19, 0, 3, 1)))),
            (18, 1, None),
        ] {
            let drag = MouseEventKind::Drag(MouseButton::Left);
            let event = mouse(drag, column, row, KeyModifiers::NONE);

            let flow = flow_for_mouse(&mut app, event, &fs, test_fs::now());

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
        flow_for_mouse(&mut app, onto_folds, &fs, test_fs::now());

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
    fn only_a_left_click_on_a_toggle_runs_it() {
        let mut app = mouse_app();
        app.place_toggles(STRIP);
        let before = toggle_states(&app);

        for column in [STRIP.x - 1, STRIP.right()] {
            assert_eq!(click_at(&mut app, (column, 0), 0), Flow::Continue);
        }
        for column in STRIP.columns().map(|cell| cell.x) {
            for kind in [
                RELEASE,
                MouseEventKind::Down(MouseButton::Right),
                MouseEventKind::ScrollDown,
                MouseEventKind::ScrollUp,
                PRESS,
            ] {
                send(&mut app, kind, (column, 0), 0);
                assert_eq!(toggle_states(&app), before, "{kind:?} at {column}");
            }
            // Let go off the strip.
            send(&mut app, RELEASE, (60, 0), 0);
            assert_eq!(toggle_states(&app), before, "at {column}");
        }

        let blank_after_sort = (STRIP.x + 1, 0);
        assert_eq!(click_at(&mut app, blank_after_sort, 0), Flow::Redraw);
        assert_eq!(app.tree().sort(), SortOrder::GitStatus);
    }

    #[test]
    fn a_click_or_a_drag_on_a_row_keeps_the_typed_search_and_goes_there() {
        let fs = test_fs::fixture_fs();

        for (drag_to, marks) in [(None, 0), (Some(4), 2)] {
            let mut app = mouse_app();
            feed(&mut app, "/lib", &fs);

            send(&mut app, PRESS, (NAME, 3), 0);
            assert!(app.search().prompt().is_open());
            if let Some(row) = drag_to {
                send(&mut app, DRAG, (NAME, row), 0);
            }
            send(&mut app, RELEASE, (NAME, drag_to.unwrap_or(3)), 0);

            let prompt = app.search().prompt();
            assert_eq!((prompt.is_open(), prompt.text()), (false, "lib"));
            assert_eq!(app.marks().len(), marks);
            assert!(app.cursor() > 1);
        }
    }

    #[test]
    fn the_tree_ignores_the_mouse_while_the_sheet_or_the_jump_picker_is_open() {
        let fs = test_fs::fixture_fs();

        for keys in ["?", "zi"] {
            let mut app = mouse_app();
            feed(&mut app, keys, &fs);
            let flow = click_with(&mut app, 3, KeyModifiers::CONTROL, &fs);
            assert_eq!(flow, Flow::Continue);
            assert_eq!(app.cursor(), 0);
            assert!(app.marks().is_empty());
        }
    }

    #[test]
    fn the_tree_ignores_clicks_while_the_grep_prompt_shows_or_a_search_runs() {
        let fs = test_fs::fixture_fs();

        for keys in ["g/a", "g/a<CR>"] {
            let mut app = mouse_app();
            feed(&mut app, keys, &fs);

            let flow = click_with(&mut app, 3, KeyModifiers::NONE, &fs);

            assert_eq!(flow, Flow::Continue, "{keys}");
            assert_eq!(app.cursor(), 0, "{keys}");
        }
    }
}

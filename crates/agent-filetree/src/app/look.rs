//! The look: `<Space>` fills the Rex window with the companion's pane, so the file under the
//! cursor shows at a readable width beside a tree that keeps its width, side and scroll. Where
//! there is no room for that, the file shows beside the tree in a wide pane, or on its page in a
//! narrow one. A look is also the rung above an open file, where the window has the room. Also the
//! key that goes to the agent's pane, which a look covers.

use agent_filetree::corners::Rounded;
use agent_filetree::keymap::Action;
use agent_filetree::rex::{AgentStatus, Focus, News, Place, Request, Share, Side};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};

use super::marks::CLEAR_MARKS;
use super::navigate::CLOSE_NODE;
use super::preview::{BESIDE_MIN_WIDTH, Back, Mode};
use super::{App, Flow, FocusSource, Notice, PaneFocus, QUIT};

/// Opens the look, or closes it.
pub const LOOK: Action = Action {
    name: "look",
    default_keys: &["<Space>"],
    description: "show the file across the window, or go back",
};
/// Goes to the agent's pane, which also ends a look.
pub const GO_TO_AGENT: Action = Action {
    name: "go_to_agent",
    default_keys: &["ga"],
    description: "go to the agent's pane",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&LOOK, &GO_TO_AGENT];

/// The blank cells between the tree and a look's preview.
const GAP: u16 = 2;
/// The narrowest preview worth a look, border included: about what a line of code needs beside its
/// number.
const MIN_PREVIEW: u16 = 60;

/// The tree's place in the frame during a look: where it was before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Column {
    side: Side,
    width: u16,
}

impl Column {
    /// Whether a frame `columns` wide holds the tree and a preview worth a look.
    fn fits(self, columns: u16) -> bool {
        columns >= self.width.saturating_add(GAP + MIN_PREVIEW)
    }

    fn areas(self, frame: Rect) -> LookAreas {
        let tree_width = Constraint::Length(self.width);
        let gap = Constraint::Length(GAP);
        let rest = Constraint::Fill(1);
        let (tree, beside) = match self.side {
            Side::Left => {
                let [tree, _, beside] = Layout::horizontal([tree_width, gap, rest]).areas(frame);
                (tree, beside)
            }
            Side::Right => {
                let [beside, _, tree] = Layout::horizontal([rest, gap, tree_width]).areas(frame);
                (tree, beside)
            }
        };
        let [preview, line] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(beside);

        LookAreas {
            tree,
            preview,
            line,
        }
    }
}

/// The look, and what drawing and closing it need.
#[derive(Debug, Default)]
pub(super) struct LookState {
    stage: Stage,
    /// How many columns the tree was last drawn in.
    tree_columns: u16,
    /// How many columns the last frame had.
    frame_columns: u16,
    /// What the last frame of a look across the window held beside the tree.
    beside: Option<Beside>,
    /// Where Rex last said the pane sits without a look; `None` outside Rex.
    place: Option<Place>,
    /// The width a frame opened the look at, until the loop reads the resize to it.
    opened_at: Option<u16>,
    /// The pane's width when it last changed and Rex was asked again, until Rex answers.
    asked_at: Option<u16>,
    /// Where the tree sat in a look whose zoom is to be undone, until Rex says the pane is not
    /// zoomed.
    unzooming: Option<Column>,
    /// What the covered agent last reported.
    agent: Option<AgentStatus>,
}

#[derive(Debug)]
struct Beside {
    cells: Buffer,
    rounded: Vec<Rounded>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Closed,
    /// Waits for Rex to say where the pane sits. The tree keeps its column while the pane still
    /// has to narrow from the look before.
    Locating { asked: Asked, tree: Option<Column> },
    /// Waits for the zoom to widen the pane.
    Widening { tree: Column, asked: Asked },
    Open {
        spot: Spot,
        /// How the file showed before the look, which closing it puts back.
        before: Mode,
    },
    /// Waits for the pane to narrow, with the tree still in its column so it never jumps, and
    /// beside it what the look last showed.
    Narrowing(Column),
}

/// How a look was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// By its key: whatever has the keys keeps them, and without room the file shows in the pane.
    Directly,
    /// As the rung above the open file: its page gets the keys, and without room nothing changes.
    AsRung,
    /// To review in: the file keeps showing as it does under the review, and without room nothing
    /// changes.
    ForReview,
}

/// Where a look shows its preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// Beside the tree, in a pane that fills the window.
    Window { tree: Column, zoom: Zoom },
    /// Beside the tree in the pane as it is.
    Pane,
}

/// Whose zoom fills the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zoom {
    /// The look's, which closing it undoes.
    Look,
    /// The user's, from before the look.
    User,
}

/// What the control on an open file does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expander {
    /// Shows the file across the window.
    Expand,
    /// Puts the panes back.
    Restore,
}

/// The places of a look's parts in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookAreas {
    /// Everything the pane shows without a look.
    pub tree: Rect,
    pub preview: Rect,
    /// The row under the preview, level with the footer.
    pub line: Rect,
}

impl LookAreas {
    /// Everything beside the tree's column.
    pub fn beside(&self) -> Rect {
        self.preview.union(self.line)
    }
}

/// Performs `action` when it is one of this module's, or one that closes an open look.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    match action {
        a if a == &LOOK => app.toggle_look(),
        a if a == &GO_TO_AGENT => app.rex_requests.push(Request::GoToAgent),
        a if app.is_look_wanted() && [&CLEAR_MARKS, &QUIT].contains(&a) => app.close_look(),
        a if a == &CLOSE_NODE && app.is_rung_on_its_way() => app.close_look(),
        _ => return None,
    }

    // Even with nothing new to draw yet: the loop hands requests over only before a draw.
    Some(Flow::Redraw)
}

/// Takes in what Rex answered.
pub(super) fn heard(app: &mut App, news: News) -> Flow {
    match news {
        News::Place(place) => app.place_found(place),
        News::Device(device) => app.device_found(device),
        News::ZoomFailed if let Stage::Widening { asked, .. } = app.look.stage => {
            app.go_without_room(asked);
            Flow::Redraw
        }
        // A pane that never widened has nothing to narrow from.
        News::ZoomFailed if matches!(app.look.stage, Stage::Narrowing(_)) => {
            app.look.stage = Stage::Closed;
            Flow::Redraw
        }
        News::Visibility(visibility) => app.set_visibility(visibility),
        News::Agent(status) if app.is_look_across_window() => {
            app.look.agent = status;
            Flow::Redraw
        }
        News::ZoomFailed | News::Agent(_) => Flow::Continue,
        News::NoAgentPane => {
            app.notice = Some(Notice::NoAgentPane);
            Flow::Redraw
        }
        News::FloatFailed => {
            app.notice = Some(Notice::FloatFailed);
            Flow::Redraw
        }
    }
}

/// Where a look goes across the window `place` says the pane sits in, with its tree as wide as in
/// the pane `columns` wide, and whose zoom makes it; `None` without room for it.
fn across(place: &Place, columns: u16) -> Option<(Column, Zoom)> {
    let share = place.share?;
    let (window_columns, width, zoom) = if place.is_zoomed {
        (columns, share.columns_of(columns), Zoom::User)
    } else {
        (share.window_columns(columns), columns, Zoom::Look)
    };
    let side = share.side();
    let tree = Column { side, width };

    tree.fits(window_columns).then_some((tree, zoom))
}

/// Whether a pane that `place` says no longer fills its window still has to narrow from
/// `columns`, the window's own width.
fn narrows(place: &Place, columns: u16) -> bool {
    let is_part = |share: Share| share.columns_of(columns) < columns;
    !place.is_zoomed && place.share.is_some_and(is_part)
}

impl App {
    /// What to ask of Rex next, oldest first, handed over once.
    pub fn take_rex_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.rex_requests)
    }

    /// Whether `<Space>` would go back.
    pub fn is_look_open(&self) -> bool {
        matches!(self.look.stage, Stage::Open { .. })
    }

    /// Whether the look fills the window, its file beside the pane's usual contents.
    pub fn is_look_across_window(&self) -> bool {
        matches!(
            self.look.stage,
            Stage::Open {
                spot: Spot::Window { .. },
                ..
            }
        )
    }

    /// What the control on the open file does; `None` with no file open, or where it is as large
    /// as it gets.
    pub fn expander(&self) -> Option<Expander> {
        match self.look.stage {
            Stage::Open {
                spot: Spot::Window { .. },
                ..
            } => Some(Expander::Restore),
            Stage::Open { .. } => None,
            _ if self.inspected().is_some() || self.preview.mode == Mode::Hidden => None,
            _ => self.has_room_for_look().then_some(Expander::Expand),
        }
    }

    /// Whether a look would show a file larger, by filling a window the pane is only part of.
    pub(super) fn has_room_for_look(&self) -> bool {
        let look = self
            .look
            .place
            .as_ref()
            .and_then(|place| across(place, self.look.tree_columns));

        look.is_some_and(|(_, zoom)| zoom == Zoom::Look)
    }

    /// Whether a look is open or on its way.
    fn is_look_wanted(&self) -> bool {
        !matches!(self.look.stage, Stage::Closed | Stage::Narrowing(_))
    }

    /// Climbs from the open file to the whole window, where that shows more of it.
    pub(super) fn climb(&mut self) {
        if self.expander() == Some(Expander::Expand) && !self.is_look_wanted() {
            self.ask_for_look(Asked::AsRung);
        }
    }

    /// Whether a look is on its way whose page will have the keys, so going back closes it.
    fn is_rung_on_its_way(&self) -> bool {
        let (Stage::Locating { asked, .. } | Stage::Widening { asked, .. }) = self.look.stage
        else {
            return false;
        };
        asked == Asked::AsRung || matches!(self.preview.mode, Mode::Page { .. })
    }

    /// Closes a look whose file the tree no longer shows, along with what showed it before.
    pub(super) fn end_look_at_gone_file(&mut self) {
        let is_gone = self
            .preview_path()
            .is_some_and(|path| self.row_of(path).is_none());
        if is_gone && self.is_look_open() && !self.is_reviewing() {
            self.close_look();
            self.close_file();
        }
    }

    /// What the agent last reported, while a look covers its pane.
    pub fn agent_status(&self) -> Option<&AgentStatus> {
        self.look.agent.as_ref()
    }

    /// Closes the look, putting the preview back as it was, and Rex's layout too when the look
    /// changed it.
    pub fn close_look(&mut self) {
        match std::mem::take(&mut self.look.stage) {
            Stage::Closed | Stage::Locating { tree: None, .. } => {}
            Stage::Locating {
                tree: Some(tree), ..
            } => self.look.stage = Stage::Narrowing(tree),
            Stage::Widening { tree, .. } => self.narrow(tree),
            Stage::Open { spot, before } => {
                self.show_as_before(before);
                if let Spot::Window { tree, zoom } = spot {
                    self.look.agent = None;
                    self.rex_requests.push(Request::UnwatchAgent);
                    if zoom == Zoom::Look {
                        self.narrow(tree);
                    }
                }
            }
            narrowing @ Stage::Narrowing(_) => self.look.stage = narrowing,
        }
    }

    /// Undoes the look's zoom, keeping `tree` in its column until the pane narrows.
    fn narrow(&mut self, tree: Column) {
        self.unzoom(tree);
        self.look.stage = Stage::Narrowing(tree);
    }

    /// Asks Rex to undo the look's zoom, whose tree is in `tree`.
    fn unzoom(&mut self, tree: Column) {
        self.rex_requests.push(Request::Unzoom);
        self.look.unzooming = Some(tree);
    }

    /// Asks again for an unzoom that Rex has not said is done, now that the pane has the focus: Rex
    /// zooms by window, so it leaves the pane alone while another has it.
    pub(super) fn unzoom_again(&mut self) {
        if self.look.stage == Stage::Closed
            && let Some(tree) = self.look.unzooming
        {
            self.look.beside = None;
            self.narrow(tree);
        }
    }

    /// Whether Rex has said where the pane sits.
    pub(super) fn is_in_rex(&self) -> bool {
        self.look.place.is_some()
    }

    /// Asks for a look to review in, unless one is open or on its way, and says whether it did.
    pub(super) fn ask_for_review_look(&mut self) -> bool {
        let is_new = !self.is_look_wanted();
        if is_new {
            self.ask_for_look(Asked::ForReview);
        }

        is_new
    }

    fn toggle_look(&mut self) {
        match self.look.stage {
            Stage::Closed | Stage::Narrowing(_) if self.is_reviewing() => {
                self.ask_for_look(Asked::ForReview);
            }
            Stage::Closed | Stage::Narrowing(_) => self.ask_for_look(Asked::Directly),
            Stage::Locating { .. } | Stage::Widening { .. } | Stage::Open { .. } => {
                self.close_look();
            }
        }
    }

    fn ask_for_look(&mut self, asked: Asked) {
        let tree = match self.look.stage {
            Stage::Narrowing(tree) => Some(tree),
            _ => None,
        };
        if tree.is_none() {
            self.look.beside = None;
        }

        self.rex_requests.push(Request::Locate);
        self.look.stage = Stage::Locating { asked, tree };
    }

    /// Takes in where the pane sits: whether it started with the focus, whether the window has room
    /// to show more, and where a look that waits for it goes.
    fn place_found(&mut self, place: Option<Place>) -> Flow {
        let focus_flow = match place.as_ref().map(|place| place.focus) {
            Some(focus) if self.focus_source == FocusSource::Start => {
                self.set_pane_focus(match focus {
                    Focus::Own => PaneFocus::Focused,
                    Focus::Elsewhere => PaneFocus::Unfocused,
                })
            }
            _ => Flow::Continue,
        };
        let asked_at = self.look.asked_at.take();
        // From here on, a zoom of this pane is the user's.
        if place.as_ref().is_some_and(|place| !place.is_zoomed) {
            self.look.unzooming = None;
        }

        match self.look.stage {
            Stage::Locating { asked, .. } => {
                self.look.place.clone_from(&place);
                self.place_look(place, asked);
                Flow::Redraw
            }
            Stage::Closed => {
                let before = self.expander();
                self.look.place = place;
                if asked_at.is_some_and(|columns| columns != self.look.tree_columns) {
                    self.locate_again(self.look.tree_columns);
                    return Flow::Redraw;
                }
                if self.expander() == before {
                    focus_flow
                } else {
                    Flow::Redraw
                }
            }
            Stage::Narrowing(_) => {
                let has_yet_to_narrow = place
                    .as_ref()
                    .is_some_and(|place| narrows(place, self.look.frame_columns));
                if place.is_some() {
                    self.look.place = place;
                }
                if has_yet_to_narrow {
                    return focus_flow;
                }
                self.look.stage = Stage::Closed;
                Flow::Redraw
            }
            // The look's own zoom, which is not where the pane sits without it.
            Stage::Widening { .. } | Stage::Open { .. } => focus_flow,
        }
    }

    /// Asks Rex where a pane now `columns` wide sits, unless it has yet to answer the last such
    /// question or there is no Rex.
    fn locate_again(&mut self, columns: u16) {
        if self.look.place.is_some() && self.look.asked_at.is_none() {
            self.rex_requests.push(Request::Locate);
            self.look.asked_at = Some(columns);
        }
    }

    /// Starts the look across the window where `place` leaves room for it.
    fn place_look(&mut self, place: Option<Place>, asked: Asked) {
        // Zooming goes by window, so it would act on the pane that has its focus.
        let found = place
            .filter(|place| place.has_window_focus)
            .and_then(|place| Some((across(&place, self.look.tree_columns)?, place.window)));

        match found {
            None => self.go_without_room(asked),
            Some(((tree, zoom @ Zoom::User), _)) => {
                self.open_look(Spot::Window { tree, zoom }, asked);
            }
            Some(((tree, Zoom::Look), window)) => {
                self.rex_requests.push(Request::Zoom(window));
                self.look.stage = Stage::Widening { tree, asked };
            }
        }
    }

    /// Does what a look comes down to where the window has no room for it.
    fn go_without_room(&mut self, asked: Asked) {
        self.look.stage = Stage::Closed;
        if asked == Asked::Directly {
            self.look_in_pane();
        }
    }

    /// Goes back from an open page, or shows the file beside the tree in a pane with room for both,
    /// or else on its page.
    fn look_in_pane(&mut self) {
        if self.leave_page() || self.close_beside() {
            return;
        }

        if self.has_room_beside() {
            self.open_look(Spot::Pane, Asked::Directly);
        } else {
            self.enter_page();
        }
    }

    /// Whether the pane has room for a page beside the tree.
    pub(super) fn has_room_beside(&self) -> bool {
        self.look.tree_columns >= BESIDE_MIN_WIDTH
    }

    fn open_look(&mut self, spot: Spot, asked: Asked) {
        let before = self.preview.mode;
        if asked != Asked::ForReview {
            self.show_across(asked);
        }
        if matches!(spot, Spot::Window { .. }) {
            self.rex_requests.push(Request::WatchAgent);
        }
        self.look.stage = Stage::Open { spot, before };
    }

    /// Shows the file beside the tree, with the keys where `asked` puts them.
    fn show_across(&mut self, asked: Asked) {
        if self.is_peek_on_cursor() {
            self.land_on_peeks_change();
        }

        let has_keys = asked == Asked::AsRung || matches!(self.preview.mode, Mode::Page { .. });
        self.show_in(if has_keys {
            let back = Back::BeforeLook;
            Mode::Page { back }
        } else {
            let back = Back::Look;
            Mode::Beside { back }
        });
    }

    /// Lays the look out in `frame`, once per frame before anything is drawn: opens a look that
    /// waited for this width, which queues requests of Rex, and notes the frame's columns and the
    /// tree's. Returns the look's places, or `None` when the pane's usual contents take all of
    /// the frame.
    pub fn lay_out_look(&mut self, frame: Rect) -> Option<LookAreas> {
        // The pane can widen before the loop reads its resize.
        if let Stage::Widening { tree, .. } = self.look.stage
            && frame.width > self.look.frame_columns
            && tree.fits(frame.width)
        {
            self.resize_look(frame.width);
            self.look.opened_at = Some(frame.width);
        }
        self.look.frame_columns = frame.width;

        let tree = match self.look.stage {
            Stage::Widening { tree, .. }
            | Stage::Narrowing(tree)
            | Stage::Open {
                spot: Spot::Window { tree, .. },
                ..
            } => Some(tree),
            Stage::Locating { tree, .. } => tree,
            Stage::Closed | Stage::Open { .. } => None,
        };
        let Some(tree) = tree.filter(|tree| tree.fits(frame.width)) else {
            self.look.tree_columns = frame.width;
            return None;
        };

        self.look.tree_columns = tree.width;
        Some(tree.areas(frame))
    }

    /// Keeps `cells`, what a look across the window shows beside the tree, and its round grounds,
    /// for the frames between its end and the pane's narrowing.
    pub fn keep_look(&mut self, cells: Buffer) {
        let shapes = self.rounded.iter().copied();
        let rounded = shapes
            .filter(|shape| shape.cells.intersects(cells.area))
            .collect();
        self.look.beside = Some(Beside { cells, rounded });
    }

    /// Draws what the last look kept into `area` of `buf`, beside the tree of a pane that has yet
    /// to narrow from it.
    pub fn show_kept_look(&mut self, area: Rect, buf: &mut Buffer) {
        if let Some(beside) = &self.look.beside
            && !self.is_look_open()
            && beside.cells.area == area
        {
            buf.merge(&beside.cells);
            self.rounded.extend(&beside.rounded);
        }
    }

    /// Whether the resize to `columns` that the loop just read comes from the look's own zoom or its
    /// undoing. Ask it once for each resize, before `resize_look` moves the look on.
    pub(super) fn take_look_resize(&mut self, columns: u16) -> bool {
        let opened_at = self.look.opened_at.take();
        let is_zoom_under_way = matches!(
            self.look.stage,
            Stage::Widening { .. } | Stage::Narrowing(_) | Stage::Locating { tree: Some(_), .. }
        );

        is_zoom_under_way || opened_at == Some(columns)
    }

    /// Moves the look on once the pane is `columns` wide.
    pub(super) fn resize_look(&mut self, columns: u16) {
        match self.look.stage {
            Stage::Closed if columns != self.look.tree_columns => self.locate_again(columns),
            Stage::Widening { tree, asked } if tree.fits(columns) => {
                let zoom = Zoom::Look;
                self.open_look(Spot::Window { tree, zoom }, asked);
            }
            Stage::Widening { tree, asked } if columns > tree.width => {
                self.unzoom(tree);
                self.go_without_room(asked);
            }
            Stage::Narrowing(tree) if columns < self.look.frame_columns || !tree.fits(columns) => {
                self.look.stage = Stage::Closed;
            }
            Stage::Locating {
                asked,
                tree: Some(_),
            } if columns < self.look.frame_columns => {
                self.look.stage = Stage::Locating { asked, tree: None };
            }
            Stage::Open {
                spot: Spot::Window { tree, .. },
                ..
            } if !tree.fits(columns) => {
                self.close_look();
                self.look.stage = Stage::Closed;
            }
            Stage::Open {
                spot: Spot::Pane, ..
            } if columns < BESIDE_MIN_WIDTH => self.close_look(),
            _ => {}
        }

        if columns < BESIDE_MIN_WIDTH {
            self.close_beside();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree::rex::{Device, ReportedState, Visibility, Window};
    use crossterm::event::Event;

    use super::*;
    use agent_filetree::watch::Changes;
    use agent_filetree_core::{Kind, Phase};

    use crate::app::mouse::tests::click_at;
    use crate::app::tests::{app, feed, summary};
    use crate::app::touch::tests::click_on_tablet;
    use crate::app::{AppEvent, Region, Target, flow_for_event, flow_for_input};
    use crate::test_fs;

    /// The user's own panes: the agent's at 70% and the tree's 34 columns to its right.
    const RIGHT: Share = Share {
        left: 0.7,
        width: 0.3,
    };
    const NARROW: Rect = Rect::new(0, 0, 34, 41);
    const WIDE: Rect = Rect::new(0, 0, 118, 41);

    fn window() -> Window {
        Window {
            session: "session:s".into(),
            id: "window:w".into(),
        }
    }

    fn place(share: Share) -> Place {
        Place {
            window: window(),
            focus: Focus::Own,
            has_window_focus: true,
            is_zoomed: false,
            share: Some(share),
            visibility: Visibility::Shown,
        }
    }

    /// Has Rex say it holds the pane, in a window with no room for a look.
    pub(crate) fn place_in_rex(app: &mut App) {
        let place = Place {
            share: None,
            ..place(RIGHT)
        };
        hear(app, News::Place(Some(place)));
    }

    /// Has Rex say the pane sits beside the agent's.
    pub(in crate::app) fn place_beside_the_agent(app: &mut App) {
        hear(app, News::Place(Some(place(RIGHT))));
    }

    fn press(app: &mut App, keys: &str) -> Flow {
        feed(app, keys, &test_fs::fixture_fs())
    }

    fn hear(app: &mut App, news: News) -> Flow {
        flow_for_event(app, AppEvent::Rex(news), &test_fs::fixture_fs())
    }

    /// Resizes the pane to `frame` and draws it, as the loop does.
    pub(in crate::app) fn resize(app: &mut App, frame: Rect) -> Option<LookAreas> {
        let resized = Event::Resize(frame.width, frame.height);
        flow_for_input(app, &resized, &test_fs::fixture_fs());
        app.lay_out_look(frame)
    }

    /// The fixture app, drawn in a pane 34 columns wide, with the cursor on a file.
    fn narrow_app() -> App {
        let mut app = app();
        app.lay_out_look(NARROW);
        press(&mut app, "7j");
        app
    }

    /// `narrow_app` with a look open across a window of 118 columns.
    fn looking_app() -> App {
        let mut app = narrow_app();
        press(&mut app, "<Space>");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        resize(&mut app, WIDE);
        assert!(app.is_look_across_window());
        app.take_rex_requests();
        app
    }

    #[test]
    fn space_fills_the_window_with_the_pane_and_leaves_the_tree_where_it_was() {
        let mut app = narrow_app();

        assert_eq!(press(&mut app, "<Space>"), Flow::Redraw);
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
        assert_eq!(app.lay_out_look(NARROW), None);

        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.take_rex_requests(), [Request::Zoom(window())]);
        assert!(!app.is_page_shown(), "nothing shows until the pane widens");
        assert_eq!(app.lay_out_look(NARROW), None);

        assert_eq!(
            resize(&mut app, WIDE),
            Some(LookAreas {
                tree: Rect::new(84, 0, 34, 41),
                preview: Rect::new(0, 0, 82, 40),
                line: Rect::new(0, 40, 82, 1),
            })
        );
        assert!(app.is_look_open() && app.is_page_shown());
        assert_eq!(app.active_region(), Region::Tree);
        assert_eq!(app.take_rex_requests(), [Request::WatchAgent]);
    }

    #[test]
    fn the_agents_status_is_read_only_while_the_look_shows() {
        let mut app = looking_app();

        hear(&mut app, News::Visibility(Visibility::Hidden));
        assert_eq!(app.take_rex_requests(), [Request::UnwatchAgent]);

        hear(&mut app, News::Visibility(Visibility::Hidden));
        assert_eq!(app.take_rex_requests(), []);

        hear(&mut app, News::Visibility(Visibility::Shown));
        assert_eq!(app.take_rex_requests(), [Request::WatchAgent]);
    }

    #[test]
    fn a_tree_on_the_left_stays_on_the_left() {
        let mut app = narrow_app();
        press(&mut app, "<Space>");
        let left = Share {
            left: 0.0,
            width: 0.3,
        };
        hear(&mut app, News::Place(Some(place(left))));

        let areas = resize(&mut app, WIDE).unwrap();

        assert_eq!(areas.tree, Rect::new(0, 0, 34, 41));
        assert_eq!(areas.preview, Rect::new(36, 0, 82, 40));
        assert_eq!(areas.line, Rect::new(36, 40, 82, 1));
    }

    #[test]
    fn the_keys_that_leave_a_view_close_the_look() {
        for key in ["<Space>", "<Esc>", "q", "P"] {
            let mut app = looking_app();

            assert_eq!(press(&mut app, key), Flow::Redraw, "{key}");

            assert!(!app.is_look_open() && !app.is_page_shown(), "{key}");
            assert_eq!(
                app.take_rex_requests(),
                [Request::UnwatchAgent, Request::Unzoom],
                "{key}"
            );
            let areas = app.lay_out_look(WIDE).expect("the pane is still wide");
            assert_eq!(areas.tree, Rect::new(84, 0, 34, 41), "{key}");

            assert_eq!(resize(&mut app, NARROW), None, "{key}");
            assert_eq!(
                app.lay_out_look(WIDE),
                None,
                "{key}: a later widening is plain"
            );
        }
    }

    #[test]
    fn closing_puts_back_what_showed_before() {
        for (keys, region, has_peek) in [("l", Region::Tree, true), ("<CR>", Region::Page, false)] {
            let mut app = narrow_app();
            press(&mut app, keys);
            press(&mut app, "<Space>");
            hear(&mut app, News::Place(Some(place(RIGHT))));
            resize(&mut app, WIDE);
            assert!(app.is_look_across_window() && app.is_page_shown(), "{keys}");

            press(&mut app, "<Space>");

            assert_eq!(app.active_region(), region, "{keys}");
            assert_eq!(app.is_peek_on_cursor(), has_peek, "{keys}");
        }
    }

    #[test]
    fn a_page_in_a_look_goes_back_to_the_tree_beside_it() {
        let mut app = looking_app();

        press(&mut app, "l");
        assert_eq!(app.active_region(), Region::Page);
        assert!(!app.is_page_covering());

        press(&mut app, "h");
        assert_eq!(app.active_region(), Region::Tree);
        assert!(app.is_look_open() && app.is_page_shown());
    }

    #[test]
    fn the_look_follows_the_cursor() {
        let mut app = looking_app();
        app.take_preview_request();
        let first = app.preview_path().unwrap().to_path_buf();

        press(&mut app, "j");
        app.take_preview_request();

        assert_ne!(app.preview_path().unwrap(), first);
        assert!(app.is_look_open());
    }

    /// Cases where the window has no room for a look.
    #[test]
    fn without_room_the_file_opens_on_its_page_until_the_key_goes_back() {
        let alone = Share {
            left: 0.0,
            width: 1.0,
        };
        let half = Share {
            left: 0.5,
            width: 0.5,
        };
        let floating = Place {
            share: None,
            ..place(RIGHT)
        };
        let unfocused = Place {
            has_window_focus: false,
            ..place(RIGHT)
        };
        for found in [
            None,
            Some(place(alone)),
            Some(place(half)),
            Some(floating),
            Some(unfocused),
        ] {
            let mut app = narrow_app();
            press(&mut app, "<Space>");
            app.take_rex_requests();

            let flow = hear(&mut app, News::Place(found.clone()));

            assert!(app.take_rex_requests().is_empty(), "{found:?}");
            assert_eq!(
                summary(&app, &flow),
                "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=7 rows=17 page",
                "{found:?}"
            );
            press(&mut app, "<Space>");
            hear(&mut app, News::Place(found.clone()));
            assert!(!app.is_page_shown(), "{found:?}");
        }
    }

    #[test]
    fn a_zoom_that_fails_opens_the_page_in_the_pane() {
        let mut app = narrow_app();
        press(&mut app, "<Space>");
        hear(&mut app, News::Place(Some(place(RIGHT))));

        assert_eq!(hear(&mut app, News::ZoomFailed), Flow::Redraw);

        assert!(app.is_page_covering());
        assert!(!app.is_look_open());
    }

    #[test]
    fn a_wide_pane_without_a_window_to_fill_shows_the_file_beside_its_tree() {
        let mut app = narrow_app();
        app.lay_out_look(WIDE);
        press(&mut app, "<Space>");

        hear(&mut app, News::Place(None));
        assert!(app.is_look_open() && app.is_page_shown());
        assert_eq!(app.active_region(), Region::Tree);

        resize(&mut app, NARROW);
        assert!(!app.is_look_open() && !app.is_page_shown());
    }

    #[test]
    fn a_pane_the_user_zoomed_stays_zoomed_after_the_look() {
        let mut app = narrow_app();
        app.lay_out_look(WIDE);
        press(&mut app, "<Space>");
        app.take_rex_requests();
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };

        assert_eq!(hear(&mut app, News::Place(Some(zoomed))), Flow::Redraw);

        assert_eq!(app.take_rex_requests(), [Request::WatchAgent]);
        assert_eq!(
            app.lay_out_look(WIDE).unwrap().tree,
            Rect::new(83, 0, 35, 41),
            "30% of the window"
        );
        press(&mut app, "<Space>");
        assert_eq!(app.take_rex_requests(), [Request::UnwatchAgent]);
        assert_eq!(app.lay_out_look(WIDE), None);
    }

    #[test]
    fn a_pane_that_narrows_by_itself_ends_the_look() {
        let mut app = looking_app();

        assert_eq!(resize(&mut app, NARROW), None);

        assert!(!app.is_look_open() && !app.is_page_shown());
        // Harmless when the zoom is gone, and needed when the window itself narrowed.
        assert_eq!(
            app.take_rex_requests(),
            [Request::UnwatchAgent, Request::Unzoom]
        );
    }

    #[test]
    fn a_wide_look_survives_a_resize_that_leaves_it_room() {
        let mut app = looking_app();

        let areas = resize(&mut app, Rect::new(0, 0, 140, 50)).unwrap();

        assert!(app.is_look_open());
        assert_eq!(areas.tree, Rect::new(106, 0, 34, 50));
        assert_eq!(areas.preview, Rect::new(0, 0, 104, 49));
    }

    #[test]
    fn a_second_space_calls_off_a_look_that_has_not_opened() {
        let mut early = narrow_app();
        press(&mut early, "<Space><Space>");
        early.take_rex_requests();
        hear(&mut early, News::Place(Some(place(RIGHT))));
        assert_eq!(early.take_rex_requests(), Vec::<Request>::new());

        let mut late = narrow_app();
        press(&mut late, "<Space>");
        hear(&mut late, News::Place(Some(place(RIGHT))));
        late.take_rex_requests();
        press(&mut late, "<Space>");
        assert_eq!(late.take_rex_requests(), [Request::Unzoom]);
        resize(&mut late, WIDE);
        assert!(!late.is_look_open());
        assert_eq!(resize(&mut late, NARROW), None);
    }

    #[test]
    fn the_tree_keeps_its_column_until_the_pane_narrows_however_often_the_look_is_asked_for() {
        let mut app = looking_app();
        for _ in 0..3 {
            press(&mut app, "<Space>");
            assert_eq!(app.lay_out_look(WIDE).unwrap().tree.width, 34);
            assert!(!app.is_look_open());
        }
        assert_eq!(resize(&mut app, NARROW), None);

        let mut app = looking_app();
        press(&mut app, "<Space><Space>");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.lay_out_look(WIDE).unwrap().tree.width, 34);
        assert!(!app.is_look_open(), "the zoom of before");
        resize(&mut app, NARROW);

        assert_eq!(resize(&mut app, WIDE).unwrap().tree.width, 34);
        assert!(app.is_look_open());
    }

    #[test]
    fn a_closed_look_waits_for_the_pane_to_narrow_only_where_rex_says_it_will() {
        let whole = Share {
            left: 0.0,
            width: 1.0,
        };
        let refused = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };
        let floating = Place {
            share: None,
            ..place(RIGHT)
        };
        for found in [None, Some(refused), Some(floating), Some(place(whole))] {
            let mut app = looking_app();
            press(&mut app, "<Space>");
            assert!(app.lay_out_look(WIDE).is_some());

            assert_eq!(hear(&mut app, News::Place(found.clone())), Flow::Redraw);

            assert_eq!(app.lay_out_look(WIDE), None, "{found:?}");
        }

        let mut app = looking_app();
        press(&mut app, "<Space>");
        app.lay_out_look(WIDE);
        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert!(app.lay_out_look(WIDE).is_some());
        assert_eq!(resize(&mut app, NARROW), None);
    }

    #[test]
    fn a_pane_still_wide_once_it_narrows_shows_its_usual_contents() {
        for keys in ["<Space>", "<Space><Space>"] {
            let mut app = looking_app();
            resize(&mut app, Rect::new(0, 0, 400, 41));
            press(&mut app, keys);

            assert_eq!(resize(&mut app, Rect::new(0, 0, 120, 41)), None, "{keys}");
        }
    }

    #[test]
    fn a_pane_rex_could_not_narrow_asks_again_at_its_next_width() {
        let mut app = looking_app();
        press(&mut app, "<Space>");
        hear(&mut app, News::Place(None));
        app.lay_out_look(WIDE);
        app.take_rex_requests();

        resize(&mut app, NARROW);

        assert_eq!(app.take_rex_requests(), [Request::Locate]);
    }

    #[test]
    fn a_look_called_off_before_its_zoom_failed_leaves_nothing_to_wait_for() {
        let mut app = narrow_app();
        press(&mut app, "<Space>");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        press(&mut app, "<Space>");

        hear(&mut app, News::ZoomFailed);

        assert_eq!(app.lay_out_look(WIDE), None);
    }

    #[test]
    fn a_frame_that_widens_before_its_resize_is_read_shows_the_file() {
        let mut app = narrow_app();
        press(&mut app, "<Space>");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        app.lay_out_look(NARROW);

        assert!(app.lay_out_look(WIDE).is_some());

        assert!(app.is_look_across_window() && app.is_page_shown());
    }

    /// Draws a frame at `frame` first when `is_drawn_first`, as happens when the pane changes size
    /// before the loop reads that, then has the loop read it.
    fn resize_around_a_frame(app: &mut App, frame: Rect, is_drawn_first: bool) {
        if is_drawn_first {
            app.lay_out_look(frame);
        }
        resize(app, frame);
    }

    #[test]
    fn a_tablets_mouse_stays_one_as_the_look_opens_and_closes() {
        for is_drawn_first in [false, true] {
            let mut app = narrow_app();
            press(&mut app, "<Space>");
            hear(&mut app, News::Place(Some(place(RIGHT))));
            click_on_tablet(&mut app, (20, 3), 0);
            app.take_device_question();
            hear(&mut app, News::Device(Device::Touchscreen));

            resize_around_a_frame(&mut app, WIDE, is_drawn_first);
            assert!(app.is_look_across_window(), "{is_drawn_first}");
            assert!(!app.is_by_finger(), "opened, {is_drawn_first}");
            assert!(app.take_device_question(), "{is_drawn_first}");

            press(&mut app, "<Space>");
            resize_around_a_frame(&mut app, NARROW, is_drawn_first);
            assert!(!app.is_look_open(), "{is_drawn_first}");
            assert!(!app.is_by_finger(), "closed, {is_drawn_first}");
        }
    }

    #[test]
    fn a_size_that_ends_a_look_on_a_touchscreen_starts_with_a_finger() {
        for is_drawn_first in [false, true] {
            let mut app = narrow_app();
            press(&mut app, "<Space>");
            hear(&mut app, News::Place(Some(place(RIGHT))));
            resize_around_a_frame(&mut app, WIDE, is_drawn_first);
            click_on_tablet(&mut app, (20, 3), 0);

            resize_around_a_frame(&mut app, NARROW, is_drawn_first);

            assert!(!app.is_look_open(), "{is_drawn_first}");
            assert!(app.is_by_finger(), "{is_drawn_first}");
        }
    }

    #[test]
    fn the_covered_agents_status_shows_only_during_a_look() {
        let status = |state| AgentStatus {
            state,
            app: Some("claude-code".into()),
            message: None,
        };
        let working = News::Agent(Some(status(ReportedState::Working)));

        let mut closed = narrow_app();
        assert_eq!(hear(&mut closed, working.clone()), Flow::Continue);
        assert_eq!(closed.agent_status(), None);

        let mut app = looking_app();
        assert_eq!(hear(&mut app, working), Flow::Redraw);
        assert_eq!(app.agent_status(), Some(&status(ReportedState::Working)));
        press(&mut app, "<Space>");
        assert_eq!(app.agent_status(), None);
    }

    #[test]
    fn ga_goes_to_the_agents_pane_and_says_when_there_is_none() {
        let mut app = narrow_app();

        assert_eq!(press(&mut app, "ga"), Flow::Redraw);
        assert_eq!(app.take_rex_requests(), [Request::GoToAgent]);

        assert_eq!(hear(&mut app, News::NoAgentPane), Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::NoAgentPane));
    }

    #[test]
    fn rex_says_whether_the_pane_starts_with_the_focus() {
        use agent_filetree::theme::Ground;

        let elsewhere = News::Place(Some(Place {
            focus: Focus::Elsewhere,
            ..place(RIGHT)
        }));

        let mut app = narrow_app();
        assert_eq!(hear(&mut app, News::Place(None)), Flow::Continue);
        assert_eq!(app.cursor_ground(), Ground::Band);
        assert_eq!(hear(&mut app, elsewhere.clone()), Flow::Redraw);
        assert_eq!(app.cursor_ground(), Ground::Hover);

        let mut focused = narrow_app();
        let fs = test_fs::fixture_fs();
        flow_for_input(&mut focused, &Event::FocusGained, &fs);
        assert_eq!(hear(&mut focused, elsewhere), Flow::Continue);
        assert_eq!(
            focused.cursor_ground(),
            Ground::Band,
            "the terminal knows better"
        );
    }

    /// `narrow_app` once Rex has said where its pane sits, after `keys`.
    fn located_app(keys: &str) -> App {
        let mut app = narrow_app();
        hear(&mut app, News::Place(Some(place(RIGHT))));
        press(&mut app, keys);
        app
    }

    /// Answers the look that `app` just asked for, as Rex does where the window has room.
    fn widen(app: &mut App) {
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
        hear(app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.take_rex_requests(), [Request::Zoom(window())]);
        resize(app, WIDE);
        assert_eq!(app.take_rex_requests(), [Request::WatchAgent]);
        assert!(app.is_look_across_window());
    }

    /// Clicks the control on the open file.
    fn click_expander(app: &mut App) {
        app.clear_targets();
        app.place_target(Rect::new(31, 0, 3, 1), Target::Expander);
        click_at(app, (32, 0), 0);
    }

    #[test]
    fn l_climbs_from_a_peek_to_the_whole_window_and_h_steps_back_down() {
        let mut app = located_app("l");
        assert!(app.is_peek_on_cursor());
        press(&mut app, "l");
        assert!(app.is_page_covering());

        press(&mut app, "l");
        assert!(app.is_page_covering(), "until the pane widens");
        widen(&mut app);
        assert_eq!(app.active_region(), Region::Page);

        press(&mut app, "l");
        assert_eq!(app.take_rex_requests(), [], "the top rung");

        press(&mut app, "h");
        assert_eq!(
            app.take_rex_requests(),
            [Request::UnwatchAgent, Request::Unzoom]
        );
        resize(&mut app, NARROW);
        assert!(app.is_page_covering());

        press(&mut app, "h");
        assert!(app.is_peek_on_cursor());
        press(&mut app, "h");
        assert!(!app.is_peek_on_cursor());
    }

    #[test]
    fn every_way_out_of_the_window_puts_the_page_and_the_panes_back() {
        for way in ["h", "<Space>", "<Esc>", "q", "the control"] {
            let mut app = located_app("<CR>l");
            widen(&mut app);

            if way == "the control" {
                click_expander(&mut app);
            } else {
                press(&mut app, way);
            }

            assert_eq!(
                app.take_rex_requests(),
                [Request::UnwatchAgent, Request::Unzoom],
                "{way}"
            );
            resize(&mut app, NARROW);
            assert!(app.is_page_covering(), "{way}");
        }
    }

    #[test]
    fn space_on_a_page_is_the_same_rung_as_l() {
        let mut app = located_app("<CR><Space>");
        widen(&mut app);
        assert_eq!(app.active_region(), Region::Page);

        press(&mut app, "h");

        assert!(!app.is_look_open());
        assert_eq!(app.active_region(), Region::Page);
    }

    /// Deletes the file `app` shows from the disk.
    fn lose_shown_file(app: &mut App) {
        let gone = app.preview_path().unwrap().to_path_buf();
        let folder = gone.parent().unwrap().to_path_buf();
        let mut fs = test_fs::fixture_fs();
        let entries = fs.dirs.get_mut(&folder).unwrap();
        entries.retain(|entry| gone.file_name() != Some(&entry.name));

        let changes = Changes {
            paths: [gone.clone()].into(),
            ..Changes::default()
        };
        flow_for_event(app, AppEvent::Changed(changes), &fs);
        assert_eq!(app.row_of(&gone), None);
    }

    #[test]
    fn a_file_that_goes_closes_the_look_and_its_page() {
        for keys in ["<CR>l", "<Space>"] {
            let mut app = located_app(keys);
            widen(&mut app);
            app.take_preview_request();

            lose_shown_file(&mut app);

            assert_eq!(
                app.take_rex_requests(),
                [Request::UnwatchAgent, Request::Unzoom],
                "{keys}"
            );
            assert!(!app.is_look_open() && !app.is_page_shown(), "{keys}");
        }
    }

    /// Loses the shown file of a look while a floating pane has the focus, so Rex leaves the pane
    /// zoomed, then gives the pane the focus back.
    fn app_left_zoomed() -> App {
        let mut app = located_app("<CR>l");
        widen(&mut app);
        app.take_preview_request();
        flow_for_input(&mut app, &Event::FocusLost, &test_fs::fixture_fs());
        lose_shown_file(&mut app);
        app.take_rex_requests();
        let refused = Place {
            has_window_focus: false,
            is_zoomed: true,
            ..place(RIGHT)
        };
        hear(&mut app, News::Place(Some(refused)));
        assert_eq!(app.take_rex_requests(), []);
        gain_focus(&mut app);

        app
    }

    fn gain_focus(app: &mut App) {
        flow_for_input(app, &Event::FocusGained, &test_fs::fixture_fs());
    }

    #[test]
    fn a_pane_left_zoomed_behind_a_float_narrows_once_it_has_the_focus() {
        let mut app = app_left_zoomed();

        assert_eq!(app.take_rex_requests(), [Request::Unzoom]);
        assert_eq!(app.lay_out_look(WIDE).unwrap().tree.width, 34);
        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(resize(&mut app, NARROW), None);

        gain_focus(&mut app);
        assert_eq!(app.take_rex_requests(), [], "nothing left to put back");
    }

    #[test]
    fn a_focus_gained_leaves_the_users_own_zoom_alone() {
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };

        let mut never_looked = narrow_app();
        hear(&mut never_looked, News::Place(Some(zoomed.clone())));
        gain_focus(&mut never_looked);
        assert_eq!(never_looked.take_rex_requests(), []);

        let mut looked = looking_app();
        press(&mut looked, "<Space>");
        hear(&mut looked, News::Place(Some(place(RIGHT))));
        resize(&mut looked, NARROW);
        looked.take_rex_requests();
        hear(&mut looked, News::Place(Some(zoomed)));
        gain_focus(&mut looked);
        assert_eq!(looked.take_rex_requests(), []);
    }

    #[test]
    fn an_editor_that_did_not_open_says_so() {
        let mut app = narrow_app();

        assert_eq!(hear(&mut app, News::FloatFailed), Flow::Redraw);

        assert_eq!(app.notice(), Some(Notice::FloatFailed));
    }

    #[test]
    fn the_control_takes_a_peek_straight_to_the_window_and_back() {
        let mut app = located_app("l");
        assert_eq!(app.expander(), Some(Expander::Expand));

        click_expander(&mut app);
        assert!(app.is_peek_on_cursor(), "until the pane widens");
        widen(&mut app);
        assert_eq!(app.active_region(), Region::Page);
        assert_eq!(app.expander(), Some(Expander::Restore));

        click_expander(&mut app);
        resize(&mut app, NARROW);
        assert!(!app.is_look_open() && app.is_peek_on_cursor());
        assert_eq!(app.expander(), Some(Expander::Expand));
    }

    #[test]
    fn the_control_on_a_peek_moves_the_cursor_to_its_file() {
        let mut app = located_app("l");
        let file = app.cursor();
        press(&mut app, "k");

        click_expander(&mut app);

        assert_eq!(app.cursor(), file);
        widen(&mut app);
    }

    #[test]
    fn the_keys_that_step_down_call_off_a_window_on_its_way() {
        for key in ["h", "<Esc>", "q", "<Space>"] {
            let mut early = located_app("<CR>l");
            press(&mut early, key);
            early.take_rex_requests();
            hear(&mut early, News::Place(Some(place(RIGHT))));
            assert_eq!(early.take_rex_requests(), [], "{key}");
            assert!(early.is_page_covering(), "{key}");

            let mut late = located_app("<CR>l");
            hear(&mut late, News::Place(Some(place(RIGHT))));
            late.take_rex_requests();
            press(&mut late, key);
            assert_eq!(late.take_rex_requests(), [Request::Unzoom], "{key}");
            resize(&mut late, WIDE);
            resize(&mut late, NARROW);
            assert!(late.is_page_covering(), "{key}");
        }
    }

    #[test]
    fn a_page_as_large_as_it_gets_has_no_control_and_l_leaves_it_alone() {
        let small = Share {
            left: 0.5,
            width: 0.5,
        };
        let floating = Place {
            share: None,
            ..place(RIGHT)
        };
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };
        for found in [None, Some(place(small)), Some(floating), Some(zoomed)] {
            let mut app = narrow_app();
            hear(&mut app, News::Place(found.clone()));

            for keys in ["l", "l"] {
                press(&mut app, keys);
                assert_eq!(app.expander(), None, "{found:?}");
            }
            press(&mut app, "l");

            assert_eq!(app.take_rex_requests(), [], "{found:?}");
            assert!(app.is_page_covering(), "{found:?}");
        }
    }

    #[test]
    fn a_pane_the_user_zoomed_has_nothing_larger_to_offer() {
        let mut app = narrow_app();
        app.lay_out_look(WIDE);
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };
        hear(&mut app, News::Place(Some(zoomed)));

        press(&mut app, "<CR>l");

        assert_eq!(app.expander(), None);
        assert_eq!(app.take_rex_requests(), []);
        assert!(app.is_page_open());
    }

    #[test]
    fn a_calls_page_has_no_control() {
        let mut app = located_app("<CR>");
        assert_eq!(app.expander(), Some(Expander::Expand));
        let call = test_fs::activity("1", Kind::Read, Phase::Succeeded);
        for news in [
            test_fs::shows("ses_a", test_fs::ROOT),
            Followed::Activity(vec![call]),
        ] {
            flow_for_event(&mut app, AppEvent::Followed(news), &test_fs::fixture_fs());
        }

        press(&mut app, "A<C-w>j<Space>");

        assert!(app.inspected().is_some());
        assert_eq!(app.expander(), None);
    }

    #[test]
    fn a_page_in_the_pane_stays_open_when_its_file_goes() {
        let mut app = located_app("<CR>");
        app.take_preview_request();

        lose_shown_file(&mut app);

        assert!(app.is_page_covering());
    }

    #[test]
    fn the_control_takes_the_keys_to_the_page_beside_the_tree() {
        const PANE: Rect = Rect::new(0, 0, 100, 41);
        let half = Share {
            left: 0.5,
            width: 0.5,
        };
        let mut app = narrow_app();
        app.lay_out_look(PANE);
        hear(&mut app, News::Place(Some(place(half))));
        press(&mut app, "<CR><Tab>");
        assert_eq!(app.active_region(), Region::Tree);

        click_expander(&mut app);

        assert_eq!(app.active_region(), Region::Page);
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
    }

    #[test]
    fn the_second_click_of_a_double_click_on_the_control_does_nothing_to_the_page() {
        let mut app = located_app("l");
        click_expander(&mut app);
        widen(&mut app);
        app.clear_targets();
        app.place_target(Rect::new(0, 0, 80, 1), Target::Expander);

        click_at(&mut app, (32, 0), 100);
        assert!(!app.is_look_across_window(), "the same control");

        let mut app = located_app("l");
        click_expander(&mut app);
        widen(&mut app);
        app.clear_targets();
        app.place_target(Rect::new(0, 0, 80, 1), Target::Key(&LOOK));
        click_at(&mut app, (32, 0), 100);
        assert!(
            app.is_look_across_window(),
            "what the first click put there"
        );
    }

    #[test]
    fn a_window_that_opens_too_narrow_gives_the_panes_back() {
        let mut app = located_app("<CR>l");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        app.take_rex_requests();

        resize(&mut app, Rect::new(0, 0, 80, 41));

        assert_eq!(app.take_rex_requests(), [Request::Unzoom]);
        assert!(app.is_page_open() && !app.is_look_open());
    }

    #[test]
    fn a_page_stays_where_it_is_when_the_window_turns_out_to_have_no_room() {
        let unfocused = Place {
            has_window_focus: false,
            ..place(RIGHT)
        };
        for news in [News::Place(Some(unfocused)), News::Place(None)] {
            let mut app = located_app("<CR>l");
            app.take_rex_requests();

            hear(&mut app, news.clone());

            assert_eq!(app.take_rex_requests(), [], "{news:?}");
            assert!(app.is_page_covering(), "{news:?}");
        }

        let mut app = located_app("<CR>l");
        hear(&mut app, News::Place(Some(place(RIGHT))));
        hear(&mut app, News::ZoomFailed);
        assert!(app.is_page_covering());
        press(&mut app, "l");
        assert!(app.take_rex_requests().ends_with(&[Request::Locate]));
    }

    #[test]
    fn a_page_beside_its_tree_climbs_to_the_window_too() {
        const PANE: Rect = Rect::new(0, 0, 100, 41);
        const WINDOW: Rect = Rect::new(0, 0, 200, 41);
        let half = Share {
            left: 0.5,
            width: 0.5,
        };
        let mut app = narrow_app();
        app.lay_out_look(PANE);
        hear(&mut app, News::Place(Some(place(half))));
        press(&mut app, "<CR>");
        assert!(app.is_page_open() && !app.is_page_covering());
        assert_eq!(app.expander(), Some(Expander::Expand));

        press(&mut app, "l");
        hear(&mut app, News::Place(Some(place(half))));
        let areas = resize(&mut app, WINDOW).unwrap();
        assert_eq!((areas.tree.width, areas.preview.width), (100, 98));

        press(&mut app, "h");
        resize(&mut app, PANE);
        assert!(app.is_page_open() && !app.is_look_open());
    }

    #[test]
    fn a_new_width_asks_rex_again_where_the_pane_sits_one_question_at_a_time() {
        let mut app = located_app("l");

        resize(&mut app, Rect::new(0, 0, 40, 41));
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
        resize(&mut app, Rect::new(0, 0, 45, 41));
        resize(&mut app, Rect::new(0, 0, 50, 41));
        assert_eq!(app.take_rex_requests(), []);

        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.take_rex_requests(), [Request::Locate]);
        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.take_rex_requests(), []);
    }

    #[test]
    fn outside_rex_a_new_width_asks_nothing() {
        let mut app = narrow_app();
        hear(&mut app, News::Place(None));

        resize(&mut app, Rect::new(0, 0, 40, 41));

        assert_eq!(app.take_rex_requests(), []);
    }

    #[test]
    fn where_the_pane_sat_during_the_looks_own_zoom_is_forgotten() {
        let mut app = located_app("<CR>l");
        widen(&mut app);
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };
        hear(&mut app, News::Place(Some(zoomed)));

        press(&mut app, "h");
        resize(&mut app, NARROW);

        assert_eq!(app.expander(), Some(Expander::Expand));
    }

    #[test]
    fn a_page_put_back_after_its_look_ended_goes_back_to_the_tree() {
        let mut app = located_app("<CR>l");
        widen(&mut app);
        press(&mut app, "/");
        resize(&mut app, NARROW);

        press(&mut app, "<Esc>");
        assert!(app.is_page_covering());
        press(&mut app, "h");

        assert!(!app.is_page_shown());
    }

    #[test]
    fn closing_a_look_that_never_opened_asks_nothing_of_rex() {
        let mut app = narrow_app();

        app.close_look();

        assert_eq!(app.take_rex_requests(), Vec::<Request>::new());
    }
}

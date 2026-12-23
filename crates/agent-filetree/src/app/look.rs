//! The look: `<Space>` fills the Rex window with the companion's pane, so the file under the
//! cursor shows at a readable width beside a tree that keeps its width, side and scroll. Where
//! there is no room for that, the file shows beside the tree in a wide pane, or on its page in a
//! narrow one. Also the key that goes to the agent's pane, which a look covers.

use agent_filetree::keymap::Action;
use agent_filetree::rex::{AgentStatus, Focus, News, Place, Request, Side};
use ratatui::layout::{Constraint, Layout, Rect};

use super::marks::CLEAR_MARKS;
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
/// The narrowest preview worth a look, border included: the diff pagers people use need about
/// this much for a line of code beside its numbers.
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
    /// What the covered agent last reported.
    agent: Option<AgentStatus>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Closed,
    /// Waits for Rex to say where the pane sits.
    Locating,
    /// Waits for the zoom to widen the pane.
    Widening(Column),
    Open {
        spot: Spot,
        /// How the file showed before the look, which closing it puts back.
        before: Mode,
    },
    /// Waits for the pane to narrow, with the tree still in its column so it never jumps.
    Narrowing(Column),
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

/// The places of a look's parts in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookAreas {
    /// Everything the pane shows without a look.
    pub tree: Rect,
    pub preview: Rect,
    /// The row under the preview, level with the footer.
    pub line: Rect,
}

/// Performs `action` when it is one of this module's, or one that closes an open look.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    match action {
        a if a == &LOOK => app.toggle_look(),
        a if a == &GO_TO_AGENT => app.rex_requests.push(Request::GoToAgent),
        a if app.is_look_open() && [&CLEAR_MARKS, &QUIT].contains(&a) => app.close_look(),
        _ => return None,
    }

    // Even with nothing new to draw yet: the loop hands requests over only before a draw.
    Some(Flow::Redraw)
}

/// Takes in what Rex answered.
pub(super) fn heard(app: &mut App, news: News) -> Flow {
    match news {
        News::Place(place) => app.place_found(place),
        News::ZoomFailed if matches!(app.look.stage, Stage::Widening(_)) => {
            app.look_in_pane();
            Flow::Redraw
        }
        News::Agent(status) if app.is_look_across_window() => {
            app.look.agent = status;
            Flow::Redraw
        }
        News::ZoomFailed | News::Agent(_) => Flow::Continue,
        News::NoAgentPane => {
            app.notice = Some(Notice::NoAgentPane);
            Flow::Redraw
        }
    }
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

    /// What the agent last reported, while a look covers its pane.
    pub fn agent_status(&self) -> Option<&AgentStatus> {
        self.look.agent.as_ref()
    }

    /// Closes the look, putting the preview back as it was, and Rex's layout too when the look
    /// changed it.
    pub fn close_look(&mut self) {
        match std::mem::take(&mut self.look.stage) {
            Stage::Closed | Stage::Locating => {}
            Stage::Widening(tree) => self.narrow(tree),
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
        self.rex_requests.push(Request::Unzoom);
        self.look.stage = Stage::Narrowing(tree);
    }

    fn toggle_look(&mut self) {
        match self.look.stage {
            Stage::Closed | Stage::Narrowing(_) => {
                self.rex_requests.push(Request::Locate);
                self.look.stage = Stage::Locating;
            }
            Stage::Locating | Stage::Widening(_) | Stage::Open { .. } => self.close_look(),
        }
    }

    /// Takes in where the pane sits: whether it started with the focus, and where a look that
    /// waits for it goes.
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
        if self.look.stage != Stage::Locating {
            return focus_flow;
        }

        self.place_look(place);
        Flow::Redraw
    }

    /// Starts the look where `place` leaves room for it: across the window, or in the pane.
    fn place_look(&mut self, place: Option<Place>) {
        let columns = self.look.tree_columns;
        // Zooming goes by window, so it would act on the pane that has its focus.
        let Some((place, share)) = place
            .filter(|place| place.has_window_focus)
            .and_then(|place| {
                let share = place.share?;
                Some((place, share))
            })
        else {
            return self.look_in_pane();
        };

        let (window_columns, tree_columns) = if place.is_zoomed {
            (columns, share.columns_of(columns))
        } else {
            (share.window_columns(columns), columns)
        };
        let tree = Column {
            side: share.side(),
            width: tree_columns,
        };
        if !tree.fits(window_columns) {
            self.look_in_pane();
        } else if place.is_zoomed {
            let zoom = Zoom::User;
            self.open_look(Spot::Window { tree, zoom });
        } else {
            self.rex_requests.push(Request::Zoom(place.window));
            self.look.stage = Stage::Widening(tree);
        }
    }

    /// Goes back from an open page, or shows the file beside the tree in a pane with room for both,
    /// or else on its page.
    fn look_in_pane(&mut self) {
        self.look.stage = Stage::Closed;
        if self.leave_page() || self.close_beside() {
            return;
        }

        if self.has_room_beside() {
            self.open_look(Spot::Pane);
        } else {
            self.enter_page();
        }
    }

    /// Whether the pane has room for a page beside the tree.
    pub(super) fn has_room_beside(&self) -> bool {
        self.look.tree_columns >= BESIDE_MIN_WIDTH
    }

    fn open_look(&mut self, spot: Spot) {
        let before = self.preview.mode;
        let back = Back::Look;
        let mode = match before {
            Mode::Hidden | Mode::Peek | Mode::Beside { .. } => Mode::Beside { back },
            Mode::Page { .. } => Mode::Page { back },
        };
        self.show_in(mode);
        if matches!(spot, Spot::Window { .. }) {
            self.rex_requests.push(Request::WatchAgent);
        }
        self.look.stage = Stage::Open { spot, before };
    }

    /// The look's places in `frame`, or `None` when the pane's usual contents take all of it.
    pub fn look_areas(&mut self, frame: Rect) -> Option<LookAreas> {
        let tree = match self.look.stage {
            Stage::Widening(tree)
            | Stage::Narrowing(tree)
            | Stage::Open {
                spot: Spot::Window { tree, .. },
                ..
            } => Some(tree),
            Stage::Closed | Stage::Locating | Stage::Open { .. } => None,
        };
        let Some(tree) = tree.filter(|tree| tree.fits(frame.width)) else {
            self.look.tree_columns = frame.width;
            return None;
        };

        self.look.tree_columns = tree.width;
        Some(tree.areas(frame))
    }

    /// Moves the look on once the pane is `columns` wide.
    pub(super) fn resize_look(&mut self, columns: u16) {
        match self.look.stage {
            Stage::Widening(tree) if tree.fits(columns) => {
                let zoom = Zoom::Look;
                self.open_look(Spot::Window { tree, zoom });
            }
            Stage::Widening(tree) if columns > tree.width => {
                self.rex_requests.push(Request::Unzoom);
                self.look_in_pane();
            }
            Stage::Narrowing(tree) if !tree.fits(columns) => self.look.stage = Stage::Closed,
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
mod tests {
    use agent_filetree::rex::{AgentState, Share, Window};
    use crossterm::event::Event;

    use super::*;
    use crate::app::tests::{app, feed, summary};
    use crate::app::{AppEvent, Region, flow_for_event, flow_for_input};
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
        }
    }

    fn press(app: &mut App, keys: &str) -> Flow {
        feed(app, keys, &test_fs::fixture_fs())
    }

    fn hear(app: &mut App, news: News) -> Flow {
        flow_for_event(app, AppEvent::Rex(news), &test_fs::fixture_fs())
    }

    /// Resizes the pane to `frame` and draws it, as the loop does.
    fn resize(app: &mut App, frame: Rect) -> Option<LookAreas> {
        let resized = Event::Resize(frame.width, frame.height);
        flow_for_input(app, &resized, &test_fs::fixture_fs());
        app.look_areas(frame)
    }

    /// The fixture app, drawn in a pane 34 columns wide, with the cursor on a file.
    fn narrow_app() -> App {
        let mut app = app();
        app.look_areas(NARROW);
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
        assert_eq!(app.look_areas(NARROW), None);

        hear(&mut app, News::Place(Some(place(RIGHT))));
        assert_eq!(app.take_rex_requests(), [Request::Zoom(window())]);
        assert!(!app.is_page_shown(), "nothing shows until the pane widens");
        assert_eq!(app.look_areas(NARROW), None);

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
            let areas = app.look_areas(WIDE).expect("the pane is still wide");
            assert_eq!(areas.tree, Rect::new(84, 0, 34, 41), "{key}");

            assert_eq!(resize(&mut app, NARROW), None, "{key}");
            assert_eq!(
                app.look_areas(WIDE),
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
        app.look_areas(WIDE);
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
        app.look_areas(WIDE);
        press(&mut app, "<Space>");
        app.take_rex_requests();
        let zoomed = Place {
            is_zoomed: true,
            ..place(RIGHT)
        };

        assert_eq!(hear(&mut app, News::Place(Some(zoomed))), Flow::Redraw);

        assert_eq!(app.take_rex_requests(), [Request::WatchAgent]);
        assert_eq!(
            app.look_areas(WIDE).unwrap().tree,
            Rect::new(83, 0, 35, 41),
            "30% of the window"
        );
        press(&mut app, "<Space>");
        assert_eq!(app.take_rex_requests(), [Request::UnwatchAgent]);
        assert_eq!(app.look_areas(WIDE), None);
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
    fn reopening_before_the_pane_narrows_keeps_the_trees_width() {
        let mut app = looking_app();
        press(&mut app, "<Space>");
        app.look_areas(WIDE);
        press(&mut app, "<Space>");
        resize(&mut app, NARROW);

        hear(&mut app, News::Place(Some(place(RIGHT))));

        assert_eq!(resize(&mut app, WIDE).unwrap().tree.width, 34);
    }

    #[test]
    fn the_covered_agents_status_shows_only_during_a_look() {
        let status = |state| AgentStatus {
            state,
            app: Some("claude-code".into()),
            message: None,
        };
        let working = News::Agent(Some(status(AgentState::Working)));

        let mut closed = narrow_app();
        assert_eq!(hear(&mut closed, working.clone()), Flow::Continue);
        assert_eq!(closed.agent_status(), None);

        let mut app = looking_app();
        assert_eq!(hear(&mut app, working), Flow::Redraw);
        assert_eq!(app.agent_status(), Some(&status(AgentState::Working)));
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

    #[test]
    fn closing_a_look_that_never_opened_asks_nothing_of_rex() {
        let mut app = narrow_app();

        app.close_look();

        assert_eq!(app.take_rex_requests(), Vec::<Request>::new());
    }
}

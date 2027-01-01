//! The companion's state and how inputs and events change the loop's course.

mod activity;
mod agent_directory;
mod agent_scroll;
mod arrival;
mod cascade;
mod changed;
mod columns;
mod context;
mod corner;
mod corner_motion;
mod feed;
mod flight;
mod folds;
mod follow;
mod frame_clock;
pub(crate) mod git;
mod glide;
mod grep;
pub(crate) mod hands;
mod help;
mod hidden;
mod ignored;
mod indent;
mod insert_path;
mod inspect;
mod jump;
mod key_hints;
mod launch;
mod loader;
pub(crate) mod look;
mod marks;
mod menu;
pub(crate) mod mouse;
mod navigate;
mod on_disk;
mod outside;
mod page;
mod palette;
mod pane;
mod peek;
mod preview;
mod prompt;
mod prompted;
mod rebuild;
mod references;
pub(crate) mod review;
mod row_lines;
mod search;
mod shimmer;
pub mod signs;
mod sort;
mod step;
mod tally;
mod toggles;
pub(crate) mod touch;
mod touched;
mod unfold;
mod view;
pub(crate) mod watcher_health;
pub(crate) mod wrap;
mod yank;

pub use activity::{ActivitySection, ShownTouches};
pub use cascade::Cascades;
pub use changed::{FileToVisit, NEXT_CHANGED};
pub use columns::{ColumnChoice, TreeSection};
pub use corner::{AgentState, LONG_CALL};
pub use corner_motion::{CornerIcon, CornerRest};
pub use feed::{FEED_ONLY, Feed, TOGGLE_FEED};
pub use git::{BranchRowSection, RepoView};
pub use grep::{Grep, HitLine, HitList};
pub use hands::{GO_TO_AGENT_FILE, epoch_millis};
pub use help::{FooterSection, Help, SheetKey, SheetLine, SheetRow};
pub use indent::Indent;
pub use inspect::DiffBody;
pub use jump::{Jump, Offer};
pub use key_hints::Hint;
pub use look::{Expander, LookAreas};
pub use marks::{MAX_MARKS, Marks};
pub use menu::{MENU, MenuButton};
pub use mouse::{Target, flow_for_mouse};
pub use navigate::CLOSE_NODE;
pub use outside::FeedFilter;
pub use page::{Body, Gutter, PageRow, Part};
pub use palette::PaletteSection;
pub use pane::PaneSection;
pub use peek::{PeekRow, Place};
pub use preview::{BESIDE_MIN_WIDTH, Region};
pub use prompt::{Prompt, Query, SEARCH_FOLDER, SEARCH_REGEX};
pub use review::{
    Card, CardPart, DocRow, DocRowKind, Editor, EditorKey, Group, REVIEW, Review, ReviewPart,
    ReviewRoom, ReviewTarget, SideRow, Standing,
};
pub use row_lines::{LineAt, RowLines};
pub use search::{Search, is_searched};
pub use shimmer::{AutoCollapse, Shimmer};
pub use tally::Tallied;
pub use toggles::Toggle;
pub use touch::TAP_SPAN;
pub use touched::TOGGLE_TOUCHED;
pub use unfold::{Coming, Unfold};
pub use view::Direction;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agent_filetree::corners::Rounded;
use agent_filetree::follow::{ConnectionState, Followed};
use agent_filetree::git_status::GitRead;
use agent_filetree::grep::Grepped;
use agent_filetree::keymap::{Action, Fired, Keymap, OnlyIn, Pending};
use agent_filetree::launch::{Launch, Os};
use agent_filetree::opencode::{ContextDone, ContextError, ContextJob};
use agent_filetree::pane_paste::{Paste, PasteError, PasteKind, Pasted};
use agent_filetree::preview::PreviewDone;
use agent_filetree::recent::{Ranking, RecentJob};
use agent_filetree::review::{ReviewNews, ReviewSection};
use agent_filetree::rex::{self, Visibility};
use agent_filetree::search::Found;
use agent_filetree::theme::{
    GlyphSet, Glyphs, Ground, Shades, SlotOverrides, TerminalColours, Theme,
};
use agent_filetree::tree::{Fs, NodeId, Relisted, Row, RowKey, ScanDone, ScanJob, Tree};
use agent_filetree::version::Version;
use agent_filetree::watch::Changes;
use agent_filetree_core::{Agent, Prompted};
use crossterm::event::{Event, KeyEvent, KeyEventKind};
use jiff::tz::TimeZone;
use ratatui::layout::Rect;

/// Leaves the companion.
pub const QUIT: Action = Action {
    name: "quit",
    default_keys: &["q", "<C-c>", "<C-x>d"],
    description: "quit",
};
/// Opens the keys sheet.
pub const HELP: Action = Action {
    name: "help",
    default_keys: &["?"],
    description: "show the keys",
};
/// The key actions this module performs.
pub const ACTIONS: &[&Action] = &[&HELP, &QUIT];

/// The actions that have keys only in one place.
pub const ONLY_IN: OnlyIn<'static> = OnlyIn {
    feed: FEED_ONLY,
    review: review::REVIEW_ONLY,
};

/// The config sections the companion reads.
#[derive(Debug, PartialEq, Eq)]
pub struct Sections {
    pub keymap: Keymap,
    pub theme: Theme,
    pub tree: TreeSection,
    pub activity: ActivitySection,
    pub feed: Feed,
    pub preview: agent_filetree::preview::Preview,
    pub editor: agent_filetree::launch::Editor,
    pub shimmer: Shimmer,
    pub auto_collapse: AutoCollapse,
    pub footer: FooterSection,
    pub branch_row: BranchRowSection,
    pub palette: PaletteSection,
    pub pane: PaneSection,
    pub review: ReviewSection,
}

/// The state views read.
pub struct App {
    tree: Tree,
    /// `tree.rows_with_ghosts(…)` over the shown family's deleted files whose badges
    /// `[activity]` shows; refresh with `refresh_rows` after anything that changes which
    /// nodes show, their order, depth or git status (`Row::dimmed`), or which family shows and
    /// what it deleted.
    rows: Vec<Row>,
    view: view::View,
    selection: Selection,
    /// The system it runs on, which decides what the row's menu offers.
    os: Os,
    pending: Pending,
    /// Some while the keys sheet is open.
    help: Option<Help>,
    preview: preview::PreviewState,
    inspect: inspect::InspectState,
    look: look::LookState,
    /// Boxed because `App` moves by value.
    review: Box<Review>,
    /// What to ask of Rex next, oldest first.
    rex_requests: Vec<rex::Request>,
    feed: feed::FeedState,
    search: Search,
    grep: Grep,
    jump: Option<jump::Jump>,
    /// `None` while the row's menu is closed.
    menu: Option<menu::Menu>,
    menu_shortcuts: menu::Shortcuts,
    recent_jobs: Vec<RecentJob>,
    marks: Marks,
    notice: Option<Notice>,
    clipboard: Option<Vec<u8>>,
    mouse: mouse::Mouse,
    touch: touch::TouchInput,
    glyphs: GlyphSet,
    /// The zone inspect's clock shows; UTC until main.rs reads the system's.
    time_zone: TimeZone,
    /// Blank until main.rs says.
    version: Version,
    /// The default until the terminal reports its colours.
    shades: Shades,
    pane_focus: PaneFocus,
    visibility: Visibility,
    focus_source: FocusSource,
    colour_reread: ColourReread,
    colour_output: ColourOutput,
    rounded: Vec<Rounded>,
    sections: Sections,
    launch: Option<Launch>,
    store: agent_filetree_core::Store,
    outside: outside::OutsideWrites,
    connection: Option<ConnectionState>,
    /// The agent that has exited, until another session shows.
    exited: Option<Agent>,
    /// The call the corner last named, if any.
    named: Option<corner::Named>,
    corner_motion: corner_motion::CornerMotion,
    session: Option<Focused>,
    /// `None` while no session shows.
    agent_directory: Option<agent_directory::AgentDirectory>,
    /// The shown session's newest prompt that named files, until the next `App::advance`.
    prompted: Option<Prompted>,
    /// What changed on disk since the last `App::advance` that a command may light.
    on_disk: on_disk::OnDisk,
    ignored: ignored::Ignored,
    references: references::References,
    git_need: GitNeed,
    watcher_health: watcher_health::WatcherHealth,
    /// `Some` only while the root is in a repo.
    repo: Option<RepoView>,
    /// What `App::project` returns.
    project: PathBuf,
    /// What `App::main_checkout` returns.
    main_checkout: Option<String>,
    /// Times the tree coming up on a new root; `None` until the first re-root.
    arrival: Option<frame_clock::FrameClock>,
    glide: glide::Glide,
    unfold: Unfold,
    context_job: Option<ContextJob>,
    /// What to paste into the agent's prompt next.
    paste: Option<Paste>,
    // ponytail: the count is what this companion attached; an entry from an earlier run or
    // another companion is not listed on focus. List the entries on focus if that confuses.
    /// Session id → how many files this companion attached to it.
    attached_by_session: HashMap<String, usize>,
    shimmer: shimmer::ShimmerState,
    cascades: Cascades,
    hands: hands::Hands,
    agent_scroll: agent_scroll::AgentScroll,
    /// What `I` flips; `App::columns` says which details show.
    details_shown: bool,
    /// The files the tree was last cut down to; `None` while it shows every file.
    touched: Option<BTreeSet<PathBuf>>,
    quit_by_user: bool,
    rebuild: rebuild::Rebuild,
}

/// Whether gaining focus asks the terminal for its colours again.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ColourReread {
    /// Start-up didn't ask either: there is no terminal, or `NO_COLOR` is set.
    #[default]
    Never,
    /// The next focus gain asks.
    OnFocus,
    /// The pane gained focus, and the loop has yet to ask.
    Requested,
}

/// Whether frames carry colours.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ColourOutput {
    #[default]
    Colours,
    /// `NO_COLOR` is set.
    None,
}

/// Where the pane's focus is known from.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum FocusSource {
    /// A guess, or what Rex said at start.
    #[default]
    Start,
    /// The terminal, which reports every change.
    Terminal,
}

/// Why git may have to be read again, the weaker reason first.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GitNeed {
    #[default]
    None,
    /// A call ended that may have changed what git reports.
    CallEnded,
    /// Something git reports changed, or the root did.
    Read,
}

impl GitNeed {
    /// Clears this and returns whether it was `need`.
    fn take_if(&mut self, need: Self) -> bool {
        let is_needed = *self == need;
        if is_needed {
            *self = Self::None;
        }

        is_needed
    }
}

/// Whether keys reach the companion's pane or another one, such as the agent's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PaneFocus {
    /// The terminal has yet to say, and may never.
    #[default]
    Unreported,
    Focused,
    Unfocused,
}

/// Where the keys go, to a row under a cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorState {
    /// To the cursor.
    Keys,
    /// To the row's open menu.
    MenuOpen,
    /// To the cursor, whose row a finger has just tapped.
    Tapped,
    /// To another region or pane.
    Away,
}

impl CursorState {
    /// What the row lies on: the fainter hover ground while the keys are away, so the cursor never
    /// outshines the agent's work.
    pub fn ground(self) -> Ground {
        match self {
            Self::Keys => Ground::Band,
            Self::MenuOpen => Ground::Open,
            Self::Tapped => Ground::Picked,
            Self::Away => Ground::Hover,
        }
    }

    /// Whether the keys act on the row, or on its open menu.
    pub fn has_keys(self) -> bool {
        match self {
            Self::Keys | Self::MenuOpen | Self::Tapped => true,
            Self::Away => false,
        }
    }
}

/// Who changed the tree's rows, which decides where the cursor goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The user, whose cursor goes to this node: `App::cursor_node` leaves it on what they
    /// selected, and `None` at its index.
    User(Option<NodeId>),
    /// The agent, git or the disk, which leave the cursor on what the user selected, and its row on
    /// its line of the screen.
    Agent,
}

/// What the user last put the cursor on, or, once the tree followed the agent elsewhere, the row
/// that stands in for it, with their own place in `left_at`. The cursor's row can come to be another
/// without them: a folder's joins that of one below it, or goes with its file.
#[derive(Debug, Default)]
struct Selection {
    row: Option<RowKey>,
    /// The cursor's row since the last input, or since the agent last changed the rows.
    noted: Option<RowKey>,
    /// Where the user left the cursor, once the tree followed the agent away from there.
    left_at: Option<LeftAt>,
}

/// A path the user put the cursor on, which the tree may not show now.
#[derive(Debug, Clone)]
struct LeftAt {
    /// The tree's root at the time.
    root: PathBuf,
    path: PathBuf,
}

/// The focused session and the directory its relative paths resolve against.
#[derive(Debug)]
struct Focused {
    id: String,
    directory: PathBuf,
}

impl App {
    pub fn new(mut tree: Tree, glyphs: GlyphSet, sections: Sections) -> Self {
        tree.set_name_filter(sections.tree.name_filter());

        Self {
            rows: tree.visible_rows(),
            project: tree.root().to_path_buf(),
            tree,
            view: view::View::new(),
            selection: Selection::default(),
            os: Os::HOST,
            pending: Pending::default(),
            help: None,
            preview: preview::PreviewState::new(),
            inspect: inspect::InspectState::new(),
            look: look::LookState::default(),
            review: Box::default(),
            rex_requests: Vec::new(),
            feed: feed::FeedState::new(&sections.feed),
            search: Search::default(),
            grep: Grep::default(),
            jump: None,
            menu: None,
            menu_shortcuts: menu::Shortcuts::default(),
            recent_jobs: Vec::new(),
            marks: Marks::default(),
            notice: None,
            clipboard: None,
            mouse: mouse::Mouse::default(),
            touch: touch::TouchInput::default(),
            glyphs,
            time_zone: TimeZone::UTC,
            version: Version::default(),
            shades: Shades::default(),
            pane_focus: PaneFocus::default(),
            visibility: Visibility::default(),
            focus_source: FocusSource::default(),
            colour_reread: ColourReread::default(),
            colour_output: ColourOutput::default(),
            rounded: Vec::new(),
            shimmer: shimmer::ShimmerState::new(sections.auto_collapse.enabled),
            cascades: Cascades::default(),
            hands: hands::Hands::default(),
            agent_scroll: agent_scroll::AgentScroll::default(),
            sections,
            launch: None,
            store: agent_filetree_core::Store::default(),
            outside: outside::OutsideWrites::default(),
            connection: None,
            exited: None,
            named: None,
            corner_motion: corner_motion::CornerMotion::default(),
            session: None,
            agent_directory: None,
            prompted: None,
            on_disk: on_disk::OnDisk::default(),
            ignored: ignored::Ignored::default(),
            references: references::References::default(),
            git_need: GitNeed::Read,
            watcher_health: watcher_health::WatcherHealth::default(),
            repo: None,
            main_checkout: None,
            arrival: None,
            glide: glide::Glide::default(),
            unfold: Unfold::default(),
            context_job: None,
            paste: None,
            attached_by_session: HashMap::new(),
            details_shown: false,
            touched: None,
            quit_by_user: false,
            rebuild: rebuild::Rebuild::default(),
        }
    }

    /// Whether the `quit` action ended the run, rather than the parent's exit, a signal or
    /// the terminal going away.
    pub fn quit_by_user(&self) -> bool {
        self.quit_by_user
    }

    pub fn root(&self) -> &Path {
        self.tree.root()
    }

    /// The root to read git status for, once per request.
    pub fn take_git_request(&mut self) -> Option<PathBuf> {
        self.git_need
            .take_if(GitNeed::Read)
            .then(|| self.root().to_path_buf())
    }

    fn request_git(&mut self) {
        self.git_need = GitNeed::Read;
    }

    /// Notes that a call ended that may have changed what git reports.
    fn expect_git_change(&mut self) {
        self.git_need = self.git_need.max(GitNeed::CallEnded);
    }

    /// Whether such a call ended since the last read was asked for, once per call.
    pub fn take_expected_git_change(&mut self) -> bool {
        self.git_need.take_if(GitNeed::CallEnded)
    }

    /// The root's branch and line counts; `None` outside a repo or before the first read.
    pub fn repo(&self) -> Option<&RepoView> {
        self.repo.as_ref()
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    /// The first line of the tree where it rests, for keys and requests. Anything that maps to the
    /// screen takes `drawn_offset`.
    pub fn offset(&self) -> usize {
        self.view.offset()
    }

    /// Records how many lines the tree view shows, scrolling so the cursor stays on screen. A new
    /// height shows at once, because the frame being drawn has it.
    pub fn set_viewport(&mut self, height: usize) {
        self.view.set_height(height, self.tree_lines());
        self.lay_out_peek();
        self.keep_rest();
    }

    pub fn glyphs(&self) -> &'static Glyphs {
        self.glyphs.glyphs()
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.time_zone
    }

    pub fn set_time_zone(&mut self, time_zone: TimeZone) {
        self.time_zone = time_zone;
    }

    pub fn set_version(&mut self, version: Version) {
        self.version = version;
    }

    /// The grounds and greys every view draws in.
    pub fn shades(&self) -> Shades {
        self.shades
    }

    #[cfg(test)]
    pub fn set_os(&mut self, os: Os) {
        self.os = os;
    }

    #[cfg(test)]
    pub fn set_shades(&mut self, shades: &Shades) {
        self.shades = *shades;
    }

    /// The grounds the last frame drew that have round corners.
    pub fn rounded(&self) -> &[Rounded] {
        &self.rounded
    }

    /// As [`App::rounded`], for `ground::spread` to give each its room.
    pub fn rounded_mut(&mut self) -> &mut [Rounded] {
        &mut self.rounded
    }

    /// Forgets the last frame's round grounds, for the next frame to record its own.
    pub fn clear_rounded(&mut self) {
        self.rounded.clear();
    }

    pub fn round(&mut self, ground: Rounded) {
        self.rounded.push(ground);
    }

    /// Leaves of each round ground that something was just drawn over in `area` what shows above
    /// and below it.
    pub fn cover_rounded(&mut self, area: Rect) {
        for ground in std::mem::take(&mut self.rounded) {
            let cells = ground.cells;
            let shown = if cells.intersects(area) {
                [(cells.y, area.y), (area.bottom(), cells.bottom())]
            } else {
                [(cells.y, cells.bottom()), (0, 0)]
            };
            for (y, bottom) in shown.into_iter().filter(|(y, bottom)| y < bottom) {
                let height = bottom - y;
                let cells = Rect { y, height, ..cells };
                self.rounded.push(Rounded { cells, ..ground });
            }
        }
    }

    pub fn colour_output(&self) -> ColourOutput {
        self.colour_output
    }

    pub fn set_colour_output(&mut self, colour_output: ColourOutput) {
        self.colour_output = colour_output;
    }

    /// The cursor of whatever has the pane's keys, which are away while the pane is known to be out
    /// of focus.
    fn cursor_state(&self) -> CursorState {
        match self.pane_focus {
            PaneFocus::Unreported | PaneFocus::Focused => CursorState::Keys,
            PaneFocus::Unfocused => CursorState::Away,
        }
    }

    /// What the row of that cursor lies on.
    pub fn cursor_ground(&self) -> Ground {
        self.cursor_state().ground()
    }

    /// The tree's cursor: tapped while a finger's tap on its row waits for a second. Otherwise its
    /// keys are away while the feed, the page or a palette has them, unless a press is on its row.
    pub fn tree_cursor_state(&self) -> CursorState {
        if self.menu.is_some() {
            return CursorState::MenuOpen;
        }

        let has_keys = !self.is_palette_shown()
            && !self.is_feed_active()
            && self.active_region() == Region::Tree;
        if self.is_tap_waiting() {
            CursorState::Tapped
        } else if has_keys || self.is_row_pressed() {
            self.cursor_state()
        } else {
            CursorState::Away
        }
    }

    /// The feed's cursor, whose keys are away while the page of its call has them.
    pub fn feed_cursor_state(&self) -> CursorState {
        if self.inspected().is_some() {
            CursorState::Away
        } else {
            self.cursor_state()
        }
    }

    /// What the page cursor's row lies on: the fainter ground while the feed under it has the keys.
    pub fn page_cursor_ground(&self) -> Ground {
        if self.are_keys_on_feed_lines() {
            Ground::Hover
        } else {
            self.cursor_ground()
        }
    }

    /// Records where keys go, redrawing when that changes the cursor's row.
    fn set_pane_focus(&mut self, pane_focus: PaneFocus) -> Flow {
        let before = self.cursor_ground();
        self.pane_focus = pane_focus;

        if self.cursor_ground() == before {
            Flow::Continue
        } else {
            Flow::Redraw
        }
    }

    /// Records whether the pane is on screen, redrawing when that changes. An open look has the
    /// agent's status read only while it shows.
    pub fn set_visibility(&mut self, visibility: Visibility) -> Flow {
        if std::mem::replace(&mut self.visibility, visibility) == visibility {
            return Flow::Continue;
        }

        if self.is_look_across_window() {
            self.rex_requests.push(match visibility {
                Visibility::Shown => rex::Request::WatchAgent,
                Visibility::Hidden => rex::Request::UnwatchAgent,
            });
        }

        Flow::Redraw
    }

    /// Whether the pane can be on screen, so that drawing it is worth it.
    pub fn is_shown(&self) -> bool {
        self.visibility == Visibility::Shown
    }

    /// `[theme.palette]`, which recolours every drawn frame.
    pub fn slot_overrides(&self) -> &SlotOverrides {
        &self.sections.theme.palette
    }

    /// The grounds and greys for a terminal that reports `colours`, under `[theme.palette]`.
    pub fn shades_for(&self, colours: &TerminalColours) -> Shades {
        Shades::new(&self.slot_overrides().over(colours))
    }

    /// Moves the grounds and greys to `colours`, redrawing only when that changes them.
    pub fn recolour(&mut self, colours: &TerminalColours) -> Flow {
        let shades = self.shades_for(colours);
        if self.shades == shades {
            return Flow::Continue;
        }

        self.shades = shades;
        Flow::Redraw
    }

    /// Turns on asking for the terminal's colours each time the pane gains focus.
    pub fn reread_colours_on_focus(&mut self) {
        self.colour_reread = ColourReread::OnFocus;
    }

    /// Whether to ask the terminal for its colours now, once per request.
    pub fn take_colour_request(&mut self) -> bool {
        let requested = self.colour_reread == ColourReread::Requested;
        if requested {
            self.colour_reread = ColourReread::OnFocus;
        }

        requested
    }

    /// Whether to keep asking for the colours: the pane shows, no focus gain will ask, and no key
    /// can cross the replies.
    pub fn polls_colours(&self) -> bool {
        self.colour_reread != ColourReread::Never && self.is_focus_elsewhere() && self.is_shown()
    }

    /// Whether the terminal said that another pane has the keys.
    pub fn is_focus_elsewhere(&self) -> bool {
        self.pane_focus == PaneFocus::Unfocused
    }

    /// Queues a request for the terminal's colours, unless re-reading is off.
    pub fn request_colours(&mut self) {
        if self.colour_reread == ColourReread::OnFocus {
            self.colour_reread = ColourReread::Requested;
        }
    }

    pub fn is_help_open(&self) -> bool {
        self.help.is_some()
    }

    /// Whether the keys sheet, the `g/` palette, the jump picker or the menu is open.
    pub fn is_palette_open(&self) -> bool {
        self.is_help_open() || self.grep.is_active() || self.jump.is_some() || self.menu.is_some()
    }

    pub fn keymap(&self) -> &Keymap {
        &self.sections.keymap
    }

    /// The followed session's family, once it has activity.
    pub fn shown_family(&self) -> Option<&agent_filetree_core::Family> {
        self.store.shown()
    }

    /// The notice the footer shows until the next key, click or wheel turn.
    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    /// The followed session's id; `None` on the agent's home screen.
    pub fn session(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.id.as_str())
    }

    /// The scans the Size and Lines columns wait on; none while neither shows, because a scan
    /// reads every file below its folder.
    pub fn take_scan_requests(&mut self) -> Vec<ScanJob> {
        let shown = self.columns();
        if !shown.contains(&ColumnChoice::Size) && !shown.contains(&ColumnChoice::Lines) {
            return Vec::new();
        }

        self.tree.take_scan_requests()
    }

    /// Whether a row shimmers or its counts run up, a moved file flies, a folder unfolds, a menu
    /// opens, the corner changes or a tree comes up on a new root at `now`, which is what arms the
    /// frame tick. A faster one is armed by `App::is_gliding` and `App::is_stroking`. Never off
    /// screen.
    pub fn is_animating(&self, now: SystemTime) -> bool {
        self.is_shown()
            && (self.any_moving(now)
                || self.is_row_moving(now)
                || self.is_menu_opening(now)
                || self.is_corner_moving(now)
                || self.is_arriving(now))
    }

    /// Whether a name is written or struck, a moved file flies, counts run up, a folder unfolds or
    /// the corner changes at `now`, all of them so quick that the glide's faster frames show them.
    /// Never off screen.
    pub fn is_stroking(&self, now: SystemTime) -> bool {
        self.is_shown()
            && (self.is_row_moving(now)
                || self.is_corner_moving(now)
                || self.any_light(now, |light, width| {
                    light.is_some_and(|light| light.is_stroking(width))
                }))
    }

    /// Whether a moved file flies, counts run up or a folder's rows unfold at `now` where nothing
    /// covers them.
    fn is_row_moving(&self, now: SystemTime) -> bool {
        !self.is_tree_covered() && (self.cascades.is_running(now) || self.unfold.is_running(now))
    }

    /// How long until the loop must turn without being asked: for the next folder due to close,
    /// the tree's due move to the agent's directory, a folder that waits to open, the view's due
    /// scroll to the agent's work, the next frame of rows that cool, the end of a resting pointer's
    /// hover, the end of a tap's wait for a second, a change in what the corner or a running call's
    /// row says, or a page saying that it is loading; `None` while none waits, and off screen, where
    /// all of them wait for the pane to show again or for an event.
    pub fn next_wake(&self, now: SystemTime) -> Option<Duration> {
        if !self.is_shown() {
            return None;
        }

        [
            self.next_collapse(now),
            self.next_agent_move(now),
            self.next_reveal(now),
            self.next_scroll(now),
            self.next_cooling(now),
            self.next_hover_end(now),
            self.next_tap_end(now),
            self.next_agent_change(now),
            self.next_running_count(now),
            self.next_slow_page(now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn perform(&mut self, action: &Action, count: Option<NonZeroUsize>, fs: &impl Fs) -> Flow {
        // Before the rest, because an open look or page takes the keys that would close or quit.
        if let Some(flow) = look::perform(self, action) {
            return flow;
        }
        if self.active_region() == Region::Page
            && [&navigate::CLOSE_NODE, &marks::CLEAR_MARKS, &QUIT].contains(&action)
        {
            self.leave_page();
            return Flow::Redraw;
        }
        if self.is_page_covering() && shows_in_tree(action) {
            self.close_inspect();
            self.leave_page();
        }

        if action == &QUIT {
            self.quit_by_user = true;
            return Flow::Quit;
        }
        if action == &HELP {
            self.help = Some(Help::of_tree(self));
            return Flow::Redraw;
        }
        navigate::perform(self, action, count, fs)
            .or_else(|| agent_directory::perform(self, action, fs))
            .or_else(|| hands::perform(self, action))
            .or_else(|| changed::perform(self, action, count, fs))
            .or_else(|| menu::perform(self, action))
            .or_else(|| launch::perform(self, action))
            .or_else(|| jump::perform(self, action))
            .or_else(|| folds::perform(self, action, fs))
            .or_else(|| shimmer::perform(self, action))
            .or_else(|| sort::perform(self, action))
            .or_else(|| toggles::perform(self, action))
            .or_else(|| hidden::perform(self, action))
            .or_else(|| touched::perform(self, action, fs))
            .or_else(|| activity::perform(self, action))
            .or_else(|| preview::perform(self, action))
            .or_else(|| search::perform(self, action, count, fs))
            .or_else(|| grep::perform(self, action))
            .or_else(|| prompt::perform(self, action))
            .or_else(|| marks::perform(self, action, count))
            .or_else(|| yank::perform(self, action))
            .or_else(|| feed::perform(self, action, count))
            .or_else(|| context::perform(self, action))
            .or_else(|| insert_path::perform(self, action))
            .or_else(|| review::perform(self, action))
            .or_else(|| rebuild::perform(self, action, fs))
            .unwrap_or(Flow::Continue)
    }

    fn cursor_node(&self) -> Option<NodeId> {
        self.rows.get(self.view.cursor()).map(|row| row.id)
    }

    /// The row that names `id`.
    fn row_of_node(&self, id: NodeId) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| self.tree.is_on_row(row, id))
    }

    fn row_with(&self, key: RowKey) -> Option<usize> {
        self.rows.iter().position(|row| row.key() == key)
    }

    /// The path `row` names; `None` on the row for what a folder leaves out.
    fn row_path(&self, row: usize) -> Option<PathBuf> {
        let id = self.rows.get(row)?.entry()?;

        Some(self.tree.path(id))
    }

    /// [`Self::row_path`], or the folder's on the row for what it leaves out.
    fn row_or_folder_path(&self, row: usize) -> Option<PathBuf> {
        self.rows.get(row).map(|r| self.tree.path(r.id))
    }

    /// The folder that holds the cursor's row, while that row is on screen and the folder's own has
    /// scrolled off the top; `None` in the root, which has no row.
    pub fn folder_above(&self) -> Option<PathBuf> {
        let lines = self.tree_lines();
        let top = self.offset();
        let cursor = self.cursor();
        if !(top..top + self.view.height().get()).contains(&lines.line_of(cursor)) {
            return None;
        }

        let depth = self.rows.get(cursor)?.depth;
        let folder = self.rows[..cursor]
            .iter()
            .rposition(|row| row.depth < depth)?;

        (lines.line_of(folder) < top).then(|| self.tree.path(self.rows[folder].id))
    }

    /// The marked paths, or the one the cursor's row names when nothing is marked.
    fn picked_paths(&self) -> Vec<PathBuf> {
        if self.marks.is_empty() {
            self.row_path(self.cursor()).into_iter().collect()
        } else {
            self.marks.iter().map(Path::to_path_buf).collect()
        }
    }

    /// Takes the cursor's row as the user's selection when it is another than was last noted. Every
    /// input ends with this, so a cursor that moved since was moved by the user.
    fn note_selection(&mut self) {
        let row = self.rows.get(self.view.cursor()).map(Row::key);
        if row != self.selection.noted {
            self.selection = Selection {
                row,
                noted: row,
                left_at: None,
            };
        }
    }

    /// Refreshes `rows` from the tree and the shown family's deleted files whose badges
    /// `[activity]` shows, and puts the cursor where `cause` says, or on its nearest visible
    /// ancestor. A cursor sent to another node scrolls into view. When it stays on what the user
    /// selected, one row holds its line of the screen. After a change of the user's, that is the one
    /// under the pointer. After any other, it is the first of these that was on screen and still has
    /// a row: those the agent works on while the tree is the agent's, the cursor's, the pointer's,
    /// and the view's first unless it starts at the top. With none, a view that left the cursor
    /// stays where it is.
    fn refresh_rows(&mut self, cause: Cause) {
        self.note_selection();
        let (selected, goes_to) = match cause {
            Cause::User(node) if node != self.cursor_node() => (None, node),
            Cause::User(_) | Cause::Agent => (self.selection.row, None),
        };
        let has_jumped = self.has_jumped();
        let lines = self.drawn_lines();
        let top = match cause {
            Cause::User(_) => self.drawn_offset(),
            // A glide goes on to its end, so the row holds the line it is on then.
            Cause::Agent => self.offset_after_glide(),
        };
        let place_on_screen = |row: usize| {
            let line = lines.line_of(row).checked_sub(top)?;
            let is_shown = line < self.view.height().get();
            is_shown.then_some((self.rows.get(row)?.key(), line))
        };
        let is_agents_change = cause == Cause::Agent;
        let places_at_work: Vec<_> = self
            .rows_to_keep()
            .filter(|_| is_agents_change)
            .filter_map(place_on_screen)
            .collect();
        let other_places: Vec<_> = [
            is_agents_change.then(|| self.view.cursor()),
            self.row_under_pointer(),
            // A view at the very top stays there, so that a new first row shows.
            (is_agents_change && top > 0).then(|| lines.row_from(top)),
        ]
        .into_iter()
        .flatten()
        .filter_map(place_on_screen)
        .collect();
        let cursor_key = self.rows.get(self.view.cursor()).map(Row::key);

        let deleted: Vec<&Path> = self
            .store
            .shown()
            .into_iter()
            .flat_map(|family| &family.badges)
            .filter(|(path, file)| {
                use agent_filetree_core::Badge;
                matches!(
                    file.badge,
                    Badge::Deleted | Badge::Committed | Badge::Pushed
                ) && self.sections.activity.shows_file(&self.tree, path, file)
            })
            .map(|(path, _)| path.as_path())
            .collect();
        self.rows = self.tree.rows_with_ghosts(deleted);
        self.search.note_rows(&self.tree, &self.rows);

        let keep = goes_to.or(selected.map(RowKey::id));
        let row = selected
            .and_then(|key| self.row_with(key))
            // A deleted file's row is a new one, which has its path alone in common with the old.
            .or_else(|| self.row_of(&self.tree.path(keep?)))
            .or_else(|| {
                std::iter::successors(keep, |&id| self.tree.parent(id))
                    .find_map(|id| self.row_of_node(id))
            })
            .unwrap_or(self.view.cursor());
        let lines = self.tree_lines();
        if goes_to.is_some() {
            self.view.move_to(row, lines);
        } else {
            self.view.keep(row, lines);
            let at_work = places_at_work
                .into_iter()
                .find_map(|(key, line)| Some((self.row_with(key)?, line)));
            let other_place = other_places.into_iter().find_map(|(key, line)| {
                let cursors_new_row = (Some(key) == cursor_key).then_some(row);
                Some((self.row_with(key).or(cursors_new_row)?, line))
            });
            let is_held = at_work
                .map(|(row, line)| self.scroll_row_to(row, line))
                .or_else(|| other_place.map(|(row, line)| self.hold_row(row, line)));
            if let Some(is_held) = is_held {
                self.carry_coast();
                if is_held && !has_jumped {
                    self.keep_rest();
                }
            }
        }
        if cause == Cause::Agent {
            self.selection.noted = self.rows.get(self.view.cursor()).map(Row::key);
        }
        self.close_stale_menu();
    }

    /// Expands `id`, logging a listing error.
    fn expand(&mut self, id: NodeId, fs: &impl Fs) {
        if let Err(error) = self.tree.expand(id, fs) {
            let path = self.tree.path(id);
            tracing::warn!(path = %path.display(), %error, "listing a folder failed");
        }
    }

    /// Records finished scans; a scan changes no row, so `rows` stays valid.
    fn apply_scans(&mut self, batch: Vec<ScanDone>) {
        for done in batch {
            self.tree.apply_scan(done);
        }
    }

    /// Lists again each folder holding a changed path — every shown folder after a rescan — and
    /// returns the most that changed in a listing. A git signal, or a path or a listing that
    /// changed and that git does not ignore, asks for a git read.
    fn apply_changes(&mut self, changes: &Changes, fs: &impl Fs) -> Relisted {
        let folders = if changes.rescan {
            self.tree.shown_folders()
        } else {
            changes.folders()
        };
        let relisted = self.relist(&folders, fs);

        let paths = changes.paths.iter().map(PathBuf::as_path);
        let is_seen_by_git = |path| !self.tree.is_ignored(path);
        let relisted_paths = relisted.iter().map(|&(folder, _)| folder);
        if changes.git || paths.chain(relisted_paths).any(is_seen_by_git) {
            self.request_git();
        }

        relisted
            .iter()
            .map(|&(_, found)| found)
            .max()
            .unwrap_or(Relisted::Unchanged)
    }

    /// Lists again each of `folders` whose listing shows and returns those that changed, with what
    /// did, keeping the cursor on its node or, if that went, its nearest visible ancestor.
    fn relist<'a>(
        &mut self,
        folders: &'a BTreeSet<PathBuf>,
        fs: &impl Fs,
    ) -> Vec<(&'a Path, Relisted)> {
        let mut relisted = Vec::new();
        for folder in folders {
            match self.tree.relist(folder, fs) {
                Ok(Relisted::Unchanged) => {}
                Ok(found) => relisted.push((folder.as_path(), found)),
                // A folder deleted with its parent's event still to come.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    tracing::debug!(path = %folder.display(), "a changed folder went");
                }
                Err(error) => {
                    tracing::warn!(path = %folder.display(), %error, "listing a folder failed");
                }
            }
        }

        if !relisted.is_empty() {
            self.refresh_rows(Cause::Agent);
            self.end_look_at_gone_file();
        }

        relisted
    }
}

/// A transient message the footer shows until the next key, click or wheel turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// A mark was refused because `MAX_MARKS` paths are marked.
    MarkLimit,
    /// A yank copied this many paths.
    Copied(usize),
    /// A context send or clear had no focused session to go to.
    NoSession,
    /// A context send or clear failed.
    ContextFailed(ContextError),
    /// A path was not added to the agent's prompt.
    PasteFailed(PasteError),
    /// The agent touched no file the tree has a row for.
    NoAgentFile,
    /// Auto-collapse was turned on (`true`) or off.
    AutoCollapse(bool),
    /// The tree started following the agent's directory (`true`) or stopped.
    FollowAgent(bool),
    /// Dotfiles were shown (`true`) or hidden.
    Dotfiles(bool),
    /// Whether activity on gitignored files now opens folders and lights at full strength.
    Gitignored(bool),
    /// A key asked for a path the tree hides by its name.
    HiddenName,
    /// The shown family wrote its first file outside its project.
    WroteOutside,
    /// There is no agent's pane to go to.
    NoAgentPane,
    /// Rex did not open the editor's floating pane.
    FloatFailed,
    /// The edit key was pressed on a file that is no longer there.
    FileIsGone,
    /// `zi` has no folder to offer.
    NoRecentFolders,
    /// `go` has no file to offer.
    NoOutsideEdits,
    /// `gr` has no line to offer.
    NoNamedLines,
    /// A build of the companion runs, which restarts it.
    Rebuilding,
    /// The companion could not be built and installed.
    RebuildFailed,
    /// This many comments were pasted into the agent's prompt.
    Submitted(usize),
    /// No comment is saved, so there is nothing to hand to the agent.
    NothingToSubmit { has_drafts: bool },
    /// The agent waits for an answer, so the comments stayed.
    AgentIsAsking,
    /// A suggestion was asked for where there are no lines to replace, or not all of them show.
    NothingToReplace,
    /// A comment was asked for on a file the branch did not change, or on none.
    NothingToCommentOn,
    /// A comment was asked for on a line that no change is near.
    LineNotInDiff,
    /// The comments did not reach the agent's prompt.
    NotSubmitted(PasteError),
    /// This many comments came back.
    Restored(usize),
    /// No comment was submitted or deleted that could come back.
    NothingToRestore,
    /// This many comments were copied.
    CopiedComments(usize),
    /// The review's comments could not be written to disk.
    ReviewNotKept,
    /// The changes could not be read again, so the review keeps those it has.
    ReviewNotRead,
    /// The agent does not work in a checkout of agent-filetree.
    NotOwnCheckout,
}

/// What the loop hears besides terminal input.
#[derive(Debug)]
pub enum AppEvent {
    /// Background scans finished, batched by what was queued at once.
    Scanned(Vec<ScanDone>),
    /// The `--parent-pid` process has exited.
    ParentExited,
    /// SIGTERM or SIGHUP arrived.
    Terminated,
    /// The session follower heard from `OpenCode` or the pane's Focus.
    Followed(Followed),
    /// The git worker read the root's repo.
    GitRead(GitRead),
    /// The preview worker loaded a file or a diff.
    Previewed(PreviewDone),
    /// A name search's walk found more matches.
    Found(Found),
    /// A content search found hits or finished.
    Grepped(Grepped),
    /// Files or folders changed outside the companion, batched by the watcher.
    Changed(Changes),
    /// The recent-folder worker ranked the folders to offer.
    Ranked(Ranking),
    /// A context send or clear finished.
    Context(ContextDone),
    /// A paste reached the agent's prompt, or did not.
    Pasted(Pasted),
    /// The review worker read the branch's changes, coloured a file's, or failed.
    Review(ReviewNews),
    /// The terminal reported its colours.
    TerminalColours(TerminalColours),
    /// Rex answered a request.
    Rex(rex::News),
}

/// What the loop does after one input, event or frame tick. A later variant outranks an earlier
/// one, so `max` merges two.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flow {
    /// Nothing visible changed.
    Continue,
    /// Something visible changed; draw before waiting again.
    Redraw,
    /// Leave the loop.
    Quit,
}

impl From<Relisted> for Flow {
    fn from(found: Relisted) -> Self {
        match found {
            Relisted::Unchanged => Self::Continue,
            Relisted::Details | Relisted::Entries => Self::Redraw,
        }
    }
}

/// A key press does what a waiting tap asks, clears the hover and the notice, and goes to
/// `flow_for_key`; losing focus clears the hover, dims the cursor and hands the tree back to
/// the agent; gaining it lights the cursor, has Rex asked what device the pane is on and requests the
/// terminal's colours, once `App::reread_colours_on_focus` turned that on; a resize redraws, has
/// Rex asked that too, takes a mouse on a touchscreen for gone unless the look asked for the size,
/// and opens or closes the look the new width is for; anything else, mouse events included (the
/// loop sends those to `flow_for_mouse`), is ignored.
pub fn flow_for_input(app: &mut App, input: &Event, fs: &impl Fs) -> Flow {
    let flow = match input {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            let tap_flow = app.act_on_tap(fs);
            let hint_flow = app.move_pointer(None);
            let key_flow = clearing_notice(app, |app| flow_for_key(app, key, fs));
            tap_flow.max(hint_flow).max(key_flow)
        }
        Event::FocusLost => {
            app.focus_source = FocusSource::Terminal;
            app.lose_pointer();
            app.hand_back();
            app.set_pane_focus(PaneFocus::Unfocused)
        }
        Event::FocusGained => {
            app.focus_source = FocusSource::Terminal;
            app.request_colours();
            app.unzoom_again();
            app.ask_device();
            app.set_pane_focus(PaneFocus::Focused)
        }
        &Event::Resize(columns, _) => {
            let is_by_look = app.take_look_resize(columns);
            app.resize_look(columns);
            app.ask_device();
            if !is_by_look {
                app.note_new_size();
            }
            Flow::Redraw
        }
        _ => Flow::Continue,
    };
    app.note_selection();

    flow
}

/// While the keys sheet is open, it takes the press; while a review is open, that does; while the
/// name search's prompt is open, the press edits it; while the `g/` palette, the jump picker or a
/// row's menu is open, that takes it; otherwise it goes through the keymap to [`dispatch`].
fn flow_for_key(app: &mut App, key: &KeyEvent, fs: &impl Fs) -> Flow {
    if app.is_help_open() {
        return help::type_key(app, key, fs);
    }
    if app.is_reviewing() {
        return review::type_key(app, key, fs);
    }
    if app.search.prompt().is_open() {
        return search::type_key(app, key);
    }
    if app.grep.is_active() {
        return grep::type_key(app, key, fs);
    }
    if app.jump.is_some() {
        return jump::type_key(app, key, fs);
    }
    if app.menu.is_some() {
        return menu::type_key(app, key, fs);
    }

    let fired = if app.is_feed_active() {
        app.sections.keymap.press_in_feed(&mut app.pending, key)
    } else {
        app.sections.keymap.press(&mut app.pending, key)
    };

    fired.map_or(Flow::Continue, |fired| dispatch(app, &fired, fs))
}

/// The actions that leave the tree with whoever has it: giving it to the agent, and ways to look
/// that move nothing.
const KEEP_HOLDER: [&Action; 7] = [
    &HELP,
    &REVIEW,
    &hands::GO_TO_AGENT_FILE,
    &preview::TOGGLE_PREVIEW,
    &TOGGLE_FEED,
    &feed::FEED_TALLER,
    &feed::FEED_SHORTER,
];

/// Whether only the tree shows what `action` does, so a page over it gives way.
fn shows_in_tree(action: &Action) -> bool {
    [
        folds::ACTIONS,
        shimmer::ACTIONS,
        sort::ACTIONS,
        toggles::ACTIONS,
        hidden::ACTIONS,
        touched::ACTIONS,
        activity::ACTIONS,
        marks::ACTIONS,
        &[&navigate::NAVIGATE_UP],
    ]
    .into_iter()
    .flatten()
    .any(|shown| *shown == action)
}

/// Performs `fired` as whatever holds the keys does: a review, the feed, else the tree and the page.
/// Outside a review, every action but `KEEP_HOLDER`'s makes the tree the user's.
fn dispatch(app: &mut App, fired: &Fired, fs: &impl Fs) -> Flow {
    if app.is_reviewing() {
        return review::perform_open(app, fired);
    }
    if !KEEP_HOLDER.contains(&fired.action) {
        app.give_to_user();
    }

    if app.is_feed_active() {
        feed::dispatch(app, fired, fs)
    } else {
        app.perform(fired.action, fired.count, fs)
    }
}

/// Runs `act` with the notice cleared first, redrawing when clearing it is all `act` changed.
fn clearing_notice(app: &mut App, act: impl FnOnce(&mut App) -> Flow) -> Flow {
    let had_notice = app.notice.take().is_some();
    match act(app) {
        Flow::Continue if had_notice => Flow::Redraw,
        flow => flow,
    }
}

/// Every module's key actions, as the keymap registers them.
pub fn actions() -> Vec<&'static Action> {
    [
        navigate::ACTIONS,
        agent_directory::ACTIONS,
        hands::ACTIONS,
        changed::ACTIONS,
        menu::ACTIONS,
        jump::ACTIONS,
        launch::ACTIONS,
        folds::ACTIONS,
        shimmer::ACTIONS,
        sort::ACTIONS,
        toggles::ACTIONS,
        hidden::ACTIONS,
        touched::ACTIONS,
        activity::ACTIONS,
        look::ACTIONS,
        preview::ACTIONS,
        search::ACTIONS,
        grep::ACTIONS,
        prompt::ACTIONS,
        marks::ACTIONS,
        yank::ACTIONS,
        feed::ACTIONS,
        context::ACTIONS,
        insert_path::ACTIONS,
        review::ACTIONS,
        review::REVIEW_ONLY,
        rebuild::ACTIONS,
        ACTIONS,
    ]
    .concat()
}

/// Scan results land in the tree and redraw; a loaded preview shows when it is still the one
/// asked for; search results land in the search; a content search's hits fill the `g/`
/// palette; ranked recent folders fill the open jump picker; outside changes list again each
/// changed folder that shows, redrawing only when a listing changed; the parent exiting or a
/// signal quits; the followed session's news goes to `follow::followed`; a git read of the
/// shown root stamps its statuses on the tree; a finished context send or clear, or a failed
/// paste, updates the footer; a review that reached the agent ends; the review worker's news goes
/// to `review::heard`; the terminal's colours move the grounds and greys, redrawing only
/// when they changed; what Rex answered goes to `look::heard`.
pub fn flow_for_event(app: &mut App, event: AppEvent, fs: &impl Fs) -> Flow {
    match event {
        AppEvent::Scanned(batch) => {
            app.apply_scans(batch);
            Flow::Redraw
        }
        AppEvent::Previewed(done) => app.apply_preview(done),
        AppEvent::Found(found) => search::found(app, found, fs),
        AppEvent::Grepped(grepped) => grep::grepped(app, grepped),
        AppEvent::Changed(changes) => app.hear_watcher(&changes, fs),
        AppEvent::Ranked(ranking) => jump::ranked(app, ranking),
        AppEvent::ParentExited | AppEvent::Terminated => Flow::Quit,
        AppEvent::Followed(followed) => follow::followed(app, followed, fs),
        AppEvent::GitRead(read) => git::refreshed(app, read, fs),
        AppEvent::Context(done) => context::done(app, done),
        AppEvent::Pasted(Pasted {
            kind: PasteKind::Review,
            outcome,
        }) => review::pasted(app, outcome),
        AppEvent::Pasted(Pasted { outcome, .. }) => match outcome {
            Ok(()) => Flow::Continue,
            Err(error) => insert_path::failed(app, error),
        },
        AppEvent::Review(news) => review::heard(app, news),
        AppEvent::TerminalColours(colours) => app.recolour(&colours),
        AppEvent::Rex(news) => look::heard(app, news),
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::fmt::Write;
    use std::path::PathBuf;

    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    use agent_filetree::keymap::KeySequence;
    use agent_filetree::preview::PreviewKind;
    use agent_filetree::search::Syntax;
    use agent_filetree::tree::{GitStatus, ScanState, SortOrder, Totals};

    use super::*;
    use crate::app::help::tests::run_entry;
    use crate::test_fs::{self, MemFs, ROOT};

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    pub(super) fn app_with_config(text: &str) -> App {
        let mut app = App::new(test_fs::fixture(), GlyphSet::Nerd, test_fs::sections(text));
        app.set_version(test_fs::VERSION);
        app
    }

    pub(super) fn app_with_tree(tree: Tree) -> App {
        App::new(tree, GlyphSet::Nerd, test_fs::sections(""))
    }

    pub(super) fn app() -> App {
        app_with_config("")
    }

    /// Types `keys`, written in vim notation, and returns the last key's flow.
    pub(super) fn feed(app: &mut App, keys: &str, fs: &impl Fs) -> Flow {
        let sequence: KeySequence = keys.parse().unwrap();
        sequence
            .events()
            .map(|key| flow_for_input(app, &Event::Key(key), fs))
            .last()
            .unwrap()
    }

    /// The marked rows' indices.
    pub(super) fn marked(app: &App) -> Vec<usize> {
        (0..app.rows().len())
            .filter(|&row| app.marks().contains(&app.tree().path(app.rows()[row].id)))
            .collect()
    }

    /// Whether `folder`, relative to the root or absolute, is open in the tree.
    pub(in crate::app) fn is_open(app: &App, folder: &str) -> bool {
        let id = app.tree().find(&app.root().join(folder)).unwrap();
        app.tree().node(id).is_expanded()
    }

    /// The path of the tree's cursor row, relative to the fixture's root.
    pub(super) fn relative_cursor_path(app: &App) -> PathBuf {
        let path = app.tree().path(app.rows()[app.cursor()].id);
        path.strip_prefix(ROOT).unwrap().to_path_buf()
    }

    /// The state a case checks: the flow, the root's name, the cursor's index and
    /// root-relative path, the offset, the visible row count, whether help shows and a look is
    /// open, where a file shows, whether that is its diff, whether a peek stays open, the search, the launch or the last thing asked of Rex, the mark count, queued paste and
    /// notice when there are any, the feed's state when it shows, with its height once resized,
    /// and whether the details show.
    pub(super) fn summary(app: &App, flow: &Flow) -> String {
        let root = app.root().file_name().unwrap().to_string_lossy();
        let path = app.rows().get(app.cursor()).map_or_default(|row| {
            let path = app.tree().path(row.id);
            path.strip_prefix(app.root()).unwrap().display().to_string()
        });
        let help = if app.is_help_open() { " help" } else { "" };
        let jump = if app.jump().is_some() { " jump" } else { "" };
        let menu = if app.menu().is_some() { " menu" } else { "" };
        let place = match app.preview.mode {
            preview::Mode::Hidden => "",
            preview::Mode::Peek => " peek",
            preview::Mode::Beside { .. } => " beside",
            preview::Mode::Page { .. } => " page",
        };
        let is_diff = app.preview_path().is_some() && app.preview_kind() == PreviewKind::Diff;
        let kind = if is_diff { " diff" } else { "" };
        let keeps = if app.keeps_peek() { " keeps-peek" } else { "" };
        let look = if app.is_look_open() { " look" } else { "" };
        let review = if app.is_reviewing() { " review" } else { "" };
        let search = search_summary(app);
        let launch = launch_summary(app);
        let mut out = format!(
            "{flow:?} {root} cursor={} {path} offset={} rows={}{help}{jump}{menu}{look}{review}{place}{kind}{keeps}{search}{launch}",
            app.cursor(),
            app.offset(),
            app.rows().len(),
        );
        if !app.marks().is_empty() {
            write!(out, " marked={}", app.marks().len()).unwrap();
        }
        if let Some(paste) = &app.paste {
            write!(out, " paste={:?}", paste.text).unwrap();
        }
        if let Some(notice) = app.notice() {
            write!(out, " notice={notice:?}").unwrap();
        }
        if app.is_feed_shown() {
            out.push_str(" feed=shown");
        }
        if let Some(rows) = app.feed.chosen_height() {
            write!(out, ":{rows}").unwrap();
        }
        if app.is_feed_active() {
            out.push_str(" feed-active");
        }
        if app.feed_filter().hides_outside {
            out.push_str(" outside=hidden");
        }
        if app.are_details_shown() {
            out.push_str(" details=shown");
        }

        out
    }

    /// The path and line an editor's float opens.
    pub(super) fn edited(float: &rex::Float) -> (PathBuf, Option<NonZeroUsize>) {
        let (path, options) = float.command[1..].split_last().unwrap();
        let line = options
            .first()
            .map(|line| line.strip_prefix('+').unwrap().parse().unwrap());

        (path.into(), line)
    }

    fn launch_summary(app: &App) -> String {
        let relative = |path: &Path| path.strip_prefix(app.root()).unwrap().display().to_string();
        match app.rex_requests.last() {
            Some(rex::Request::Float(float)) => {
                let (path, line) = edited(float);
                let line = line.map_or_default(|line| format!(":{line}"));
                return format!(" launch=edit {}{line}", relative(&path));
            }
            Some(request) => return format!(" rex={request:?}"),
            None => {}
        }

        app.launch.as_ref().map_or_default(|launch| match launch {
            Launch::Shell { dir } => format!(" launch=shell {}", relative(dir)),
            Launch::DefaultApp { path } => format!(" launch=default-app {}", relative(path)),
            Launch::QuickLook { path } => format!(" launch=quick-look {}", relative(path)),
            Launch::Link { url } => format!(" launch=link {url}"),
        })
    }

    fn search_summary(app: &App) -> String {
        let search = app.search();
        let prompt = search.prompt();
        let mut out = if prompt.is_open() {
            format!(" /{}", prompt.text())
        } else if search.is_active() {
            format!(" search={}", prompt.text())
        } else {
            String::new()
        };
        if prompt.syntax() == Syntax::Regex {
            out.push_str(" regex");
        }
        if let Some(folder) = prompt.folder() {
            let folder = folder.strip_prefix(app.root()).unwrap().display();
            write!(out, " in={folder}").unwrap();
        }
        if search.match_count() > 0 {
            write!(out, " matches={}", search.match_count()).unwrap();
        }

        let grep = app.grep();
        if grep.prompt().is_open() {
            write!(out, " g/{}", grep.prompt().text()).unwrap();
        }
        if let Some(list) = grep.list() {
            write!(out, " list={}", list.hits().len()).unwrap();
        }

        out
    }

    /// (action name, keys typed first to set up, keys under test, expected summary)
    const CASES: &[(&str, &str, &str, &str)] = &[
        (
            "quit",
            "",
            "q",
            "Quit agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "quit",
            "",
            "<C-c>",
            "Quit agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "quit",
            "",
            "<C-x>d",
            "Quit agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "down",
            "",
            "j",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17",
        ),
        (
            "down",
            "",
            "5j",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17",
        ),
        (
            "down",
            "G",
            "j",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "up",
            "G",
            "k",
            "Redraw agent-filetree cursor=15 modified.rs offset=12 rows=17",
        ),
        (
            "up",
            "G",
            "3k",
            "Redraw agent-filetree cursor=13 link-in-root offset=12 rows=17",
        ),
        (
            "up",
            "",
            "k",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "top",
            "G",
            "gg",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "top",
            "G",
            "4gg",
            "Redraw agent-filetree cursor=3 crates/core/CLAUDE.md offset=3 rows=17",
        ),
        (
            "bottom",
            "",
            "G",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "bottom",
            "",
            "7G",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=17",
        ),
        (
            "half_page_down",
            "",
            "<C-d>",
            "Redraw agent-filetree cursor=2 crates/core offset=2 rows=17",
        ),
        (
            "half_page_down",
            "",
            "3<C-d>",
            "Redraw agent-filetree cursor=3 crates/core/CLAUDE.md offset=3 rows=17",
        ),
        (
            "half_page_down",
            "15j",
            "<C-d>",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "half_page_up",
            "G",
            "<C-u>",
            "Redraw agent-filetree cursor=14 link-out offset=10 rows=17",
        ),
        (
            "half_page_up",
            "G",
            "3<C-u>",
            "Redraw agent-filetree cursor=13 link-in-root offset=9 rows=17",
        ),
        (
            "scroll_down",
            "",
            "<C-e>",
            "Redraw agent-filetree cursor=1 crates offset=1 rows=17",
        ),
        (
            "scroll_down",
            "",
            "4<C-e>",
            "Redraw agent-filetree cursor=4 crates/core/lib.rs offset=4 rows=17",
        ),
        (
            "scroll_down",
            "",
            "20<C-e>",
            "Redraw agent-filetree cursor=12 link-broken offset=12 rows=17",
        ),
        (
            "scroll_up",
            "G",
            "<C-y>",
            "Redraw agent-filetree cursor=15 modified.rs offset=11 rows=17",
        ),
        (
            "scroll_up",
            "G",
            "2<C-y>",
            "Redraw agent-filetree cursor=14 link-out offset=10 rows=17",
        ),
        (
            "close_node",
            "j",
            "h",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=13",
        ),
        (
            "close_node",
            "4j",
            "h",
            "Redraw agent-filetree cursor=2 crates/core offset=0 rows=17",
        ),
        (
            "close_node",
            "7j",
            "h",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17",
        ),
        (
            "open",
            "6j",
            "l",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=18",
        ),
        (
            "open_page",
            "6j",
            "<CR>",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=18",
        ),
        (
            "open",
            "7j",
            "l",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 peek",
        ),
        (
            "open",
            "7jl",
            "l",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 page",
        ),
        (
            "open_page",
            "7j",
            "<CR>",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 page",
        ),
        (
            "close_node",
            "7jl",
            "h",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17",
        ),
        (
            "close_node",
            "7jll",
            "h",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 peek",
        ),
        (
            "down",
            "7jll",
            "j",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 page",
        ),
        (
            "navigate_up",
            "",
            "-",
            "Redraw work cursor=1 agent-filetree offset=0 rows=3",
        ),
        // No session shows in this app, so there is no agent to follow.
        (
            "follow_agent",
            "",
            "_",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "menu",
            "G",
            "m",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17 menu",
        ),
        (
            "next_changed",
            "",
            "w",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoAgentFile",
        ),
        (
            "prev_changed",
            "",
            "b",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoAgentFile",
        ),
        (
            "next_sibling",
            "j",
            "}",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=17",
        ),
        (
            "next_sibling",
            "3j",
            "2}",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17",
        ),
        (
            "next_sibling",
            "G",
            "}",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "prev_sibling",
            "6j",
            "{",
            "Redraw agent-filetree cursor=1 crates offset=1 rows=17",
        ),
        (
            "prev_sibling",
            "3j",
            "{",
            "Redraw agent-filetree cursor=2 crates/core offset=0 rows=17",
        ),
        (
            "go_to_agent_file",
            "Gl",
            "f",
            "Redraw agent-filetree cursor=16 README.md offset=12 rows=17",
        ),
        (
            "next_change",
            "",
            "]c",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoAgentFile",
        ),
        (
            "prev_change",
            "",
            "[c",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoAgentFile",
        ),
        (
            "jump",
            "",
            "zi",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 jump",
        ),
        (
            "jump_outside",
            "",
            "go",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoOutsideEdits",
        ),
        (
            "references",
            "",
            "gr",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoNamedLines",
        ),
        (
            "fold_close",
            "4j",
            "zc",
            "Redraw agent-filetree cursor=2 crates/core offset=0 rows=15",
        ),
        (
            "fold_open",
            "6j",
            "zo",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=18",
        ),
        (
            "fold_toggle",
            "6j",
            "za",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=18",
        ),
        (
            "fold_toggle",
            "6jza",
            "za",
            "Redraw agent-filetree cursor=6 docs offset=2 rows=17",
        ),
        (
            "fold_toggle",
            "4j",
            "za",
            "Redraw agent-filetree cursor=2 crates/core offset=0 rows=15",
        ),
        (
            "expand_all",
            "7j",
            "zR",
            "Redraw agent-filetree cursor=8 a-file-name-longer-than-thirty-cells.txt offset=4 rows=18",
        ),
        (
            "collapse_all",
            "4j",
            "zM",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=13",
        ),
        (
            "sort_by_git_status",
            "15j",
            "og",
            "Redraw agent-filetree cursor=7 modified.rs offset=7 rows=17",
        ),
        (
            "sort_by_modified",
            "15j",
            "om",
            "Redraw agent-filetree cursor=8 modified.rs offset=8 rows=17",
        ),
        (
            "sort_by_name",
            "15jom",
            "on",
            "Redraw agent-filetree cursor=15 modified.rs offset=11 rows=17",
        ),
        (
            "toggle_preview",
            "",
            "P",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 keeps-peek",
        ),
        (
            "toggle_preview",
            "P",
            "P",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "toggle_preview",
            "7j",
            "P",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 keeps-peek",
        ),
        (
            "toggle_diff",
            "7j",
            "d",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 page diff",
        ),
        (
            "switch_region",
            "7j<CR>",
            "<Tab>",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17",
        ),
        (
            "switch_region",
            "7j<CR>",
            "<C-w>w",
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17",
        ),
        (
            "switch_region",
            "",
            "<Tab>",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "help",
            "",
            "?",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 help",
        ),
        (
            "help",
            "?",
            "q",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "help",
            "?",
            "<Esc>",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "help",
            "?",
            "j",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 help",
        ),
        (
            "search",
            "",
            "/",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 /",
        ),
        (
            "search_next",
            "",
            "n",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "search_prev",
            "",
            "N",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "search_regex",
            "/",
            "<C-r>",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 / regex",
        ),
        (
            "search_folder",
            "j/",
            "<C-f>",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17 / in=crates",
        ),
        (
            "edit",
            "5j",
            "e",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17 launch=edit crates/Cargo.toml",
        ),
        (
            "review",
            "",
            "r",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 review rex=Locate",
        ),
        (
            "comment",
            "",
            "c",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NothingToCommentOn",
        ),
        (
            "look",
            "5j",
            "<Space>",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17 rex=Locate",
        ),
        (
            "go_to_agent",
            "",
            "ga",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 rex=GoToAgent",
        ),
        (
            "shell",
            "5j",
            "t",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17 launch=shell crates",
        ),
        (
            "default_app",
            "5j",
            "gx",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17 launch=default-app crates/Cargo.toml",
        ),
        (
            "quick_look",
            "5j",
            "gq",
            "Redraw agent-filetree cursor=5 crates/Cargo.toml offset=1 rows=17 launch=quick-look crates/Cargo.toml",
        ),
        (
            "toggle_details",
            "",
            "I",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 details=shown",
        ),
        (
            "toggle_touched",
            "",
            "T",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoAgentFile",
        ),
        (
            "toggle_dotfiles",
            "",
            "H",
            "Redraw agent-filetree cursor=0 crates offset=0 rows=16 notice=Dotfiles(false)",
        ),
        (
            "toggle_dotfiles",
            "H",
            "H",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17 notice=Dotfiles(true)",
        ),
        (
            "grep",
            "",
            "g/",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 g/",
        ),
        (
            "mark",
            "",
            "v",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 marked=1",
        ),
        (
            "mark_range",
            "j",
            "V",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17 marked=1",
        ),
        (
            "extend_down",
            "",
            "J",
            "Redraw agent-filetree cursor=1 crates offset=0 rows=17 marked=2",
        ),
        (
            "extend_up",
            "G",
            "K",
            "Redraw agent-filetree cursor=15 modified.rs offset=12 rows=17 marked=2",
        ),
        (
            "clear_marks",
            "v",
            "<Esc>",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17",
        ),
        (
            "toggle_gitignored",
            "",
            "zg",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=Gitignored(true)",
        ),
        (
            "toggle_auto_collapse",
            "",
            "zA",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=AutoCollapse(true)",
        ),
        (
            "yank_relative",
            "",
            "y",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=Copied(1)",
        ),
        (
            "yank_absolute",
            "",
            "Y",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=Copied(1)",
        ),
        (
            "toggle_feed",
            "",
            "A",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 feed=shown",
        ),
        (
            "feed_taller",
            "A",
            "<C-w>+",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 feed=shown:13",
        ),
        (
            "feed_shorter",
            "A",
            "<C-w>-",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 feed=shown:11",
        ),
        (
            "enter_feed",
            "",
            "<C-w>j",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 feed=shown feed-active",
        ),
        // This app's feed is empty, so there is no line to inspect.
        (
            "inspect",
            "<C-w>j",
            "<Space>",
            "Continue agent-filetree cursor=0 .git offset=0 rows=17 feed=shown feed-active",
        ),
        (
            "hide_outside",
            "<C-w>j",
            "O",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 feed=shown feed-active outside=hidden",
        ),
        (
            "send_context",
            "",
            "a",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoSession",
        ),
        (
            "clear_context",
            "",
            "gc",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NoSession",
        ),
        (
            "insert_path",
            "",
            "@",
            r#"Redraw agent-filetree cursor=0 .git offset=0 rows=17 paste="\u{1b}[200~ @/work/agent-filetree/.git \u{1b}[201~""#,
        ),
        (
            "rebuild",
            "",
            "R",
            "Redraw agent-filetree cursor=0 .git offset=0 rows=17 notice=NotOwnCheckout",
        ),
    ];

    #[test]
    fn every_binding_changes_the_state_it_documents() {
        let fs = test_fs::fixture_fs();
        for &case @ (_, setup, keys, expected) in CASES {
            let mut app = app();
            app.set_viewport(5);
            if !setup.is_empty() {
                feed(&mut app, setup, &fs);
            }

            let flow = feed(&mut app, keys, &fs);

            assert_eq!(summary(&app, &flow), expected, "{case:?}");
        }
    }

    /// `help`'s own tests cover what this skips: counts, which an entry never takes, `help`
    /// itself, and the entries that run only in a prompt or the feed.
    #[test]
    fn running_an_entry_does_what_its_key_does() {
        let fs = test_fs::fixture_fs();
        for &case @ (name, setup, keys, expected) in CASES {
            let mut app = app();
            app.set_viewport(5);
            if !setup.is_empty() {
                feed(&mut app, setup, &fs);
            }
            let in_prompt = app.search().prompt().is_open() || app.grep().prompt().is_open();
            if in_prompt
                || keys.starts_with(|c: char| c.is_ascii_digit())
                || [
                    "help",
                    "search_regex",
                    "search_folder",
                    "inspect",
                    "hide_outside",
                ]
                .contains(&name)
            {
                continue;
            }

            let flow = run_entry(&mut app, name, &fs);

            // Closing the palette redraws even when the action changes nothing.
            let expected = expected
                .strip_prefix("Continue")
                .map_or_else(|| expected.to_owned(), |state| format!("Redraw{state}"));
            assert_eq!(summary(&app, &flow), expected, "{case:?}");
        }
    }

    /// The tests of `review` press the keys that only a review has.
    #[test]
    fn every_action_has_a_case() {
        let is_of_review = |action: &&Action| review::REVIEW_ONLY.contains(action);
        for action in actions().into_iter().filter(|action| !is_of_review(action)) {
            for &key in action.default_keys {
                assert!(
                    CASES
                        .iter()
                        .any(|&(name, _, keys, _)| name == action.name && keys == key),
                    "no case for `{}` on `{key}`",
                    action.name
                );
            }
        }
    }

    #[test]
    fn navigate_up_stops_at_the_filesystem_root() {
        let fs = MemFs {
            dirs: [(PathBuf::from("/"), vec![test_fs::file("a", 1, 1)])].into(),
            ..MemFs::default()
        };
        let tree = Tree::new(Path::new("/"), SortOrder::default(), &fs).unwrap();
        let mut app = App::new(tree, GlyphSet::Nerd, test_fs::sections(""));

        feed(&mut app, "-", &fs);

        assert_eq!(app.root(), Path::new("/"));
        assert_eq!((app.cursor(), app.rows().len()), (0, 1));
    }

    #[test]
    fn expanding_and_re_rooting_queue_new_scans() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "I6jzo", &fs);
        assert!(!app.take_scan_requests().is_empty());

        feed(&mut app, "-", &fs);
        assert!(!app.take_scan_requests().is_empty());
    }

    #[test]
    fn scans_are_queued_only_while_a_column_they_fill_shows() {
        let fs = test_fs::fixture_fs();

        for (columns, keys, is_queued) in [
            (r#"["modified", "git"]"#, "I6jzo", false),
            (r#"["size"]"#, "I6jzo", true),
            (r#"["lines"]"#, "I6jzo", true),
            (r#"["size", "lines"]"#, "6jzo", false),
            (r#"["size", "lines"]"#, "6jzoI", true),
            (r#"["size", "lines"]"#, "II6jzo", false),
        ] {
            let mut app = app_with_config(&format!("[tree]\ncolumns = {columns}\n"));

            feed(&mut app, keys, &fs);

            assert_eq!(
                !app.take_scan_requests().is_empty(),
                is_queued,
                "{columns} {keys}"
            );
        }
    }

    #[test]
    fn a_remapped_key_moves_and_the_old_one_does_not() {
        let mut app = app_with_config("[keymap]\ndown = [\"<C-n>\"]\n");
        app.set_viewport(5);

        feed(&mut app, "j", &MemFs::default());
        assert_eq!(app.cursor(), 0);

        feed(&mut app, "<C-n>", &MemFs::default());
        assert_eq!(app.cursor(), 1);
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        let mut app = app();

        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('q'), KeyModifiers::NONE),
                &MemFs::default()
            ),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('c'), KeyModifiers::CONTROL),
                &MemFs::default()
            ),
            Flow::Quit
        );
        assert!(app.quit_by_user());

        let mut app = super::tests::app();
        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('x'), KeyModifiers::CONTROL),
                &MemFs::default()
            ),
            Flow::Continue
        );
        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('d'), KeyModifiers::NONE),
                &MemFs::default()
            ),
            Flow::Quit
        );
        assert!(app.quit_by_user());
    }

    #[test]
    fn a_remapped_quit_key_quits_and_the_old_one_does_not() {
        let mut app = app_with_config("[keymap]\nquit = [\"x\"]\n");

        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('x'), KeyModifiers::NONE),
                &MemFs::default()
            ),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('q'), KeyModifiers::NONE),
                &MemFs::default()
            ),
            Flow::Continue
        );
    }

    #[test]
    fn resize_redraws() {
        assert_eq!(
            flow_for_input(&mut app(), &Event::Resize(80, 24), &MemFs::default()),
            Flow::Redraw
        );
    }

    #[test]
    fn a_resize_keeps_the_palette_open() {
        let mut app = app();
        feed(&mut app, "?", &MemFs::default());

        let flow = flow_for_input(&mut app, &Event::Resize(80, 24), &MemFs::default());

        assert_eq!(flow, Flow::Redraw);
        assert!(app.is_help_open());
    }

    #[test]
    fn other_keys_and_key_releases_do_nothing() {
        let release = Event::Key(KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
            KeyEventState::NONE,
        ));

        let mut app = app();

        assert_eq!(
            flow_for_input(
                &mut app,
                &press(KeyCode::Char('x'), KeyModifiers::NONE),
                &MemFs::default()
            ),
            Flow::Continue
        );
        assert_eq!(
            flow_for_input(&mut app, &release, &MemFs::default()),
            Flow::Continue
        );
    }

    #[test]
    fn parent_exit_and_termination_quit() {
        let mut app = app();

        let fs = MemFs::default();

        assert_eq!(
            flow_for_event(&mut app, AppEvent::ParentExited, &fs),
            Flow::Quit
        );
        assert_eq!(
            flow_for_event(&mut app, AppEvent::Terminated, &fs),
            Flow::Quit
        );
        assert!(!app.quit_by_user());
    }

    #[test]
    fn scan_results_update_the_tree_and_redraw() {
        let mut app = app();
        let crates = app.tree().find(Path::new("crates")).unwrap();
        let totals = Totals { bytes: 7, lines: 3 };
        let done = ScanDone {
            path: app.root().join("crates"),
            totals: Some(totals),
        };

        let flow = flow_for_event(&mut app, AppEvent::Scanned(vec![done]), &MemFs::default());

        assert_eq!(flow, Flow::Redraw);
        assert_matches!(app.tree().node(crates).scan(), ScanState::Done(t) if *t == totals);
    }

    #[test]
    fn a_connection_change_redraws() {
        let mut app = app();

        assert_eq!(
            flow_for_event(
                &mut app,
                AppEvent::Followed(Followed::Connection(
                    agent_filetree::follow::ConnectionState::NoService
                )),
                &MemFs::default()
            ),
            Flow::Redraw
        );
    }

    /// Fails to list `failing` with `error`; lists everything else from `fs`.
    pub(super) struct FailingFs<'a> {
        pub(super) fs: &'a MemFs,
        pub(super) failing: &'a Path,
        pub(super) error: io::ErrorKind,
    }

    impl Fs for FailingFs<'_> {
        fn read_dir(&self, dir: &Path) -> io::Result<Vec<agent_filetree::tree::DirEntry>> {
            if dir == self.failing {
                return Err(self.error.into());
            }
            self.fs.read_dir(dir)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.fs.canonicalize(path)
        }

        fn read_to_string(&self, path: &Path) -> io::Result<String> {
            self.fs.read_to_string(path)
        }
    }

    /// A file changed in each of `folders`.
    fn changed(folders: &[&str]) -> AppEvent {
        let paths = folders
            .iter()
            .map(|folder| Path::new(folder).join("changed.txt"));
        AppEvent::Changed(Changes {
            paths: paths.collect(),
            ..Changes::default()
        })
    }

    fn shown(app: &App) -> Vec<PathBuf> {
        app.rows()
            .iter()
            .map(|row| app.tree().path(row.id))
            .collect()
    }

    pub(super) fn add(fs: &mut MemFs, dir: &str, entry: agent_filetree::tree::DirEntry) {
        fs.dirs.get_mut(Path::new(dir)).unwrap().push(entry);
    }

    pub(super) fn fixture_app(fs: &MemFs) -> App {
        app_with_tree(Tree::new(Path::new(ROOT), SortOrder::default(), fs).unwrap())
    }

    /// The fixture app with `crates` expanded, and `crates`' absolute path.
    pub(super) fn crates_app(fs: &MemFs) -> (App, String) {
        let mut app = fixture_app(fs);
        app.expand(app.tree().find(Path::new("crates")).unwrap(), fs);
        (app, format!("{ROOT}/crates"))
    }

    #[test]
    fn a_new_app_asks_for_git_once() {
        let mut app = fixture_app(&test_fs::fixture_fs());

        assert_eq!(app.take_git_request(), Some(PathBuf::from(ROOT)));
        assert_eq!(app.take_git_request(), None);
    }

    #[test]
    fn outside_changes_ask_for_git() {
        let fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);
        app.take_git_request();
        let git = AppEvent::Changed(Changes {
            git: true,
            ..Changes::default()
        });

        let rescan_and_folder = AppEvent::Changed(Changes {
            paths: [Path::new(ROOT).join("changed.txt")].into(),
            rescan: true,
            ..Changes::default()
        });

        for event in [git, changed(&[ROOT]), rescan_and_folder] {
            flow_for_event(&mut app, event, &fs);

            assert_eq!(app.take_git_request(), Some(PathBuf::from(ROOT)));
        }
    }

    #[test]
    fn a_change_git_ignores_does_not_ask_for_git() {
        let fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);
        let ignored = ["target", "dev.log"].map(|path| (path.into(), GitStatus::Ignored));
        app.tree.set_git_statuses(ignored.into());
        app.take_git_request();

        for (paths, asks) in [
            (&["target/debug/a.o", "target/debug", "dev.log"][..], false),
            (&["dev.log", "src/main.rs"], true),
            (&["dev.log.1"], true),
            (&[".gitignore"], true),
        ] {
            let paths = paths.iter().map(|path| Path::new(ROOT).join(path));
            let change = AppEvent::Changed(Changes {
                paths: paths.collect(),
                ..Changes::default()
            });

            flow_for_event(&mut app, change, &fs);

            assert_eq!(app.take_git_request().is_some(), asks, "{asks}");
        }
    }

    #[test]
    fn a_rescan_asks_for_git_when_a_listing_git_reads_changed() {
        let rescan = || {
            AppEvent::Changed(Changes {
                rescan: true,
                ..Changes::default()
            })
        };

        for (status, asks) in [(GitStatus::Ignored, false), (GitStatus::Modified, true)] {
            let mut fs = test_fs::fixture_fs();
            let (mut app, crates) = crates_app(&fs);
            app.tree
                .set_git_statuses([("crates".into(), status)].into());
            app.take_git_request();
            add(&mut fs, &crates, test_fs::file("new.txt", 1, 1));

            flow_for_event(&mut app, rescan(), &fs);

            assert_eq!(app.take_git_request().is_some(), asks, "{status:?}");
        }
    }

    #[test]
    fn a_periodic_rescan_that_finds_nothing_neither_redraws_nor_asks_for_git() {
        let fs = test_fs::fixture_fs();
        let (mut app, _) = crates_app(&fs);
        app.take_git_request();
        let rescan = AppEvent::Changed(Changes {
            rescan: true,
            ..Changes::default()
        });

        let flow = flow_for_event(&mut app, rescan, &fs);

        assert_eq!(flow, Flow::Continue);
        assert_eq!(app.take_git_request(), None);
    }

    #[test]
    fn outside_changes_list_a_shown_folder_again() {
        let mut fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);
        add(&mut fs, ROOT, test_fs::file("new.txt", 1, 1));

        let flow = flow_for_event(&mut app, changed(&[ROOT]), &fs);

        assert_eq!(flow, Flow::Redraw);
        assert!(shown(&app).contains(&Path::new(ROOT).join("new.txt")));
    }

    #[test]
    fn outside_changes_below_a_collapsed_folder_change_nothing() {
        let mut fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);
        let before = shown(&app);
        let crates = format!("{ROOT}/crates");
        add(&mut fs, &crates, test_fs::file("new.txt", 1, 1));

        let flow = flow_for_event(&mut app, changed(&[&crates]), &fs);

        assert_eq!(flow, Flow::Continue);
        assert_eq!(shown(&app), before);
    }

    #[test]
    fn a_changed_folder_that_fails_to_list_keeps_its_rows() {
        for error in [io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied] {
            let mut fs = test_fs::fixture_fs();
            let (mut app, crates) = crates_app(&fs);
            let before = shown(&app);
            add(&mut fs, ROOT, test_fs::file("new.txt", 1, 1));
            let failing = FailingFs {
                fs: &fs,
                failing: Path::new(&crates),
                error,
            };

            let alone = flow_for_event(&mut app, changed(&[&crates]), &failing);
            assert_eq!(alone, Flow::Continue, "{error}");
            assert_eq!(shown(&app), before, "{error}");

            let batch = flow_for_event(&mut app, changed(&[&crates, ROOT]), &failing);
            assert_eq!(batch, Flow::Redraw, "{error}");
            let rows = shown(&app);
            assert!(rows.contains(&Path::new(ROOT).join("new.txt")), "{error}");
            assert!(
                rows.contains(&Path::new(&crates).join("Cargo.toml")),
                "{error}"
            );
        }
    }

    #[test]
    fn an_unchanged_listing_does_not_redraw() {
        let fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);

        assert_eq!(
            flow_for_event(&mut app, changed(&[ROOT]), &fs),
            Flow::Continue
        );
    }

    #[test]
    fn a_rescan_lists_every_shown_folder_again() {
        let mut fs = test_fs::fixture_fs();
        let (mut app, crates) = crates_app(&fs);
        add(&mut fs, ROOT, test_fs::file("new-root.txt", 1, 1));
        add(&mut fs, &crates, test_fs::file("new-crate.txt", 1, 1));
        app.take_git_request();

        let rescan = AppEvent::Changed(Changes {
            rescan: true,
            ..Changes::default()
        });
        flow_for_event(&mut app, rescan, &fs);

        let rows = shown(&app);
        assert!(rows.contains(&Path::new(ROOT).join("new-root.txt")));
        assert!(rows.contains(&Path::new(&crates).join("new-crate.txt")));
        assert_eq!(app.take_git_request(), Some(PathBuf::from(ROOT)));
    }

    #[test]
    fn gaining_focus_asks_for_the_colours_once() {
        let fs = MemFs::default();
        let mut app = app();

        let unasked = flow_for_input(&mut app, &Event::FocusGained, &fs);
        assert_eq!(unasked, Flow::Continue);
        assert!(!app.take_colour_request());

        app.reread_colours_on_focus();
        assert!(!app.take_colour_request());

        for _ in 0..2 {
            let asked = flow_for_input(&mut app, &Event::FocusGained, &fs);
            assert_eq!(asked, Flow::Continue);
            assert!(app.take_colour_request());
            assert!(!app.take_colour_request());
        }
    }

    #[test]
    fn new_colours_move_the_band_and_redraw_once() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        let colours = TerminalColours {
            foreground: [0xf8, 0xf8, 0xf2],
            background: [0x0b, 0x0d, 0x0f],
            slots: [[0x80; 3]; 16],
        };

        let first = flow_for_event(&mut app, AppEvent::TerminalColours(colours), &fs);
        assert_eq!(first, Flow::Redraw);
        assert_eq!(app.shades(), Shades::new(&colours));

        let again = flow_for_event(&mut app, AppEvent::TerminalColours(colours), &fs);
        assert_eq!(again, Flow::Continue);
    }

    #[test]
    fn a_palette_override_stays_in_the_band_through_new_colours() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config("[theme.palette]\ncyan = \"#8be9fd\"\n");

        for (foreground, background) in [([0xf8; 3], [0x0b; 3]), ([0x1f; 3], [0xf7; 3])] {
            let colours = TerminalColours {
                foreground,
                background,
                slots: [[0x80; 3]; 16],
            };
            let mut overridden = colours;
            overridden.slots[6] = [0x8b, 0xe9, 0xfd];

            let flow = flow_for_event(&mut app, AppEvent::TerminalColours(colours), &fs);

            assert_eq!(flow, Flow::Redraw);
            assert_eq!(app.shades(), Shades::new(&overridden));
        }
    }

    #[test]
    fn the_cursor_moves_up_when_its_file_goes() {
        let mut fs = test_fs::fixture_fs();
        let mut app = fixture_app(&fs);
        let crates = format!("{ROOT}/crates");
        let folder = app.tree().find(Path::new("crates")).unwrap();
        app.expand(folder, &fs);
        app.refresh_rows(Cause::User(app.tree().find(Path::new("crates/Cargo.toml"))));
        fs.dirs
            .get_mut(Path::new(&crates))
            .unwrap()
            .retain(|entry| entry.name != "Cargo.toml");

        flow_for_event(&mut app, changed(&[&crates]), &fs);

        assert_eq!(app.rows()[app.cursor()].id, folder);
    }
}

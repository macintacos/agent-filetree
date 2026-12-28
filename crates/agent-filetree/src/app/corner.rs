//! What the agent is doing, for the footer's corner to tell, and when that next changes by itself.

use std::time::{Duration, SystemTime};

use agent_filetree::follow::ConnectionState;
use agent_filetree::opencode::TESTED_VERSION;
use agent_filetree_core::{Agent, Family, FeedLine, Kind, Outcome};

use super::shimmer::age_at;
use super::{App, signs};

const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);

/// How long a call runs before the corner says for how long.
pub const LONG_CALL: Duration = Duration::from_secs(2);
/// The most calls whose signs the corner shows.
const RECENT_CALLS: usize = 4;
/// How long the corner names a failed call that others follow.
const FAILURE_FOR: Duration = Duration::from_secs(5);
/// The shortest time the corner names a call for, so the words can be read.
const NAMED_FOR: Duration = Duration::from_millis(1_500);
/// How long after its last call the agent still counts as working, so the corner holds steady
/// between quick calls.
const WORKING_FOR: Duration = Duration::from_secs(10);

/// What the agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState<'a> {
    /// It has no session open to follow.
    Waiting(Agent),
    Exited(Agent),
    /// `OpenCode`'s service is not running.
    ServiceDown,
    /// The stream from `OpenCode`'s service broke.
    Reconnecting,
    /// This command or MCP tool runs, or just ended.
    Running(&'a FeedLine),
    Working,
    /// This call failed just now, or is the agent's last.
    Stopped(&'a FeedLine),
    /// It is followed and has made no call yet.
    Ready {
        agent: Agent,
        /// Its version, when the companion was not tested with it.
        untested: Option<&'a str>,
    },
    /// Its turn ended after it changed this many files, and the user has not acted since.
    Finished {
        changed: usize,
    },
    Idle,
}

/// A call the corner names.
#[derive(Debug)]
pub(super) struct Named {
    call_id: String,
    /// Whether the corner says what went wrong with it, not how long it has run.
    is_failure: bool,
    /// When the corner began to say so.
    since: SystemTime,
}

impl App {
    pub fn agent_state(&self, now: SystemTime) -> AgentState<'_> {
        if let Some(gone) = self.gone() {
            return gone;
        }
        let Some(family) = self.shown_family().filter(|family| !family.feed.is_empty()) else {
            return self.ready().unwrap_or(AgentState::Idle);
        };

        let is_running = running(family).next().is_some();
        let named = self
            .held(family, now)
            .or_else(|| self.newest_to_name(family, now))
            .or_else(|| self.last_failure(family).filter(|_| !is_running));

        if let Some(line) = named {
            if is_failure(line) {
                AgentState::Stopped(line)
            } else {
                AgentState::Running(line)
            }
        } else if is_running || settles_in(family, now).is_some() {
            AgentState::Working
        } else if let Some(changed) = self.changed_last_turn() {
            AgentState::Finished { changed }
        } else {
            AgentState::Idle
        }
    }

    /// The newest calls of a turn that has not ended, oldest first but for the one the corner names,
    /// which is last.
    pub fn recent_calls(&self, now: SystemTime) -> Vec<&FeedLine> {
        let named = match self.agent_state(now) {
            AgentState::Running(line) => Some(line),
            AgentState::Working | AgentState::Idle => None,
            _ => return Vec::new(),
        };
        let Some(family) = self.shown_family() else {
            return Vec::new();
        };

        let turn_start = family.last_turn_end();
        let is_named = |line: &FeedLine| named.is_some_and(|named| named.call_id == line.call_id);
        let newest_first = self
            .feed_filter()
            .shown_lines(&family.feed)
            .rev()
            .map(|(_, line)| line)
            .filter(|line| turn_start.is_none_or(|start| line.started_at > start))
            .filter(|line| !is_named(line));
        let mut recent: Vec<&FeedLine> = named
            .into_iter()
            .chain(newest_first)
            .take(RECENT_CALLS)
            .collect();
        recent.reverse();

        recent
    }

    /// Records which call the corner names at `now`, which it then does for [`NAMED_FOR`].
    pub(super) fn note_named(&mut self, now: SystemTime) {
        let (AgentState::Running(line) | AgentState::Stopped(line)) = self.agent_state(now) else {
            self.named = None;
            return;
        };

        let is_failure = is_failure(line);
        let is_same = self
            .named
            .as_ref()
            .is_some_and(|named| named.call_id == line.call_id && named.is_failure == is_failure);
        if !is_same {
            self.named = Some(Named {
                call_id: line.call_id.clone(),
                is_failure,
                since: now,
            });
        }
    }

    /// The call the corner has not named for [`NAMED_FOR`] yet, unless the feed has shown its end.
    fn held<'a>(&self, family: &'a Family, now: SystemTime) -> Option<&'a FeedLine> {
        let named = self.named.as_ref()?;
        named.left(now)?;

        family
            .feed
            .iter()
            .find(|line| line.call_id == named.call_id)
            .filter(|line| line.outcome == Outcome::InProgress || !self.has_shown(line))
    }

    /// The call that last gave cause to name it at `now`: a command or an MCP tool that runs, or a
    /// call that failed within [`FAILURE_FOR`], unless the feed has shown it.
    fn newest_to_name<'a>(&self, family: &'a Family, now: SystemTime) -> Option<&'a FeedLine> {
        let failed = family
            .feed
            .iter()
            .filter(|line| is_failure(line) && !self.has_shown(line))
            .map(|line| (age_at(line.at, now), line))
            .filter(|&(age, _)| age < FAILURE_FOR);
        let running = running(family)
            .filter(|line| has_name(line))
            .map(|line| (age_at(line.started_at, now), line));

        failed
            .chain(running)
            .min_by_key(|&(age, _)| age)
            .map(|(_, line)| line)
    }

    /// Why no agent can be heard; `None` while one can.
    fn gone(&self) -> Option<AgentState<'_>> {
        if let Some(agent) = self.exited {
            return Some(AgentState::Exited(agent));
        }

        match self.connection.as_ref()? {
            ConnectionState::NoSessionFile if self.session.is_none() => {
                Some(AgentState::Waiting(Agent::ClaudeCode))
            }
            ConnectionState::NoService => Some(AgentState::ServiceDown),
            ConnectionState::Reconnecting => Some(AgentState::Reconnecting),
            ConnectionState::Connected { .. }
            | ConnectionState::Tailing
            | ConnectionState::NoSessionFile => None,
        }
    }

    fn ready(&self) -> Option<AgentState<'_>> {
        let (agent, untested) = match self.connection.as_ref()? {
            ConnectionState::Connected { version } => (
                Agent::Opencode,
                Some(version.as_str()).filter(|&version| version != TESTED_VERSION),
            ),
            ConnectionState::Tailing | ConnectionState::NoSessionFile => (Agent::ClaudeCode, None),
            ConnectionState::NoService | ConnectionState::Reconnecting => return None,
        };

        Some(AgentState::Ready { agent, untested })
    }

    /// The family's last call when it failed, unless the feed has shown it.
    fn last_failure<'a>(&self, family: &'a Family) -> Option<&'a FeedLine> {
        family
            .feed
            .iter()
            .max_by_key(|line| line.at)
            .filter(|line| is_failure(line) && !self.has_shown(line))
    }

    /// How long until what the corner or the open feed says changes without an event: a call's
    /// seconds, the end of a name's time or of the agent's work, or a line's age. `None` while
    /// nothing waits.
    pub(super) fn next_agent_change(&self, now: SystemTime) -> Option<Duration> {
        let family = self.shown_family()?;
        let ages = self.is_feed_shown().then(|| next_age_change(family, now));
        let seconds = running(family)
            .filter(|line| has_name(line))
            .map(|line| {
                let age = age_at(line.started_at, now);
                time_left(LONG_CALL, age).unwrap_or_else(|| next_count(age))
            })
            .min();

        let failures = family
            .feed
            .iter()
            .filter(|line| is_failure(line))
            .filter_map(|line| time_left(FAILURE_FOR, age_at(line.at, now)))
            .min();
        let held = self.named.as_ref().and_then(|named| named.left(now));

        [
            ages.flatten(),
            seconds,
            failures,
            held,
            settles_in(family, now),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

impl Named {
    /// How long the corner still has to name it; `None` once it has long enough.
    fn left(&self, now: SystemTime) -> Option<Duration> {
        let age = now.duration_since(self.since).unwrap_or_default();
        time_left(NAMED_FOR, age)
    }
}

/// What is left of `whole` at `age`; `None` once nothing is.
fn time_left(whole: Duration, age: Duration) -> Option<Duration> {
    whole.checked_sub(age).filter(|left| !left.is_zero())
}

/// Whether the corner has a name for what `line`'s call runs: a command, or an MCP server's tool.
fn has_name(line: &FeedLine) -> bool {
    !line.commands.is_empty()
        || line.kind == Kind::Other && signs::server_and_tool(&line.tool).is_some()
}

fn running(family: &Family) -> impl Iterator<Item = &FeedLine> {
    family
        .feed
        .iter()
        .filter(|line| line.outcome == Outcome::InProgress)
}

/// How long an agent between calls still counts as working; `None` once it does not, or while a
/// call runs.
fn settles_in(family: &Family, now: SystemTime) -> Option<Duration> {
    if running(family).next().is_some() {
        return None;
    }

    let last_call = family.feed.iter().map(|line| line.at).max()?;
    if family.last_turn_end().is_some_and(|end| end >= last_call) {
        return None;
    }

    time_left(WORKING_FOR, age_at(last_call, now))
}

/// How long until the age of a line in the feed changes: the seconds of a running call, or the
/// minutes of the newest line, which every other line's follow within a minute.
fn next_age_change(family: &Family, now: SystemTime) -> Option<Duration> {
    let running = running(family).map(|line| next_count(age_at(line.started_at, now)));
    let newest = family
        .feed
        .iter()
        .map(|line| age_at(line.started_at, now))
        .min()
        .filter(|&age| age < HOUR)
        .map(|age| until_next(MINUTE, age));

    running.chain(newest).min()
}

/// How long until an age counted by the second, then the minute, then the hour goes up.
pub(super) fn next_count(age: Duration) -> Duration {
    let unit = if age < MINUTE {
        Duration::from_secs(1)
    } else if age < HOUR {
        MINUTE
    } else {
        HOUR
    };

    until_next(unit, age)
}

/// How long until `age` reaches its next multiple of `unit`.
fn until_next(unit: Duration, age: Duration) -> Duration {
    let past = age.as_nanos() % unit.as_nanos();
    unit.saturating_sub(Duration::from_nanos(u64::try_from(past).unwrap_or(0)))
}

fn is_failure(line: &FeedLine) -> bool {
    matches!(line.outcome, Outcome::Failed { .. })
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree_core::{Activity, Phase};
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };

    use super::*;
    use crate::app::shimmer::tests::ended_edit_of;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, Flow, flow_for_event};
    use crate::test_fs::{self, NOW_MS};

    fn follow(app: &mut App, followed: Followed) {
        flow_for_event(app, AppEvent::Followed(followed), &test_fs::fixture_fs());
    }

    /// An app that follows a session after `events`.
    fn after(events: impl IntoIterator<Item = Followed>) -> App {
        let mut app = app();
        follow(&mut app, test_fs::shows("ses_a", test_fs::ROOT));
        for event in events {
            follow(&mut app, event);
        }
        app
    }

    /// Call `id` at `ms` after `NOW_MS`; a shell call when `kind` is, running `cargo test`.
    fn call(id: &str, kind: Kind, phase: Phase, ms: u64) -> Followed {
        let commands = match kind {
            Kind::Shell => vec!["cargo test".into()],
            _ => Vec::new(),
        };
        Followed::Activity(vec![Activity {
            commands,
            at: NOW_MS + ms,
            ..test_fs::activity(id, kind, phase)
        }])
    }

    fn edited(file: &str, ms: u64) -> Followed {
        Followed::Activity(vec![Activity {
            call_id: format!("{file} {ms}"),
            ..ended_edit_of(file, NOW_MS + ms)
        }])
    }

    fn turn_end(ms: u64) -> Followed {
        Followed::TurnEnds {
            root: "ses_a".into(),
            ats: vec![NOW_MS + ms],
        }
    }

    fn at(ms: u64) -> SystemTime {
        test_fs::now() + Duration::from_millis(ms)
    }

    /// The state `ms` after `NOW_MS`, its line by its call id.
    fn state(app: &App, ms: u64) -> String {
        match app.agent_state(at(ms)) {
            AgentState::Running(line) => format!("running {}", line.call_id),
            AgentState::Stopped(line) => format!("stopped {}", line.call_id),
            AgentState::Finished { changed } => format!("changed {changed}"),
            other => format!("{other:?}").to_lowercase(),
        }
    }

    #[test]
    fn a_command_or_a_tool_with_a_sign_is_named_as_long_as_it_runs() {
        let tool = |tool: &str| {
            Followed::Activity(vec![Activity {
                tool: tool.into(),
                at: NOW_MS,
                ..test_fs::activity("1", Kind::Other, Phase::Started)
            }])
        };
        for (started, named) in [
            (call("1", Kind::Shell, Phase::Started, 0), true),
            (tool("mcp__codegraph__codegraph_explore"), true),
            (tool("AskUserQuestion"), false),
            (call("1", Kind::Read, Phase::Started, 0), false),
        ] {
            let message = format!("{started:?}");
            let app = after([started]);
            let expected = if named { "running 1" } else { "working" };

            assert_eq!(state(&app, 0), expected, "{message}");
            assert_eq!(state(&app, 100_000), expected, "{message}");
        }
    }

    #[test]
    fn the_last_four_calls_of_the_turn_are_recent_with_the_named_one_last() {
        let read = |id, ms| call(id, Kind::Read, Phase::Succeeded, ms);
        let app = after([
            read("0", 0),
            turn_end(10),
            read("1", 20),
            read("2", 30),
            call("3", Kind::Shell, Phase::Started, 40),
            read("4", 50),
            read("5", 60),
        ]);
        let ids = |app: &App, ms| -> Vec<String> {
            let calls = app.recent_calls(at(ms));
            calls.iter().map(|line| line.call_id.clone()).collect()
        };
        assert_eq!(ids(&app, 100), ["2", "4", "5", "3"]);

        let mut next_turn = after([read("0", 0), turn_end(10), read("1", 20)]);
        for ms in [100, 60_000] {
            assert_eq!(ids(&next_turn, ms), ["1"], "{ms}");
        }
        follow(&mut next_turn, turn_end(30));
        assert_eq!(ids(&next_turn, 100), [] as [&str; 0]);
    }

    #[test]
    fn the_newest_running_command_is_named() {
        let app = after([
            call("1", Kind::Shell, Phase::Started, 0),
            call("2", Kind::Shell, Phase::Started, 3_000),
            call("3", Kind::Read, Phase::Started, 3_500),
        ]);

        assert_eq!(state(&app, 4_000), "running 2");
    }

    #[test]
    fn the_agent_works_until_its_turn_ends_or_ten_seconds_pass() {
        let read = || call("1", Kind::Read, Phase::Succeeded, 0);
        let going = after([read()]);
        let ended = after([read(), turn_end(500)]);
        let next_turn = after([
            read(),
            turn_end(500),
            call("2", Kind::Read, Phase::Succeeded, 700),
        ]);

        assert_eq!(state(&going, 9_999), "working");
        assert_eq!(state(&going, 10_000), "idle");
        assert_eq!(state(&ended, 1_000), "idle");
        assert_eq!(state(&next_turn, 1_000), "working");
    }

    #[test]
    fn a_failure_shows_for_five_seconds_and_on_while_it_is_the_last_call() {
        let failed = || call("1", Kind::Shell, Phase::Failed, 0);
        let last = after([failed()]);
        let ended = after([failed(), turn_end(500)]);
        let recovered = after([failed(), call("2", Kind::Read, Phase::Succeeded, 700)]);
        let reading = after([failed(), call("2", Kind::Read, Phase::Started, 700)]);
        let read_beside = after([call("2", Kind::Read, Phase::Started, 0), failed()]);

        for ms in [0, 5_000, 9_999, 10_000, 600_000] {
            assert_eq!(state(&last, ms), "stopped 1", "{ms}");
        }
        assert_eq!(state(&ended, 1_000), "stopped 1");
        for (ms, after_a_read, during_one) in [
            (4_999, "stopped 1", "stopped 1"),
            (5_000, "working", "working"),
            (20_000, "idle", "working"),
        ] {
            assert_eq!(state(&recovered, ms), after_a_read, "{ms}");
            assert_eq!(state(&reading, ms), during_one, "{ms}");
            assert_eq!(state(&read_beside, ms), during_one, "{ms}");
        }
    }

    #[test]
    fn a_failure_gives_way_to_a_command_that_starts_after_it() {
        let failed_at = |ms| call("1", Kind::Shell, Phase::Failed, ms);
        let next = after([failed_at(0), call("2", Kind::Shell, Phase::Started, 1_000)]);
        let beside = after([call("2", Kind::Shell, Phase::Started, 0), failed_at(2_500)]);

        assert_eq!(state(&next, 1_000), "running 2");
        assert_eq!(state(&beside, 7_499), "stopped 1");
        assert_eq!(state(&beside, 7_500), "running 2");
    }

    #[test]
    fn a_calls_words_stay_a_second_and_a_half_once_they_show() {
        let ran = |id, phase, ms| call(id, Kind::Shell, phase, ms);
        for (first, shown_at, then, last_ms, held, next) in [
            (
                vec![ran("1", Phase::Started, 0)],
                2_000,
                ran("1", Phase::Succeeded, 2_400),
                3_499,
                "running 1",
                "working",
            ),
            (
                vec![ran("1", Phase::Failed, 1_900)],
                1_900,
                ran("2", Phase::Started, 1_950),
                3_399,
                "stopped 1",
                "running 2",
            ),
        ] {
            let mut app = after(first);
            app.advance(at(shown_at), &test_fs::fixture_fs());
            follow(&mut app, then);

            for ms in [shown_at + 500, last_ms] {
                app.advance(at(ms), &test_fs::fixture_fs());
                assert_eq!(state(&app, ms), held, "{ms}");
            }
            assert_eq!(
                app.next_wake(at(last_ms)),
                Some(Duration::from_millis(1)),
                "{held}"
            );
            assert_eq!(state(&app, last_ms + 1), next);
        }
    }

    #[test]
    fn a_commands_failure_takes_the_place_of_its_time_at_once_and_stays_as_long() {
        let mut app = after([call("1", Kind::Shell, Phase::Started, 0)]);
        app.advance(at(2_000), &test_fs::fixture_fs());

        follow(&mut app, call("1", Kind::Shell, Phase::Failed, 2_100));
        app.advance(at(2_100), &test_fs::fixture_fs());
        follow(&mut app, call("2", Kind::Shell, Phase::Started, 2_200));

        assert_eq!(state(&app, 2_100), "stopped 1");
        assert_eq!(state(&app, 3_599), "stopped 1");
        assert_eq!(state(&app, 3_600), "running 2");
    }

    /// A turn that edits one file, then one that edits two more, one of them twice.
    fn two_turns() -> Vec<Followed> {
        vec![
            edited("modified.rs", 0),
            turn_end(100),
            edited("README.md", 1_000),
            edited("docs/config.md", 1_100),
            edited("README.md", 1_200),
            edited("/elsewhere/notes.md", 1_300),
            call("read", Kind::Read, Phase::Succeeded, 1_400),
        ]
    }

    #[test]
    fn a_turns_end_leaves_how_many_files_it_changed_until_the_next_turns_first_call() {
        let mut app = after(two_turns());
        assert_eq!(state(&app, 20_000), "idle");

        follow(&mut app, turn_end(1_500));
        assert_eq!(state(&app, 1_600), "changed 2");
        assert_eq!(state(&app, 600_000), "changed 2");

        follow(
            &mut app,
            call("next", Kind::Read, Phase::Succeeded, 700_000),
        );
        assert_eq!(state(&app, 700_100), "working");
        assert_eq!(state(&app, 800_000), "idle");

        follow(&mut app, turn_end(800_000));
        assert_eq!(state(&app, 800_100), "idle");
    }

    #[test]
    fn a_turns_trouble_is_told_before_the_files_it_changed() {
        let mut app = after(two_turns());
        follow(&mut app, call("1", Kind::Shell, Phase::Failed, 1_450));
        follow(&mut app, turn_end(1_500));

        assert_eq!(state(&app, 60_000), "stopped 1");
    }

    #[test]
    fn a_key_or_a_click_after_the_turn_ends_the_word_of_its_files() {
        let mouse = |kind| {
            Event::Mouse(MouseEvent {
                kind,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            })
        };
        let key = || Event::Key(KeyEvent::from(KeyCode::Char('j')));
        for (input, ms, expected) in [
            (key(), 1_400, "changed 2"),
            (key(), 1_600, "idle"),
            (mouse(MouseEventKind::Up(MouseButton::Left)), 1_600, "idle"),
            // Its words are still there to be clicked.
            (
                mouse(MouseEventKind::Down(MouseButton::Left)),
                1_600,
                "changed 2",
            ),
            (mouse(MouseEventKind::ScrollDown), 1_600, "changed 2"),
            (mouse(MouseEventKind::Moved), 1_600, "changed 2"),
        ] {
            let mut app = after(two_turns());
            follow(&mut app, turn_end(1_500));

            let flow = app.note_input(&input, at(ms));

            assert_eq!(state(&app, 2_000), expected, "{input:?} at {ms}");
            assert_eq!(
                flow == Flow::Redraw,
                expected == "idle",
                "{input:?} at {ms}"
            );
        }
    }

    #[test]
    fn a_denied_call_is_not_told() {
        let refused = Activity {
            reason: Some("Permission denied: edit".into()),
            at: NOW_MS,
            ..test_fs::activity("1", Kind::Write, Phase::Denied)
        };
        let app = after([Followed::Activity(vec![refused])]);

        assert_eq!(state(&app, 200_000), "idle");
    }

    #[test]
    fn an_opened_feed_has_shown_the_trouble_so_far() {
        let mut app = after([call("1", Kind::Shell, Phase::Failed, 0)]);
        app.advance(at(0), &test_fs::fixture_fs());

        feed(&mut app, "AA", &test_fs::fixture_fs());
        assert_eq!(state(&app, 100), "working");
        assert_eq!(state(&app, 20_000), "idle");

        follow(&mut app, call("2", Kind::Shell, Phase::Failed, 30_000));
        assert_eq!(state(&app, 50_000), "stopped 2");
    }

    #[test]
    fn without_a_call_the_state_says_who_is_followed_or_why_no_one_is() {
        let home = || {
            let mut target = test_fs::shows("ses_a", test_fs::ROOT);
            if let Followed::Target(target) = &mut target {
                target.session = None;
            }
            target
        };
        let connected = |version: &str| {
            Followed::Connection(ConnectionState::Connected {
                version: version.into(),
            })
        };
        let ready = |agent, untested| AgentState::Ready { agent, untested };

        for (events, expected) in [
            (vec![], AgentState::Idle),
            (
                vec![home(), Followed::Connection(ConnectionState::NoSessionFile)],
                AgentState::Waiting(Agent::ClaudeCode),
            ),
            (
                vec![Followed::Connection(ConnectionState::NoSessionFile)],
                ready(Agent::ClaudeCode, None),
            ),
            (
                vec![Followed::Connection(ConnectionState::Tailing)],
                ready(Agent::ClaudeCode, None),
            ),
            (
                vec![connected(TESTED_VERSION)],
                ready(Agent::Opencode, None),
            ),
            (
                vec![connected("0.0.1")],
                ready(Agent::Opencode, Some("0.0.1")),
            ),
            (
                vec![Followed::Connection(ConnectionState::NoService)],
                AgentState::ServiceDown,
            ),
            (
                vec![Followed::Connection(ConnectionState::Reconnecting)],
                AgentState::Reconnecting,
            ),
        ] {
            let app = after(events);

            assert_eq!(app.agent_state(at(0)), expected);
        }
    }

    #[test]
    fn an_exited_agent_is_told_until_another_session_shows() {
        let mut app = after([
            call("1", Kind::Shell, Phase::Started, 0),
            Followed::Connection(ConnectionState::Tailing),
            Followed::Exited(Agent::ClaudeCode),
            Followed::Connection(ConnectionState::NoSessionFile),
        ]);
        assert_eq!(
            app.agent_state(at(5_000)),
            AgentState::Exited(Agent::ClaudeCode)
        );

        follow(&mut app, test_fs::shows("ses_b", test_fs::ROOT));
        assert_eq!(
            app.agent_state(at(5_000)),
            AgentState::Ready {
                agent: Agent::ClaudeCode,
                untested: None
            }
        );
    }

    #[test]
    fn the_loop_wakes_when_what_the_corner_says_changes() {
        let started = || call("1", Kind::Shell, Phase::Started, 0);
        let read = || call("1", Kind::Read, Phase::Succeeded, 0);
        for (event, ms, wake_ms) in [
            // Timed from two seconds, then counted by the second, the minute and the hour.
            (started(), 500, Some(1_500)),
            (started(), 2_000, Some(1_000)),
            (started(), 14_300, Some(700)),
            (started(), 61_000, Some(59_000)),
            (started(), 3_600_000, Some(3_600_000)),
            // Told for five seconds.
            (call("1", Kind::Shell, Phase::Failed, 0), 1_000, Some(4_000)),
            // Working for ten seconds after its last call.
            (read(), 4_000, Some(6_000)),
            (read(), 10_000, None),
            (call("1", Kind::Read, Phase::Started, 0), 4_000, None),
        ] {
            let app = after([event]);

            let wake = app.next_wake(at(ms));

            assert_eq!(wake, wake_ms.map(Duration::from_millis), "at {ms}");
        }
    }

    #[test]
    fn the_loop_wakes_for_the_ages_an_open_feed_shows() {
        let read = || call("1", Kind::Read, Phase::Succeeded, 0);
        for (event, ms, wake_ms) in [
            (call("1", Kind::Read, Phase::Started, 0), 4_200, Some(800)),
            (read(), 20_000, Some(40_000)),
            (read(), 60_000, Some(60_000)),
            (read(), 3_600_000, None),
        ] {
            let mut app = after([event]);
            feed(&mut app, "A", &test_fs::fixture_fs());

            let wake = app.next_wake(at(ms));

            assert_eq!(wake, wake_ms.map(Duration::from_millis), "at {ms}");
        }
    }
}

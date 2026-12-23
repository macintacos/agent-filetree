//! What the agent is doing, for the footer's corner to tell, and when that next changes by itself.

use std::time::{Duration, SystemTime};

use agent_filetree::follow::ConnectionState;
use agent_filetree::guards::decide::guarded_path;
use agent_filetree::opencode::TESTED_VERSION;
use agent_filetree_core::{Agent, Family, FeedLine, Outcome};

use super::App;
use super::shimmer::age_at;

const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);

/// How long a command runs before the corner names it.
const LONG_COMMAND: Duration = Duration::from_secs(2);
/// How long after its last call the agent still counts as working, so the corner holds steady
/// between quick calls.
const WORKING_FOR: Duration = Duration::from_secs(10);
/// How long after a denial a new call is taken as a new turn's, for an agent that reports no turn
/// ends.
const NEW_TURN: Duration = MINUTE;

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
    /// A guard kept it from this edit.
    Guarded(&'a FeedLine),
    /// This command has run for [`LONG_COMMAND`] or longer.
    Running(&'a FeedLine),
    Working,
    /// Its last call is this failed one.
    Stopped(&'a FeedLine),
    /// It is followed and has made no call yet.
    Ready {
        agent: Agent,
        /// Its version, when the companion was not tested with it.
        untested: Option<&'a str>,
    },
    Idle,
}

impl App {
    pub fn agent_state(&self, now: SystemTime) -> AgentState<'_> {
        if let Some(gone) = self.gone() {
            return gone;
        }
        let Some(family) = self.shown_family().filter(|family| !family.feed.is_empty()) else {
            return self.ready().unwrap_or(AgentState::Idle);
        };

        if let Some(line) = self.guard_denial(family) {
            AgentState::Guarded(line)
        } else if let Some(line) = long_command(family, now) {
            AgentState::Running(line)
        } else if running(family).next().is_some() || settles_in(family, now).is_some() {
            AgentState::Working
        } else if let Some(line) = self.last_failure(family) {
            AgentState::Stopped(line)
        } else {
            AgentState::Idle
        }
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

    /// The newest edit a guard denied in the family's newest turn, unless the feed has shown it.
    fn guard_denial<'a>(&self, family: &'a Family) -> Option<&'a FeedLine> {
        let line = family
            .feed
            .iter()
            .rev()
            .find(|line| is_guard_denial(&line.outcome) && !self.has_shown(line))?;
        let is_from_an_earlier_turn = match self.connection {
            Some(ConnectionState::Connected { .. }) => family
                .feed
                .iter()
                .any(|later| later.started_at >= line.at + millis(NEW_TURN)),
            _ => family.turn_start().is_some_and(|start| line.at <= start),
        };

        (!is_from_an_earlier_turn).then_some(line)
    }

    /// The family's last call when it failed, unless the feed has shown it.
    fn last_failure<'a>(&self, family: &'a Family) -> Option<&'a FeedLine> {
        family
            .feed
            .iter()
            .max_by_key(|line| line.at)
            .filter(|line| matches!(line.outcome, Outcome::Failed { .. }) && !self.has_shown(line))
    }

    /// How long until what the corner or the open feed says changes without an event: a command's
    /// seconds, the end of the agent's work, or a line's age. `None` while nothing waits.
    pub(super) fn next_agent_change(&self, now: SystemTime) -> Option<Duration> {
        let family = self.shown_family()?;
        let ages = self.is_feed_shown().then(|| next_age_change(family, now));
        let commands = running(family)
            .filter(|line| !line.commands.is_empty())
            .map(|line| {
                let age = age_at(line.started_at, now);
                LONG_COMMAND
                    .checked_sub(age)
                    .filter(|left| !left.is_zero())
                    .unwrap_or_else(|| next_count(age))
            })
            .min();

        [ages.flatten(), commands, settles_in(family, now)]
            .into_iter()
            .flatten()
            .min()
    }
}

fn running(family: &Family) -> impl Iterator<Item = &FeedLine> {
    family
        .feed
        .iter()
        .filter(|line| line.outcome == Outcome::InProgress)
}

/// The newest running command that has run for [`LONG_COMMAND`].
fn long_command(family: &Family, now: SystemTime) -> Option<&FeedLine> {
    running(family)
        .filter(|line| !line.commands.is_empty())
        .filter(|line| age_at(line.started_at, now) >= LONG_COMMAND)
        .max_by_key(|line| line.started_at)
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

    WORKING_FOR
        .checked_sub(age_at(last_call, now))
        .filter(|left| !left.is_zero())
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
fn next_count(age: Duration) -> Duration {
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

fn is_guard_denial(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Denied { reason } => reason.as_deref().and_then(guarded_path).is_some(),
        _ => false,
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use agent_filetree::follow::Followed;
    use agent_filetree_core::{Activity, Kind, Phase};

    use super::*;
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS};

    const GUARD: &str = "agent-filetree: Cargo.lock is guarded; ask the user before changing it";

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

    fn denied(id: &str, reason: &str, ms: u64) -> Followed {
        Followed::Activity(vec![Activity {
            reason: Some(reason.into()),
            at: NOW_MS + ms,
            ..test_fs::activity(id, Kind::Write, Phase::Denied)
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
            AgentState::Guarded(line) => format!("guarded {}", line.call_id),
            AgentState::Running(line) => format!("running {}", line.call_id),
            AgentState::Stopped(line) => format!("stopped {}", line.call_id),
            other => format!("{other:?}").to_lowercase(),
        }
    }

    #[test]
    fn a_command_is_named_once_it_has_run_two_seconds() {
        let app = after([call("1", Kind::Shell, Phase::Started, 0)]);

        assert_eq!(state(&app, 1_999), "working");
        assert_eq!(state(&app, 2_000), "running 1");
        assert_eq!(state(&app, 600_000), "running 1");
    }

    #[test]
    fn the_newest_long_command_is_named() {
        let app = after([
            call("1", Kind::Shell, Phase::Started, 0),
            call("2", Kind::Shell, Phase::Started, 3_000),
            call("3", Kind::Read, Phase::Started, 3_500),
        ]);

        assert_eq!(state(&app, 4_000), "running 1");
        assert_eq!(state(&app, 5_000), "running 2");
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
    fn a_failure_shows_once_the_agent_has_stopped_on_it() {
        let failed = || call("1", Kind::Shell, Phase::Failed, 0);
        let going = after([failed()]);
        let ended = after([failed(), turn_end(500)]);
        let recovered = after([failed(), call("2", Kind::Read, Phase::Succeeded, 700)]);

        assert_eq!(state(&going, 9_999), "working");
        assert_eq!(state(&going, 10_000), "stopped 1");
        assert_eq!(state(&ended, 1_000), "stopped 1");
        assert_eq!(state(&recovered, 20_000), "idle");
    }

    #[test]
    fn a_guards_denial_shows_until_the_next_turns_first_call() {
        let tailing = || Followed::Connection(ConnectionState::Tailing);
        let denied = || denied("1", GUARD, 0);
        let same_turn = after([
            tailing(),
            denied(),
            call("2", Kind::Read, Phase::Succeeded, 90_000),
        ]);
        let between_turns = after([tailing(), denied(), turn_end(500)]);
        let next_turn = after([
            tailing(),
            denied(),
            turn_end(500),
            call("2", Kind::Read, Phase::Succeeded, 700),
        ]);

        assert_eq!(state(&same_turn, 200_000), "guarded 1");
        assert_eq!(state(&between_turns, 200_000), "guarded 1");
        assert_eq!(state(&next_turn, 200_000), "idle");
    }

    #[test]
    fn without_turn_ends_a_call_a_minute_after_a_denial_starts_a_new_turn() {
        let connected = || {
            Followed::Connection(ConnectionState::Connected {
                version: TESTED_VERSION.into(),
            })
        };
        for (ms, expected) in [(59_999, "guarded 1"), (60_000, "idle")] {
            let app = after([
                connected(),
                denied("1", GUARD, 0),
                call("2", Kind::Read, Phase::Succeeded, ms),
            ]);

            assert_eq!(state(&app, 200_000), expected, "{ms}");
        }
    }

    #[test]
    fn a_refusal_of_the_users_own_is_not_told() {
        let refused = "agent-filetree: Cargo.lock is guarded, and this command names it";
        let app = after([denied("1", refused, 0)]);

        assert_eq!(state(&app, 200_000), "idle");
    }

    #[test]
    fn an_opened_feed_has_shown_the_trouble_so_far() {
        for trouble in [
            denied("1", GUARD, 0),
            call("1", Kind::Shell, Phase::Failed, 0),
        ] {
            let mut app = after([trouble]);

            feed(&mut app, "AA", &test_fs::fixture_fs());
            assert_eq!(state(&app, 20_000), "idle");

            follow(&mut app, denied("2", GUARD, 30_000));
            assert_eq!(state(&app, 50_000), "guarded 2");
        }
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
            // Named at two seconds, then counted by the second, the minute and the hour.
            (started(), 500, Some(1_500)),
            (started(), 2_000, Some(1_000)),
            (started(), 14_300, Some(700)),
            (started(), 61_000, Some(59_000)),
            (started(), 3_600_000, Some(3_600_000)),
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

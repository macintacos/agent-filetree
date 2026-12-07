//! The live activity on the tree: rows the agent is touching shimmer, reveal and scroll into
//! view, and folders activity opened close again.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_filetree::config::Section;
use agent_filetree::theme;
use agent_filetree_core::Touch;
use serde::Deserialize;

use super::App;

/// `[shimmer]`: whether rows the agent touches shimmer.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Shimmer {
    pub enabled: bool,
}

impl Default for Shimmer {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Section for Shimmer {
    const NAME: &'static str = "shimmer";
}

/// How long ago a touch at `at`, in epoch milliseconds, was at `now`; zero for one stamped later.
pub fn touch_age(at: u64, now: SystemTime) -> Duration {
    now.duration_since(UNIX_EPOCH + Duration::from_millis(at))
        .unwrap_or_default()
}

/// Whether a touch at `at` still lights its row at `now`.
pub(super) fn is_lit(at: u64, now: SystemTime) -> bool {
    touch_age(at, now) < theme::SHIMMER_FADE
}

impl App {
    /// The shown family's touches by absolute path, while the shimmer is on.
    pub fn touches(&self) -> Option<&BTreeMap<PathBuf, Touch>> {
        if !self.sections.shimmer.enabled {
            return None;
        }
        self.shown_family().map(|family| &family.shimmer)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::config::Config;
    use agent_filetree::opencode::{Followed, SessionIds, Target};
    use agent_filetree_core::{Activity, Kind, Phase};

    use super::*;
    use crate::app::tests::{app, app_with_config};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};

    fn read(at: u64) -> Activity {
        Activity {
            tool: "read".into(),
            paths: vec![Path::new(ROOT).join("README.md")],
            at,
            ..test_fs::activity("call_1", Kind::Read, Phase::Succeeded)
        }
    }

    /// Follows session `ses_a` at the root, then applies `activity`.
    fn touch(app: &mut App, activity: Activity) {
        let fs = test_fs::fixture_fs();
        let target = Followed::Target(Target {
            directory: PathBuf::from(ROOT),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
        });
        flow_for_event(app, AppEvent::Followed(target), &fs);
        flow_for_event(
            app,
            AppEvent::Followed(Followed::Activity(vec![activity])),
            &fs,
        );
    }

    #[test]
    fn a_touch_animates_until_the_fade_ends() {
        let mut app = app();
        touch(&mut app, read(NOW_MS));
        let now = test_fs::now();

        assert!(app.is_animating(now));
        assert!(app.is_animating(now + Duration::from_millis(2_999)));
        assert!(!app.is_animating(now + Duration::from_secs(3)));
    }

    #[test]
    fn nothing_animates_without_a_touch() {
        assert!(!app().is_animating(test_fs::now()));
    }

    #[test]
    fn history_past_the_fade_never_animates() {
        let mut app = app();
        touch(&mut app, read(NOW_MS - 10_000));

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn a_subagent_touch_animates() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                session_id: "ses_child".into(),
                root_session_id: "ses_a".into(),
                agent_id: Some("agent_1".into()),
                ..read(NOW_MS)
            },
        );

        assert!(app.is_animating(test_fs::now()));
    }

    #[test]
    fn another_familys_touch_does_not_animate() {
        let mut app = app();
        touch(
            &mut app,
            Activity {
                root_session_id: "ses_b".into(),
                ..read(NOW_MS)
            },
        );

        assert!(!app.is_animating(test_fs::now()));
    }

    #[test]
    fn the_shimmer_setting_off_stops_the_frames() {
        let mut app = app_with_config("[shimmer]\nenabled = false\n");
        touch(&mut app, read(NOW_MS));

        assert!(!app.is_animating(test_fs::now()));
        assert!(app.touches().is_none());
    }

    #[test]
    fn reads_the_shimmer_section() {
        assert_eq!(
            Config::new("[shimmer]\nenabled = false\n")
                .section::<Shimmer>()
                .unwrap(),
            Shimmer { enabled: false }
        );
        let error = Config::new("[shimmer]\nenabled = \"yes\"\n")
            .section::<Shimmer>()
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2"), "{error}");
    }
}

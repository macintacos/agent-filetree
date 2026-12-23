//! Revealing the files the user's prompt names with `@`.

use std::time::{Duration, SystemTime};

use agent_filetree::tree::Fs;
use agent_filetree_core::Prompted;

use super::shimmer::age_at;
use super::{App, Flow, Region};

/// How old a prompt may be and still move the cursor. Attaching to a Claude Code session reads
/// every prompt it ever had.
const FRESH_FOR: Duration = Duration::from_secs(10);
/// How long after their last input the user still counts as busy in the companion.
const BUSY_FOR: Duration = Duration::from_secs(5);
/// How long the cursor stays on the prompt's file before the agent can take it on.
const HOLD_FOR: Duration = Duration::from_secs(5);

impl App {
    /// Keeps the newest of `prompts` to session `root` for the next frame, when it shows.
    pub(super) fn note_prompts(&mut self, root: &str, prompts: Vec<Prompted>) -> Flow {
        if self.store.shown_root() != Some(root) {
            return Flow::Continue;
        }

        self.prompted = prompts.into_iter().max_by_key(|prompted| prompted.at);

        Flow::Redraw
    }

    /// Reveals the files the newest prompt named, with the cursor on the first the tree shows, and
    /// keeps it there for `HOLD_FOR`. Drops the prompt instead when it is stale or the user
    /// is busy in the companion, because a late jump is worse than none.
    pub(super) fn reveal_prompted(&mut self, now: SystemTime, fs: &impl Fs) {
        let Some(prompted) = self.prompted.take() else {
            return;
        };
        let is_fresh = age_at(prompted.at, now) <= FRESH_FOR;
        let is_busy = self.idle_for(now).is_some_and(|idle| idle < BUSY_FOR);
        if !is_fresh || is_busy || self.is_tree_without_keys() {
            return;
        }

        let mut first_revealed = None;
        for path in &prompted.paths {
            match self.tree.reveal(path, fs) {
                Ok(Some(_)) => first_revealed = first_revealed.or_else(|| self.tree.find(path)),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "listing a folder failed");
                }
            }
        }

        // A path the tree can't show may still have opened folders above it.
        self.refresh_rows(first_revealed.or(self.cursor_node()));
        if first_revealed.is_some() {
            self.show_folder();
            self.hold_cursor(now + HOLD_FOR);
        }
    }

    /// Whether a palette, the search prompt, the feed or the preview has the keys. Unlike
    /// `is_tree_held`, which guards a re-root, it lets a reveal through while the preview only
    /// shows or a submitted search is active, because a reveal loses neither.
    fn is_tree_without_keys(&self) -> bool {
        self.is_palette_open()
            || self.search.prompt().is_open()
            || self.is_feed_active()
            || self.active_region() == Region::Preview
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use agent_filetree::follow::Followed;
    use agent_filetree_core::{Activity, Kind, Phase, Prompted};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::preview::tests::cursor_path;
    use crate::app::shimmer::tests::{AUTO_COLLAPSE_ON, docs_opened_by_activity};
    use crate::app::tests::{app, feed as press};
    use crate::app::{AppEvent, Flow, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};

    const SECOND: Duration = Duration::from_secs(1);

    fn under_root(path: &str) -> PathBuf {
        Path::new(ROOT).join(path)
    }

    /// Delivers a prompt to session `root` at `at` that names `paths`.
    fn prompt(app: &mut App, root: &str, at: u64, paths: &[PathBuf]) -> Flow {
        let prompts = Followed::Prompts {
            root: root.into(),
            prompts: vec![Prompted {
                at,
                paths: paths.to_vec(),
            }],
        };
        flow_for_event(app, AppEvent::Followed(prompts), &test_fs::fixture_fs())
    }

    /// An app showing session `ses_a` at the root, `docs` collapsed and the cursor on `.git`.
    fn following() -> App {
        let mut app = app();
        app.set_viewport(20);
        let shown = AppEvent::Followed(test_fs::shows("ses_a", ROOT));
        flow_for_event(&mut app, shown, &test_fs::fixture_fs());
        assert_eq!(cursor_path(&app), under_root(".git"));
        app
    }

    fn advance(app: &mut App) {
        app.advance(test_fs::now(), &test_fs::fixture_fs());
    }

    fn is_open(app: &App, folder: &str) -> bool {
        let id = app.tree().find(&under_root(folder)).unwrap();
        app.tree().node(id).is_expanded()
    }

    #[test]
    fn a_prompt_reveals_its_file_and_puts_the_cursor_on_it() {
        let mut app = following();

        let flow = prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(cursor_path(&app), under_root("docs/config.md"));
    }

    #[test]
    fn the_first_of_two_files_gets_the_cursor() {
        let mut app = following();
        press(&mut app, "jzc", &test_fs::fixture_fs());
        assert!(!is_open(&app, "crates"));

        prompt(
            &mut app,
            "ses_a",
            NOW_MS,
            &[
                PathBuf::from("/elsewhere/a.rs"),
                under_root("docs/config.md"),
                under_root("crates/Cargo.toml"),
            ],
        );
        advance(&mut app);

        assert_eq!(cursor_path(&app), under_root("docs/config.md"));
        assert!(is_open(&app, "crates"));
    }

    #[test]
    fn the_newest_prompt_wins_whatever_order_they_arrive_in() {
        let newest = Prompted {
            at: NOW_MS,
            paths: vec![under_root("docs/config.md")],
        };
        let older = Prompted {
            at: NOW_MS - 1,
            paths: vec![under_root("README.md")],
        };
        for prompts in [[newest.clone(), older.clone()], [older, newest]] {
            let mut app = following();

            let batch = Followed::Prompts {
                root: "ses_a".into(),
                prompts: prompts.to_vec(),
            };
            flow_for_event(&mut app, AppEvent::Followed(batch), &test_fs::fixture_fs());
            advance(&mut app);

            assert_eq!(cursor_path(&app), under_root("docs/config.md"));
        }
    }

    #[test]
    fn a_prompt_reveals_once() {
        let fs = test_fs::fixture_fs();
        let mut app = following();
        prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);

        press(&mut app, "gg", &fs);
        app.advance(test_fs::now() + 6 * SECOND, &fs);

        assert_eq!(cursor_path(&app), under_root(".git"));
    }

    #[test]
    fn another_familys_prompt_reveals_nothing() {
        let mut app = following();

        let flow = prompt(&mut app, "ses_b", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);

        assert_eq!(flow, Flow::Continue);
        assert!(!is_open(&app, "docs"));
    }

    #[test]
    fn a_file_outside_the_root_moves_nothing() {
        let mut app = following();

        prompt(&mut app, "ses_a", NOW_MS, &[PathBuf::from("/other/a.rs")]);
        advance(&mut app);

        assert_eq!(app.root(), Path::new(ROOT));
        assert_eq!(cursor_path(&app), under_root(".git"));
    }

    #[test]
    fn a_hidden_file_is_passed_over_in_silence() {
        let hidden = under_root("docs/config.md");
        let visible = under_root("crates/Cargo.toml");
        let start = under_root("crates");
        for (paths, cursor) in [
            (vec![hidden.clone()], &start),
            (vec![hidden, visible.clone()], &visible),
        ] {
            let mut app = following();
            press(&mut app, "jzc", &test_fs::fixture_fs());
            let mut filter = app.tree.name_filter().clone();
            filter.hidden_names = vec!["config.md".into()];
            app.tree.set_name_filter(filter);

            prompt(&mut app, "ses_a", NOW_MS, &paths);
            advance(&mut app);

            assert_eq!(cursor_path(&app), *cursor);
            assert!(!is_open(&app, "docs"));
            assert_eq!(app.notice(), None);
        }
    }

    #[test]
    fn a_prompt_goes_stale_after_ten_seconds() {
        for (age, revealed) in [(10_000, true), (11_000, false)] {
            let mut app = following();

            let at = NOW_MS - age;
            prompt(&mut app, "ses_a", at, &[under_root("docs/config.md")]);
            advance(&mut app);

            assert_eq!(is_open(&app, "docs"), revealed, "{age} ms old");
        }
    }

    #[test]
    fn a_key_press_in_the_last_five_seconds_drops_the_reveal() {
        for (ago, revealed) in [(4, false), (5, true)] {
            let mut app = following();
            let key = Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
            app.note_input(&key, test_fs::now() - ago * SECOND);

            prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
            advance(&mut app);
            assert_eq!(is_open(&app, "docs"), revealed, "key {ago} s ago");

            app.advance(test_fs::now() + 2 * SECOND, &test_fs::fixture_fs());
            assert_eq!(is_open(&app, "docs"), revealed, "key {ago} s ago, later");
        }
    }

    #[test]
    fn a_prompt_leaves_the_tree_while_something_else_has_the_keys() {
        for (case, keys) in [
            ("the keys sheet", "?"),
            ("the `g/` palette", "g/"),
            ("the jump picker", "zi"),
            ("the search prompt", "/lib"),
            ("the feed", "<C-w>j"),
            ("the preview", "P<Tab>"),
        ] {
            let mut app = following();
            press(&mut app, keys, &test_fs::fixture_fs());

            prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
            advance(&mut app);

            assert!(!is_open(&app, "docs"), "{case}");
        }
    }

    #[test]
    fn a_preview_that_only_shows_goes_to_the_file() {
        let mut app = following();
        press(&mut app, "P", &test_fs::fixture_fs());

        prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);
        app.take_preview_request();

        assert_eq!(
            app.preview_path(),
            Some(under_root("docs/config.md").as_path())
        );
    }

    #[test]
    fn an_agents_touch_in_the_same_frame_leaves_the_cursor_on_the_file() {
        let mut app = following();
        app.set_viewport(3);
        let touch = Activity {
            paths: vec![under_root("modified.rs")],
            at: NOW_MS,
            ..test_fs::activity("call_1", Kind::Read, Phase::Succeeded)
        };
        let touched = AppEvent::Followed(Followed::Activity(vec![touch]));
        flow_for_event(&mut app, touched, &test_fs::fixture_fs());

        prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);

        assert_eq!(cursor_path(&app), under_root("docs/config.md"));
    }

    #[test]
    fn a_folder_activity_opened_stays_open_around_the_file() {
        let fs = test_fs::fixture_fs();
        let mut app = docs_opened_by_activity(AUTO_COLLAPSE_ON);

        prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);
        app.advance(test_fs::now() + 60 * SECOND, &fs);

        assert!(is_open(&app, "docs"));
        assert_eq!(cursor_path(&app), under_root("docs/config.md"));
    }
}

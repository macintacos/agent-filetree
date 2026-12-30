//! Revealing the files the user's prompt names with `@`.

use std::time::{Duration, SystemTime};

use agent_filetree::tree::Fs;
use agent_filetree_core::Prompted;

use super::shimmer::age_at;
use super::{App, Cause, Flow, Region};

/// How old a prompt may be and still open folders. Attaching to a Claude Code session reads every
/// prompt it ever had.
const FRESH_FOR: Duration = Duration::from_secs(10);
/// How long after their last input the user still counts as busy in the companion.
const BUSY_FOR: Duration = Duration::from_secs(5);

impl App {
    /// Keeps the newest of `prompts` to session `root` for the next frame, when it shows.
    pub(super) fn note_prompts(&mut self, root: &str, prompts: Vec<Prompted>) -> Flow {
        if self.store.shown_root() != Some(root) {
            return Flow::Continue;
        }

        self.prompted = prompts.into_iter().max_by_key(|prompted| prompted.at);

        Flow::Redraw
    }

    /// Reveals the files the newest prompt named, less the gitignored ones while activity on such
    /// files opens no folder, leaving the cursor where it is. Drops the prompt instead when it is
    /// stale or the user is busy in the companion.
    pub(super) fn reveal_prompted(&mut self, now: SystemTime, fs: &impl Fs) {
        let Some(prompted) = self.prompted.take() else {
            return;
        };
        let is_fresh = age_at(prompted.at, now) <= FRESH_FOR;
        let is_busy = self.idle_for(now).is_some_and(|idle| idle < BUSY_FOR);
        if !is_fresh || is_busy || self.is_tree_without_keys() {
            return;
        }

        for path in &prompted.paths {
            if self.leaves_out(path) {
                continue;
            }
            if let Err(error) = self.tree.sift(path, fs) {
                tracing::warn!(path = %path.display(), %error, "listing a folder failed");
            }
        }

        self.refresh_rows(Cause::Agent);
    }

    /// Whether a palette, the search prompt, the feed or a page has the keys. Unlike
    /// `is_tree_held`, which guards a re-root, it lets a reveal through while a peek shows
    /// or a submitted search is active, because a reveal loses neither.
    fn is_tree_without_keys(&self) -> bool {
        self.is_palette_open()
            || self.search.prompt().is_open()
            || self.is_feed_active()
            || self.active_region() == Region::Page
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use agent_filetree::follow::Followed;
    use agent_filetree_core::Prompted;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::preview::tests::cursor_path;
    use crate::app::tests::{app, feed as press, is_open};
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

    #[test]
    fn a_prompt_reveals_its_files_and_leaves_the_cursor() {
        let mut app = following();
        press(&mut app, "jzcgg", &test_fs::fixture_fs());
        assert!(!is_open(&app, "crates"));

        let flow = prompt(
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

        assert_eq!(flow, Flow::Redraw);
        assert!(is_open(&app, "docs"));
        assert!(is_open(&app, "crates"));
        assert_eq!(cursor_path(&app), under_root(".git"));
    }

    #[test]
    fn the_newest_prompt_wins_whatever_order_they_arrive_in() {
        let newest = Prompted {
            at: NOW_MS,
            paths: vec![under_root("docs/config.md")],
        };
        let older = Prompted {
            at: NOW_MS - 1,
            paths: vec![under_root("crates/Cargo.toml")],
        };
        for prompts in [[newest.clone(), older.clone()], [older, newest]] {
            let mut app = following();
            press(&mut app, "jzc", &test_fs::fixture_fs());

            let batch = Followed::Prompts {
                root: "ses_a".into(),
                prompts: prompts.to_vec(),
            };
            flow_for_event(&mut app, AppEvent::Followed(batch), &test_fs::fixture_fs());
            advance(&mut app);

            assert!(is_open(&app, "docs"));
            assert!(!is_open(&app, "crates"));
        }
    }

    #[test]
    fn a_prompt_reveals_once() {
        let fs = test_fs::fixture_fs();
        let mut app = following();
        prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
        advance(&mut app);

        press(&mut app, "zM", &fs);
        app.advance(test_fs::now() + 6 * SECOND, &fs);

        assert!(!is_open(&app, "docs"));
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
    fn a_file_git_ignores_opens_its_folder_only_when_asked_for() {
        let fs = test_fs::fs_ignoring_docs();
        for (keys, opens) in [("gg", false), ("zg", true)] {
            let mut app = following();
            press(&mut app, keys, &fs);

            prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
            // Past the time that the user's own key keeps folders closed for.
            app.advance(test_fs::now() + 6 * SECOND, &fs);

            assert_eq!(is_open(&app, "docs"), opens, "{keys}");
        }
    }

    #[test]
    fn a_hidden_file_is_passed_over_in_silence() {
        let hidden = under_root("docs/config.md");
        let visible = under_root("crates/Cargo.toml");
        for (paths, opens) in [(vec![hidden.clone()], false), (vec![hidden, visible], true)] {
            let mut app = following();
            press(&mut app, "jzc", &test_fs::fixture_fs());
            let mut filter = app.tree.name_filter().clone();
            filter.hidden_names = vec!["config.md".into()];
            app.tree.set_name_filter(filter);

            prompt(&mut app, "ses_a", NOW_MS, &paths);
            advance(&mut app);

            assert_eq!(is_open(&app, "crates"), opens);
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
            ("a page", "7j<CR>"),
        ] {
            let mut app = following();
            press(&mut app, keys, &test_fs::fixture_fs());

            prompt(&mut app, "ses_a", NOW_MS, &[under_root("docs/config.md")]);
            advance(&mut app);

            assert!(!is_open(&app, "docs"), "{case}");
        }
    }
}

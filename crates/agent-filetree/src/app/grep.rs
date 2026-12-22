//! Content search: a `g/` prompt whose query runs through `rg`, `git grep` or `grep` on
//! `<CR>`, and a quickfix-style list of the hits that holds the keys until it closes.

use std::path::Path;

use agent_filetree::grep::{GrepError, GrepJob, Grepped, Hit, Hits};
use agent_filetree::keymap::{Action, Fired};
use agent_filetree::tree::{CancelToken, Fs};
use crossterm::event::KeyEvent;

use super::marks::CLEAR_MARKS;
use super::navigate::{CLOSE_NODE, OPEN};
use super::preview::SWITCH_REGION;
use super::prompt::{self, Edit, Prompt, Query};
use super::view::View;
use super::{App, Flow, QUIT};

const GREP: Action = Action {
    name: "grep",
    default_keys: &["g/"],
    group: "Search",
    description: "search contents",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&GREP];

/// The `g/` prompt, the search it ran and the list of its hits.
#[derive(Debug, Default)]
pub struct Grep {
    prompt: Prompt,
    /// Tags the current search; a [`Grepped`] with another generation is stale.
    generation: u64,
    cancel: CancelToken,
    /// The search queued for the loop to submit; taken by [`App::take_grep_job`].
    job: Option<GrepJob>,
    /// Some while the list shows and holds the keys.
    list: Option<HitList>,
}

/// The hits list: what the search has found so far, `None` until its first message, whether
/// it has finished, and the list's cursor.
#[derive(Debug)]
pub struct HitList {
    outcome: Option<Result<Hits, GrepError>>,
    done: bool,
    view: View,
}

impl Grep {
    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    pub fn list(&self) -> Option<&HitList> {
        self.list.as_ref()
    }

    pub fn is_list_open(&self) -> bool {
        self.list.is_some()
    }

    /// Whether the footer shows the `g/` line: the prompt or the list is open.
    pub fn is_active(&self) -> bool {
        self.prompt.is_open() || self.is_list_open()
    }

    /// The list's view and its row count, while it shows.
    pub(super) fn list_view(&mut self) -> Option<(&mut View, usize)> {
        let list = self.list.as_mut()?;
        let len = list.hits().len();
        Some((&mut list.view, len))
    }
}

impl HitList {
    pub fn outcome(&self) -> Option<&Result<Hits, GrepError>> {
        self.outcome.as_ref()
    }

    /// Whether the search has finished.
    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn hits(&self) -> &[Hit] {
        match &self.outcome {
            Some(Ok(hits)) => &hits.hits,
            _ => &[],
        }
    }

    pub fn cursor(&self) -> usize {
        self.view.cursor()
    }

    pub fn offset(&self) -> usize {
        self.view.offset()
    }
}

/// Performs `action` when it is this module's: drops any search and opens an empty prompt,
/// taking the keys from the preview so closing the list returns them to the tree, where `open`
/// revealed the hit.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &GREP {
        return None;
    }
    app.clear_grep();
    app.leave_preview();
    app.grep.prompt.open();

    Some(Flow::Redraw)
}

/// Edits the open prompt as `/` does; `<CR>` on a valid query runs it and opens the list.
pub(super) fn type_key(app: &mut App, key: &KeyEvent) -> Flow {
    match prompt::edit(&mut app.grep.prompt, key, &app.sections.keymap) {
        Edit::Changed => {}
        Edit::FolderToggled => {
            let folder = app.folder_under_cursor();
            app.grep.prompt.toggle_folder(folder);
        }
        Edit::Cleared => app.clear_grep(),
        Edit::Submitted => match app.grep.prompt.query() {
            Query::Empty => app.grep.prompt.close(),
            Query::Invalid => {}
            Query::Valid(_) => app.run_grep(),
        },
        Edit::Ignored => return Flow::Continue,
    }

    Flow::Redraw
}

/// Performs `fired` while the list shows: `open` reveals the hit, `quit`, `close_node` and
/// `clear_marks` close the list, `switch_region` does nothing, and every other action performs
/// as usual, the Move actions on the list.
pub(super) fn dispatch(app: &mut App, fired: &Fired, fs: &impl Fs) -> Flow {
    match fired.action {
        a if a == &OPEN => app.open_hit(fs),
        a if a == &QUIT || a == &CLOSE_NODE || a == &CLEAR_MARKS => {
            app.clear_grep();
            Flow::Redraw
        }
        a if a == &SWITCH_REGION => Flow::Continue,
        action => app.perform(action, fired.count, fs),
    }
}

/// Shows what the current search has found so far in the open list, leaving the cursor on its
/// row; a stale search's message is dropped.
pub(super) fn grepped(app: &mut App, grepped: Grepped) -> Flow {
    if grepped.generation != app.grep.generation {
        return Flow::Continue;
    }
    let Some(list) = &mut app.grep.list else {
        return Flow::Continue;
    };

    list.outcome = Some(grepped.outcome);
    list.done = grepped.done;
    list.view.move_to(list.cursor(), list.hits().len());

    Flow::Redraw
}

impl App {
    pub fn grep(&self) -> &Grep {
        &self.grep
    }

    /// Records how many rows the list shows, scrolling so its cursor stays on screen.
    pub fn set_grep_viewport(&mut self, rows: usize) {
        if let Some((view, len)) = self.grep.list_view() {
            view.set_height(rows, len);
        }
    }

    /// The search `<CR>` asked for, if it has not been taken yet.
    pub fn take_grep_job(&mut self) -> Option<GrepJob> {
        self.grep.job.take()
    }

    /// Closes the prompt and the list and drops the query and any search.
    pub(super) fn clear_grep(&mut self) {
        self.grep.cancel.cancel();
        self.grep = Grep {
            generation: self.grep.generation + 1,
            ..Grep::default()
        };
    }

    /// Closes the prompt, queues a search of its folder or the tree root, and opens the list.
    fn run_grep(&mut self) {
        self.leave_feed();
        let grep = &mut self.grep;
        grep.prompt.close();
        grep.cancel.cancel();
        grep.generation += 1;
        grep.cancel = CancelToken::new();
        grep.job = Some(GrepJob {
            generation: grep.generation,
            root: grep
                .prompt
                .folder()
                .map_or_else(|| self.tree.root().to_path_buf(), Path::to_path_buf),
            query: grep.prompt.text().to_owned(),
            syntax: grep.prompt.syntax(),
            cancel: grep.cancel.clone(),
        });
        grep.list = Some(HitList {
            outcome: None,
            done: false,
            view: View::new(),
        });
    }

    /// Reveals the hit under the list's cursor in the tree and shows it in the preview at its
    /// line; a hit the tree cannot reveal changes nothing.
    fn open_hit(&mut self, fs: &impl Fs) -> Flow {
        let Some(list) = &self.grep.list else {
            return Flow::Continue;
        };
        let Some(hit) = list.hits().get(list.cursor()) else {
            return Flow::Continue;
        };
        let (path, line) = (hit.path.clone(), hit.line);

        match self.tree.reveal(&path, fs) {
            Ok(Some(_)) => {}
            Ok(None) => {
                tracing::warn!(path = %path.display(), "a hit is not in the tree");
                return Flow::Continue;
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "listing a folder failed");
                return Flow::Continue;
            }
        }
        self.refresh_rows(self.tree.find(&path));
        self.show_in_preview(path, Some(line));

        Flow::Redraw
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::num::NonZeroUsize;
    use std::sync::Arc;

    use agent_filetree::grep::Tool;
    use agent_filetree::preview::{Content, Outcome, PreviewDone, PreviewKind};
    use agent_filetree::search::Syntax;
    use ratatui::text::Line;

    use super::*;
    use crate::app::preview::tests::launched_edit;
    use crate::app::tests::{app, feed, relative_cursor_path};
    use crate::app::{AppEvent, Notice, Region, flow_for_event};
    use crate::test_fs::{self, ROOT};

    fn hit(relative: &str, line: usize) -> Hit {
        Hit {
            path: Path::new(ROOT).join(relative),
            line: NonZeroUsize::new(line).unwrap(),
            snippet: "text".to_owned(),
        }
    }

    /// Delivers `job`'s only message.
    fn inject(app: &mut App, job: &GrepJob, hits: Vec<Hit>) -> Flow {
        inject_batch(app, job, hits, true)
    }

    fn inject_batch(app: &mut App, job: &GrepJob, hits: Vec<Hit>, done: bool) -> Flow {
        let grepped = Grepped {
            generation: job.generation,
            outcome: Ok(Hits {
                tool: Tool::Rg,
                hits,
                more: false,
            }),
            done,
        };
        flow_for_event(app, AppEvent::Grepped(grepped), &test_fs::fixture_fs())
    }

    #[test]
    fn g_slash_opens_the_prompt_and_typing_queues_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/fn main", &fs);

        assert!(app.grep().prompt().is_open());
        assert_eq!(app.grep().prompt().text(), "fn main");
        assert!(app.take_grep_job().is_none());
        assert!(!app.grep().is_list_open());
    }

    #[test]
    fn enter_queues_a_search_of_the_folder_or_root() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/a.b<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        assert_eq!(
            (job.root.as_path(), job.query.as_str(), job.syntax),
            (Path::new(ROOT), "a.b", Syntax::Literal)
        );
        assert!(app.grep().is_list_open());
        assert!(!app.grep().prompt().is_open());

        let mut app = self::app();
        feed(&mut app, "jg/<C-f><C-r>a.b<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        assert_eq!(
            (job.root.as_path(), job.syntax),
            (Path::new(ROOT).join("crates").as_path(), Syntax::Regex)
        );
    }

    #[test]
    fn enter_keeps_an_invalid_regex_open() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/<C-r>(<CR>", &fs);

        assert!(app.grep().prompt().is_open());
        assert!(app.take_grep_job().is_none());
        assert!(!app.grep().is_list_open());
    }

    #[test]
    fn a_stale_result_is_dropped() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/a<CR>", &fs);
        let first = app.take_grep_job().unwrap();
        feed(&mut app, "g/b<CR>", &fs);

        let flow = inject(&mut app, &first, vec![hit("README.md", 1)]);

        assert_eq!(flow, Flow::Continue);
        assert!(first.cancel.is_cancelled());
        assert!(app.grep().list().unwrap().outcome().is_none());
    }

    #[test]
    fn a_later_batch_keeps_the_cursor() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/a<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        let hits = |count| (1..=count).map(|n| hit("README.md", n)).collect();
        inject_batch(&mut app, &job, hits(3), false);
        assert!(!app.grep().list().unwrap().is_done());
        feed(&mut app, "jj", &fs);

        inject_batch(&mut app, &job, hits(5), true);

        let list = app.grep().list().unwrap();
        assert_eq!((list.cursor(), list.hits().len()), (2, 5));
        assert!(list.is_done());
    }

    #[test]
    fn move_keys_move_the_list() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/a<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        inject(
            &mut app,
            &job,
            (1..=10).map(|n| hit("README.md", n)).collect(),
        );
        app.set_grep_viewport(4);

        let mut seen = Vec::new();
        for keys in ["j", "3j", "G"] {
            feed(&mut app, keys, &fs);
            seen.push(app.grep().list().unwrap().cursor());
        }

        assert_eq!(seen, [1, 4, 9]);
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn enter_on_a_hit_reveals_the_file_and_opens_the_preview_at_its_line() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/config<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        inject(
            &mut app,
            &job,
            vec![hit("README.md", 1), hit("docs/config.md", 50)],
        );

        feed(&mut app, "j<CR>", &fs);

        assert_eq!(relative_cursor_path(&app), Path::new("docs/config.md"));
        let request = app
            .take_preview_request()
            .expect("the preview loads the hit");
        assert_eq!(request.path, Path::new(ROOT).join("docs/config.md"));
        app.set_preview_viewport(10);
        let content = Arc::new(Content::Text {
            lines: (1..=100).map(|n| Line::from(n.to_string())).collect(),
            truncated: None,
        });
        let done = PreviewDone {
            path: request.path,
            kind: PreviewKind::File,
            outcome: Outcome::Loaded(content),
        };
        flow_for_event(&mut app, AppEvent::Previewed(done), &fs);
        assert_eq!(app.preview_cursor(), 49);
        assert!(app.grep().is_list_open());
    }

    #[test]
    fn q_and_h_close_the_list_and_q_does_not_quit() {
        let fs = test_fs::fixture_fs();
        for key in ["q", "h"] {
            let mut app = app();
            feed(&mut app, "g/a<CR>", &fs);
            let job = app.take_grep_job().unwrap();

            let flow = feed(&mut app, key, &fs);

            assert_eq!(flow, Flow::Redraw, "{key}");
            assert!(!app.grep().is_list_open(), "{key}");
            assert!(job.cancel.is_cancelled(), "{key}");
        }
    }

    #[test]
    fn other_actions_still_perform_while_the_list_shows() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "g/config<CR>", &fs);
        let job = app.take_grep_job().unwrap();
        inject(&mut app, &job, vec![hit("docs/config.md", 1)]);
        feed(&mut app, "<CR>", &fs);
        assert!(app.is_preview_visible());

        feed(&mut app, "P", &fs);

        assert!(!app.is_preview_visible());
        assert!(app.grep().is_list_open());
    }

    /// An app whose list shows `docs/config.md:50` after `g/config<CR>`.
    pub(in crate::app) fn app_with_config_hit(fs: &test_fs::MemFs) -> App {
        let mut app = app();
        feed(&mut app, "g/config<CR>", fs);
        let job = app.take_grep_job().unwrap();
        inject(
            &mut app,
            &job,
            vec![hit("docs/config.md", 50), hit("README.md", 1)],
        );
        app
    }

    #[test]
    fn enter_on_an_empty_query_closes_the_prompt_without_a_search() {
        let fs = test_fs::fixture_fs();
        let mut app = app();

        feed(&mut app, "g/<CR>", &fs);

        assert!(!app.grep().is_active());
        assert!(app.take_grep_job().is_none());
    }

    #[test]
    fn switch_region_leaves_the_keys_with_the_list() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);
        feed(&mut app, "<CR>", &fs);
        assert!(app.is_preview_visible());

        feed(&mut app, "<Tab>j", &fs);

        assert_eq!(app.active_region(), Region::Tree);
        assert_eq!(app.grep().list().unwrap().cursor(), 1);
    }

    #[test]
    fn edit_after_opening_a_hit_opens_its_file_at_its_line() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "<CR>e", &fs);

        assert_eq!(
            launched_edit(&mut app),
            (
                Path::new(ROOT).join("docs/config.md"),
                NonZeroUsize::new(50)
            )
        );
    }

    #[test]
    fn esc_closes_the_list_before_it_clears_the_marks() {
        let fs = test_fs::fixture_fs();
        let mut app = app();
        feed(&mut app, "jvg/a<CR>", &fs);

        feed(&mut app, "<Esc>", &fs);

        assert!(!app.grep().is_list_open());
        assert_eq!(app.marks().len(), 1);

        feed(&mut app, "<Esc>", &fs);

        assert!(app.marks().is_empty());
    }

    #[test]
    fn yank_after_opening_a_hit_copies_the_hits_file() {
        let fs = test_fs::fixture_fs();
        let mut app = app_with_config_hit(&fs);

        feed(&mut app, "<CR>y", &fs);

        assert_eq!(app.take_clipboard().unwrap(), b"docs/config.md");
        assert_eq!(app.notice(), Some(Notice::Copied(1)));
    }
}

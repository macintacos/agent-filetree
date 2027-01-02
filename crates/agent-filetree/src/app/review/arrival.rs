//! Opening the review on what the user was reading in the tree or on a page, to read on there or to
//! comment on it.

use std::path::PathBuf;

use agent_filetree::review::{Anchor, Place};
use crossterm::event::KeyEvent;

use super::document::Spot;
use super::{Fold, Review, ReviewPart, Stale};
use crate::app::{App, Notice};

/// A file the branch changed, and the line of it the user was on, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AtHand {
    path: PathBuf,
    line: Option<Anchor>,
}

/// What the review was opened on, until it has that file's changes.
#[derive(Debug)]
pub(super) struct Arrival {
    at: AtHand,
    purpose: Purpose,
}

#[derive(Debug)]
enum Purpose {
    Read,
    /// To comment on it, with the keys typed before there was a box for them.
    Comment(Vec<KeyEvent>),
}

impl Purpose {
    fn has_text(&self) -> bool {
        matches!(self, Purpose::Comment(typed) if !typed.is_empty())
    }
}

/// Where the review has what was at hand.
enum Found {
    Exactly(Spot),
    Near(Spot),
    Nowhere,
}

impl App {
    /// Opens the review on what is at hand, or as it was left when the user is where they opened it
    /// from before or on nothing that changed.
    pub(super) fn review_at_hand(&mut self) {
        let at_hand = self.at_hand();
        self.open_review();

        let review = &mut self.review;
        if review.opened_on == at_hand {
            return;
        }
        review.opened_on.clone_from(&at_hand);
        if let Some(at) = at_hand {
            self.set_out(at, Purpose::Read);
        }
    }

    /// Opens the review with a box for a comment on what is at hand, or says that it has no changes or
    /// is outside the work tree under review.
    pub(super) fn comment_at_hand(&mut self) {
        let held = self.review.held.as_ref();
        let root = held.map(|of| &of.root).filter(|it| **it == self.project);
        let can_hold = |at: &AtHand| root.is_none_or(|root| at.path.starts_with(root));
        let Some(at) = self.at_hand().filter(can_hold) else {
            self.notice = Some(Notice::NothingToCommentOn);
            return;
        };
        self.open_review();

        self.review.opened_on = Some(at.clone());
        self.set_out(at, Purpose::Comment(Vec::new()));
    }

    /// Goes to what was at hand now if the files read before have it and are of the branch checked
    /// out, or else once git answers.
    fn set_out(&mut self, at: AtHand, purpose: Purpose) {
        let held = self.review.held.as_ref();
        let is_current = held.is_some_and(|of| self.is_checked_out(of.branch.as_deref()));
        let is_here = is_current && matches!(self.review.find(&at), Found::Exactly(_));

        self.review.arrival = Some(Arrival { at, purpose });
        if is_here {
            self.review.arrive();
        }
    }

    /// The changed file of the page, a call's included, or under the tree's cursor.
    fn at_hand(&self) -> Option<AtHand> {
        let path = if self.is_page_open() {
            self.page_path()?.to_path_buf()
        } else if self.is_feed_active() {
            return None;
        } else {
            self.row_path(self.view.cursor())?
        };
        if !self.is_changed_file(&path) {
            return None;
        }

        let line = self
            .previewed_line(&path)
            .and_then(|line| Anchor::of_line(&line));
        Some(AtHand { path, line })
    }
}

impl Review {
    /// Whether the box for a comment is on its way, and has the keys.
    pub(in crate::app) fn is_box_coming(&self) -> bool {
        matches!(
            self.arrival,
            Some(Arrival {
                purpose: Purpose::Comment(_),
                ..
            })
        )
    }

    /// Goes nowhere once the changes could not be read, unless text typed for a comment waits for the
    /// next read.
    pub(super) fn call_off_untyped(&mut self) {
        self.arrival = self.arrival.take().filter(|it| it.purpose.has_text());
    }

    /// Keeps `key` for the box that is on its way, and says whether one is. The keys that leave a box
    /// call it off.
    pub(super) fn type_ahead(&mut self, key: &KeyEvent) -> bool {
        let Some(Arrival {
            purpose: Purpose::Comment(typed),
            ..
        }) = &mut self.arrival
        else {
            return false;
        };

        if super::text_box::is_leaving(key) {
            self.arrival = None;
        } else {
            typed.push(*key);
        }

        true
    }

    /// Goes to what was at hand, or the line nearest it, with a box there when the user came to
    /// comment; says so when the diff does not have it. The box is then on the whole file, because a
    /// comment on a line the user did not choose sends the agent to the wrong code.
    ///
    /// Text typed already gets its box on a file without changes too. Where the review can't hold the
    /// file, the keys stay with the arrival until one leaves the box, or the text would run as commands.
    pub(super) fn arrive(&mut self) -> Option<Notice> {
        let Arrival { at, purpose } = self.arrival.take()?;
        let is_comment = matches!(purpose, Purpose::Comment(_));
        let has_text = purpose.has_text();
        if has_text && let Some(path) = self.path_of(&at) {
            self.files.index_or_stand_in(path);
            self.mark_stale(Stale::Files);
        }

        let (spot, notice) = match self.find(&at) {
            Found::Exactly(spot) => (spot, None),
            Found::Near(Spot::Line { file, .. }) if is_comment => {
                (Spot::Name(file), Some(Notice::LineNotInDiff))
            }
            Found::Near(spot) => (spot, is_comment.then_some(Notice::LineNotInDiff)),
            Found::Nowhere => {
                self.arrival = has_text.then_some(Arrival { at, purpose });
                return is_comment.then_some(Notice::NothingToCommentOn);
            }
        };

        self.chosen = Some(ReviewPart::Diff);
        if let Spot::Name(file) | Spot::Line { file, .. } = spot {
            self.fold(file, Fold::Open);
        }
        self.settle();
        self.land_on(spot);

        let Purpose::Comment(typed) = purpose else {
            return None;
        };
        self.comment_on(spot);
        self.settle();
        for key in &typed {
            self.type_in_editor(key);
            self.settle();
        }

        notice
    }

    /// The repo-relative path of the file `at` is in; `None` outside the work tree under review.
    fn path_of<'a>(&self, at: &'a AtHand) -> Option<&'a str> {
        let root = &self.held.as_ref()?.root;
        at.path.strip_prefix(root).ok()?.to_str()
    }

    fn find(&self, at: &AtHand) -> Found {
        let path = self.path_of(at);
        let Some(file) = path.and_then(|path| self.files.index_of(path)) else {
            return Found::Nowhere;
        };
        let Some(line) = &at.line else {
            return Found::Exactly(Spot::Name(file));
        };

        let diff = &self.file(file).patch;
        match line.find(diff) {
            Place::Lines(lines) => {
                let spot = Spot::Line {
                    file,
                    line: lines.start,
                };
                // The same words can stand on another line.
                let is_same_line =
                    Anchor::new(diff, lines).is_some_and(|it| it.numbers() == line.numbers());
                if is_same_line {
                    Found::Exactly(spot)
                } else {
                    Found::Near(spot)
                }
            }
            Place::Near(line) => Found::Near(Spot::Line { file, line }),
            Place::Nowhere => Found::Near(Spot::Name(file)),
        }
    }

    /// Goes to `spot`, and again once the review has other room, until the user moves.
    pub(super) fn land_on(&mut self, spot: Spot) {
        self.landing = Some(spot);
        match spot {
            Spot::Name(file) => self.go_to_file(file),
            Spot::Line { .. } | Spot::Comment(_) => {
                self.selected_from = None;
                if let Some(row) = self.document.row_of(spot) {
                    self.rest_on(row);
                }
            }
        }
    }

    /// Leaves the review where the user put it, but for a comment's box that is on its way.
    pub(super) fn stay(&mut self) {
        self.landing = None;
        if !self.is_box_coming() {
            self.arrival = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::SystemTime;

    use agent_filetree::git_status::LineCounts;
    use agent_filetree::preview::Content;
    use agent_filetree::review::{Notes, ReviewError, ReviewNews, reference};
    use agent_filetree::tree::GitStatus;
    use ratatui::text::Line;

    use super::super::tests::{SPLIT, comments, file, on, snapshot, type_in};
    use super::super::{Clicked, Reach, ReviewTarget};
    use super::*;
    use crate::app::feed::tests::{app_with, call};
    use crate::app::git::tests::{hear_branch, hear_git};
    use crate::app::preview::tests::answer;
    use crate::app::tests::app;
    use crate::app::view::Direction;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs;

    const README: &str = "@1 \n one\n+two\n three\n@40 \n-gone\n+forty\n end";

    /// An app whose branch changed `README.md`, the tree's last row, and `modified.rs`, after `keys`.
    fn after(keys: &str) -> App {
        let mut app = app();
        app.set_viewport(20);
        let counts = LineCounts::default();
        hear_branch(&mut app, &[("README.md", counts), ("modified.rs", counts)]);
        type_in(&mut app, keys);

        app
    }

    /// [`after`] `G`, with the page of `README.md` open on `content` and the cursor `down` rows below
    /// its first line.
    fn on_page(content: Content, down: usize) -> App {
        let mut app = after("G<CR>");
        answer(&mut app, content);
        app.lay_out_page(80, 30);
        type_in(&mut app, &format!("gg{}", "j".repeat(down)));

        app
    }

    fn diff() -> Content {
        Content::Diff {
            patch: (*file("README.md", README).patch).clone(),
            truncated: false,
        }
    }

    /// Hears what the branch changed, the other files first.
    fn hear_changes(app: &mut App) {
        let files = vec![
            file("modified.rs", "@1 \n+new"),
            file("src/a.rs", "@1 \n+new"),
            file("README.md", README),
        ];
        let news = snapshot(files, Some(Notes::default()));
        flow_for_event(app, news, &test_fs::fixture_fs());
        app.lay_out_review(SPLIT);
    }

    #[test]
    fn opens_on_the_line_the_page_is_on() {
        let mut lines = Vec::new();
        for down in 0..12 {
            let mut app = on_page(diff(), down);
            type_in(&mut app, "r");
            hear_changes(&mut app);
            lines.push(on(&app));
        }
        lines.dedup();

        for line in [" one", "+two", " three", "-gone", "+forty", " end"] {
            assert!(lines.iter().any(|it| it == line), "{line:?} in {lines:?}");
        }
    }

    #[test]
    fn opens_on_the_file_under_the_trees_cursor() {
        for (keys, expected) in [("Gr", "+two"), ("ggr", "+new")] {
            let mut app = after(keys);
            hear_changes(&mut app);
            assert_eq!(on(&app), expected, "{keys}");
        }
    }

    #[test]
    fn opens_where_it_was_left_until_the_user_goes_to_another_file() {
        let mut app = after("Gr");
        hear_changes(&mut app);

        type_in(&mut app, "]cjqr");
        assert_eq!(on(&app), "+forty");

        type_in(&mut app, "q");
        while app
            .at_hand()
            .is_none_or(|at| at.path.ends_with("README.md"))
        {
            type_in(&mut app, "k");
        }
        type_in(&mut app, "r");
        assert_eq!(on(&app), "+new");
    }

    #[test]
    fn a_comment_starts_on_the_line_the_page_is_on() {
        for (content, number) in [
            (diff(), 2),
            (
                Content::Text {
                    lines: ["one", "two", "three"].map(Line::from).to_vec(),
                    truncated: None,
                },
                2,
            ),
        ] {
            let mut app = on_page(content, 0);
            while app.page_line().is_none_or(|line| line.get() < number) {
                type_in(&mut app, "j");
            }

            // Typed before git has answered.
            type_in(&mut app, "cWhy<Space>q?");
            assert!(app.is_reviewing());
            hear_changes(&mut app);
            type_in(&mut app, "!<C-s>");

            assert_eq!(comments(&app), ["README.md:L2 Why q?!"]);
        }
    }

    #[test]
    fn a_comment_from_the_tree_is_on_the_file() {
        let mut app = after("Gchi<C-s>");
        hear_changes(&mut app);
        assert_eq!(comments(&app), ["README.md hi"]);

        type_in(&mut app, "qcyes<C-s>");
        assert_eq!(
            comments(&app),
            ["README.md hiyes"],
            "the box is here at once"
        );
    }

    #[test]
    fn a_comment_can_be_called_off_before_its_box_opens() {
        let mut app = after("Gcx<Esc>");
        hear_changes(&mut app);

        assert!(app.review().editor().is_none());
        assert_eq!(comments(&app), Vec::<String>::new());
    }

    #[test]
    fn the_keys_come_back_when_the_changes_cannot_be_read() {
        let mut app = after("Gc");
        let failed = AppEvent::Review(ReviewNews::Failed(ReviewError::Unread));
        flow_for_event(&mut app, failed, &test_fs::fixture_fs());

        type_in(&mut app, "q");

        assert!(!app.is_reviewing());
    }

    #[test]
    fn typed_text_waits_for_a_read_that_works() {
        let mut app = after("GcWhy");
        let failed = || AppEvent::Review(ReviewNews::Failed(ReviewError::Unread));
        flow_for_event(&mut app, failed(), &test_fs::fixture_fs());

        type_in(&mut app, "?");
        hear_changes(&mut app);
        type_in(&mut app, "<C-s>");

        assert_eq!(comments(&app), ["README.md Why?"]);
    }

    #[test]
    fn the_wheel_does_not_call_a_comment_off() {
        let mut app = after("GcWhy");

        app.review.wheel(ReviewPart::Diff, Direction::Down, 3);
        type_in(&mut app, "?");
        hear_changes(&mut app);
        type_in(&mut app, "<C-s>");

        assert_eq!(comments(&app), ["README.md Why?"]);
    }

    /// The page of `README.md`, whole, on a line its diff leaves out.
    fn on_a_line_out_of_the_diff() -> App {
        let text = Content::Text {
            lines: (1..=20).map(|it| Line::from(it.to_string())).collect(),
            truncated: None,
        };

        on_page(text, 9)
    }

    #[test]
    fn a_comment_on_a_line_the_diff_leaves_out_is_on_the_file() {
        let mut app = on_a_line_out_of_the_diff();
        type_in(&mut app, "cShould");
        hear_changes(&mut app);

        assert_eq!(app.notice(), Some(Notice::LineNotInDiff));
        type_in(&mut app, "<C-s>");
        assert_eq!(comments(&app), ["README.md Should"]);
    }

    #[test]
    fn opens_on_the_line_nearest_one_the_diff_leaves_out() {
        let mut app = on_a_line_out_of_the_diff();
        type_in(&mut app, "r");
        hear_changes(&mut app);

        assert_eq!(on(&app), " three");
    }

    #[test]
    fn a_comment_waits_for_the_changes_of_a_branch_switched_to() {
        let mut app = after("Gr");
        hear_changes(&mut app);
        type_in(&mut app, "q");

        // The read names another branch than the review does.
        hear_git(&mut app, &[("README.md", GitStatus::Modified)], &[]);
        type_in(&mut app, "cWhy");

        assert!(app.is_reviewing());
        assert!(app.review().editor().is_none());
        assert_eq!(comments(&app), Vec::<String>::new());
    }

    #[test]
    fn a_comment_from_a_calls_page_is_on_the_line_that_page_is_on() {
        let mut app = app_with(vec![call("1", &["README.md"])]);
        app.set_viewport(20);
        hear_branch(&mut app, &[("README.md", LineCounts::default())]);
        // The file's own page, on another line, stays open behind the call's.
        type_in(&mut app, "G<CR>");
        answer(&mut app, diff());
        app.lay_out_page(80, 30);
        type_in(&mut app, "G");
        type_in(&mut app, "<C-w>j<Space>");
        answer(&mut app, diff());
        app.lay_out_inspect(80, 30, 3);
        assert!(app.inspected().is_some());
        let place = |app: &App| reference("README.md", app.at_hand().unwrap().line.as_ref());

        assert_eq!(place(&app), "README.md", "on the call's fields");

        while app.page_line().is_none_or(|line| line.get() < 2) {
            type_in(&mut app, "j");
        }
        assert_eq!(place(&app), "README.md:L2");
    }

    #[test]
    fn what_has_no_changes_takes_no_comment() {
        let app = after("ggc");

        assert!(!app.is_reviewing());
        assert_eq!(app.notice(), Some(Notice::NothingToCommentOn));
    }

    /// Hears the changes of the work tree at `root`, which `README.md` has none of.
    fn hear_changes_without_readme(app: &mut App, root: &Path) {
        let mut news = snapshot(
            vec![file("modified.rs", "@1 \n+new")],
            Some(Notes::default()),
        );
        if let AppEvent::Review(ReviewNews::Read(snapshot)) = &mut news {
            snapshot.of.root = root.to_path_buf();
        }
        flow_for_event(app, news, &test_fs::fixture_fs());
        app.lay_out_review(SPLIT);
    }

    #[test]
    fn typed_text_gets_a_box_on_a_file_the_review_has_no_changes_of() {
        let mut app = after("GcWhy");
        hear_changes_without_readme(&mut app, Path::new(test_fs::ROOT));

        type_in(&mut app, "?<C-s>");

        assert_eq!(comments(&app), ["README.md Why?"]);
    }

    #[test]
    fn typed_text_runs_no_commands_where_the_review_cannot_hold_it() {
        let mut app = after("GcWhy");
        let nested = Path::new(test_fs::ROOT).join("nested");
        hear_changes_without_readme(&mut app, &nested);
        assert_eq!(app.notice(), Some(Notice::NothingToCommentOn));

        type_in(&mut app, "xq");
        assert!(app.is_reviewing());
        assert_eq!(app.review().viewed_count(), 0);

        type_in(&mut app, "<Esc>q");
        assert!(!app.is_reviewing());
    }

    #[test]
    fn a_file_outside_the_reviews_work_tree_takes_no_comment() {
        let mut app = after("Gr");
        let nested = Path::new(test_fs::ROOT).join("nested");
        hear_changes_without_readme(&mut app, &nested);
        app.project = nested;

        type_in(&mut app, "qc");

        assert!(!app.is_reviewing());
        assert_eq!(app.notice(), Some(Notice::NothingToCommentOn));
    }

    #[test]
    fn a_click_opens_no_other_box_while_one_is_on_its_way() {
        let mut app = after("Gr");
        hear_changes(&mut app);
        type_in(&mut app, "q");
        // The read names another branch than the review does, so the box waits for the next.
        hear_git(&mut app, &[("README.md", GitStatus::Modified)], &[]);
        type_in(&mut app, "cWhy");

        let row = app.review.document.row_of(Spot::Line { file: 0, line: 1 });
        for _ in 0..2 {
            app.review.click(Clicked {
                target: ReviewTarget::Row(row.unwrap()),
                column: 20,
                reach: Reach::Here,
                now: SystemTime::UNIX_EPOCH,
            });
        }
        assert!(app.review().editor().is_none());

        type_in(&mut app, "?");
        hear_changes(&mut app);
        type_in(&mut app, "<C-s>");
        assert_eq!(comments(&app), ["README.md Why?"]);
    }

    #[test]
    fn a_viewed_file_opens_again() {
        let mut app = after("Gr");
        hear_changes(&mut app);
        type_in(&mut app, "xqc<Esc>");

        let index = app.review().current_file().unwrap();
        assert!(app.review().is_file_open(index));
    }
}

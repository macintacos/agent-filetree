//! The keys worth showing on screen now: above the footer, in an open peek and under a look.

use agent_filetree::keymap::{Action, KeySequence};
use agent_filetree::preview::PreviewKind;
use agent_filetree::tree::{Kind, RowKind};

use super::changed::{NEXT_CHANGE, NEXT_CHANGED};
use super::feed::INSPECT;
use super::launch::EDIT;
use super::look::{GO_TO_AGENT, LOOK};
use super::marks::{CLEAR_MARKS, MARK};
use super::navigate::{CLOSE_NODE, OPEN, OPEN_PAGE};
use super::preview::{Region, SWITCH_REGION, TOGGLE_DIFF};
use super::review::{COMMENT, DELETE_COMMENT, REVIEW, ReviewPart, SUBMIT, SUGGEST, VIEWED};
use super::search::SEARCH;
use super::{App, QUIT, TOGGLE_FEED};

/// A key action and what it does where the keys go now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub action: &'static Action,
    pub words: &'static str,
    /// The words for a narrow pane.
    pub short: &'static str,
}

const fn hint(action: &'static Action, words: &'static str, short: &'static str) -> Hint {
    Hint {
        action,
        words,
        short,
    }
}

const TO_EDIT: Hint = hint(&EDIT, "edit", "edit");
const FULLSCREEN: Hint = hint(&LOOK, "fullscreen", "full");
const NEXT_FILE: Hint = hint(&NEXT_CHANGED, "next file", "next");
const TO_NEXT_CHANGE: Hint = hint(&NEXT_CHANGE, "next change", "change");
const FIND: Hint = hint(&SEARCH, "find", "find");
const TO_TREE: Hint = hint(&SWITCH_REGION, "to the tree", "tree");

impl App {
    /// The key to show for `action`: its first.
    pub fn key_for(&self, action: &Action) -> Option<&KeySequence> {
        self.keymap().keys(action).first()
    }

    /// What the keys do for whatever has them, the most useful first; nothing while a palette, a
    /// menu or a search being typed has them.
    pub fn key_hints(&self) -> Vec<Hint> {
        if self.is_reviewing() {
            return self.review_hints();
        }
        if self.grep().hit().is_some() {
            return self.edit_hint().into_iter().collect();
        }
        if self.is_typing_shown_elsewhere() {
            return Vec::new();
        }
        if self.inspected().is_some() {
            let back = Some(hint(&CLOSE_NODE, "back", "back"));
            return [back, self.edit_hint()].into_iter().flatten().collect();
        }
        if self.is_feed_active() {
            return [
                Some(hint(&INSPECT, "the call", "call")),
                self.edit_hint(),
                Some(TO_TREE),
                Some(hint(&TOGGLE_FEED, "hide this", "hide")),
            ]
            .into_iter()
            .flatten()
            .collect();
        }

        match self.active_region() {
            Region::Page if self.is_page_covering() => self.page_hints(),
            Region::Page if self.is_look_across_window() => vec![TO_TREE],
            Region::Page => self.beside_hints(),
            Region::Tree => self.tree_hints(),
        }
    }

    /// The keys for the file of the open peek, for the peek's last row, whatever has the keys.
    pub fn peek_hints(&self) -> Vec<Hint> {
        let edit = (self.is_in_rex() && self.is_peek_on_file()).then_some(TO_EDIT);
        let fullscreen = self.has_room_for_look().then_some(FULLSCREEN);

        [
            Some(hint(&OPEN_PAGE, "page", "page")),
            edit,
            fullscreen,
            Some(hint(&CLOSE_NODE, "close", "close")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The keys under a look, for the look itself and for its page while that has them.
    pub fn look_hints(&self) -> Vec<Hint> {
        if self.is_typing_shown_elsewhere() || self.is_feed_active() {
            return Vec::new();
        }
        let answer = self
            .agent_status()
            .is_some_and(|status| status.state.needs_answer())
            .then_some(hint(&GO_TO_AGENT, "answer", "answer"));
        let back = Some(hint(&LOOK, "back", "back"));
        if self.active_region() == Region::Tree {
            return [
                back,
                answer,
                self.edit_hint(),
                self.review_hint(),
                self.diff_hint(),
            ]
            .into_iter()
            .flatten()
            .collect();
        }

        [
            back,
            answer,
            self.comment_hint(),
            self.edit_hint(),
            self.next_change_hint(),
            self.next_file_hint(),
            self.diff_hint(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// What the keys do in a review, the most useful first, with the one that edits the file early
    /// enough to show in a narrow pane; nothing while something is typed, which names its own.
    pub fn review_hints(&self) -> Vec<Hint> {
        let review = &self.review;
        let is_typing =
            review.editor().is_some() || review.is_box_coming() || review.search_prompt().is_open();
        if is_typing || self.is_palette_shown() {
            return Vec::new();
        }

        let is_in_diff = review.part() == ReviewPart::Diff;
        let submit = (review.saved_count() > 0).then_some(hint(&SUBMIT, "submit", "submit"));
        let viewed = review
            .current_file()
            .filter(|&file| review.is_changed(file))
            .map(|file| {
                if review.is_viewed(file) {
                    hint(&VIEWED, "not viewed", "unmark")
                } else {
                    hint(&VIEWED, "viewed", "viewed")
                }
            });
        let suggest = review
            .can_suggest()
            .then_some(hint(&SUGGEST, "suggest code", "suggest"));
        // Short enough to show beside `edit` in a pane of 34 columns. The next file has no `next` of its
        // own here, because the two would read alike.
        let next_change = hint(&NEXT_CHANGE, "next change", "next");
        let next_change = review.has_change_below().then_some(next_change);
        let next_file = hint(&NEXT_CHANGED, "next file", "next file");
        let next_file = review.has_file_below().then_some(next_file);
        let back = Some(hint(&QUIT, "back", "back"));
        let edit = self.edit_hint();

        let hints = if review.current_file().is_none() {
            vec![back]
        } else if !is_in_diff {
            let open = Some(hint(&OPEN, "go in", "go in"));
            vec![open, edit, back, submit, viewed, Some(FIND)]
        } else if review.is_selecting() {
            vec![
                Some(hint(&COMMENT, "comment", "comment")),
                Some(hint(&CLEAR_MARKS, "stop selecting", "stop")),
                edit,
                back,
                suggest,
            ]
        } else if review.is_on_comment() {
            vec![
                Some(hint(&COMMENT, "edit", "edit")),
                Some(hint(&DELETE_COMMENT, "delete", "delete")),
                submit,
                next_change,
                back,
                next_file,
            ]
        } else {
            vec![
                Some(hint(&COMMENT, "comment", "comment")),
                submit,
                edit,
                back,
                next_change,
                next_file,
                suggest,
                viewed,
                Some(hint(&MARK, "select", "select")),
            ]
        };

        hints.into_iter().flatten().collect()
    }

    /// Whether a palette, a menu or a search being typed has the keys and is on screen, so that the
    /// hints don't blink for a picker that may have nothing to list.
    fn is_typing_shown_elsewhere(&self) -> bool {
        self.is_palette_shown() || self.search.prompt().is_open()
    }

    fn page_hints(&self) -> Vec<Hint> {
        [
            Some(hint(&CLOSE_NODE, "back", "back")),
            self.edit_hint(),
            self.has_room_for_look().then_some(FULLSCREEN),
            self.next_change_hint(),
            self.comment_hint(),
            self.next_file_hint(),
            self.diff_hint(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The keys for a page that shares the pane with the tree, where no line under it names them.
    fn beside_hints(&self) -> Vec<Hint> {
        [
            Some(TO_TREE),
            self.is_look_open().then_some(hint(&LOOK, "back", "back")),
            self.fullscreen_beside_hint(),
            self.next_change_hint(),
            self.edit_hint(),
            self.comment_hint(),
            self.next_file_hint(),
            self.diff_hint(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn tree_hints(&self) -> Vec<Hint> {
        let Some(row) = self.rows.get(self.view.cursor()) else {
            return Vec::new();
        };
        let node = self.tree.node(row.id);
        let next_file = self.next_file_hint();

        let page = Some(hint(&OPEN_PAGE, "page", "page"));
        let edit = self.edit_hint();
        let fullscreen = self.has_room_for_look().then_some(FULLSCREEN);

        let hints = match (row.kind, node.kind()) {
            (RowKind::Rest(_), _) => {
                vec![Some(hint(&OPEN, "show all", "all")), next_file, Some(FIND)]
            }
            (_, Kind::Dir) if node.is_expanded() => vec![
                Some(hint(&CLOSE_NODE, "close", "close")),
                next_file,
                Some(FIND),
            ],
            (_, Kind::Dir) => vec![Some(hint(&OPEN, "open", "open")), next_file, Some(FIND)],
            _ if self.is_page_shown() => vec![
                Some(hint(&OPEN_PAGE, "go in", "go in")),
                edit,
                self.fullscreen_beside_hint(),
                next_file,
                self.review_hint(),
                Some(FIND),
            ],
            _ if self.is_peek_on_cursor() => {
                let next_change = self.has_peek_change_below().then_some(TO_NEXT_CHANGE);
                // A peek too short for its own keys leaves them to this line.
                if self.peek().is_some_and(|peek| !peek.has_keys) {
                    vec![page, edit, fullscreen, next_change, next_file]
                } else {
                    vec![next_change, next_file, self.review_hint(), Some(FIND)]
                }
            }
            _ => vec![
                Some(hint(&OPEN, "peek", "peek")),
                page,
                edit,
                fullscreen,
                next_file,
                self.review_hint(),
            ],
        };

        hints.into_iter().flatten().collect()
    }

    /// The way from a page beside the tree to the whole window; `None` in a look, which is there.
    fn fullscreen_beside_hint(&self) -> Option<Hint> {
        (!self.is_look_open() && self.has_room_for_look()).then_some(FULLSCREEN)
    }

    /// `w`, while it leaves the cursor's row.
    fn next_file_hint(&self) -> Option<Hint> {
        let path = self.row_path(self.view.cursor());

        self.has_file_to_visit_past(path.as_deref())
            .then_some(NEXT_FILE)
    }

    /// `]c`, while the page has a change below its cursor; past the last it does what `w` does.
    /// It goes before the next file, which the page's last row names too.
    fn next_change_hint(&self) -> Option<Hint> {
        self.has_change_below().then_some(TO_NEXT_CHANGE)
    }

    /// `e`, while the keys are on a file.
    fn edit_hint(&self) -> Option<Hint> {
        (self.is_in_rex() && self.is_on_file()).then_some(TO_EDIT)
    }

    /// `c`, while the page is of a file with changes.
    fn comment_hint(&self) -> Option<Hint> {
        self.shown_path()
            .is_some_and(|path| self.is_changed_file(path))
            .then_some(hint(&COMMENT, "comment", "comment"))
    }

    /// `r`, while the cursor is on a file with changes.
    fn review_hint(&self) -> Option<Hint> {
        self.is_cursor_changed()
            .then_some(hint(&REVIEW, "review", "review"))
    }

    /// `d`, naming the view it goes to, for a file with changes; `None` until one is on screen.
    fn diff_hint(&self) -> Option<Hint> {
        self.shown_content()?;
        match self.shown_kind() {
            PreviewKind::Diff => Some(hint(&TOGGLE_DIFF, "whole file", "file")),
            PreviewKind::File if self.is_cursor_changed() => {
                Some(hint(&TOGGLE_DIFF, "diff", "diff"))
            }
            PreviewKind::File => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::git_diff::Change;
    use agent_filetree::review::ReviewFile;
    use agent_filetree_core::{Activity, Kind as CallKind, WriteKind};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::feed::tests::{app_with, call};
    use crate::app::grep::tests::{app_with_hits, hit};
    use crate::app::look::tests::{place_beside_the_agent, place_in_rex, resize};
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::review::tests::{SPLIT, file, reviewing};
    use crate::app::shimmer::tests::{ended_edit_of, hear, touch};
    use crate::app::tests::{app, feed};
    use crate::test_fs::{self, NOW_MS};

    fn words(hints: &[Hint]) -> Vec<&'static str> {
        hints.iter().map(|hint| hint.words).collect()
    }

    /// An app in Rex whose agent edited two files, with `keys` pressed.
    fn after(keys: &str) -> App {
        let mut app = app();
        place_in_rex(&mut app);
        app.set_viewport(20);
        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        hear(&mut app, ended_edit_of("modified.rs", NOW_MS));
        if !keys.is_empty() {
            feed(&mut app, keys, &test_fs::fixture_fs());
        }
        app
    }

    /// Opens the cursor's file in a peek, on the first of two changes.
    fn peek_at_two_changes(app: &mut App) {
        feed(app, "l", &test_fs::fixture_fs());
        answer(app, diff_of(&["one", "two"]));
        assert!(app.is_peek_on_cursor());
    }

    #[test]
    fn the_keys_shown_are_those_of_what_has_the_keys() {
        for (keys, expected) in [
            ("gg", vec!["open", "next file", "find"]),
            ("ggl", vec!["close", "next file", "find"]),
            ("ggw", vec!["peek", "page", "edit", "next file", "review"]),
            (
                "ggw<CR>",
                vec!["back", "edit", "comment", "next file", "whole file"],
            ),
            ("?", vec![]),
            ("/", vec![]),
            ("m", vec![]),
        ] {
            let mut app = after(keys);
            if app.is_page_shown() {
                answer(&mut app, diff_of(&["new"]));
            }

            assert_eq!(words(&app.key_hints()), expected, "{keys}");
        }
    }

    /// Under a look across the window, its own line names them.
    #[test]
    fn a_page_beside_the_tree_names_its_keys_above_the_footer() {
        for (keys, expected) in [
            (
                "<CR>",
                ["to the tree", "edit", "comment", "next file", "whole file"].as_slice(),
            ),
            (
                "<Space>",
                &[
                    "to the tree",
                    "back",
                    "edit",
                    "comment",
                    "next file",
                    "whole file",
                ],
            ),
        ] {
            let mut app = after("ggw");
            resize(&mut app, Rect::new(0, 0, 120, 40));
            feed(&mut app, keys, &test_fs::fixture_fs());
            place_in_rex(&mut app);
            if app.active_region() == Region::Tree {
                feed(&mut app, "<Tab>", &test_fs::fixture_fs());
            }
            app.lay_out_page(78, 38);
            answer(&mut app, diff_of(&["new"]));
            assert_eq!(app.active_region(), Region::Page, "{keys}");

            assert_eq!(words(&app.key_hints()), expected, "{keys}");
        }
    }

    #[test]
    fn a_page_beside_the_tree_offers_the_window_while_that_has_room() {
        for (keys, expected) in [
            (
                "",
                ["go in", "edit", "fullscreen", "next file", "review", "find"],
            ),
            (
                "<Tab>",
                [
                    "to the tree",
                    "fullscreen",
                    "edit",
                    "comment",
                    "next file",
                    "whole file",
                ],
            ),
        ] {
            let mut app = after("ggw");
            resize(&mut app, Rect::new(0, 0, 120, 40));
            place_beside_the_agent(&mut app);
            feed(&mut app, "<CR><Tab>", &test_fs::fixture_fs());
            app.lay_out_page(78, 38);
            answer(&mut app, diff_of(&["new"]));
            if !keys.is_empty() {
                feed(&mut app, keys, &test_fs::fixture_fs());
            }

            assert_eq!(words(&app.key_hints()), expected, "{keys}");
        }
    }

    #[test]
    fn a_page_names_the_next_change_until_its_cursor_is_on_the_last() {
        let mut app = after("ggw");
        resize(&mut app, Rect::new(0, 0, 120, 40));
        feed(&mut app, "<CR>", &test_fs::fixture_fs());
        app.lay_out_page(78, 38);
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_page(78, 38);
        assert_eq!(
            words(&app.look_hints()),
            [
                "back",
                "comment",
                "edit",
                "next change",
                "next file",
                "whole file"
            ]
        );

        feed(&mut app, "]c", &test_fs::fixture_fs());

        assert_eq!(
            words(&app.look_hints()),
            ["back", "comment", "edit", "next file", "whole file"]
        );
    }

    #[test]
    fn a_page_over_a_narrow_pane_names_the_next_change_too() {
        let mut app = after("ggw");
        resize(&mut app, Rect::new(0, 0, 34, 40));
        feed(&mut app, "<CR>", &test_fs::fixture_fs());
        app.lay_out_page(30, 30);
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_page(30, 30);

        assert_eq!(
            words(&app.key_hints()),
            [
                "back",
                "edit",
                "next change",
                "comment",
                "next file",
                "whole file"
            ]
        );
    }

    #[test]
    fn a_review_names_no_keys_while_they_go_to_a_comment_on_its_way() {
        let mut app = after("ggwc");
        assert!(app.is_reviewing());

        assert_eq!(words(&app.key_hints()), Vec::<&str>::new());

        feed(&mut app, "<Esc>", &test_fs::fixture_fs());
        assert_eq!(words(&app.key_hints()), ["back"]);
    }

    #[test]
    fn a_peek_too_short_for_its_keys_has_them_above_the_footer() {
        for (rows, expected) in [
            (
                12,
                ["page", "edit", "fullscreen", "next change", "next file"].as_slice(),
            ),
            (20, &["next change", "next file", "review", "find"]),
        ] {
            let mut app = after("ggw");
            resize(&mut app, Rect::new(0, 0, 34, 40));
            place_beside_the_agent(&mut app);
            app.set_viewport(rows);
            peek_at_two_changes(&mut app);

            assert_eq!(words(&app.key_hints()), expected, "{rows}");
        }
    }

    #[test]
    fn a_peek_names_the_next_change_until_it_shows_the_last() {
        let mut app = after("ggw");
        peek_at_two_changes(&mut app);
        assert_eq!(
            words(&app.key_hints()),
            ["next change", "next file", "review", "find"]
        );

        feed(&mut app, "]c", &test_fs::fixture_fs());

        assert!(app.is_peek_on_cursor());
        assert_eq!(words(&app.key_hints()), ["next file", "review", "find"]);
    }

    #[test]
    fn a_page_beside_the_tree_names_the_next_change_before_the_next_file() {
        let mut app = after("ggw");
        resize(&mut app, Rect::new(0, 0, 120, 40));
        feed(&mut app, "<CR>", &test_fs::fixture_fs());
        place_in_rex(&mut app);
        app.lay_out_page(78, 38);
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_page(78, 38);
        assert_eq!(app.active_region(), Region::Page);

        assert_eq!(
            words(&app.key_hints()),
            [
                "to the tree",
                "next change",
                "edit",
                "comment",
                "next file",
                "whole file"
            ]
        );
    }

    #[test]
    fn next_file_shows_only_while_there_is_another() {
        let mut app = app();
        place_in_rex(&mut app);
        assert_eq!(words(&app.key_hints()), ["open", "find"]);

        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        feed(&mut app, "w", &test_fs::fixture_fs());

        assert_eq!(words(&app.key_hints()), ["peek", "page", "edit", "review"]);
    }

    fn names_edit(hints: &[Hint]) -> bool {
        words(hints).contains(&"edit")
    }

    #[test]
    fn edit_is_named_wherever_the_keys_are_on_a_file() {
        for (keys, expected) in [
            ("ggw", true),
            ("ggw<CR>", true),
            // The call that edited a file, and the page of that call.
            ("<C-w>j", true),
            ("<C-w>j<Space>", true),
            // A folder, and the prompt of a search.
            ("gg", false),
            ("g/", false),
        ] {
            let app = after(keys);

            assert_eq!(names_edit(&app.key_hints()), expected, "{keys}");
        }

        let mut app = after("ggw");
        peek_at_two_changes(&mut app);
        assert!(names_edit(&app.peek_hints()));
    }

    #[test]
    fn edit_waits_for_rex_which_floats_the_editor() {
        let mut app = app();
        feed(&mut app, "G", &test_fs::fixture_fs());
        assert!(app.is_on_file());
        assert!(!names_edit(&app.key_hints()));

        place_in_rex(&mut app);

        assert!(names_edit(&app.key_hints()));
    }

    #[test]
    fn a_call_names_edit_only_for_a_file_that_is_there() {
        let named = |call| {
            let mut app = app_with(vec![call]);
            place_in_rex(&mut app);
            feed(&mut app, "<C-w>j", &test_fs::fixture_fs());
            names_edit(&app.key_hints())
        };
        let call_on = |file: &str, kind, write_kind| Activity {
            kind,
            write_kind,
            ..call("1", &[file])
        };

        assert!(named(call_on("README.md", CallKind::Shell, None)));
        // In a folder not read yet.
        assert!(named(call_on("docs/new/a.md", CallKind::Write, None)));
        assert!(!named(call_on("docs/new/a.md", CallKind::Search, None)));
        assert!(!named(call_on("docs", CallKind::Search, None)));
        assert!(!named(call_on("gone.rs", CallKind::Read, None)));
        let deleted = Some(WriteKind::Deleted);
        assert!(!named(call_on("docs/new/a.md", CallKind::Write, deleted)));
        assert!(!named(call("1", &[])));
    }

    #[test]
    fn a_hit_of_a_text_search_names_the_key_that_edits_it() {
        let mut app = app_with_hits(&test_fs::fixture_fs(), vec![hit("docs/config.md", 50)]);
        place_in_rex(&mut app);

        assert_eq!(words(&app.key_hints()), ["edit"]);
    }

    #[test]
    fn a_review_names_edit_for_a_file_and_not_for_a_comment_or_what_is_gone() {
        let gone = ReviewFile {
            change: Change::Deleted,
            ..file("src/b.rs", "@1 \n-one")
        };
        for (keys, expected) in [
            ("gg]c", true),
            ("v", true),
            ("<Tab>", true),
            ("G", false),
            ("gg<Tab>G", false),
        ] {
            let files = vec![file("src/a.rs", "@1 \n+one"), gone.clone()];
            let mut app = reviewing(files, SPLIT);
            place_in_rex(&mut app);
            feed(&mut app, keys, &test_fs::fixture_fs());

            assert_eq!(names_edit(&app.key_hints()), expected, "{keys}");
        }

        let mut app = reviewing(vec![file("src/a.rs", "@1 \n+one")], SPLIT);
        feed(&mut app, "gg]ccWhy<C-s>", &test_fs::fixture_fs());
        assert!(app.review().is_on_comment());
        let edits: Vec<_> = app
            .key_hints()
            .into_iter()
            .filter(|it| it.words == "edit")
            .collect();
        assert_eq!(edits, [hint(&COMMENT, "edit", "edit")]);
    }
}

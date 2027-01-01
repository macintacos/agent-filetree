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
        if self.is_typing_shown_elsewhere() {
            return Vec::new();
        }
        if self.is_feed_active() {
            return vec![
                hint(&INSPECT, "the call", "call"),
                TO_TREE,
                hint(&TOGGLE_FEED, "hide this", "hide"),
            ];
        }

        match self.active_region() {
            _ if self.inspected().is_some() => vec![hint(&CLOSE_NODE, "back", "back")],
            Region::Page if self.is_page_covering() => self.page_hints(),
            Region::Page if self.is_look_across_window() => vec![TO_TREE],
            Region::Page => self.beside_hints(),
            Region::Tree => self.tree_hints(),
        }
    }

    /// The keys for the file of the open peek, for the peek's last row.
    pub fn peek_hints(&self) -> Vec<Hint> {
        let fullscreen = self.has_room_for_look().then_some(FULLSCREEN);

        [
            Some(hint(&OPEN_PAGE, "page", "page")),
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
            return [back, answer, self.diff_hint()]
                .into_iter()
                .flatten()
                .collect();
        }

        [
            back,
            answer,
            self.comment_hint(),
            self.next_change_hint(),
            self.next_file_hint(),
            self.diff_hint(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// What the keys do in a review, the most useful first, and last the one that leaves it; nothing
    /// while something is typed, which names its own.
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
        let next_change = review.has_change_below().then_some(TO_NEXT_CHANGE);
        let next_file = review.has_file_below().then_some(NEXT_FILE);
        let suggest = review
            .can_suggest()
            .then_some(hint(&SUGGEST, "suggest code", "suggest"));
        let back = Some(hint(&QUIT, "back", "back"));

        let hints = if review.current_file().is_none() {
            vec![back]
        } else if !is_in_diff {
            let open = Some(hint(&OPEN, "go in", "go in"));
            vec![open, submit, viewed, Some(FIND), back]
        } else if review.is_selecting() {
            vec![
                Some(hint(&COMMENT, "comment", "comment")),
                Some(hint(&CLEAR_MARKS, "stop selecting", "stop")),
                back,
                suggest,
            ]
        } else if review.is_on_comment() {
            vec![
                Some(hint(&COMMENT, "edit", "edit")),
                Some(hint(&DELETE_COMMENT, "delete", "delete")),
                submit,
                next_change,
                next_file,
                back,
            ]
        } else {
            vec![
                Some(hint(&COMMENT, "comment", "comment")),
                submit,
                next_change,
                next_file,
                suggest,
                viewed,
                Some(hint(&MARK, "select", "select")),
                back,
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
            self.has_room_for_look().then_some(FULLSCREEN),
            self.next_change_hint(),
            self.comment_hint(),
            self.next_file_hint(),
            self.diff_hint(),
            Some(hint(&EDIT, "edit", "edit")),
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
                self.fullscreen_beside_hint(),
                next_file,
                self.review_hint(),
                Some(FIND),
            ],
            _ if self.is_peek_on_cursor() => {
                let next_change = self.has_peek_change_below().then_some(TO_NEXT_CHANGE);
                // A peek too short for its own keys leaves them to this line.
                if self.peek().is_some_and(|peek| !peek.has_keys) {
                    vec![page, fullscreen, next_change, next_file]
                } else {
                    vec![next_change, next_file, self.review_hint(), Some(FIND)]
                }
            }
            _ => vec![
                Some(hint(&OPEN, "peek", "peek")),
                page,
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
    use agent_filetree::rex::News;
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::look::tests::{place_beside_the_agent, resize};
    use crate::app::preview::tests::{answer, diff_of};
    use crate::app::shimmer::tests::{ended_edit_of, hear, touch};
    use crate::app::tests::{app, feed};
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS};

    fn words(hints: &[Hint]) -> Vec<&'static str> {
        hints.iter().map(|hint| hint.words).collect()
    }

    /// An app whose agent edited two files, with `keys` pressed.
    fn after(keys: &str) -> App {
        let mut app = app();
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
            ("ggw", vec!["peek", "page", "next file"]),
            ("ggw<CR>", vec!["back", "next file", "whole file", "edit"]),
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
                ["to the tree", "next file", "whole file"].as_slice(),
            ),
            (
                "<Space>",
                &["to the tree", "back", "next file", "whole file"],
            ),
        ] {
            let mut app = after("ggw");
            resize(&mut app, Rect::new(0, 0, 120, 40));
            feed(&mut app, keys, &test_fs::fixture_fs());
            // The window has no more room than the pane.
            let nowhere = AppEvent::Rex(News::Place(None));
            flow_for_event(&mut app, nowhere, &test_fs::fixture_fs());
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
            ("", ["go in", "fullscreen", "next file", "find"]),
            (
                "<Tab>",
                ["to the tree", "fullscreen", "next file", "whole file"],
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
            ["back", "next change", "next file", "whole file"]
        );

        feed(&mut app, "]c", &test_fs::fixture_fs());

        assert_eq!(
            words(&app.look_hints()),
            ["back", "next file", "whole file"]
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
            ["back", "next change", "next file", "whole file", "edit"]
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
                ["page", "fullscreen", "next change", "next file"].as_slice(),
            ),
            (20, &["next change", "next file", "find"]),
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
            ["next change", "next file", "find"]
        );

        feed(&mut app, "]c", &test_fs::fixture_fs());

        assert!(app.is_peek_on_cursor());
        assert_eq!(words(&app.key_hints()), ["next file", "find"]);
    }

    #[test]
    fn a_page_beside_the_tree_names_the_next_change_before_the_next_file() {
        let mut app = after("ggw");
        resize(&mut app, Rect::new(0, 0, 120, 40));
        feed(&mut app, "<CR>", &test_fs::fixture_fs());
        let nowhere = AppEvent::Rex(News::Place(None));
        flow_for_event(&mut app, nowhere, &test_fs::fixture_fs());
        app.lay_out_page(78, 38);
        answer(&mut app, diff_of(&["one", "two"]));
        app.lay_out_page(78, 38);
        assert_eq!(app.active_region(), Region::Page);

        assert_eq!(
            words(&app.key_hints()),
            ["to the tree", "next change", "next file", "whole file"]
        );
    }

    #[test]
    fn next_file_shows_only_while_there_is_another() {
        let mut app = app();
        assert_eq!(words(&app.key_hints()), ["open", "find"]);

        touch(&mut app, ended_edit_of("README.md", NOW_MS));
        feed(&mut app, "w", &test_fs::fixture_fs());

        assert_eq!(words(&app.key_hints()), ["peek", "page"]);
    }
}

//! Review mode: the list of comments and changed files beside one diff that holds them all, or the
//! one that has the keys in a pane with no room for both.

mod card;
mod diff;
mod sidebar;

use std::ffi::OsStr;

use agent_filetree::git_diff::Change;
use agent_filetree::git_status::LineCounts;
use agent_filetree::review::{Anchor, ReviewError, ReviewFile};
use agent_filetree::theme::{self, Glyphs, Ink};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;

use super::tree_view::counts_text;
use super::{MARGIN, footer, keys, look, printable};
use crate::app::{
    App, BESIDE_MIN_WIDTH, Hint, LookAreas, QUIT, Review, ReviewPart, ReviewRoom, Standing,
};

/// The columns of the list beside the diff in a wide pane, margins included.
const SIDEBAR: u16 = 40;
/// The blank columns between the list and the diff.
const GAP: u16 = 2;
/// The fewest rows a pane has for a blank one under the names at its top.
const LEAST_WITH_AIR: u16 = 16;

/// Draws the review in the frame, or in the tree's column of `look` until that is across the window,
/// and returns the area a palette goes over.
///
/// Fits the review to its room with `App::lay_out_review`, records that neither the tree, a page nor
/// the feed shows, and places a target on every row and control.
pub(super) fn draw(frame: &mut Frame, app: &mut App, look: Option<LookAreas>) -> Rect {
    app.set_areas(Rect::ZERO, None);
    app.set_feed_area(Rect::ZERO);
    app.place_feed_lines(Rect::ZERO);

    let across = look.filter(|_| app.is_look_open());
    let pane = look.map_or(frame.area(), |look| look.tree);
    let under_palette = match across.or_else(|| split(pane)) {
        Some(areas) => draw_split(frame, app, areas),
        None => draw_alone(frame, app, pane),
    };

    if let Some(look) = across {
        look::keep(frame, app, look);
    } else if let Some(look) = look {
        app.show_kept_look(look.beside(), frame.buffer_mut());
    }

    under_palette
}

/// The places of both parts in a pane with room for them.
fn split(pane: Rect) -> Option<LookAreas> {
    if pane.width < BESIDE_MIN_WIDTH {
        return None;
    }
    let [tree, _, beside] = Layout::horizontal([
        Constraint::Length(SIDEBAR),
        Constraint::Length(GAP),
        Constraint::Fill(1),
    ])
    .areas(pane);
    let [preview, line] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(beside);

    Some(LookAreas {
        tree,
        preview,
        line,
    })
}

/// Draws both parts, with what the keys do on the line under the diff.
fn draw_split(frame: &mut Frame, app: &mut App, areas: LookAreas) -> Rect {
    let list = sidebar::areas(areas.tree.inner(MARGIN), 0);
    let body = Block::bordered().inner(areas.preview).inner(MARGIN);
    app.lay_out_review(ReviewRoom {
        is_split: true,
        sidebar_height: usize::from(list.rows.height),
        diff_width: body.width,
        diff_height: usize::from(body.height),
    });

    sidebar::draw(frame, app, list);
    footer::draw_for_review(frame, app, list.footer, Line::default());
    diff::draw_frame(frame, app, areas.preview);
    diff::draw_rows(frame, app, body);

    if app.review().search_prompt().is_open() {
        footer::draw_search(frame, app, look::line_text(areas.line));
    } else {
        let hints = hints_from_right(app, look::line_text(areas.line).width);
        look::draw_line(frame, app, areas.line, &hints);
    }

    list.about.union(list.rows)
}

/// Draws the part that has the keys, over the whole pane.
fn draw_alone(frame: &mut Frame, app: &mut App, pane: Rect) -> Rect {
    let text = pane.inner(MARGIN);
    let key_rows = keys::rows(app, pane.height);
    let list = sidebar::areas(text, key_rows);
    let cover = diff::cover_areas(text, key_rows);
    app.lay_out_review(ReviewRoom {
        is_split: false,
        sidebar_height: usize::from(list.rows.height),
        diff_width: cover.rows.width,
        diff_height: usize::from(cover.rows.height),
    });

    let (facts, under_palette) = match app.review().part() {
        ReviewPart::Sidebar => {
            sidebar::draw(frame, app, list);
            (Line::default(), list.about.union(list.rows))
        }
        ReviewPart::Diff => {
            diff::draw_header(frame, app, cover.header);
            diff::draw_rows(frame, app, cover.rows);
            (diff::status(app), cover.rows)
        }
    };

    if app.review().search_prompt().is_open() {
        footer::draw_search(frame, app, list.footer);
    } else {
        footer::draw_for_review(frame, app, list.footer, facts);
    }
    let hints = app.key_hints();
    keys::draw(frame, app, list.keys, &hints);

    under_palette
}

/// The hints that fit a line `width` cells wide beside what the agent does, from its right end: the
/// way back, then the rest with the most useful last, so that it comes first on screen.
fn hints_from_right(app: &App, width: u16) -> Vec<Hint> {
    let (back, hints): (Vec<Hint>, Vec<Hint>) = app
        .review_hints()
        .into_iter()
        .partition(|hint| hint.action == &QUIT);
    let [back] = back[..] else {
        return Vec::new();
    };

    let used = look::MIN_STATUS
        + keys::fit(app, &[back], width)
            .iter()
            .map(|(_, line)| super::saturate(line.width()) + GAP)
            .sum::<u16>();
    let rest = keys::fit(app, &hints, width.saturating_sub(used));

    [back]
        .into_iter()
        .chain(rest.into_iter().rev().map(|(hint, _)| hint))
        .collect()
}

/// What stands in for the files while there are none to show.
fn notice(app: &App) -> Option<Span<'static>> {
    let review = app.review();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    if review.current_file().is_some() {
        return None;
    }

    Some(match review.standing() {
        Standing::Reading => {
            let ellipsis = app.glyphs().ellipsis;
            Span::styled(format!("reading the changes{ellipsis}"), quiet)
        }
        Standing::Read => Span::styled(unchanged(review), quiet),
        Standing::Failed(error) => trouble(error),
    })
}

fn unchanged(review: &Review) -> String {
    let since = review.base_name().unwrap_or("the last commit");
    format!("no changes since {}", printable(OsStr::new(since)))
}

fn trouble(error: ReviewError) -> Span<'static> {
    let words = match error {
        ReviewError::NotARepo => "not in a git repository",
        ReviewError::NoCommits => "no commits yet",
        ReviewError::Unread => "can't read the changes",
    };

    Span::styled(words, theme::ERROR)
}

/// The name of the file at `path`, and its folder, empty at the root.
fn split_path(path: &str) -> (String, String) {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));

    (printable(OsStr::new(name)), printable(OsStr::new(folder)))
}

/// What the branch did to a file: how many lines it added and removed, or a word where that says
/// more.
fn change_words(review: &Review, index: usize, glyphs: &Glyphs) -> String {
    let ReviewFile {
        change,
        added,
        removed,
        ..
    } = review.file(index);
    if !review.is_changed(index) {
        return "no longer changed".to_owned();
    }

    let counts = LineCounts {
        added: u64::try_from(*added).unwrap_or(u64::MAX),
        deleted: u64::try_from(*removed).unwrap_or(u64::MAX),
    };
    let counts = counts_text(counts, glyphs);
    match change {
        Change::Deleted => "deleted".to_owned(),
        Change::Renamed { .. } if counts.is_empty() => "moved".to_owned(),
        Change::Renamed { .. } => format!("moved {counts}"),
        Change::Added | Change::Untracked if counts.is_empty() => "new".to_owned(),
        _ => counts,
    }
}

/// The lines a comment is about: `line 52`, `lines 58 to 60`, or `the file` without an anchor.
fn lines_words(anchor: Option<&Anchor>) -> String {
    let Some(anchor) = anchor else {
        return "the file".to_owned();
    };
    let removed = if anchor.is_removed() { "removed " } else { "" };

    match anchor.numbers() {
        (first, last) if first == last => format!("{removed}line {first}"),
        (first, last) => format!("{removed}lines {first} to {last}"),
    }
}

#[cfg(test)]
mod tests {
    use agent_filetree::review::{CommentKind, ReviewFile, ReviewNews};
    use agent_filetree::rex::{Device, News};
    use agent_filetree::theme::Ground;
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    use super::*;
    use crate::app::review::tests::{SPLIT, file, reviewing};
    use crate::app::touch::tests::{swipe, tap_at};
    use crate::app::{AppEvent, Editor, SideRow, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{
        click_at, mouse_at, press, render_sized, row_text, typed, van_helsing_shades,
    };

    /// The text of a pane with room for both parts, and of one beside an agent.
    const WIDE: (u16, u16) = (118, 34);
    const NARROW: (u16, u16) = (34, 34);

    const SESSIONS: &str = "@46 impl Sessions
     pub fn open(&self, id: &str) -> Result<Arc<Session>> {
-        let row = self.rows.get(id);
+        let guard = self.lock.read();
+        if let Some(session) = guard.get(id) {
+            return Ok(Arc::clone(session));
+        }
\u{20}
@57 impl Sessions
     pub fn close(&mut self, id: &str) {
+        let mut guard = self.lock.write();
+        drop(guard);
     }";

    fn files() -> Vec<ReviewFile> {
        let worker = "@1 \n+use std::thread;\n //! Reads one path at a time.";
        let mut gone = file("src/app/paging.rs", "@1 \n-fn page() {}");
        gone.change = Change::Deleted;
        let mut moved = file("src/app/look.rs", "");
        moved.change = Change::Renamed {
            from: "src/app/zoom.rs".into(),
        };

        vec![
            file("src/store/sessions.rs", SESSIONS),
            file("src/preview/worker.rs", worker),
            gone,
            moved,
            file("tests/it/worker.rs", "@1 \n+#[test]"),
            file("CHANGELOG.md", "@1 \n+- Review a branch"),
            file("Cargo.lock", "@1 \n+version = 4"),
        ]
    }

    /// A review with a viewed file, a saved comment on two lines and a draft, the cursor on the
    /// second change.
    fn under_way() -> App {
        let mut app = reviewing(files(), SPLIT);
        press(
            &mut app,
            "jVjcKeep<Space>the<Space>lock<Space>out<Space>of<Space>it.<C-s>",
        );
        press(&mut app, "]cjcWhy?<Esc>wx/guard<CR>gg]c");

        app
    }

    fn draw(app: &mut App, (width, height): (u16, u16)) -> Terminal<TestBackend> {
        render_sized(app, width, height)
    }

    /// The first row of `terminal` that shows `words`, from 0.
    fn row_with(terminal: &Terminal<TestBackend>, words: &str) -> u16 {
        let height = terminal.backend().buffer().area.height;
        let mut rows = (0..height).filter(|&y| row_text(terminal, y).contains(words));
        rows.next()
            .unwrap_or_else(|| panic!("no row shows {words:?}"))
    }

    #[test]
    fn draws_the_list_beside_the_diff() {
        insta::assert_snapshot!(draw(&mut under_way(), WIDE).backend());
    }

    #[test]
    fn draws_the_diff_over_a_narrow_pane() {
        insta::assert_snapshot!(draw(&mut under_way(), NARROW).backend());
    }

    #[test]
    fn draws_the_list_over_a_narrow_pane() {
        let mut app = under_way();
        draw(&mut app, NARROW);
        press(&mut app, "h");
        insta::assert_snapshot!(draw(&mut app, NARROW).backend());
    }

    #[test]
    fn the_smallest_pane_keeps_names_and_counts() {
        let mut app = under_way();
        draw(&mut app, (26, 16));
        press(&mut app, "hgg");
        insta::assert_snapshot!("smallest_list", draw(&mut app, (26, 16)).backend());

        press(&mut app, "zcgg");
        let closed = row_text(&draw(&mut app, (26, 16)), 3);
        assert_eq!(closed.trim_end(), "Comments         2, closed");

        press(&mut app, "zol");
        press(&mut app, "gg]cc");
        insta::assert_snapshot!("smallest_box", draw(&mut app, (26, 16)).backend());
    }

    #[test]
    fn draws_the_box_under_the_selected_lines() {
        let mut app = reviewing(files(), SPLIT);
        press(&mut app, "VjcTake<Space>the<Space>lock<CR>once.");
        let mut terminal = draw(&mut app, WIDE);

        insta::assert_snapshot!(terminal.backend());
        let row = row_with(&terminal, "once.");
        let text = row_text(&terminal, row);
        let before = text[..text.find("once.").unwrap()].chars().count();
        let end = u16::try_from(before + "once.".len()).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (end, row));
    }

    #[test]
    fn draws_what_a_comment_suggests() {
        let mut app = reviewing(files(), SPLIT);
        press(
            &mut app,
            "js<BS>.unwrap();<Up>It<Space>can<Space>fail.<Tab>",
        );
        insta::assert_snapshot!("suggestion_typed", draw(&mut app, WIDE).backend());

        press(&mut app, "<C-s>");
        insta::assert_snapshot!("suggestion_kept", draw(&mut app, NARROW).backend());
    }

    #[test]
    fn code_left_empty_is_one_blank_line_until_it_deletes_the_lines() {
        let mut app = reviewing(vec![file("a.rs", "@1 \n+let a;")], SPLIT);
        press(&mut app, "s<C-u>");
        let terminal = draw(&mut app, WIDE);
        let suggests = row_with(&terminal, "suggests");
        assert!(!row_text(&terminal, suggests).contains("no lines"));
        assert_eq!(row_with(&terminal, "^s save"), suggests + 2);

        press(&mut app, "<BS>");
        let mut terminal = draw(&mut app, WIDE);
        let suggests = row_with(&terminal, "suggests no lines here");
        assert_eq!(row_with(&terminal, "^s save"), suggests + 1);
        assert_eq!(terminal.get_cursor_position().unwrap().y, suggests);

        // A press there gets the caret back from the words.
        press(&mut app, "<Up>");
        let text = row_text(&terminal, suggests);
        let x = text[..text.find("suggests").unwrap()].chars().count();
        click_at(&mut app, (u16::try_from(x).unwrap(), suggests), 0);
        press(&mut app, "x");
        assert_eq!(app.review().editor().unwrap().code(), Some("x"));
    }

    #[test]
    fn the_list_names_a_comment_without_words_by_its_code() {
        for (keys, words) in [
            ("js!<C-s>", "sessions.rs:47  suggests let guar"),
            ("js<C-u><BS><C-s>", "sessions.rs:47  suggests no lines"),
        ] {
            let mut app = reviewing(files(), SPLIT);
            press(&mut app, keys);
            row_with(&draw(&mut app, WIDE), words);
        }
    }

    #[test]
    fn a_press_in_the_box_puts_the_caret_there() {
        for is_by_finger in [false, true] {
            let mut app = reviewing(files(), SPLIT);
            if is_by_finger {
                let found = AppEvent::Rex(News::Device(Device::Touchscreen));
                flow_for_event(&mut app, found, &test_fs::fixture_fs());
            }
            draw(&mut app, WIDE);
            press(&mut app, "jcWhy?<C-g>");

            // The words, the row that says it suggests code, and the code.
            for (below_title, words) in [(2, "hy?"), (3, "gests"), (4, "guard")] {
                let terminal = draw(&mut app, WIDE);
                let row = row_with(&terminal, "Comment on line 47") + below_title;
                let text = row_text(&terminal, row);
                let x = text[..text.find(words).unwrap()].chars().count();
                let x = u16::try_from(x).unwrap();
                let millis = u64::from(below_title) * 1_000;
                if is_by_finger {
                    tap_at(&mut app, (x + MARGIN.horizontal, row), millis);
                } else {
                    click_at(&mut app, (x, row), millis);
                }
                let is_open = app.review().editor().is_some();
                assert!(is_open, "{words:?}, by finger: {is_by_finger}");
                press(&mut app, "_");
            }

            let editor = app.review().editor().unwrap();
            assert_eq!(editor.text(), "W__hy?");
            let code = "        let _guard = self.lock.read();";
            assert_eq!(editor.code(), Some(code));
        }
    }

    #[test]
    fn suggested_code_lies_on_the_tint_of_new_lines() {
        let shades = van_helsing_shades();
        for (keys, rest) in [("js!", Ground::Open), ("js!<C-s>j", Ground::Hover)] {
            let mut app = reviewing(files(), SPLIT);
            app.set_shades(&shades);
            press(&mut app, keys);
            let terminal = draw(&mut app, WIDE);

            let row = row_with(&terminal, "read();!");
            let ground = terminal.backend().buffer()[(60, row)].bg;
            let tint = shades.over(Ground::Added, rest, Color::Reset).unwrap();
            assert_eq!(Some(ground), tint.bg, "{keys}");
        }
    }

    #[test]
    fn a_click_on_a_type_picks_it() {
        // A narrow box shows the one it has, where a click takes the next.
        for (size, words) in [(WIDE, "Issue"), ((26, 16), "Feedback")] {
            let mut app = reviewing(files(), SPLIT);
            draw(&mut app, size);
            press(&mut app, "]cc");
            let terminal = draw(&mut app, size);
            let row = row_with(&terminal, "tab type");
            let text = row_text(&terminal, row);
            let x = text[..text.find(words).unwrap()].chars().count();

            click_at(&mut app, (u16::try_from(x).unwrap(), row), 0);

            let kind = app.review().editor().map(Editor::kind);
            assert_eq!(kind, Some(CommentKind::Issue), "{words}");
        }
    }

    #[test]
    fn the_help_sheet_goes_over_the_list() {
        let mut app = reviewing(files(), SPLIT);
        press(&mut app, "?");
        insta::assert_snapshot!("help", draw(&mut app, WIDE).backend());

        press(&mut app, "/comment");
        insta::assert_snapshot!("help_filtered", draw(&mut app, NARROW).backend());
    }

    #[test]
    fn says_in_words_why_there_is_nothing_to_review() {
        let mut reading = typed("r");
        let mut unchanged = reviewing(Vec::new(), SPLIT);
        let failed = |error| {
            let mut app = typed("r");
            let news = AppEvent::Review(ReviewNews::Failed(error));
            flow_for_event(&mut app, news, &test_fs::fixture_fs());
            app
        };

        for (app, words) in [
            (&mut reading, "reading the changes"),
            (&mut unchanged, "no changes since main"),
            (
                &mut failed(ReviewError::NotARepo),
                "not in a git repository",
            ),
            (&mut failed(ReviewError::NoCommits), "no commits yet"),
            (&mut failed(ReviewError::Unread), "can't read the changes"),
        ] {
            for size in [WIDE, NARROW] {
                let terminal = draw(app, size);
                let rows = (0..size.1).filter(|&y| row_text(&terminal, y).contains(words));
                assert_eq!(rows.count(), 1, "{words} at {size:?}");
            }
        }
    }

    #[test]
    fn a_failed_read_leaves_the_changes_there_were() {
        let mut app = reviewing(files(), SPLIT);
        let news = AppEvent::Review(ReviewNews::Failed(ReviewError::Unread));
        flow_for_event(&mut app, news, &test_fs::fixture_fs());

        let terminal = draw(&mut app, WIDE);
        assert!(row_text(&terminal, 1).starts_with("can't read the changes "));
        row_with(&terminal, "let guard = self.lock.read();");
    }

    #[test]
    fn a_click_goes_to_what_the_list_names() {
        let mut app = under_way();
        let terminal = draw(&mut app, WIDE);

        click_at(
            &mut app,
            (4, row_with(&terminal, "  worker.rs tests/it")),
            0,
        );
        assert_eq!(app.review().current_file(), Some(4));
        assert_eq!(app.review().part(), ReviewPart::Diff);

        let terminal = draw(&mut app, WIDE);
        click_at(&mut app, (4, row_with(&terminal, "sessions.rs:47")), 1_000);
        assert!(app.review().is_on_comment());

        let terminal = draw(&mut app, WIDE);
        click_at(&mut app, (4, row_with(&terminal, "Tests")), 2_000);
        let tests = SideRow::Heading(crate::app::Group::Files(
            agent_filetree::review::Section::Tests,
        ));
        let rows = app.review().sidebar_rows();
        let at = rows.iter().position(|row| *row == tests).unwrap();
        assert_eq!(rows[at + 1], SideRow::Blank);
    }

    #[test]
    fn a_drag_selects_lines_and_a_second_click_opens_the_box() {
        let mut app = reviewing(files(), SPLIT);
        let terminal = draw(&mut app, WIDE);
        let from = row_with(&terminal, "let guard");
        let button = MouseButton::Left;

        mouse_at(&mut app, MouseEventKind::Down(button), 60, from);
        mouse_at(&mut app, MouseEventKind::Drag(button), 60, from + 2);
        mouse_at(&mut app, MouseEventKind::Up(button), 60, from + 2);
        press(&mut app, "c");
        let terminal = draw(&mut app, WIDE);
        row_with(&terminal, "Comment on lines 47 to 49");
        press(&mut app, "<Esc>");
        draw(&mut app, WIDE);

        click_at(&mut app, (60, from), 1_000);
        click_at(&mut app, (60, from), 1_100);
        let terminal = draw(&mut app, WIDE);
        row_with(&terminal, "Comment on line 47");
    }

    #[test]
    fn the_boxs_keys_can_be_clicked() {
        for (words, expected) in [("save", (1, 1)), ("draft", (1, 0))] {
            let mut app = reviewing(files(), SPLIT);
            app.set_shades(&van_helsing_shades());
            press(&mut app, "cWhy?");
            let terminal = draw(&mut app, WIDE);
            let row = row_with(&terminal, "^s save");
            let text = row_text(&terminal, row);
            let x = u16::try_from(text[..text.find(words).unwrap()].chars().count()).unwrap();

            mouse_at(&mut app, MouseEventKind::Moved, x, row);
            let lit = draw(&mut app, WIDE).backend().buffer()[(x, row)].bg;
            let menu = van_helsing_shades().on(Ground::Menu, Color::Reset);
            assert_eq!(Some(lit), menu.unwrap().bg, "{words}");

            click_at(&mut app, (x, row), 0);

            let review = app.review();
            assert_eq!((review.comments().len(), review.saved_count()), expected);
            assert!(review.editor().is_none());
        }
    }

    #[test]
    fn on_a_phone_taps_select_lines_and_end_the_box() {
        let mut app = reviewing(files(), SPLIT);
        app.set_shades(&van_helsing_shades());
        let found = AppEvent::Rex(News::Device(Device::Touchscreen));
        flow_for_event(&mut app, found, &test_fs::fixture_fs());
        draw(&mut app, NARROW);
        press(&mut app, "l");
        let terminal = draw(&mut app, NARROW);
        let guard = row_with(&terminal, "let guard");

        tap_at(&mut app, (20, guard), 0);
        press(&mut app, "v");
        let terminal = draw(&mut app, NARROW);
        tap_at(&mut app, (20, row_with(&terminal, "return Ok")), 1_000);
        press(&mut app, "cWhy?");
        let terminal = draw(&mut app, NARROW);

        let row = row_with(&terminal, "save");
        let text = row_text(&terminal, row);
        let save = u16::try_from(text[..text.find("save").unwrap()].chars().count()).unwrap();
        let ground = |x| terminal.backend().buffer()[(x, row)].bg;
        let on = |ground| van_helsing_shades().on(ground, Color::Reset).unwrap().bg;
        assert_eq!(Some(ground(save)), on(Ground::Menu), "the button");
        assert_eq!(Some(ground(save + 5)), on(Ground::Open), "beside it");

        tap_at(&mut app, (save, row), 2_000);
        assert_eq!(app.review().saved_count(), 1);
        row_with(&draw(&mut app, NARROW), "lines 47 to 49");
    }

    #[test]
    fn a_swipe_scrolls_the_part_it_is_on() {
        let mut app = reviewing(files(), SPLIT);
        draw(&mut app, (34, 12));
        press(&mut app, "l");
        draw(&mut app, (34, 12));
        let before = app.review().offset();

        swipe(&mut app, (20, 8), 5);

        assert_eq!(app.review().offset(), before + 3);
    }

    #[test]
    fn the_wheel_scrolls_the_part_under_it() {
        let mut app = reviewing(files(), SPLIT);
        draw(&mut app, (118, 10));

        let offsets = |app: &App| [app.review().offset(), app.review().sidebar_offset()];
        let [diff, list] = offsets(&app);

        mouse_at(&mut app, MouseEventKind::ScrollDown, 60, 5);
        assert_eq!(offsets(&app), [diff + 1, list]);
        mouse_at(&mut app, MouseEventKind::ScrollDown, 4, 5);
        assert_eq!(offsets(&app), [diff + 1, list + 1]);
    }

    #[test]
    fn what_the_keys_are_on_stands_out_from_what_they_are_not() {
        let mut app = reviewing(files(), SPLIT);
        let shades = van_helsing_shades();
        app.set_shades(&shades);
        let ground = |ground| shades.on(ground, Color::Reset).unwrap().bg.unwrap();
        // A context line and a file, so that the diff's own grounds are not in the way.
        press(&mut app, "k");

        let in_diff = draw(&mut app, WIDE);
        let line = row_with(&in_diff, "pub fn open");
        let listed = row_with(&in_diff, "  sessions.rs src/store");
        let grounds = |terminal: &Terminal<TestBackend>| {
            let buffer = terminal.backend().buffer();
            [buffer[(60, line)].bg, buffer[(4, listed)].bg]
        };
        assert_eq!(
            grounds(&in_diff),
            [ground(Ground::Band), ground(Ground::Hover)]
        );

        press(&mut app, "h");
        let in_list = draw(&mut app, WIDE);
        assert_eq!(
            grounds(&in_list),
            [ground(Ground::Hover), ground(Ground::Band)]
        );
    }
}

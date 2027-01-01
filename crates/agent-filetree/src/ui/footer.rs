//! The footer: the help key or the kept search, what a page over the pane says of itself, whether
//! file events stopped, and the counts, or a notice or a hint in their place, and the corner.

use std::time::SystemTime;

use agent_filetree::opencode::ContextError;
use agent_filetree::pane_paste::PasteError;
use agent_filetree::theme::{self, Ink};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::search::{self, PromptLine};
use super::{corner, cut_end, ground, join, page, saturate};
use crate::app::{App, HELP, MAX_MARKS, MENU, Notice, Target};

/// The blank cells after the help key and before the corner's words.
const GAP: u16 = 2;

/// Draws the footer in `row`. An open search prompt has it whole; everything else leaves its last
/// cell to the corner's icon.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: Rect, now: SystemTime) {
    if app.search().prompt().is_open() {
        draw_search(frame, app, row);
        return;
    }

    let beside_icon = Rect {
        width: row.width.saturating_sub(2),
        ..row
    };
    let news = app
        .notice()
        .map(|notice| notice_line(app, notice, beside_icon.width))
        .or_else(|| menu_hint(app, beside_icon.width));
    let used = if let Some(news) = news {
        frame.render_widget(news, beside_icon);
        row.width.saturating_sub(1)
    } else {
        draw_resting(frame, app, row, now)
    };

    let corner = Rect {
        x: row.x + used,
        width: row.width - used,
        ..row
    };
    corner::draw(frame, app, corner, now);
}

/// Draws the footer of a review in `row`: a notice, else the help key at its left and `facts` at its
/// right.
pub(super) fn draw_for_review(frame: &mut Frame, app: &mut App, row: Rect, facts: Line<'static>) {
    if let Some(notice) = app.notice() {
        frame.render_widget(notice_line(app, notice, row.width), row);
        return;
    }

    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let mut rest = row;
    if let Some(key) = help_key(app).map(|key| Span::styled(key, quiet)) {
        let cells = Rect {
            width: saturate(key.width()).min(row.width),
            ..row
        };
        frame.render_widget(key, cells);
        if !app.is_palette_open() || app.is_on_touchscreen() {
            let button = ground::raise_control(frame, app, cells);
            app.place_target(button, Target::Key(&HELP));
        }
        rest.x += cells.width + GAP;
        rest.width = rest.width.saturating_sub(cells.width + GAP);
    }
    if facts.width() <= usize::from(rest.width) {
        frame.render_widget(facts.right_aligned(), rest);
    }
}

/// Draws the search being typed, and places a target on each of its options that a click turns on or
/// off.
pub(super) fn draw_search(frame: &mut Frame, app: &mut App, area: Rect) {
    let (prompt, status) = if app.is_reviewing() {
        (app.review().search_prompt(), search::review_status(app))
    } else {
        (app.search().prompt(), search::search_status(app))
    };
    let line = PromptLine {
        sigil: search::SIGIL,
        hint: Span::raw(""),
        prompt,
        status,
    };

    if let Some(cursor) = line.cursor(area) {
        frame.set_cursor_position(cursor);
    }
    let targets = line.targets(area);
    frame.render_widget(line, area);
    for (cells, target) in targets {
        app.place_target(cells, target);
    }
}

/// Draws the kept search, or the help key without one, and as many whole facts as fit, and returns
/// the cells they take, the blank ones after them included. Over a page the facts lead with its
/// line, and the corner's words come first, because the line is only a place.
fn draw_resting(frame: &mut Frame, app: &mut App, row: Rect, now: SystemTime) -> u16 {
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));
    let room = usize::from(row.width.saturating_sub(1 + GAP));
    let search = search::kept(app, usize::from(row.width / 2));
    let is_help_key = search.is_none();
    let lead = search
        .or_else(|| Some(Line::styled(help_key(app)?, quiet)))
        .filter(|lead| lead.width() <= room);
    let lead_width = lead.as_ref().map_or(0, Line::width);

    let lead_end = saturate(lead_width) + u16::from(lead_width > 0);
    let facts_start = if lead.is_some() {
        lead_width + usize::from(GAP)
    } else {
        0
    };
    let facts_end = if app.is_page_covering() {
        let corner = corner::width(app, row.width.saturating_sub(lead_end), now);
        usize::from(row.width.saturating_sub(corner + GAP))
    } else {
        room
    };
    // The sheet's own line has the facts' place.
    let mut facts = if app.is_help_open() {
        Vec::new()
    } else {
        let mut facts = place(app, quiet);
        if app.is_watcher_silent() {
            facts.push(Span::styled("no file events", theme::WARNING));
        }
        facts.extend(counts(app, quiet));
        facts
    };
    let facts = loop {
        let line = join(facts.clone(), app.glyphs(), quiet);
        if facts.pop().is_none() || facts_start + line.width() <= facts_end {
            break line;
        }
    };

    if let Some(lead) = lead {
        let area = Rect {
            width: saturate(lead_width),
            ..row
        };
        frame.render_widget(lead, area);
        // A palette's own rows take the clicks while it is open, but a finger has no key to close
        // the sheet with.
        let closes_sheet = app.is_help_open() && app.is_on_touchscreen();
        if is_help_key && (!app.is_palette_open() || closes_sheet) {
            let button = ground::raise_control(frame, app, area);
            app.place_target(button, Target::Key(&HELP));
        }
    }
    if facts.width() == 0 {
        return lead_end;
    }

    let area = Rect {
        x: row.x + saturate(facts_start),
        width: saturate(facts.width()),
        ..row
    };
    frame.render_widget(facts, area);

    saturate(facts_start) + area.width + GAP
}

/// The line the cursor is on in a page over the pane, then what the page is short of.
fn place(app: &App, quiet: Style) -> Vec<Span<'static>> {
    if !app.is_page_covering() {
        return Vec::new();
    }

    page::line(app)
        .into_iter()
        .chain(page::shortfalls(app))
        .map(|fact| Span::styled(fact, quiet))
        .collect()
}

/// The help action's key; `None` when it has none or `[footer]` leaves it out.
fn help_key(app: &App) -> Option<String> {
    let key = app.key_for(&HELP)?;

    app.is_key_hint_shown().then(|| key.to_string())
}

/// The marks, the files sent as context and those written outside the project, leaving out those
/// with nothing to count.
fn counts(app: &App, quiet: Style) -> Vec<Span<'static>> {
    let counts = [
        (app.marks().len(), "marked", Style::new()),
        (app.attached_files().unwrap_or(0), "in context", quiet),
        (app.outside_writes(), "outside", quiet),
    ];

    counts
        .into_iter()
        .filter(|&(count, ..)| count > 0)
        .map(|(count, noun, style)| Span::styled(format!("{count} {noun}"), style))
        .collect()
}

/// How a finger uses the menu it opened, or the quicker ways to open the one that a mouse opened
/// with its button. Each has a shorter form for a narrow pane, which the mouse's also takes where
/// no key opens the menu.
fn menu_hint(app: &App, width: u16) -> Option<Line<'static>> {
    let (whole, short) = if app.is_menu_by_finger() {
        let whole = "tap to run, tap twice to close".to_owned();
        (Some(whole), "tap twice to close")
    } else if app.hints_at_menu_shortcuts() {
        let whole = app.key_for(&MENU).map(|key| {
            let key = key.label(app.glyphs().enter);
            format!("right-click or {key} opens it")
        });
        (whole, "right-click opens it too")
    } else {
        return None;
    };

    let text = whole
        .as_deref()
        .filter(|text| Span::raw(*text).width() <= usize::from(width))
        .unwrap_or(short);
    let text = cut_end(text, usize::from(width), app.glyphs().ellipsis);

    Some(Line::styled(text, app.shades().ink(Ink::Quiet)))
}

fn notice_line(app: &App, notice: Notice, width: u16) -> Line<'static> {
    let (text, style) = match say(notice) {
        Said::News(text) => (text, Style::new().fg(app.shades().ink(Ink::Quiet))),
        Said::Trouble(text) => (text, theme::ERROR),
    };
    let text = cut_end(&text, usize::from(width), app.glyphs().ellipsis);

    Line::from(Span::styled(text, style))
}

/// A notice's words, by whether what the key asked for happened.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    News(String),
    Trouble(String),
}

/// Every text fits the 23 cells a pane of 28 columns has for it.
fn say(notice: Notice) -> Said {
    let news = |text: &str| Said::News(text.to_owned());
    let trouble = |text: &str| Said::Trouble(text.to_owned());

    match notice {
        Notice::Copied(n) => Said::News(format!("copied {}", paths(n))),
        Notice::AutoCollapse(true) => news("auto-collapse on"),
        Notice::AutoCollapse(false) => news("auto-collapse off"),
        Notice::FollowAgent(true) => news("following the agent"),
        Notice::FollowAgent(false) => news("not following the agent"),
        Notice::Dotfiles(true) => news("dotfiles shown"),
        Notice::Dotfiles(false) => news("dotfiles hidden"),
        Notice::Gitignored(true) => news("gitignored lights full"),
        Notice::Gitignored(false) => news("gitignored lights quiet"),
        Notice::WroteOutside => news("wrote outside the tree"),
        Notice::MarkLimit => Said::Trouble(format!("at most {MAX_MARKS} marks")),
        Notice::NoSession => trouble("no session for context"),
        Notice::ContextFailed(error) => match error {
            ContextError::NoService => trouble("OpenCode isn't running"),
            ContextError::Unreachable => trouble("can't reach OpenCode"),
            ContextError::Status(code) => Said::Trouble(format!("OpenCode answered {code}")),
            ContextError::Write => trouble("can't save the context"),
        },
        Notice::NotSubmitted(PasteError::NotInRex) => trouble("submitting needs Rex"),
        Notice::PasteFailed(error) | Notice::NotSubmitted(error) => trouble(match error {
            PasteError::NoPane => "no agent pane attached",
            PasteError::NotInRex => "@ needs Rex",
            PasteError::UnsafeName => "name isn't safe to send",
            PasteError::NotSent => "Rex couldn't send it",
        }),
        Notice::HiddenName => trouble("hidden by its name"),
        Notice::NoAgentPane => trouble("no agent pane to go to"),
        Notice::FloatFailed => trouble("Rex couldn't open it"),
        Notice::FileIsGone => trouble("this file is gone"),
        Notice::NoAgentFile => news("no agent file here"),
        Notice::NoRecentFolders => news("no recent folders"),
        Notice::NoOutsideEdits => news("no edits outside"),
        Notice::NoNamedLines => news("no lines mentioned yet"),
        Notice::Rebuilding => news("building agent-filetree"),
        Notice::RebuildFailed => trouble("build failed, see log"),
        Notice::NotOwnCheckout => trouble("not in agent-filetree"),
        Notice::Submitted(n) => Said::News(format!("submitted {}", comments(n))),
        Notice::NothingToSubmit { has_drafts: false } => news("no comments to submit"),
        Notice::NothingToSubmit { has_drafts: true } => news("only drafts, none saved"),
        Notice::AgentIsAsking => trouble("answer the agent first"),
        Notice::NothingToReplace => news("no lines to replace"),
        Notice::NothingToCommentOn => news("no changed file here"),
        Notice::LineNotInDiff => news("line not in the diff"),
        Notice::Restored(1) => news("1 comment is back"),
        Notice::Restored(n) => Said::News(format!("{n} comments are back")),
        Notice::NothingToRestore => news("nothing to bring back"),
        Notice::CopiedComments(n) => Said::News(format!("copied {}", comments(n))),
        Notice::ReviewNotKept => trouble("can't save the comments"),
        Notice::ReviewNotRead => trouble("can't read the changes"),
    }
}

/// `n` comments, as "1 comment" or "n comments".
fn comments(n: usize) -> String {
    if n == 1 {
        "1 comment".to_owned()
    } else {
        format!("{n} comments")
    }
}

/// `n` paths, as "1 path" or "n paths".
fn paths(n: usize) -> String {
    if n == 1 {
        "1 path".to_owned()
    } else {
        format!("{n} paths")
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use agent_filetree::follow::Followed;
    use agent_filetree::opencode::{ContextDone, ContextError};
    use agent_filetree::pane_paste::PasteError;
    use agent_filetree::rex::{Device, News};
    use agent_filetree::theme::Ink;
    use agent_filetree_core::{Activity, Kind, Phase};
    use crossterm::event::{MouseButton, MouseEventKind};
    use ratatui::style::Color;

    use super::{Said, say};
    use crate::app::look::tests::place_in_rex;
    use crate::app::review::tests::{SPLIT, file, reviewing};
    use crate::app::touch::tests::{double_tap_at, touch_at};
    use crate::app::watcher_health::tests::silence;
    use crate::app::{App, AppEvent, Flow, Notice, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_an_edit, app_with_config, click_at, mouse_at, move_to, press, render_sized,
        row_text, typed, van_helsing_shades,
    };

    fn footer(app: &mut App, width: u16) -> String {
        row_text(&render_sized(app, width, 12), 11)
    }

    /// An app that counts two marks, three files sent as context and one outside edit.
    fn counting() -> App {
        let fs = test_fs::fixture_fs();
        let mut app = typed("vjv");
        let outside = Activity {
            paths: vec![PathBuf::from("/elsewhere/notes.md")],
            ..test_fs::activity("1", Kind::Write, Phase::Succeeded)
        };
        let attached = ContextDone::Attached {
            session: "ses_a".into(),
            files: 3,
        };
        for event in [
            AppEvent::Followed(test_fs::shows("ses_a", test_fs::ROOT)),
            AppEvent::Followed(Followed::Activity(vec![outside])),
            AppEvent::Context(attached),
        ] {
            flow_for_event(&mut app, event, &fs);
        }
        // Any key clears the first outside edit's notice.
        press(&mut app, "<F12>");
        app
    }

    #[test]
    fn a_silent_watcher_is_told_before_the_counts() {
        let mut fs = test_fs::fixture_fs();
        let mut app = counting();
        silence(&mut app, &mut fs);

        for (width, expected) in [
            (41, "?  no file events - 2 marked         E  ^"),
            (28, "?  no file events       E  ^"),
        ] {
            assert_eq!(footer(&mut app, width).trim_end(), expected, "{width}");
        }
    }

    #[test]
    fn the_counts_follow_the_help_key_and_drop_whole_from_the_right() {
        let mut app = counting();
        for (width, expected) in [
            (41, "?  2 marked - 3 in context - 1 outside  ^"),
            (40, "?  2 marked - 3 in context          E  ^"),
            (28, "?  2 marked             E  ^"),
            (14, "?  2 marked  ^"),
            (13, "?        E  ^"),
            (4, "?  ^"),
            (1, "^"),
        ] {
            assert_eq!(footer(&mut app, width), expected, "{width}");
        }
    }

    #[test]
    fn only_the_marks_are_as_plain_as_the_tree() {
        let mut app = counting();
        app.set_shades(&van_helsing_shades());
        let quiet = app.shades().ink(Ink::Quiet);

        let terminal = render_sized(&mut app, 60, 12);

        let colour_at = |x: u16| terminal.backend().buffer()[(x, 11)].fg;
        assert_eq!(colour_at(0), quiet, "the help key");
        assert_eq!(colour_at(3), Color::Reset, "the marks");
        assert_eq!(colour_at(15), quiet, "the context");
    }

    #[test]
    fn the_help_key_shows_when_it_is_bound_and_wanted() {
        for (config, hint) in [
            ("", "?"),
            ("[keymap]\nhelp = [\"W\"]\n", "W"),
            ("[keymap]\nhelp = []\n", ""),
            ("[footer]\nkey_hint = false\n", ""),
        ] {
            let mut app = app_with_config(test_fs::fixture(), config);

            let row = footer(&mut app, 40);

            assert_eq!(row.trim_end_matches('^').trim(), hint, "{config:?}");
        }
    }

    #[test]
    fn a_click_on_the_help_key_opens_the_sheet() {
        let mut app = typed("");
        footer(&mut app, 40);

        assert_eq!(click_at(&mut app, (0, 11), 0), Flow::Redraw);

        assert!(app.is_help_open());
    }

    #[test]
    fn the_help_key_stays_lit_as_long_as_the_pointer_rests_on_it() {
        let mut app = typed("");
        footer(&mut app, 34);
        mouse_at(&mut app, MouseEventKind::Moved, 0, 11);
        assert!(app.lit_key().is_some());

        let later = test_fs::now() + Duration::from_secs(60);
        assert_eq!(app.next_wake(later), None);
        app.advance(later, &test_fs::fixture_fs());

        assert!(app.lit_key().is_some());
    }

    #[test]
    fn a_notice_has_the_row_up_to_the_icon() {
        let mut app = counting();
        press(&mut app, "y");

        assert_eq!(footer(&mut app, 28), "copied 2 paths             ^");
        assert_eq!(footer(&mut app, 12), "copied 2 ~ ^");
    }

    /// The footer once the button of the row the pointer is on has opened its menu.
    fn after_the_button(app: &mut App, width: u16) -> String {
        let button = (width - 1, 2);
        render_sized(app, width, 12);
        move_to(app, button);
        render_sized(app, width, 12);
        click_at(app, button, 0);
        assert!(app.menu().is_some());
        footer(app, width)
    }

    #[test]
    fn a_menu_its_button_opened_names_the_quicker_ways() {
        for (config, expected) in [
            ("", "right-click or m opens it  ^"),
            (
                "[keymap]\nmenu = [\"<C-g>\"]\n",
                "right-click or ^g opens it ^",
            ),
            (
                "[keymap]\nmenu = [\"<C-g>m\"]\n",
                "right-click opens it too   ^",
            ),
            ("[keymap]\nmenu = []\n", "right-click opens it too   ^"),
        ] {
            let mut app = app_with_config(test_fs::fixture(), config);

            assert_eq!(after_the_button(&mut app, 28), expected, "{config:?}");
        }
    }

    #[test]
    fn the_hint_stays_as_long_as_the_menu_and_goes_for_good_once_a_quicker_way_was_used() {
        let mut app = typed("");
        let hint = after_the_button(&mut app, 28);

        press(&mut app, "jj");
        assert_eq!(footer(&mut app, 28), hint);
        press(&mut app, "<Esc>");
        assert_eq!(footer(&mut app, 28), "?                          ^");

        press(&mut app, "m<Esc>");
        assert_ne!(after_the_button(&mut app, 28), hint, "after the key");

        let mut app = typed("");
        render_sized(&mut app, 28, 12);
        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Right), 3, 4);
        press(&mut app, "<Esc>");
        assert_ne!(after_the_button(&mut app, 28), hint, "after a right-click");
    }

    #[test]
    fn a_menu_a_finger_opened_says_how_to_run_an_item_and_how_to_close_it() {
        for (width, expected) in [
            (28, "tap twice to close"),
            (44, "tap to run, tap twice to close"),
        ] {
            let mut app = typed("");
            render_sized(&mut app, width, 12);
            double_tap_at(&mut app, (20, 3), 0);
            assert!(app.menu().is_some());

            let shown = footer(&mut app, width);
            assert_eq!(shown.trim_end_matches(['^', ' ']), expected);
        }
    }

    #[test]
    fn every_notice_says_what_happened_in_a_pane_of_28_columns() {
        let news = |text: &str| Said::News(text.to_owned());
        let trouble = |text: &str| Said::Trouble(text.to_owned());
        for (notice, expected) in [
            (Notice::Copied(1), news("copied 1 path")),
            (Notice::Copied(3), news("copied 3 paths")),
            (Notice::MarkLimit, trouble("at most 100 marks")),
            (Notice::NoSession, trouble("no session for context")),
            (
                Notice::ContextFailed(ContextError::NoService),
                trouble("OpenCode isn't running"),
            ),
            (
                Notice::ContextFailed(ContextError::Unreachable),
                trouble("can't reach OpenCode"),
            ),
            (
                Notice::ContextFailed(ContextError::Status(500)),
                trouble("OpenCode answered 500"),
            ),
            (
                Notice::ContextFailed(ContextError::Write),
                trouble("can't save the context"),
            ),
            (
                Notice::PasteFailed(PasteError::NoPane),
                trouble("no agent pane attached"),
            ),
            (
                Notice::PasteFailed(PasteError::NotInRex),
                trouble("@ needs Rex"),
            ),
            (
                Notice::PasteFailed(PasteError::UnsafeName),
                trouble("name isn't safe to send"),
            ),
            (
                Notice::PasteFailed(PasteError::NotSent),
                trouble("Rex couldn't send it"),
            ),
            (Notice::AutoCollapse(true), news("auto-collapse on")),
            (Notice::AutoCollapse(false), news("auto-collapse off")),
            (Notice::FollowAgent(true), news("following the agent")),
            (Notice::FollowAgent(false), news("not following the agent")),
            (Notice::Dotfiles(true), news("dotfiles shown")),
            (Notice::Dotfiles(false), news("dotfiles hidden")),
            (Notice::Gitignored(true), news("gitignored lights full")),
            (Notice::Gitignored(false), news("gitignored lights quiet")),
            (Notice::HiddenName, trouble("hidden by its name")),
            (Notice::WroteOutside, news("wrote outside the tree")),
            (Notice::NoAgentPane, trouble("no agent pane to go to")),
            (Notice::FloatFailed, trouble("Rex couldn't open it")),
            (Notice::FileIsGone, trouble("this file is gone")),
            (Notice::NoAgentFile, news("no agent file here")),
            (Notice::NoRecentFolders, news("no recent folders")),
            (Notice::NoOutsideEdits, news("no edits outside")),
            (Notice::NoNamedLines, news("no lines mentioned yet")),
            (Notice::Rebuilding, news("building agent-filetree")),
            (Notice::RebuildFailed, trouble("build failed, see log")),
            (Notice::NotOwnCheckout, trouble("not in agent-filetree")),
            (Notice::Submitted(1), news("submitted 1 comment")),
            (Notice::Submitted(12), news("submitted 12 comments")),
            (
                Notice::NothingToSubmit { has_drafts: false },
                news("no comments to submit"),
            ),
            (
                Notice::NothingToSubmit { has_drafts: true },
                news("only drafts, none saved"),
            ),
            (Notice::AgentIsAsking, trouble("answer the agent first")),
            (Notice::NothingToReplace, news("no lines to replace")),
            (Notice::NothingToCommentOn, news("no changed file here")),
            (Notice::LineNotInDiff, news("line not in the diff")),
            (
                Notice::NotSubmitted(PasteError::NotInRex),
                trouble("submitting needs Rex"),
            ),
            (
                Notice::NotSubmitted(PasteError::NotSent),
                trouble("Rex couldn't send it"),
            ),
            (Notice::Restored(1), news("1 comment is back")),
            (Notice::Restored(12), news("12 comments are back")),
            (Notice::NothingToRestore, news("nothing to bring back")),
            (Notice::CopiedComments(2), news("copied 2 comments")),
            (Notice::ReviewNotKept, trouble("can't save the comments")),
            (Notice::ReviewNotRead, trouble("can't read the changes")),
        ] {
            let said = say(notice);

            assert_eq!(said, expected);
            let (Said::News(text) | Said::Trouble(text)) = said;
            assert!(text.len() <= 23, "{text}");
        }
    }

    #[test]
    fn an_open_search_prompt_has_the_whole_footer_and_a_kept_one_the_help_keys_place() {
        let mut app = counting();

        press(&mut app, "/docs");
        assert_eq!(
            footer(&mut app, 28).trim_end(),
            "/docs           .*  dir  . 0"
        );

        press(&mut app, "<CR>");
        assert_eq!(footer(&mut app, 28), "/docs . 0  2 marked     E  ^");
    }

    #[test]
    fn a_kept_search_cuts_its_query_to_leave_the_corner_half_the_row() {
        for (keys, width, expected) in [
            ("/use-session<CR>", 34, "/use-session . 0"),
            ("/use-session-refresh<CR>", 34, "/use-session~ . 0"),
            ("/use-session-refresh<CR>", 28, "/use-sess~ . 0"),
            ("/use-session-refresh<CR>", 13, "/use-~ . 0"),
            ("/use-session-refresh<CR>", 12, ""),
            ("/<C-r>(<CR>", 34, "/( invalid regex"),
        ] {
            let row = footer(&mut typed(keys), width);

            let row = row.trim_end_matches('^').trim_end();
            assert_eq!(row, expected, "{keys} at {width}");
        }
    }

    #[test]
    fn neither_control_takes_a_click_while_something_is_open_over_the_tree() {
        for keys in ["/", "?", "zi", "g/"] {
            for column in [0, 39] {
                let mut app = typed(keys);
                footer(&mut app, 40);
                let is_help_open = app.is_help_open();

                click_at(&mut app, (column, 11), 0);

                assert!(!app.is_feed_shown(), "{keys} at {column}");
                assert_eq!(app.is_help_open(), is_help_open, "{keys} at {column}");
            }
        }
    }

    #[test]
    fn a_fingertip_beside_the_help_key_or_the_activitys_icon_presses_it() {
        // In the pane's cells, whose first and last columns are margins.
        for (at, opens_help, opens_activity) in [
            ((1, 11), true, false),
            ((4, 10), true, false),
            ((5, 10), false, false),
            ((4, 9), false, false),
            ((34, 10), false, true),
            ((34, 9), false, false),
        ] {
            let mut app = typed("");
            footer(&mut app, 34);

            touch_at(&mut app, at, 0);

            assert_eq!(
                (app.is_help_open(), app.is_feed_shown()),
                (opens_help, opens_activity),
                "{at:?}"
            );
        }
    }

    #[test]
    fn a_tap_anywhere_on_the_help_keys_ground_opens_the_keys_and_the_next_closes_them() {
        for x in 0..3 {
            let mut app = typed("");
            footer(&mut app, 34);

            for is_open in [true, false] {
                touch_at(&mut app, (x, 11), 0);
                footer(&mut app, 34);

                assert_eq!(app.is_help_open(), is_open, "{x}");
            }
        }
    }

    #[test]
    fn a_fingertip_on_a_call_beside_the_help_key_goes_to_the_call() {
        let mut app = app_with_an_edit("A");
        let edits = (2..9).map(|id| Activity {
            paths: vec![PathBuf::from(test_fs::ROOT).join("README.md")],
            ..test_fs::activity(&id.to_string(), Kind::Write, Phase::Succeeded)
        });
        let followed = AppEvent::Followed(Followed::Activity(edits.collect()));
        flow_for_event(&mut app, followed, &test_fs::fixture_fs());
        let terminal = render_sized(&mut app, 34, 12);
        assert!(row_text(&terminal, 10).contains("README.md"));

        touch_at(&mut app, (2, 10), 0);

        assert!(app.is_feed_active() && !app.is_help_open());
    }

    /// The row of keys above the footer of a review of two files, `columns` wide, after `keys`.
    fn review_keys(keys: &str, columns: u16) -> String {
        let files = vec![
            file("src/a.rs", "@1 \n+one\n two\n@40 \n+forty"),
            file("src/b.rs", "@1 \n+one"),
        ];
        let mut app = reviewing(files, SPLIT);
        place_in_rex(&mut app);
        press(&mut app, keys);
        let terminal = render_sized(&mut app, columns, 24);

        row_text(&terminal, 22).trim().to_owned()
    }

    #[test]
    fn a_review_names_edit_and_the_way_back_before_the_keys_that_can_wait() {
        insta::assert_snapshot!(review_keys("gg]c", 34), @"c comment  e edit  q back  ]c next");
        insta::assert_snapshot!(review_keys("gg]c", 80), @"c comment  e edit  q back  ]c next change  w next file  s suggest code  x viewed");
        insta::assert_snapshot!(review_keys("gg]cv", 34), @"c comment  esc stop  e edit");
        insta::assert_snapshot!(review_keys("<Tab>", 34), @"l go in  e edit  q back  x viewed");
        insta::assert_snapshot!(review_keys("<Tab>", 80), @"l go in  e edit  q back  x viewed  / find");

        // On the last change.
        insta::assert_snapshot!(review_keys("gg]c]c]c", 34), @"c comment  e edit  q back");
    }

    #[test]
    fn a_review_with_a_saved_comment_names_submit_and_edit_in_a_narrow_pane() {
        let save = "gg]ccWhy<C-s>";

        insta::assert_snapshot!(review_keys(&format!("{save}gg]c"), 34), @"c comment  S submit  e edit");
        insta::assert_snapshot!(review_keys(&format!("{save}gg]c]c]c"), 34), @"c comment  S submit  e edit");
        insta::assert_snapshot!(review_keys(&format!("{save}gg]c"), 80), @"c comment  S submit  e edit  q back  ]c next change  w next file  s suggest code");
    }

    #[test]
    fn on_a_touchscreen_the_help_key_and_the_icon_lie_on_grounds_of_their_own() {
        let mut app = typed("");
        app.set_shades(&van_helsing_shades());
        let hover = Color::Rgb(0x1c, 0x1d, 0x1f);
        let lit = |app: &mut App| -> Vec<u16> {
            let terminal = render_sized(app, 34, 12);
            let buffer = terminal.backend().buffer();
            (0..34).filter(|&x| buffer[(x, 11)].bg == hover).collect()
        };
        assert!(lit(&mut app).is_empty(), "a computer");

        let found = AppEvent::Rex(News::Device(Device::Touchscreen));
        flow_for_event(&mut app, found, &test_fs::fixture_fs());

        assert_eq!(lit(&mut app), [0, 1, 32, 33]);
    }
}

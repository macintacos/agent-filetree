//! The `g/` palette's rows, its notice and its query's status.

use std::ffi::OsStr;
use std::path::Path;

use agent_filetree::grep::{Hit, LIMIT, Progress};
use agent_filetree::theme::{self, Ink};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::app::{App, HitLine, HitList, Query};
use crate::ui::excerpt::Excerpt;
use crate::ui::jump::named_line;
use crate::ui::palette::Palette;
use crate::ui::printable;
use crate::ui::search::{Part, PromptLine, options};

/// The fewest cells a line number takes, so most files' texts start in one column.
const NUMBER_WIDTH: usize = 3;

/// How many of `list_area`'s lines show hits: all but the notice's.
pub(super) fn hit_rows(app: &App, list_area: Rect) -> usize {
    usize::from(list_area.height).saturating_sub(usize::from(notice(app).is_some()))
}

/// The `g/` palette: the query, then the lines that `list_area` fits from the list's offset on, the
/// last one blank in place of a heading whose hits don't show. No line is the cursor's while the
/// query has the keys, so a marked one always means `<CR>` acts on it.
pub(super) fn palette(app: &App, list_area: Rect) -> Palette<'_> {
    let grep = app.grep();
    let rows = hit_rows(app, list_area);
    let (lines, offset, cursor) = grep.list().map_or((Vec::new(), 0, 0), |list| {
        let lines = list
            .lines()
            .skip(list.offset())
            .take(rows)
            .enumerate()
            .map(|(row, line)| match line {
                HitLine::File(_) if row + 1 == rows => Line::default(),
                HitLine::File(path) => heading(app, path, usize::from(list_area.width)),
                HitLine::Hit(hit) => hit_line(app, list, hit, usize::from(list_area.width)),
            })
            .collect();
        (lines, list.offset(), list.cursor())
    });

    Palette {
        filter: PromptLine {
            sigil: "g/",
            hint: Span::styled(" inside files", app.shades().ink(Ink::Quiet)),
            prompt: grep.prompt(),
            status: status(app),
        },
        lines,
        cursor: if grep.prompt().is_open() {
            None
        } else {
            cursor.checked_sub(offset)
        },
        lit: app.lit_item(offset),
        notice: notice(app),
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

/// `<icon> <name>  <folder>`, the folder relative to the tree's root.
fn heading(app: &App, path: &Path, width: usize) -> Line<'static> {
    let path = path.strip_prefix(app.root()).unwrap_or(path);
    let label = printable(path.as_os_str());
    let name = printable(path.file_name().unwrap_or_default());
    let (icon, colour) = app.glyphs().file_icon(&name);

    named_line(app, Span::styled(icon, colour), &label, &[], width)
}

/// `<line number>  <text>`, with the parts of the text that the query matches marked.
fn hit_line(app: &App, list: &HitList, hit: &Hit, width: usize) -> Line<'static> {
    let in_file = list.hits().iter().filter(|other| other.path == hit.path);
    let greatest = in_file.map(|other| other.line).max().unwrap_or(hit.line);
    let number_width = greatest.to_string().len().max(NUMBER_WIDTH);
    let number = format!("{:>number_width$}  ", hit.line);
    let room = width.saturating_sub(number.len());

    let text = printable(OsStr::new(&hit.snippet));
    let matches: Vec<_> = list.matcher().ranges(&text).collect();
    let first = matches.first().cloned().unwrap_or(0..0);
    let text = Excerpt::around(&text, &first, room, app.glyphs().ellipsis);

    let mut line = Line::from(Span::styled(number, app.shades().ink(Ink::Quiet)));
    line.extend(text.spans(Style::new(), &matches));

    line
}

fn searching(app: &App) -> String {
    format!("{} searching", app.glyphs().pending)
}

/// The line under the hits, or under the query while there are none: why the query can't run or its
/// search failed, else that the search has more to find, found nothing or stopped at [`LIMIT`].
fn notice(app: &App) -> Option<Line<'static>> {
    let grep = app.grep();
    if grep.prompt().is_open()
        && let Query::Invalid = grep.prompt().query()
    {
        return Some(Line::styled("invalid regex", theme::ERROR));
    }

    let text = match grep.list()?.progress() {
        Progress::Searching(hits) if hits.is_empty() => return None,
        Progress::Searching(_) => searching(app),
        Progress::Done(Err(error)) => {
            let error = printable(OsStr::new(&error.to_string()));
            return Some(Line::styled(error, theme::ERROR));
        }
        Progress::Done(Ok(hits)) if hits.hits.is_empty() => "no matches".to_owned(),
        Progress::Done(Ok(hits)) if hits.more => format!("only the first {LIMIT} show"),
        Progress::Done(Ok(_)) => return None,
    };

    Some(Line::styled(text, app.shades().ink(Ink::Quiet)))
}

/// The query line's status: the query's options, then how many hits there are in how many files, or
/// that the search has found none yet.
fn status(app: &App) -> Vec<Part> {
    let grep = app.grep();
    let mut parts = options(app, grep.prompt());
    let quiet = app.shades().ink(Ink::Quiet);
    let Some(list) = grep.list() else {
        return parts;
    };
    if list.hits().is_empty() {
        if let Progress::Searching(_) = list.progress() {
            parts.push(Span::styled(searching(app), quiet).into());
        }
        return parts;
    }

    let (pending, more) = match list.progress() {
        Progress::Searching(_) => (format!("{} ", app.glyphs().pending), ""),
        Progress::Done(Ok(hits)) if hits.more => (String::new(), "+"),
        Progress::Done(_) => (String::new(), ""),
    };
    let files = match list.file_count() {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let count = format!("{pending}{}{more} in {files}", list.hits().len());
    parts.push(Span::styled(count, quiet).into());

    parts
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use agent_filetree::grep::{GrepError, Grepped, Hits, Tool};
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    use agent_filetree::theme::{GlyphSet, Shades};
    use ratatui::style::Modifier;

    use super::*;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};
    use crate::ui::keys;
    use crate::ui::tests::{
        app_with_glyphs, band_rows, click_at, press, render_sized, row_text, typed,
        van_helsing_shades,
    };

    /// Text that sets the terminal's title when it is not drawn inert.
    const HOSTILE: &str = "evil\x1b]0;x\x07";

    fn hit(relative: &str, line: usize, snippet: &str) -> Hit {
        Hit {
            path: Path::new(ROOT).join(relative),
            line: NonZeroUsize::new(line).unwrap(),
            snippet: snippet.to_owned(),
        }
    }

    fn hits(hits: Vec<Hit>) -> Hits {
        Hits {
            tool: Tool::Rg,
            hits,
            more: false,
        }
    }

    fn failed(message: &str) -> GrepError {
        GrepError::Failed {
            tool: Tool::Rg,
            message: message.to_owned(),
        }
    }

    /// The app after `keys` ran a search that ended with `outcome`.
    fn searched(keys: &str, outcome: Result<Hits, GrepError>) -> App {
        let mut app = typed(keys);
        grepped(&mut app, Progress::Done(outcome));
        app
    }

    fn grepped(app: &mut App, progress: Progress) {
        let job = app.take_grep_job().unwrap();
        let grepped = Grepped {
            generation: job.generation,
            progress,
        };
        flow_for_event(app, AppEvent::Grepped(grepped), &test_fs::fixture_fs());
    }

    fn draw(app: &mut App) -> Terminal<TestBackend> {
        render_sized(app, 34, 12)
    }

    /// The rows of the list `app` draws at `width`, without the blanks at their ends.
    fn list_rows(app: &mut App, width: u16) -> Vec<String> {
        let screen = render_sized(app, width, 12).backend().to_string();
        screen
            .lines()
            .skip(2)
            .take(9)
            .map(|line| line.trim_matches('"').trim_end().to_owned())
            .filter(|line| !line.is_empty())
            .collect()
    }

    #[test]
    fn draws_a_search_in_progress() {
        let mut app = typed("g/main<CR>");
        let found = vec![hit("crates/core/lib.rs", 12, "fn main() {")];
        grepped(&mut app, Progress::Searching(found));

        insta::assert_snapshot!("searching", draw(&mut app).backend());
    }

    /// The rows between the query line, which is on the row after the header, and the row of keys.
    fn rows_under_the_query(app: &mut App, height: u16) -> Vec<String> {
        let terminal = render_sized(app, 34, height);
        let end = height - 1 - keys::rows(app, height);
        (2..end).map(|y| row_text(&terminal, y)).collect()
    }

    #[test]
    fn the_tree_stays_under_the_query_until_the_first_hits() {
        for height in [12, 20, 30] {
            let tree = rows_under_the_query(&mut typed(""), height);
            for keys in ["g/", "g/main", "g/main<CR>"] {
                let mut app = typed(keys);
                assert_eq!(rows_under_the_query(&mut app, height), tree, "{keys}");
            }

            let mut app = typed("g/main<CR>");
            let found = vec![hit("crates/core/lib.rs", 12, "fn main() {")];
            grepped(&mut app, Progress::Searching(found));
            let list = rows_under_the_query(&mut app, height).join("\n");
            assert!(list.contains("fn main() {"), "{list}");
            assert!(!list.contains("README.md"), "{list}");

            press(&mut app, "/<Esc>");
            assert_eq!(rows_under_the_query(&mut app, height), tree, "cleared");
        }
    }

    #[test]
    fn a_heading_never_ends_the_list() {
        let in_file =
            |file: &str, count| -> Vec<Hit> { (1..=count).map(|n| hit(file, n, "x")).collect() };
        for first in 1..=9 {
            let found = [in_file("AGENTS.md", first), in_file("README.md", 9)].concat();
            for progress in [
                Progress::Done(Ok(hits(found.clone()))),
                Progress::Searching(found.clone()),
            ] {
                let mut app = typed("g/x<CR>");
                grepped(&mut app, progress);

                let rows = list_rows(&mut app, 34);

                let last = rows.iter().rfind(|row| !row.contains("searching")).unwrap();
                assert!(!last.contains("README.md"), "{rows:?}");
            }
        }
    }

    #[test]
    fn draws_a_bad_regex() {
        insta::assert_snapshot!("bad_regex", draw(&mut typed("g/<C-r>(")).backend());
    }

    #[test]
    fn draws_the_hits_and_marks_the_cursor_row_while_they_have_the_keys() {
        let found = vec![
            hit("crates/core/lib.rs", 12, "fn main() {"),
            hit("docs/config.md", 3, "the main loop"),
        ];
        let mut app = searched("jg/<C-r><C-f>main<CR>", Ok(hits(found)));
        press(&mut app, "j");

        let terminal = draw(&mut app);

        insta::assert_snapshot!("hits", terminal.backend());
        let reversed_rows = |terminal: &Terminal<TestBackend>| -> Vec<u16> {
            let buffer = terminal.backend().buffer();
            (1..11)
                .filter(|&y| buffer[(0, y)].modifier == theme::CURSOR_ROW.add_modifier)
                .collect()
        };
        assert_eq!(reversed_rows(&terminal), [5]);

        app.set_shades(&van_helsing_shades());
        assert_eq!(band_rows(&draw(&mut app), 0), [5]);
        app.set_shades(&Shades::default());

        press(&mut app, "/");

        assert_eq!(reversed_rows(&draw(&mut app)), [] as [u16; 0]);
    }

    #[test]
    fn a_match_past_the_edge_starts_its_text_later() {
        let far = format!("{}needle = {}", "let x = 1; ".repeat(6), "y".repeat(40));
        let found = vec![hit("a.rs", 7, "needle"), hit("a.rs", 12345, &far)];
        let mut app = searched("g/needle<CR>", Ok(hits(found)));

        for width in [28, 34, 48] {
            let rows = list_rows(&mut app, width);

            assert_eq!(rows[1], "    7  needle", "{width}");
            assert!(rows[2].starts_with("12345  ~"), "{width}: {rows:?}");
            assert!(rows[2].contains("needle"), "{width}: {rows:?}");
            assert_eq!(rows[2].chars().count(), usize::from(width), "{rows:?}");
        }
    }

    #[test]
    fn each_match_is_underlined_in_the_accent() {
        let found = vec![hit("a.rs", 1, "let ab = AB;"), hit("a.rs", 2, "other")];
        let mut app = searched("g/ab<CR>", Ok(hits(found)));

        let terminal = draw(&mut app);

        let buffer = terminal.backend().buffer();
        let marked: Vec<_> = (0..34)
            .filter(|&x| buffer[(x, 3)].modifier.contains(Modifier::UNDERLINED))
            .map(|x| (x, buffer[(x, 3)].fg))
            .collect();
        assert_eq!(marked, [9, 10, 14, 15].map(|x| (x, theme::ACCENT)));
    }

    #[test]
    fn a_heading_takes_its_files_icon_in_its_types_colour() {
        let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Nerd, "");
        press(&mut app, "g/x<CR>");
        let found = vec![hit("src/main.rs", 1, "x")];
        grepped(&mut app, Progress::Done(Ok(hits(found))));
        draw(&mut app);

        let palette = palette(&app, Rect::new(0, 0, 60, 10));

        let (icon, colour) = app.glyphs().file_icon("main.rs");
        let drawn = &palette.lines[0].spans[0];
        assert_eq!((&*drawn.content, drawn.style.fg), (icon, Some(colour)));
    }

    #[test]
    fn the_folder_gives_way_to_the_name_and_loses_its_start_first() {
        let found = vec![hit("crates/agent-filetree/src/app/references.rs", 1, "x")];
        let mut app = searched("g/x<CR>", Ok(hits(found)));

        for (width, row) in [
            (60, ". references.rs  crates/agent-filetree/src/app"),
            (34, ". references.rs  ~filetree/src/app"),
            (20, ". references.rs  ~pp"),
            (16, ". references.rs"),
        ] {
            assert_eq!(list_rows(&mut app, width)[0], row, "{width}");
        }
    }

    #[test]
    fn a_click_turns_a_querys_options_on_and_off() {
        let mut app = typed("jg/x");
        for (label, keys) in [(".*", "jg/x<C-r>"), ("dir", "jg/x<C-f>")] {
            for expected in [keys, "jg/x"] {
                let row = row_text(&render_sized(&mut app, 34, 12), 1);
                let shown = [label, "regex", "in crates/"]
                    .into_iter()
                    .find_map(|text| row.find(text))
                    .unwrap();
                click_at(&mut app, (u16::try_from(shown).unwrap(), 1), 0);

                let mut expected = typed(expected);
                assert_eq!(
                    row_text(&render_sized(&mut app, 34, 12), 1),
                    row_text(&render_sized(&mut expected, 34, 12), 1),
                    "{label}"
                );
            }
        }
    }

    #[test]
    fn a_click_on_a_hit_opens_it() {
        let found = vec![hit("docs/config.md", 3, "x"), hit("README.md", 1, "x")];
        let mut app = searched("g/x<CR>", Ok(hits(found)));
        draw(&mut app);

        click_at(&mut app, (10, 2), 0);
        assert!(app.grep().is_active(), "a heading is not a hit");
        click_at(&mut app, (10, 5), 0);

        assert!(!app.grep().is_active());
        let cursor = app.rows()[app.cursor()].id;
        assert_eq!(app.tree().path(cursor), Path::new(ROOT).join("README.md"));
    }

    #[test]
    fn draws_the_notice_past_200() {
        let found = Hits {
            more: true,
            ..hits((1..=LIMIT).map(|n| hit("README.md", n, "e")).collect())
        };
        let mut app = searched("g/e<CR>", Ok(found));

        insta::assert_snapshot!("past_200", draw(&mut app).backend());
    }

    #[test]
    fn draws_no_matches() {
        let mut app = searched("g/zzz<CR>", Ok(hits(Vec::new())));

        insta::assert_snapshot!("no_matches", draw(&mut app).backend());
    }

    #[test]
    fn draws_a_tool_error() {
        let mut app = searched("g/x<CR>", Err(failed("regex parse error")));

        insta::assert_snapshot!("tool_error", draw(&mut app).backend());
    }

    #[test]
    fn draws_a_hostile_hit() {
        let found = vec![hit(&format!("{HOSTILE}.rs"), 1, HOSTILE)];
        let mut app = searched("g/x<CR>", Ok(hits(found)));

        insta::assert_snapshot!("hostile", draw(&mut app).backend());
    }

    /// The drawn screen can't show this: ratatui drops control characters as it draws.
    #[test]
    fn hit_text_is_inert() {
        let found = vec![hit(&format!("{HOSTILE}.rs"), 1, HOSTILE)];
        for outcome in [Ok(hits(found)), Err(failed(HOSTILE))] {
            let app = searched("g/x<CR>", outcome);

            let palette = palette(&app, Rect::new(0, 0, 60, 10));

            let text: String = palette
                .lines
                .iter()
                .chain(&palette.notice)
                .map(ToString::to_string)
                .collect();
            assert!(text.contains("evil"), "{text:?}");
            assert!(!text.contains(char::is_control), "{text:?}");
        }
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_query() {
        let mut terminal = draw(&mut typed("g/ab"));

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();

        // Under the header, in a pane too short for the blank row after it.
        assert_eq!((cursor.x, cursor.y), (4, 1));
    }
}

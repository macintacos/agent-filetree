//! The `g/` palette's rows, its notice and its query's status.

use std::ffi::OsStr;
use std::path::Path;

use agent_filetree::grep::{Hit, LIMIT, Progress};
use agent_filetree::theme::{self, Glyphs};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::app::{App, Grep, Query};
use crate::ui::palette::{Palette, Row};
use crate::ui::printable;
use crate::ui::search::{PromptLine, flags};

/// How many of `list_area`'s lines show hits: all but the notice's.
pub(super) fn hit_rows(app: &App, list_area: Rect) -> usize {
    let notice = notice(app.grep(), app.glyphs());
    usize::from(list_area.height).saturating_sub(usize::from(notice.is_some()))
}

/// The `g/` palette: the query, then `rows` hits from the list's offset on. No row is the
/// cursor's while the query has the keys, so a marked row always means `<CR>` acts on it.
pub(super) fn palette(app: &App, rows: usize) -> Palette<'_> {
    let grep = app.grep();
    let (hits, offset, cursor) = grep.list().map_or((&[][..], 0, 0), |list| {
        (list.hits(), list.offset(), list.cursor())
    });

    Palette {
        filter: PromptLine {
            sigil: "g/",
            prompt: grep.prompt(),
            status: status(grep, app.glyphs()),
        },
        rows: hits
            .iter()
            .skip(offset)
            .take(rows)
            .map(|hit| row(hit, app.root()))
            .collect(),
        cursor: if grep.prompt().is_open() {
            None
        } else {
            cursor.checked_sub(offset)
        },
        notice: notice(grep, app.glyphs()),
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

/// ` path:line: snippet`, the path relative to `root`.
fn row(hit: &Hit, root: &Path) -> Row {
    let path = hit.path.strip_prefix(root).unwrap_or(&hit.path);

    Row {
        line: Line::from(vec![
            Span::raw(" "),
            Span::raw(printable(path.as_os_str())),
            Span::styled(format!(":{}:", hit.line), theme::MUTED),
            Span::raw(format!(" {}", printable(OsStr::new(&hit.snippet)))),
        ]),
        label: Span::raw(""),
    }
}

/// The line under the hits: why the query can't run or its search failed, else that the search
/// still runs, found nothing or stopped at [`LIMIT`].
fn notice(grep: &Grep, glyphs: &Glyphs) -> Option<Line<'static>> {
    if grep.prompt().is_open()
        && let Query::Invalid = grep.prompt().query()
    {
        return Some(Line::styled("invalid regex", theme::ERROR));
    }

    let text = match grep.list()?.progress() {
        Progress::Searching(_) => format!("{} searching", glyphs.pending),
        Progress::Done(Err(error)) => {
            let error = printable(OsStr::new(&error.to_string()));
            return Some(Line::styled(error, theme::ERROR));
        }
        Progress::Done(Ok(hits)) if hits.hits.is_empty() => "no matches".to_owned(),
        Progress::Done(Ok(hits)) if hits.more => format!("only the first {LIMIT} hits are shown"),
        Progress::Done(Ok(_)) => return None,
    };

    Some(Line::styled(text, theme::MUTED))
}

/// The query line's status: the prompt's flags, then the hit count so far and, once the search
/// is done, the tool that found them.
fn status(grep: &Grep, glyphs: &Glyphs) -> Vec<Span<'static>> {
    let mut parts = flags(grep.prompt());
    let Some(list) = grep.list() else {
        return parts;
    };

    match list.progress() {
        Progress::Searching(hits) => {
            let count = format!("{} {}", glyphs.pending, hits.len());
            parts.push(Span::styled(count, theme::MUTED));
        }
        Progress::Done(Err(_)) => {}
        Progress::Done(Ok(hits)) => {
            let count = match (hits.hits.len(), hits.more) {
                (n, true) => format!("{n}+ hits"),
                (1, false) => "1 hit".to_owned(),
                (n, false) => format!("{n} hits"),
            };
            parts.push(Span::styled(count, theme::MUTED));
            parts.push(Span::styled(hits.tool.to_string(), theme::MUTED));
        }
    }

    parts
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use agent_filetree::grep::{GrepError, Grepped, Hits, Tool};
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    use agent_filetree::theme::Shades;

    use super::*;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, ROOT};
    use crate::ui::tests::{band_rows, press, render_sized, typed, van_helsing_shades};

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
        render_sized(app, 60, 12)
    }

    #[test]
    fn draws_a_search_in_progress() {
        let mut app = typed("g/main<CR>");
        let found = vec![hit("crates/core/lib.rs", 12, "fn main() {")];
        grepped(&mut app, Progress::Searching(found));

        insta::assert_snapshot!("searching", draw(&mut app).backend());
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
        assert_eq!(reversed_rows(&terminal), [3]);

        app.set_shades(van_helsing_shades());
        assert_eq!(band_rows(&draw(&mut app), 0), [3]);
        app.set_shades(Shades::default());

        press(&mut app, "/");

        assert_eq!(reversed_rows(&draw(&mut app)), [] as [u16; 0]);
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

            let palette = palette(&app, 10);

            let lines = palette.rows.iter().map(|row| &row.line);
            let text: String = lines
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

        // Under the title row; the fixture is in no repo, so there is no branch row.
        assert_eq!((cursor.x, cursor.y), (4, 1));
    }
}

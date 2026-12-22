//! The content search's hits list and its footer status.

use std::path::Path;

use agent_filetree::grep::{Hits, LIMIT};
use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::app::{Grep, HitList, Query};
use crate::ui::printable;
use crate::ui::search::flags;

/// The hits as `path:line: snippet` rows, paths relative to `root`, with the cursor row
/// highlighted; or one muted row while the search runs or found nothing, or its error.
#[derive(Debug)]
pub(super) struct GrepList<'a> {
    pub list: &'a HitList,
    pub root: &'a Path,
    pub glyphs: &'static Glyphs,
}

/// How many of `area`'s rows show hits: all but the notice row past [`LIMIT`].
pub(super) fn hit_rows(list: &HitList, area: Rect) -> usize {
    let notice = matches!(list.outcome(), Some(Ok(Hits { more: true, .. })));
    usize::from(area.height).saturating_sub(usize::from(notice))
}

impl Widget for GrepList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let hits = match self.list.outcome() {
            None => {
                let text = format!("{} searching", self.glyphs.pending);
                return Line::styled(text, theme::MUTED).render(area, buf);
            }
            Some(Err(error)) => {
                return Line::styled(error.to_string(), theme::ERROR).render(area, buf);
            }
            Some(Ok(hits)) if hits.hits.is_empty() => {
                return Line::styled("no matches", theme::MUTED).render(area, buf);
            }
            Some(Ok(hits)) => hits,
        };

        let shown = hit_rows(self.list, area);
        let rows = hits
            .hits
            .iter()
            .enumerate()
            .skip(self.list.offset())
            .take(shown);
        for (y, (index, hit)) in (area.y..).zip(rows) {
            let path = hit.path.strip_prefix(self.root).unwrap_or(&hit.path);
            let row = Rect::new(area.x, y, area.width, 1);
            Line::from(vec![
                Span::raw(printable(path.as_os_str())),
                Span::styled(format!(":{}:", hit.line), theme::MUTED),
                Span::raw(format!(" {}", hit.snippet)),
            ])
            .render(row, buf);
            if index == self.list.cursor() {
                buf.set_style(row, theme::CURSOR_ROW);
            }
        }

        if hits.more && area.height > 0 {
            let notice = format!("only the first {LIMIT} hits are shown");
            let row = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            Line::styled(notice, theme::MUTED).render(row, buf);
        }
    }
}

/// The `g/` line's status: the prompt's flags, then an invalid regex while typing, or the
/// list's hit count so far, joined once the search is done by the tool that found them.
pub(super) fn grep_status(grep: &Grep, glyphs: &Glyphs) -> Vec<Span<'static>> {
    let mut parts = flags(grep.prompt());
    if grep.prompt().is_open() {
        if let Query::Invalid = grep.prompt().query() {
            parts.push(Span::styled("invalid regex", theme::ERROR));
        }
    } else if let Some(list) = grep.list() {
        match list.outcome() {
            _ if !list.is_done() => {
                let count = format!("{} {}", glyphs.pending, list.hits().len());
                parts.push(Span::styled(count, theme::MUTED));
            }
            None | Some(Err(_)) => {}
            Some(Ok(hits)) => {
                let count = match (hits.hits.len(), hits.more) {
                    (n, true) => format!("{n}+ hits"),
                    (1, false) => "1 hit".to_owned(),
                    (n, false) => format!("{n} hits"),
                };
                parts.push(Span::styled(count, theme::MUTED));
                parts.push(Span::styled(hits.tool.to_string(), theme::MUTED));
            }
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use agent_filetree::grep::{GrepError, Grepped, Hit, Tool};
    use ratatui::backend::Backend;

    use super::*;
    use crate::app::{App, AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{press, render, typed};

    fn hit(app: &App, relative: &str, line: usize, snippet: &str) -> Hit {
        Hit {
            path: app.root().join(relative),
            line: NonZeroUsize::new(line).unwrap(),
            snippet: snippet.to_owned(),
        }
    }

    fn grepped(app: &mut App, outcome: Result<Hits, GrepError>) {
        let job = app.take_grep_job().unwrap();
        let grepped = Grepped {
            generation: job.generation,
            outcome,
            done: true,
        };
        flow_for_event(app, AppEvent::Grepped(grepped), &test_fs::fixture_fs());
    }

    fn hits(hits: Vec<Hit>, more: bool) -> Hits {
        Hits {
            tool: Tool::Rg,
            hits,
            more,
        }
    }

    #[test]
    fn draws_the_prompt() {
        let terminal = render(&mut typed("g/<C-r>fn ma"));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_a_search_in_progress() {
        let terminal = render(&mut typed("g/main<CR>"));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_the_hits_with_the_cursor_row() {
        let mut app = typed("g/main<CR>");
        let found = vec![
            hit(&app, "crates/core/lib.rs", 12, "fn main() {"),
            hit(&app, "docs/config.md", 3, "the main loop"),
        ];
        grepped(&mut app, Ok(hits(found, false)));
        press(&mut app, "j");

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
        let reversed = |y| terminal.backend().buffer()[(0, y)].modifier;
        assert_eq!(reversed(5), theme::CURSOR_ROW.add_modifier);
        assert!(reversed(4).is_empty());
    }

    #[test]
    fn draws_the_notice_past_200() {
        let mut app = typed("g/e<CR>");
        let found = (1..=LIMIT)
            .map(|n| hit(&app, "README.md", n, "e"))
            .collect();
        grepped(&mut app, Ok(hits(found, true)));

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_no_matches() {
        let mut app = typed("g/zzz<CR>");
        grepped(&mut app, Ok(hits(Vec::new(), false)));

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_a_tool_error() {
        let mut app = typed("g/x<CR>");
        let error = GrepError::Failed {
            tool: Tool::Rg,
            message: "regex parse error".to_owned(),
        };
        grepped(&mut app, Err(error));

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn draws_a_name_search_opened_over_the_hits() {
        let mut app = typed("g/x<CR>");
        let found = vec![hit(&app, "README.md", 1, "x")];
        grepped(&mut app, Ok(hits(found, false)));
        press(&mut app, "/ab");

        let mut terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
        let cursor = terminal.backend_mut().get_cursor_position().unwrap();
        assert_eq!((cursor.x, cursor.y), (3, 11));
    }

    #[test]
    fn draws_the_prompt_line_beside_the_mark_count() {
        let mut app = typed("vg/main<CR>");
        let found = vec![hit(&app, "crates/core/lib.rs", 12, "fn main() {")];
        grepped(&mut app, Ok(hits(found, false)));

        let terminal = render(&mut app);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn renders_a_hostile_path_inert() {
        let mut app = typed("g/x<CR>");
        let found = vec![hit(&app, "evil\x1b]0;x\x07.rs", 1, "x")];
        grepped(&mut app, Ok(hits(found, false)));

        let terminal = render(&mut app);

        let text = terminal.backend().to_string();
        assert!(!text.contains('\x1b') && !text.contains('\x07'), "{text}");
        insta::assert_snapshot!(terminal.backend());
    }
}

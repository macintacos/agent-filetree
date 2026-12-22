//! The `zi` palette's rows: the recent folders its filter finds, or why there are none.

use std::ffi::OsStr;

use agent_filetree::theme::{self, Glyphs};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::app::{App, Jump};
use crate::ui::palette::{self, Palette, Row};
use crate::ui::printable;
use crate::ui::search::PromptLine;

/// The `zi` palette over `area`: the filter, then the matching folders from `jump`'s offset on.
pub(super) fn palette<'a>(app: &'a App, jump: &'a Jump, area: Rect) -> Palette<'a> {
    let glyphs = app.glyphs();
    let rows: Vec<Row> = jump
        .matching()
        .skip(jump.offset())
        .take(palette::list_height(area))
        .map(|folder| {
            let label = printable(OsStr::new(&folder.label));
            Row {
                line: row_line(glyphs, &label, usize::from(area.width)),
                label: Span::raw(""),
            }
        })
        .collect();

    Palette {
        filter: PromptLine {
            sigil: "zi ",
            prompt: jump.filter(),
            status: vec![Span::styled("recent folders", theme::MUTED)],
        },
        notice: rows.is_empty().then(|| notice(glyphs, jump)),
        cursor: jump.cursor().checked_sub(jump.offset()),
        rows,
        band: app.cursor_band(),
    }
}

/// Why no folder shows.
fn notice(glyphs: &Glyphs, jump: &Jump) -> Line<'static> {
    let text = match jump.folders() {
        None => format!("ranking{}", glyphs.ellipsis),
        Some([]) => "no recent folders".to_owned(),
        Some(_) => "no matches".to_owned(),
    };

    Line::styled(text, theme::MUTED)
}

/// ` <glyph> <parent/><name>` in at most `width` columns, the label cut from the left behind
/// the ellipsis when it does not fit so the folder's name stays.
fn row_line(glyphs: &Glyphs, label: &str, width: usize) -> Line<'static> {
    let prefix = format!(" {} ", glyphs.folder_closed);
    let room = width.saturating_sub(Span::raw(&prefix).width());
    let label = fit(label, room, glyphs.ellipsis);
    let name_start = label.rfind('/').map_or(0, |i| i + 1);
    let (parent, name) = label.split_at(name_start);

    Line::from(vec![
        Span::styled(prefix, theme::FOLDER),
        Span::styled(parent.to_owned(), theme::MUTED),
        Span::styled(name.to_owned(), theme::FOLDER),
    ])
}

/// `label`, or its longest tail behind `ellipsis` that fits `room` columns when it is wider.
pub(super) fn fit(label: &str, room: usize, ellipsis: &str) -> String {
    if Span::raw(label).width() <= room {
        return label.to_owned();
    }
    let room = room.saturating_sub(Span::raw(ellipsis).width());
    let start = label
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| Span::raw(&label[i..]).width() <= room)
        .unwrap_or(label.len());

    format!("{ellipsis}{}", &label[start..])
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use agent_filetree::recent::{Ranking, RecentFolder};
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};

    use super::*;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{band_rows, press, render_sized, typed, van_helsing_band};

    const LABELS: [&str; 3] = ["~/code/agent-filetree", "~/code/rex", "/tmp/scratch"];

    /// The app with the palette open and `labels` ranked into it.
    fn ranked(labels: &[&str]) -> App {
        let mut app = typed("zi");
        let folders = labels
            .iter()
            .map(|label| RecentFolder {
                path: PathBuf::from(label.replace('~', "/home")),
                label: (*label).to_owned(),
            })
            .collect();
        let ranking = Ranking {
            root: app.root().to_path_buf(),
            folders,
        };
        flow_for_event(&mut app, AppEvent::Ranked(ranking), &test_fs::fixture_fs());
        app
    }

    /// Ranks `labels` into the palette, presses `<Down>` `downs` times, and draws a `width` by
    /// `height` frame.
    fn draw_frame(labels: &[&str], downs: usize, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut app = ranked(labels);
        for _ in 0..downs {
            press(&mut app, "<Down>");
        }

        render_sized(&mut app, width, height)
    }

    #[test]
    fn draws_the_ranked_folders() {
        insta::assert_snapshot!("folders", draw_frame(&LABELS, 1, 60, 12).backend());
    }

    #[test]
    fn draws_the_folders_the_filter_finds() {
        for (state, filter) in [("filtered", "agent"), ("no_matches", "zzz")] {
            let mut app = ranked(&LABELS);
            press(&mut app, filter);

            insta::assert_snapshot!(state, render_sized(&mut app, 60, 12).backend());
        }
    }

    #[test]
    fn says_it_is_ranking() {
        let terminal = render_sized(&mut typed("zi"), 60, 12);

        insta::assert_snapshot!("ranking", terminal.backend());
    }

    #[test]
    fn says_when_there_is_nothing_to_offer() {
        insta::assert_snapshot!("no_folders", draw_frame(&[], 0, 60, 12).backend());
    }

    #[test]
    fn cuts_a_wide_label_from_the_left() {
        let labels = ["~/code/a/very/deeply/nested/path/to/a-folder-named-target"];

        insta::assert_snapshot!("cut_label", draw_frame(&labels, 0, 40, 12).backend());
    }

    #[test]
    fn cuts_a_label_of_wide_characters_from_the_left() {
        let labels = ["~/写真/プロジェクト/とても長いフォルダの名前"];

        let terminal = draw_frame(&labels, 0, 30, 12);

        insta::assert_snapshot!("cut_wide_characters", terminal.backend());
    }

    #[test]
    fn the_selected_row_is_highlighted() {
        let terminal = draw_frame(&LABELS, 1, 60, 12);
        let buffer = terminal.backend().buffer();
        let highlighted_columns = |y: u16| {
            (0..60)
                .filter(|&x| buffer[(x, y)].modifier == theme::CURSOR_ROW.add_modifier)
                .count()
        };

        // The folders start under the title row and the filter line.
        assert_eq!([2, 3, 4].map(highlighted_columns), [0, 60, 0]);
    }

    #[test]
    fn the_selected_row_is_on_the_band() {
        let mut app = ranked(&LABELS);
        app.set_cursor_band(Some(van_helsing_band()));
        press(&mut app, "<Down>");

        assert_eq!(band_rows(&render_sized(&mut app, 60, 12), 0), [3]);
    }

    #[test]
    fn keeps_the_selection_drawn_in_a_short_frame() {
        let terminal = draw_frame(&LABELS, 2, 48, 4);

        assert!(terminal.backend().to_string().contains("scratch"));
    }

    /// The drawn screen can't show this: ratatui drops control characters as it draws.
    #[test]
    fn folder_labels_are_inert() {
        let app = ranked(&["/tmp/evil\x1b]0;x\x07/folder\x1b[2J"]);

        let palette = palette(&app, app.jump().unwrap(), Rect::new(0, 0, 60, 10));

        let text: String = palette
            .rows
            .iter()
            .map(|row| row.line.to_string())
            .collect();
        assert!(text.contains("evil") && text.contains("folder"), "{text:?}");
        assert!(!text.contains(char::is_control), "{text:?}");
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_filter() {
        let mut terminal = render_sized(&mut typed("ziab"), 60, 12);

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();

        // Under the title row; the fixture is in no repo, so there is no branch row.
        assert_eq!((cursor.x, cursor.y), (5, 1));
    }
}

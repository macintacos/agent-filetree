//! The `zi` picker: recent folders in a bordered box, the selected one highlighted.

use std::ffi::OsStr;

use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use super::{overlay_area, overlay_block};
use crate::app::Jump;

const TITLE: &str = " Recent folders ";
const HINT: &str = " <CR> jump  <Esc> close ";

/// Draws `jump`'s folders in a bordered box centred over the area it draws on, sized to its
/// content and clipped to the area.
pub struct JumpPicker<'a> {
    pub jump: &'a Jump,
    pub glyphs: &'a Glyphs,
}

impl Widget for JumpPicker<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let folders = self.jump.folders();
        let labels: Vec<String> = folders
            .unwrap_or_default()
            .iter()
            .map(|folder| super::printable(OsStr::new(&folder.label)))
            .collect();
        let lines: Vec<Line> = match folders {
            None => vec![Line::styled(
                format!("ranking{}", self.glyphs.ellipsis),
                theme::MUTED,
            )],
            Some([]) => vec![Line::styled("no recent folders", theme::MUTED)],
            Some(_) => labels
                .iter()
                .map(|label| row_line(self.glyphs, label, usize::MAX))
                .collect(),
        };
        let width = lines
            .iter()
            .map(Line::width)
            .chain([Line::from(TITLE).width(), Line::from(HINT).width()])
            .max()
            .unwrap_or_default();

        let area = overlay_area(area, width + 4, lines.len() + 2);

        let block = overlay_block(self.glyphs, TITLE, HINT);
        let inner = block.inner(area);
        Clear.render(area, buf);
        block.render(area, buf);

        if labels.is_empty() {
            buf.set_line(inner.x, inner.y, &lines[0], inner.width);
            return;
        }
        let cursor = self.jump.cursor();
        let first_shown = cursor.saturating_sub(usize::from(inner.height.saturating_sub(1)));
        for (y, (row, label)) in
            (inner.top()..inner.bottom()).zip(labels.iter().enumerate().skip(first_shown))
        {
            let line = row_line(self.glyphs, label, usize::from(inner.width));
            buf.set_line(inner.x, y, &line, inner.width);
            if row == cursor {
                buf.set_style(Rect::new(inner.x, y, inner.width, 1), theme::CURSOR_ROW);
            }
        }
    }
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
    use agent_filetree::theme;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::{App, AppEvent, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs};
    use crate::ui::draw;
    use crate::ui::tests::app_with_config;

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn render(labels: Option<&[&str]>, downs: usize, width: u16) -> String {
        draw_frame(labels, downs, width, 12).backend().to_string()
    }

    /// Opens the picker, lands `labels` as its folders unless `None`, presses `j` `downs`
    /// times, and draws a `width` by `height` frame.
    fn draw_frame(
        labels: Option<&[&str]>,
        downs: usize,
        width: u16,
        height: u16,
    ) -> Terminal<TestBackend> {
        let mut app: App = app_with_config(test_fs::fixture(), "");
        let fs = MemFs::default();
        flow_for_input(&mut app, &key(KeyCode::Char('z')), &fs);
        flow_for_input(&mut app, &key(KeyCode::Char('i')), &fs);
        if let Some(labels) = labels {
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
            flow_for_event(&mut app, AppEvent::Ranked(ranking), &fs);
        }
        for _ in 0..downs {
            flow_for_input(&mut app, &key(KeyCode::Char('j')), &fs);
        }

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, &mut app, test_fs::now()))
            .unwrap();
        terminal
    }

    const LABELS: [&str; 3] = ["~/code/agent-filetree", "~/code/rex", "/tmp/scratch"];

    #[test]
    fn lists_ranked_folders() {
        insta::assert_snapshot!(render(Some(&LABELS), 1, 48));
    }

    #[test]
    fn the_selected_row_is_highlighted() {
        let terminal = draw_frame(Some(&LABELS), 1, 48, 12);
        let buffer = terminal.backend().buffer();
        let modifiers = theme::CURSOR_ROW.add_modifier;
        let highlighted_columns = |y: u16| -> Vec<u16> {
            (0..48)
                .filter(|&x| buffer[(x, y)].modifier.contains(modifiers))
                .collect()
        };

        // The 28 by 5 box over the tree pane: inner columns 12..36, rows 5..8.
        assert_eq!(highlighted_columns(6), (12..36).collect::<Vec<_>>());
        assert_eq!(highlighted_columns(5), Vec::<u16>::new());
        assert_eq!(highlighted_columns(7), Vec::<u16>::new());
    }

    #[test]
    fn keeps_the_selection_drawn_in_a_short_frame() {
        let terminal = draw_frame(Some(&LABELS), 2, 48, 4);

        assert!(terminal.backend().to_string().contains("scratch"));
    }

    #[test]
    fn cuts_a_label_of_wide_characters_from_the_left() {
        let labels = ["~/写真/プロジェクト/とても長いフォルダの名前"];

        insta::assert_snapshot!(render(Some(&labels), 0, 30));
    }

    #[test]
    fn says_it_is_ranking() {
        insta::assert_snapshot!(render(None, 0, 48));
    }

    #[test]
    fn says_when_there_is_nothing_to_offer() {
        insta::assert_snapshot!(render(Some(&[]), 0, 48));
    }

    #[test]
    fn cuts_a_wide_label_from_the_left() {
        let labels = ["~/code/a/very/deeply/nested/path/to/a-folder-named-target"];

        insta::assert_snapshot!(render(Some(&labels), 0, 40));
    }
}

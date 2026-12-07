//! The `zi` picker: recent folders in a bordered box, the selected one highlighted.

use std::ffi::OsStr;

use agent_filetree::theme::{self, Glyphs};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Widget};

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
        let prefix = self.glyphs.folder_closed.chars().count() + 2;
        let content = labels
            .iter()
            .map(|label| label.chars().count() + prefix)
            .max()
            .unwrap_or_default()
            .max(HINT.len());
        let rows = labels.len().max(1);

        let [area] = Layout::horizontal([Constraint::Length(saturate(content + 4))])
            .flex(Flex::Center)
            .areas(area);
        let [area] = Layout::vertical([Constraint::Length(saturate(rows + 2))])
            .flex(Flex::Center)
            .areas(area);
        let inner = usize::from(area.width.saturating_sub(4));

        let lines = match folders {
            None => vec![Line::styled(
                format!("ranking{}", self.glyphs.ellipsis),
                theme::MUTED,
            )],
            Some([]) => vec![Line::styled("no recent folders", theme::MUTED)],
            Some(_) => labels
                .iter()
                .enumerate()
                .map(|(row, label)| {
                    let line = row_line(self.glyphs, label, inner);
                    if row == self.jump.cursor() {
                        line.patch_style(theme::CURSOR_ROW)
                    } else {
                        line
                    }
                })
                .collect(),
        };

        let block = Block::bordered()
            .border_set(self.glyphs.border)
            .border_style(theme::MUTED)
            .padding(Padding::horizontal(1))
            .title(TITLE)
            .title_bottom(Line::from(HINT).right_aligned());
        Clear.render(area, buf);
        Paragraph::new(lines).block(block).render(area, buf);
    }
}

fn saturate(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// ` <glyph> <parent/><name>`, padded to `width`, the label cut from the left behind the
/// ellipsis when it does not fit so the folder's name stays.
fn row_line(glyphs: &Glyphs, label: &str, width: usize) -> Line<'static> {
    let prefix = format!(" {} ", glyphs.folder_closed);
    let room = width.saturating_sub(prefix.chars().count());
    let label = fit(label, room, glyphs.ellipsis);
    let split = label.rfind('/').map_or(0, |i| i + 1);
    let (parent, name) = label.split_at(split);
    let pad = room.saturating_sub(label.chars().count());

    Line::from(vec![
        Span::styled(prefix, theme::FOLDER),
        Span::styled(parent.to_owned(), theme::MUTED),
        Span::styled(name.to_owned(), theme::FOLDER),
        Span::styled(" ".repeat(pad), Style::new()),
    ])
}

/// `label`, or its last `room - 1` characters behind `ellipsis` when it is longer than `room`.
fn fit(label: &str, room: usize, ellipsis: &str) -> String {
    let len = label.chars().count();
    if len <= room {
        return label.to_owned();
    }
    let kept: String = label.chars().skip(len + 1 - room.max(1)).collect();
    format!("{ellipsis}{kept}")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use agent_filetree::recent::RecentFolder;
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

    /// Opens the picker, lands `labels` as its folders unless `None`, presses `j` `downs`
    /// times, and draws a `width`-column frame.
    fn render(labels: Option<&[&str]>, downs: usize, width: u16) -> String {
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
            flow_for_event(&mut app, AppEvent::Ranked(folders), &fs);
        }
        for _ in 0..downs {
            flow_for_input(&mut app, &key(KeyCode::Char('j')), &fs);
        }

        let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|frame| draw(frame, &mut app, test_fs::now()))
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn lists_ranked_folders_with_the_selection() {
        let labels = ["~/code/agent-filetree", "~/code/rex", "/tmp/scratch"];

        insta::assert_snapshot!(render(Some(&labels), 1, 48));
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

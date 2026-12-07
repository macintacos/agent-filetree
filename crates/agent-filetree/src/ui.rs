//! Rendering the companion's regions.

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::Paragraph;

use crate::app::App;

const FEED_ROWS: u16 = 5;

/// Draws the header, tree, activity feed and footer.
pub fn draw(frame: &mut Frame, app: &App) {
    let [header, tree, feed, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(FEED_ROWS),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    // tests/it/lifecycle.rs waits for this name as its first-frame signal.
    frame.render_widget(Paragraph::new(root_name(app.root())), header);
    frame.render_widget(Paragraph::new("No files yet"), tree);
    frame.render_widget(Paragraph::new("No activity yet"), feed);
    // Must match app::flow_for_input until EXC-2469's keymap generates it.
    frame.render_widget(Paragraph::new("q quit"), footer);
}

/// The root's final component (the whole path for `/`), with control characters dropped so a
/// hostile directory name cannot write escape sequences to the terminal.
fn root_name(root: &Path) -> String {
    root.file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::{draw, root_name};
    use crate::app::App;

    fn render(app: &App) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal
    }

    #[test]
    fn draws_the_four_regions() {
        let terminal = render(&App::new(PathBuf::from("/work/agent-filetree")));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn header_drops_control_characters_from_the_root_name() {
        let terminal = render(&App::new(PathBuf::from("/work/evil\u{1b}[2Jname")));

        let text = terminal.backend().to_string();
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(text.contains("evil[2Jname"), "{text}");
    }

    #[test]
    fn root_name_drops_c0_and_c1_control_characters() {
        assert_eq!(
            root_name(Path::new("/work/evil\u{1b}[2Jname")),
            "evil[2Jname"
        );
        assert_eq!(root_name(Path::new("/work/evil\u{9b}2Jname")), "evil2Jname");
    }

    #[test]
    fn root_name_of_the_filesystem_root_is_a_slash() {
        assert_eq!(root_name(Path::new("/")), "/");
    }
}

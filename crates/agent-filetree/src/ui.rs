//! Rendering the companion's regions.

mod help;
mod tree_view;

use std::ffi::OsStr;
use std::num::NonZeroU16;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::config::Section;
use agent_filetree::keymap::Keymap;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::Paragraph;
use serde::Deserialize;

use crate::app::{self, App};
use crate::ui::help::Help;
use crate::ui::tree_view::TreeView;

/// `[feed]`: the activity feed's rows.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    pub height: NonZeroU16,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            height: const { NonZeroU16::new(5).expect("5 is nonzero") },
        }
    }
}

impl Section for Feed {
    const NAME: &'static str = "feed";
}

/// Draws the header, tree, activity feed and footer, and the help overlay over them when it is
/// open; `now` dates the tree's ages. Records the tree area's height with `App::set_viewport`,
/// so scrolling knows the page size.
pub fn draw(frame: &mut Frame, app: &mut App, now: SystemTime) {
    let [header, tree, feed, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(app.feed_height().get()),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    // tests/it/lifecycle.rs waits for this name as its first-frame signal.
    frame.render_widget(Paragraph::new(root_name(app.root())), header);
    app.set_viewport(usize::from(tree.height));
    frame.render_widget(
        TreeView {
            tree: app.tree(),
            rows: app.rows(),
            offset: app.offset(),
            cursor: app.cursor(),
            glyphs: app.glyphs(),
            now,
        },
        tree,
    );
    frame.render_widget(Paragraph::new("No activity yet"), feed);
    frame.render_widget(Paragraph::new(key_hint(app.keymap())), footer);

    if app.is_help_open() {
        frame.render_widget(
            Help {
                keymap: app.keymap(),
                glyphs: app.glyphs(),
            },
            frame.area(),
        );
    }
}

/// The help and quit actions' first keys and names, leaving out one with no key.
fn key_hint(keymap: &Keymap) -> String {
    [&app::HELP, &app::QUIT]
        .into_iter()
        .filter_map(|action| {
            let key = keymap.keys(action).first()?;
            Some(format!("{key} {}", action.name))
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// The root's final component (the whole path for `/`), printable.
fn root_name(root: &Path) -> String {
    printable(root.file_name().unwrap_or(root.as_os_str()))
}

/// `text` with control characters dropped, so a hostile name cannot write escape sequences to
/// the terminal.
fn printable(text: &OsStr) -> String {
    text.to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agent_filetree::config::Config;
    use agent_filetree::keymap::Keymap;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::tree::{SortOrder, Tree};
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::{Feed, draw, root_name};
    use crate::app::{App, Sections, actions, flow_for_input};
    use crate::test_fs::{self, MemFs};

    fn render(app: &mut App) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, test_fs::now()))
            .unwrap();
        terminal
    }

    pub(super) fn app_with_config(tree: Tree, text: &str) -> App {
        let keymap = Keymap::load(&mut Config::new(text), &actions()).unwrap();
        App::new(
            tree,
            GlyphSet::Text,
            Sections {
                keymap,
                feed: Feed::default(),
            },
        )
    }

    fn app(tree: Tree) -> App {
        app_with_config(tree, "")
    }

    #[test]
    fn draws_the_four_regions() {
        let terminal = render(&mut app(test_fs::fixture()));

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn drawing_sizes_the_scroll_to_the_tree_area() {
        let mut app = app(test_fs::fixture());
        let go_to_bottom = Event::Key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));

        render(&mut app);
        flow_for_input(&mut app, &go_to_bottom, &MemFs::default());

        // 12 rows less the header, the default 5-row feed and the footer.
        assert_eq!(app.offset(), app.rows().len() - 5);
    }

    #[test]
    fn footer_shows_the_remapped_quit_key() {
        let terminal = render(&mut app_with_config(
            test_fs::fixture(),
            "[keymap]\nquit = [\"x\"]\n",
        ));

        let text = terminal.backend().to_string();
        assert!(text.contains("x quit"), "{text}");
        assert!(!text.contains("q quit"), "{text}");
    }

    #[test]
    fn footer_leaves_out_an_unbound_help_key() {
        let terminal = render(&mut app_with_config(
            test_fs::fixture(),
            "[keymap]\nhelp = []\n",
        ));

        let footer = terminal.backend().to_string();
        let footer = footer.lines().last().unwrap();
        assert!(footer.contains("q quit"), "{footer}");
        assert!(!footer.contains("help"), "{footer}");
    }

    #[test]
    fn header_drops_control_characters_from_the_root_name() {
        let root = PathBuf::from("/work/evil\u{1b}[2Jname");
        let tree = Tree::new(&root, SortOrder::default(), &MemFs::default()).unwrap();

        let terminal = render(&mut app(tree));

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

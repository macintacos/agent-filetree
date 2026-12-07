//! Clicks and the wheel: what a mouse event does to the tree and the preview.

use std::time::{Duration, Instant};

use agent_filetree::tree::Fs;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::preview::Region;
use super::view::Direction;
use super::{App, Flow};

/// The tree and preview areas the last frame drew, which clicks and the wheel hit-test.
#[derive(Debug, Default)]
pub(super) struct Areas {
    tree: Rect,
    preview: Option<Rect>,
}

/// The longest gap between two clicks on one row that opens it.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// How many rows one turn of the wheel scrolls.
const WHEEL_ROWS: usize = 3;

/// A left click on a tree row moves the cursor there (Ctrl toggles its mark, Shift extends the
/// range to it, and a second click within `DOUBLE_CLICK` opens it); the wheel scrolls the
/// region under the pointer. Anything else, and everything while help or the search prompt is
/// open, is ignored. A click or a wheel turn also clears the notice; `now` times double-clicks.
pub fn flow_for_mouse(app: &mut App, event: MouseEvent, fs: &impl Fs, now: Instant) -> Flow {
    if app.help_open || app.search.is_open() {
        return Flow::Continue;
    }

    let (column, row) = (event.column, event.row);
    let flow = match event.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            match row_at(app.areas.tree, app.offset(), app.rows.len(), column, row) {
                Some(index) => app.click(index, event.modifiers, now, fs),
                None => Flow::Continue,
            }
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let direction = if event.kind == MouseEventKind::ScrollDown {
                Direction::Down
            } else {
                Direction::Up
            };
            let at = Position::new(column, row);
            if app.areas.preview.is_some_and(|area| area.contains(at)) {
                app.wheel(Region::Preview, direction)
            } else if app.areas.tree.contains(at) {
                app.wheel(Region::Tree, direction)
            } else {
                Flow::Continue
            }
        }
        _ => return Flow::Continue,
    };

    if app.notice.take().is_some() {
        Flow::Redraw
    } else {
        flow
    }
}

/// The index of the row drawn at (`column`, `row`) in a tree drawn in `area` from row
/// `offset`, among `len` rows.
fn row_at(area: Rect, offset: usize, len: usize, column: u16, row: u16) -> Option<usize> {
    if !area.contains(Position::new(column, row)) {
        return None;
    }
    let index = offset + usize::from(row - area.y);

    (index < len).then_some(index)
}

impl App {
    /// Records the areas the tree and the preview were drawn in, for hit-testing.
    pub fn set_areas(&mut self, tree: Rect, preview: Option<Rect>) {
        self.areas = Areas { tree, preview };
    }

    fn click(&mut self, row: usize, modifiers: KeyModifiers, now: Instant, fs: &impl Fs) -> Flow {
        if modifiers.contains(KeyModifiers::CONTROL) {
            self.toggle_mark_at(row);
            return Flow::Redraw;
        }
        if modifiers.contains(KeyModifiers::SHIFT) {
            self.extend_marks_to(row);
            return Flow::Redraw;
        }

        let id = self.rows[row].id;
        let double = self
            .last_click
            .is_some_and(|(last, at)| last == id && now.duration_since(at) <= DOUBLE_CLICK);
        self.marks.drop_range();
        self.view.move_to(row, self.rows.len());
        self.leave_preview();
        if double {
            self.open(fs);
            self.last_click = None;
        } else {
            self.last_click = Some((id, now));
        }

        Flow::Redraw
    }

    fn wheel(&mut self, region: Region, direction: Direction) -> Flow {
        let (view, len) = self.region_view(region);
        view.scroll(direction, WHEEL_ROWS, len);
        Flow::Redraw
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use agent_filetree::preview::{Content, PreviewDone};
    use agent_filetree::tree::Kind;
    use ratatui::text::Line;

    use super::*;
    use crate::app::tests::{app, feed, summary};
    use crate::test_fs;

    const TREE: Rect = Rect::new(0, 1, 40, 5);

    fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers,
        }
    }

    fn click(row: u16, modifiers: KeyModifiers) -> MouseEvent {
        mouse(MouseEventKind::Down(MouseButton::Left), 2, row, modifiers)
    }

    /// The fixture app, five tree rows tall, drawn at `TREE` with no preview.
    fn mouse_app() -> App {
        let mut app = app();
        app.set_viewport(5);
        app.set_areas(TREE, None);
        app
    }

    fn marked(app: &App) -> Vec<usize> {
        (0..app.rows().len())
            .filter(|&row| app.marks().contains(&app.tree().path(app.rows()[row].id)))
            .collect()
    }

    fn cursor_path(app: &App) -> PathBuf {
        app.tree().path(app.rows()[app.cursor()].id)
    }

    #[test]
    fn a_click_moves_the_cursor_to_the_row() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        let flow = flow_for_mouse(&mut app, click(3, KeyModifiers::NONE), &fs, t0);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.cursor(), 2);
    }

    #[test]
    fn a_click_outside_the_rows_does_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        let outside = mouse(
            MouseEventKind::Down(MouseButton::Left),
            50,
            3,
            KeyModifiers::NONE,
        );
        assert_eq!(flow_for_mouse(&mut app, outside, &fs, t0), Flow::Continue);
        assert_eq!(
            flow_for_mouse(&mut app, click(0, KeyModifiers::NONE), &fs, t0),
            Flow::Continue
        );

        app.set_viewport(20);
        app.set_areas(Rect::new(0, 1, 40, 20), None);
        let rows = u16::try_from(app.rows().len()).unwrap();
        let below = click(1 + rows, KeyModifiers::NONE);
        assert_eq!(flow_for_mouse(&mut app, below, &fs, t0), Flow::Continue);
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn ctrl_click_toggles_a_mark() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, t0);
        assert_eq!(marked(&app), [2]);
        assert_eq!(app.cursor(), 2);

        let later = t0 + Duration::from_millis(100);
        flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, later);
        assert!(app.marks().is_empty());
    }

    #[test]
    fn shift_click_marks_the_range_from_the_last_click() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        flow_for_mouse(&mut app, click(2, KeyModifiers::NONE), &fs, t0);
        let later = t0 + Duration::from_millis(1000);
        flow_for_mouse(&mut app, click(5, KeyModifiers::SHIFT), &fs, later);

        assert_eq!(marked(&app), [1, 2, 3, 4]);
        assert_eq!(app.cursor(), 4);
    }

    #[test]
    fn a_double_click_opens_the_row() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();
        let soon = t0 + Duration::from_millis(300);

        let mut folder = mouse_app();
        feed(&mut folder, "6j", &fs);
        let rows = folder.rows().len();
        flow_for_mouse(&mut folder, click(5, KeyModifiers::NONE), &fs, t0);
        flow_for_mouse(&mut folder, click(5, KeyModifiers::NONE), &fs, soon);
        assert_eq!(folder.rows().len(), rows + 1);

        let mut file = mouse_app();
        feed(&mut file, "7j", &fs);
        flow_for_mouse(&mut file, click(5, KeyModifiers::NONE), &fs, t0);
        let flow = flow_for_mouse(&mut file, click(5, KeyModifiers::NONE), &fs, soon);
        assert_eq!(
            summary(&file, &flow),
            "Redraw agent-filetree cursor=7 a-file-name-longer-than-thirty-cells.txt offset=3 rows=17 preview active",
        );
    }

    #[test]
    fn slow_or_separate_clicks_do_not_open() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();

        let mut slow = mouse_app();
        feed(&mut slow, "7j", &fs);
        flow_for_mouse(&mut slow, click(5, KeyModifiers::NONE), &fs, t0);
        let late = t0 + Duration::from_millis(600);
        flow_for_mouse(&mut slow, click(5, KeyModifiers::NONE), &fs, late);
        assert!(!slow.is_preview_visible());

        let mut separate = mouse_app();
        feed(&mut separate, "7j", &fs);
        flow_for_mouse(&mut separate, click(4, KeyModifiers::NONE), &fs, t0);
        let soon = t0 + Duration::from_millis(100);
        flow_for_mouse(&mut separate, click(5, KeyModifiers::NONE), &fs, soon);
        assert!(!separate.is_preview_visible());
        assert_ne!(
            separate
                .tree()
                .node(separate.rows()[separate.cursor()].id)
                .kind(),
            &Kind::Dir
        );
    }

    #[test]
    fn the_wheel_scrolls_the_region_under_it() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();
        feed(&mut app, "P7j", &fs);
        app.take_preview_request();
        app.apply_preview(PreviewDone {
            path: cursor_path(&app),
            content: Arc::new(Content::Text {
                lines: (1..=100).map(|n| Line::from(n.to_string())).collect(),
                truncated: None,
            }),
        });
        app.set_preview_viewport(5);
        app.set_areas(TREE, Some(Rect::new(40, 1, 40, 5)));

        let over_preview = mouse(MouseEventKind::ScrollDown, 45, 2, KeyModifiers::NONE);
        assert_eq!(
            flow_for_mouse(&mut app, over_preview, &fs, t0),
            Flow::Redraw
        );
        assert_eq!((app.preview_offset(), app.offset()), (3, 3));

        let over_tree = mouse(MouseEventKind::ScrollUp, 2, 2, KeyModifiers::NONE);
        assert_eq!(flow_for_mouse(&mut app, over_tree, &fs, t0), Flow::Redraw);
        assert_eq!((app.preview_offset(), app.offset()), (3, 0));
    }

    #[test]
    fn moves_and_releases_do_nothing() {
        let fs = test_fs::fixture_fs();
        let mut app = mouse_app();
        let t0 = Instant::now();

        for kind in [
            MouseEventKind::Moved,
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Down(MouseButton::Right),
        ] {
            let event = mouse(kind, 2, 3, KeyModifiers::NONE);
            assert_eq!(flow_for_mouse(&mut app, event, &fs, t0), Flow::Continue);
        }
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn the_mouse_does_nothing_while_help_or_the_prompt_is_open() {
        let fs = test_fs::fixture_fs();
        let t0 = Instant::now();

        for keys in ["?", "/"] {
            let mut app = mouse_app();
            feed(&mut app, keys, &fs);
            let flow = flow_for_mouse(&mut app, click(3, KeyModifiers::CONTROL), &fs, t0);
            assert_eq!(flow, Flow::Continue);
            assert_eq!(app.cursor(), 0);
            assert!(app.marks().is_empty());
        }
    }
}

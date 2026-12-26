//! The tree's scroll and its cursor gliding to where a jump sent them.

use std::time::{Duration, SystemTime};

use agent_filetree::theme::{self, GLIDES};
use agent_filetree::tree::NodeId;

use super::App;
use super::frame_clock::FrameClock;
use super::row_lines::RowLines;

/// How far into a glide its first frame is, so that a jump shows as soon as it is made.
const HEAD_START: Duration = Duration::from_millis(16);

/// The motion from what the last frame showed to where the view rests.
#[derive(Debug, Default)]
pub(super) struct Glide {
    /// What the view rested on at the last frame; `None` before the first and on a new root.
    rest: Option<Rest>,
    /// How far from its rest it set out.
    from: Gap,
    clock: FrameClock,
    /// How far from its rest the frame being drawn shows it.
    left: Gap,
}

/// The rows a view rests on, by node, because rows can come and go above them.
#[derive(Debug, Clone, Copy)]
struct Rest {
    top: NodeId,
    /// How many lines of the block under `top` have scrolled off with it.
    past_top: usize,
    cursor: NodeId,
}

/// How many lines the view shows below where it rests, or above it when negative.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Gap {
    /// The first line shown.
    scroll: isize,
    /// The cursor's line on screen.
    cursor: isize,
}

impl Gap {
    /// What is left of it once a glide is `gone` thousandths of the way.
    fn after(self, gone: u64) -> Self {
        let left = isize::try_from(1000 - gone.min(1000)).unwrap_or(0);

        Self {
            scroll: self.scroll * left / 1000,
            cursor: self.cursor * left / 1000,
        }
    }
}

impl Glide {
    fn left_at(&self, now: SystemTime) -> Gap {
        self.clock
            .age(now, GLIDES)
            .map_or(Gap::default(), |age| self.from.after(theme::glided(age)))
    }
}

impl App {
    /// Takes the glide up to `now`, from where the last frame showed the tree when something other
    /// than the wheel has moved it since.
    pub(super) fn glide(&mut self, now: SystemTime) {
        let left = self.glide.left_at(now);
        let moved = self.gap_since_last_frame().unwrap_or_default();
        if moved != Gap::default() {
            let height = self.view.height().get().cast_signed();
            let mut clock = FrameClock::default();
            clock.start(now - HEAD_START);
            self.glide.clock = clock;
            self.glide.from = Gap {
                scroll: (left.scroll + moved.scroll).clamp(-height, height),
                cursor: (left.cursor + moved.cursor).clamp(-height, height),
            };
        }

        self.glide.left = self.glide.left_at(now);
        self.glide.rest = self.rest();
    }

    /// Whether the tree has yet to come to rest at `now`, which is what arms the glide tick.
    pub fn is_gliding(&self, now: SystemTime) -> bool {
        self.glide.from != Gap::default() && self.glide.clock.age(now, GLIDES).is_some()
    }

    /// The first line the frame being drawn shows.
    pub fn drawn_offset(&self) -> usize {
        self.offset().saturating_add_signed(self.glide.left.scroll)
    }

    /// The row the frame being drawn has the cursor on.
    pub fn drawn_cursor(&self) -> usize {
        let cursor = self.shown_cursor();
        if self.glide.left == Gap::default() {
            return cursor;
        }

        let lines = self.tree_lines();
        let line = (lines.line_of(cursor))
            .saturating_add_signed(self.glide.left.scroll + self.glide.left.cursor);
        lines.row_to(line)
    }

    /// How far what the last frame rested on is from where the view rests now; `None` when that is
    /// no glide: the wheel moved it, a row it rested on is gone, or motion is off.
    fn gap_since_last_frame(&self) -> Option<Gap> {
        if self.view.is_wheeled() || !self.is_shimmer_on() {
            return None;
        }
        let rest = self.glide.rest?;
        let lines = self.tree_lines();
        let line_of = |id| Some(lines.line_of(self.row_with(id)?));
        let height = self.view.height().get();

        let offset = line_of(rest.top)? + rest.past_top;
        let was_at = line_of(rest.cursor)?.saturating_sub(offset).min(height - 1);
        let is_at = line_on_screen(lines, self.shown_cursor(), self.offset());

        Some(Gap {
            scroll: offset.cast_signed() - self.offset().cast_signed(),
            // An open menu lies beside its row from its first frame.
            cursor: if self.menu.is_some() {
                0
            } else {
                was_at.cast_signed() - is_at.cast_signed()
            },
        })
    }

    fn rest(&self) -> Option<Rest> {
        let lines = self.tree_lines();
        let top = lines.row_to(self.offset());

        Some(Rest {
            top: self.rows.get(top)?.id,
            past_top: self.offset().saturating_sub(lines.line_of(top)),
            cursor: self.rows.get(self.shown_cursor())?.id,
        })
    }

    fn row_with(&self, id: NodeId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }
}

/// The line on screen that `row` is on, in a view whose first line is `offset`.
fn line_on_screen(lines: RowLines, row: usize, offset: usize) -> usize {
    lines.line_of(row).saturating_sub(offset)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::tree::{SortOrder, Tree};
    use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    use super::*;
    use crate::app::flow_for_mouse;
    use crate::app::tests::{app_with_tree, feed};
    use crate::test_fs;

    const HEIGHT: usize = 10;
    const FRAME: Duration = Duration::from_millis(16);

    /// Forty files, ten of them on screen, drawn once with the cursor on the first.
    fn app() -> App {
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &test_fs::flat_fs(40));
        let mut app = app_with_tree(tree.unwrap());
        app.set_viewport(HEIGHT);
        app.set_areas(Rect::new(0, 0, 40, 10), None);
        app.glide(test_fs::now());
        app
    }

    fn press(app: &mut App, keys: &str) {
        feed(app, keys, &test_fs::flat_fs(40));
    }

    /// The first line and the cursor's line on screen that each frame shows, from `after` its first.
    fn frames(app: &mut App, after: Duration) -> Vec<(usize, usize)> {
        (0..=10)
            .map(|frame| {
                app.glide(test_fs::now() + after + FRAME * frame);
                (app.drawn_offset(), app.drawn_cursor() - app.drawn_offset())
            })
            .collect()
    }

    #[test]
    fn a_jump_slows_into_place_from_its_first_frame() {
        let mut app = app();

        press(&mut app, "G");
        let frames = frames(&mut app, Duration::ZERO);

        let offsets: Vec<_> = frames.iter().map(|frame| frame.0).collect();
        assert!(offsets.is_sorted(), "{offsets:?}");
        assert!((21..30).contains(&offsets[0]), "{offsets:?}");
        assert_eq!(offsets[10], 30);
        let steps: Vec<_> = offsets.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(steps.iter().all(|&step| step <= 3), "{steps:?}");
        assert!(!app.is_gliding(test_fs::now() + GLIDES));
    }

    #[test]
    fn the_cursor_crosses_the_screen_to_where_it_went() {
        let mut app = app();

        press(&mut app, "8j");
        let frames = frames(&mut app, Duration::ZERO);

        let lines: Vec<_> = frames.iter().map(|frame| frame.1).collect();
        assert!(lines.is_sorted() && (1..8).contains(&lines[0]), "{lines:?}");
        assert_eq!(lines[10], 8);
        assert!(frames.iter().all(|frame| frame.0 == 0), "{frames:?}");
    }

    #[test]
    fn a_page_scrolls_under_a_cursor_that_stays_on_its_line() {
        let mut app = app();
        press(&mut app, "4j");
        app.glide(test_fs::now());
        let start = GLIDES;
        app.glide(test_fs::now() + start);

        press(&mut app, "<C-d>");
        let frames = frames(&mut app, start);

        assert!(frames.iter().all(|frame| frame.1 == 4), "{frames:?}");
        assert!((1..5).contains(&frames[0].0), "{frames:?}");
        assert_eq!(frames[10].0, 5);
    }

    #[test]
    fn a_single_step_and_the_wheel_show_at_once() {
        for keys in ["j", "9jj"] {
            let mut app = app();
            press(&mut app, keys);
            app.glide(test_fs::now());
            app.glide(test_fs::now() + GLIDES);
            press(&mut app, "j");
            app.glide(test_fs::now() + GLIDES);

            assert_eq!(app.drawn_offset(), app.offset(), "after {keys}j");
            assert_eq!(app.drawn_cursor(), app.cursor(), "after {keys}j");
        }

        let mut app = app();
        for _ in 0..5 {
            wheel_down(&mut app);
        }
        app.glide(test_fs::now());
        assert!(app.offset() > 0);
        assert_eq!(app.drawn_offset(), app.offset());
    }

    #[test]
    fn a_jump_during_a_glide_sets_out_from_where_the_tree_is() {
        let mut app = app();
        press(&mut app, "G");
        app.glide(test_fs::now());
        app.glide(test_fs::now() + 2 * FRAME);
        let before = app.drawn_offset();

        press(&mut app, "gg");
        app.glide(test_fs::now() + 2 * FRAME);

        assert!(app.drawn_offset() < before && app.drawn_offset() > 0);
        app.glide(test_fs::now() + 2 * FRAME + GLIDES);
        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (0, 0));
    }

    #[test]
    fn a_second_half_page_carries_on_from_the_first() {
        let mut app = app();
        press(&mut app, "<C-d>");
        app.glide(test_fs::now());
        let before = app.drawn_offset();

        press(&mut app, "<C-d>");
        app.glide(test_fs::now());

        let drawn = app.drawn_offset();
        assert!((before..=before + 3).contains(&drawn), "{before}, {drawn}");
    }

    #[test]
    fn a_press_during_a_glide_goes_to_the_row_drawn_there() {
        let mut app = app();
        press(&mut app, "G");
        app.glide(test_fs::now());
        let drawn = app.drawn_offset();
        assert_ne!(drawn, app.offset());

        mouse(&mut app, MouseEventKind::Moved, 3);

        assert_eq!(app.row_under_pointer(), Some(drawn + 3));
    }

    #[test]
    fn nothing_glides_with_motion_off() {
        let mut app = app();
        app.sections.shimmer.enabled = false;

        press(&mut app, "G");
        app.glide(test_fs::now());

        assert_eq!((app.drawn_offset(), app.drawn_cursor()), (30, 39));
        assert!(!app.is_gliding(test_fs::now()));
    }

    fn wheel_down(app: &mut App) {
        mouse(app, MouseEventKind::ScrollDown, 5);
    }

    fn mouse(app: &mut App, kind: MouseEventKind, row: u16) {
        let event = MouseEvent {
            kind,
            column: 5,
            row,
            modifiers: KeyModifiers::NONE,
        };
        flow_for_mouse(app, event, &test_fs::flat_fs(40), test_fs::now());
    }
}

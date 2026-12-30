//! A moved file on its way to its new row.

use agent_filetree::theme::shimmer::{Lighting, Shimmer};
use agent_filetree::theme::{self, Ground, ICON_WIDTH, Light, flight};
use agent_filetree_core::Badge;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::name::{ShownName, width};
use super::{Columns, TreeView};
use crate::app::LineAt;
use crate::ui::saturate;

/// How strongly the trail lights the first and the second column of the rows the file has passed.
const TRAIL: [f32; 2] = [0.4, 0.9];

/// The lines on screen a file flies between, from the top of the tree.
#[derive(Debug, Clone, Copy)]
struct Way {
    from: u16,
    to: u16,
}

impl TreeView<'_> {
    /// Draws the file that moved over the row it passes, and its trail on those it has passed.
    pub(super) fn draw_flight(&self, columns: &Columns, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let Some((moved, flight)) = self
            .cascades
            .flight()
            .and_then(|moved| Some((moved, moved.at(self.now)?)))
        else {
            return;
        };
        let carried = Shimmer::carried(theme::badge_color(Badge::Created));
        let (Some(id), Some(light)) = (
            self.tree.find(&moved.to),
            self.shades.light(Ground::Plain, carried.colour),
        ) else {
            return;
        };
        let Some(row) = self
            .rows
            .iter()
            .position(|row| self.tree.is_on_row(row, id))
        else {
            return;
        };

        let way = Way {
            from: self.line_on_screen(moved.from_line, area),
            to: self.line_on_screen(self.lines.line_of(row), area),
        };
        draw_trail(way, flight, &light, area, buf);

        if let Some(progress) = flight.progress() {
            let y = between(way.from, way.to, progress);
            let [from, to] = [moved.from_depth, self.rows[row].depth].map(saturate);
            let x = columns.indent * between(from, to, progress);
            self.clear_name(y, columns, area, buf);
            self.draw_flying(row, (x, y), (carried, &light), area, buf);
        }
    }

    /// The line of the tree's `area` that `line` is on, or the nearest one when it is off screen.
    fn line_on_screen(&self, line: usize, area: Rect) -> u16 {
        saturate(line.saturating_sub(self.offset)).min(area.height.saturating_sub(1))
    }

    /// Takes the text off the row on the `y`th line, up to the facts at its right end.
    fn clear_name(&self, y: u16, columns: &Columns, area: Rect, buf: &mut Buffer) {
        let Some(LineAt::Row(index)) = self.lines.at(self.offset + usize::from(y)) else {
            return;
        };
        let passed = self.subject(index, &self.rows[index]);
        let lights = self.lights(&passed, ICON_WIDTH + width(&passed.name));
        let layout = self.layout(&passed, &lights, columns);

        for x in 0..layout.columns.facts_end - layout.end.width {
            let cell = &mut buf[(area.x + x, area.y + y)];
            cell.set_symbol(" ");
            cell.modifier = Modifier::empty();
        }
    }

    /// Draws the icon and name of `row` at `x` on the `y`th line, as `carried` lights them.
    fn draw_flying(
        &self,
        row: usize,
        (x, y): (u16, u16),
        (carried, light): (Shimmer, &Light),
        area: Rect,
        buf: &mut Buffer,
    ) {
        let subject = self.subject(row, &self.rows[row]);
        let room = area.width.saturating_sub(x.saturating_add(ICON_WIDTH));
        let name = &subject.name;
        let name = ShownName::new(name, room, self.glyphs.ellipsis);
        let (icon, _) = self.type_icon(&subject, None);
        let text = format!(
            "{icon:<icon_width$}{}",
            name.text,
            icon_width = usize::from(ICON_WIDTH)
        );
        let end = x + ICON_WIDTH + name.width();
        buf.set_stringn(
            area.x + x,
            area.y + y,
            text,
            usize::from(area.width.saturating_sub(x)),
            Style::new().fg(carried.colour),
        );

        for cell_x in x..end.min(area.width) {
            let look = carried.look(cell_x - x, end - x);
            let cell = &mut buf[(area.x + cell_x, area.y + y)];
            cell.set_style(light.over(look, cell, cell.bg));
        }
    }
}

/// Lights the first columns of the rows on `way` that the file has passed.
fn draw_trail(way: Way, flight: flight::Flight, light: &Light, area: Rect, buf: &mut Buffer) {
    let rows = f32::from(way.from.abs_diff(way.to)).max(1.0);

    for y in way.from.min(way.to)..=way.from.max(way.to) {
        let warmth = flight.trail(f32::from(y.abs_diff(way.from)) / rows);
        if warmth == 0.0 {
            continue;
        }

        for (x, strength) in (0..area.width).zip(TRAIL) {
            let look = Lighting {
                glow: strength * warmth,
                ..Lighting::default()
            };
            let cell = &mut buf[(area.x + x, area.y + y)];
            cell.set_style(light.over(look, cell, cell.bg));
        }
    }
}

/// The whole number `progress` of the way from `from` to `to`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "between two u16"
)]
fn between(from: u16, to: u16, progress: f32) -> u16 {
    let (from, to) = (f32::from(from), f32::from(to));

    (from + (to - from) * progress).round() as u16
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use agent_filetree::follow::{Followed, SessionIds, Target};
    use agent_filetree::tree::GitStatus;
    use agent_filetree::watch::Changes;
    use agent_filetree_core::{Activity, Kind, Phase, WriteKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::app::git::tests::hear_git;
    use crate::app::{App, AppEvent, flow_for_event};
    use crate::test_fs::{self, NOW_MS, ROOT};
    use crate::ui::tests::{move_to, render_after, row_text, typed, van_helsing_shades};

    const SIZE: (u16, u16) = (34, 24);

    /// An app in the frame where `README.md` leaves for `crates/moved.md`.
    fn moving() -> App {
        let mut app = typed("");
        app.set_viewport(SIZE.1.into());
        app.set_shades(&van_helsing_shades());
        let mut fs = test_fs::fixture_fs();
        let root = Path::new(ROOT);
        let target = Followed::Target(Target {
            directory: root.into(),
            session: Some(SessionIds {
                id: "ses_a".into(),
                root: "ses_a".into(),
            }),
            at: 0,
        });
        let moved = Followed::Activity(vec![Activity {
            write_kind: Some(WriteKind::Moved),
            paths: vec![root.join("README.md"), root.join("crates/moved.md")],
            at: NOW_MS,
            ..test_fs::activity("call_move", Kind::Write, Phase::Succeeded)
        }]);
        for followed in [target, moved] {
            flow_for_event(&mut app, AppEvent::Followed(followed), &fs);
        }
        app.advance(test_fs::now(), &fs);

        let old = fs.dirs.get_mut(root).unwrap();
        old.retain(|entry| entry.name != "README.md");
        let new = fs.dirs.get_mut(&root.join("crates")).unwrap();
        new.push(test_fs::file("moved.md", 5_300, 0));
        let changes = Changes {
            rescan: true,
            ..Changes::default()
        };
        flow_for_event(&mut app, AppEvent::Changed(changes), &fs);
        app.advance(test_fs::now(), &fs);
        app
    }

    fn drawn(app: &mut App, size: (u16, u16), ms: u64) -> Terminal<TestBackend> {
        render_after(app, size, Duration::from_millis(ms))
    }

    #[test]
    fn draws_a_file_half_way_to_its_new_row() {
        let terminal = drawn(&mut moving(), SIZE, 130);

        insta::assert_snapshot!(terminal.backend());
    }

    #[test]
    fn a_file_flying_over_the_row_pointed_at_leaves_its_facts() {
        let mut app = moving();
        hear_git(&mut app, &[("AGENTS.md", GitStatus::Modified)], &[]);
        let resting = drawn(&mut app, SIZE, 5_000);
        let y = (0..SIZE.1)
            .find(|&y| row_text(&resting, y).contains("AGENTS.md"))
            .unwrap();
        move_to(&mut app, (4, y));

        let passing = (0..300)
            .map(|ms| row_text(&drawn(&mut app, SIZE, ms), y))
            .find(|row| row.contains("moved.md"))
            .expect("it passes the row");

        let at_rest = row_text(&drawn(&mut app, SIZE, 1_000), y);
        assert!(at_rest.contains(" M "), "{at_rest:?}");
        let end = |row: &str| row.trim_end().chars().rev().take(3).collect::<String>();
        assert_eq!(end(&passing), end(&at_rest));
    }

    #[test]
    fn a_pane_without_room_for_the_tree_shows_no_flight() {
        for height in [1, 2] {
            let flying = drawn(&mut moving(), (34, height), 40);

            let rows: Vec<_> = (0..height).map(|y| row_text(&flying, y)).collect();
            assert!(rows.iter().all(|row| !row.contains("moved.md")), "{rows:?}");
        }
    }
}

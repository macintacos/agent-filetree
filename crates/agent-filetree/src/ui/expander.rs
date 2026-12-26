//! The control on an open file that shows it across the window, or puts the panes back.

use agent_filetree::theme::Ink;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{ground, saturate};
use crate::app::{App, Expander, Target};

/// Where its glyph lies in the cells that press it, two wider than the glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Glyph {
    /// At their end, in line with what else ends at a row's right end.
    Last,
    /// Between two blanks, in a frame's title.
    Centred,
}

/// The control as drawn; `None` while the open file has none.
pub(super) fn line(app: &App, glyph: Glyph) -> Option<Line<'static>> {
    let glyphs = app.glyphs();
    let quiet = app.shades().ink(Ink::Quiet);
    let text = match app.expander()? {
        Expander::Expand => glyphs.expand,
        Expander::Restore => glyphs.restore,
    };
    let text = Span::styled(text, quiet);

    Some(Line::from(match glyph {
        Glyph::Last => vec!["  ".into(), text],
        Glyph::Centred => vec![" ".into(), text, " ".into()],
    }))
}

/// The cells at the end of `row` that press it.
pub fn target(app: &App, row: Rect) -> Option<Rect> {
    let width = saturate(line(app, Glyph::Centred)?.width()).min(row.width);
    let x = row.right() - width;

    Some(Rect { x, width, ..row })
}

/// The cells of the glyph that `Glyph::Last` puts at the end of its `target`.
pub(super) fn glyph(target: Rect) -> Rect {
    let width = target.width.saturating_sub(2);
    let x = target.right() - width;

    Rect { x, width, ..target }
}

/// Draws it at the end of `row` and returns what that leaves of the row.
pub(super) fn draw(buf: &mut Buffer, app: &App, row: Rect) -> Rect {
    let (Some(line), Some(target)) = (line(app, Glyph::Last), target(app, row)) else {
        return row;
    };
    line.right_aligned().render(target, buf);

    let width = row.width - target.width;
    Rect { width, ..row }
}

/// Lights it in its `target` while the pointer is there.
pub(super) fn light(buf: &mut Buffer, app: &App, target: Rect, glyph: Glyph) {
    if !app.is_hovered(Target::Expander) {
        return;
    }

    let blank = match glyph {
        Glyph::Last => target.width.min(1),
        Glyph::Centred => 0,
    };
    let cells = Rect {
        x: target.x + blank,
        width: target.width - blank,
        ..target
    };
    ground::light_button(buf, cells, &app.shades());
}

#[cfg(test)]
mod tests {
    use agent_filetree::rex::Share;

    use super::*;
    use crate::ui::tests::{app_with_an_edit, locate_at, move_to, render_sized};

    #[test]
    fn it_draws_in_a_pane_of_any_size() {
        let sliver = Share {
            left: 0.995,
            width: 0.005,
        };
        for (keys, width, height) in ["Gl", "G<CR>"]
            .into_iter()
            .flat_map(|keys| (1..=12).map(move |width| (keys, width)))
            .flat_map(|(keys, width)| (1..=8).map(move |height| (keys, width, height)))
        {
            let mut app = app_with_an_edit(keys);
            render_sized(&mut app, width, height);
            locate_at(&mut app, sliver);
            assert_eq!(
                app.expander(),
                Some(Expander::Expand),
                "{keys} {width}x{height}"
            );

            for row in 0..height {
                move_to(&mut app, (width - 1, row));
                render_sized(&mut app, width, height);
            }
        }
    }
}

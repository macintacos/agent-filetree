//! The user's Neovim in a look's frame, as it described its screen.

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::App;

/// Draws Neovim's screen in `area`, with the terminal's cursor on its own while it has the keys.
pub(super) fn draw(frame: &mut Frame, app: &App, area: Rect) {
    let Some(screen) = app.nvim_screen() else {
        return;
    };
    // It can still be of the size before.
    let shown = area.intersection(Rect {
        x: area.x,
        y: area.y,
        ..screen.cells.area
    });
    for y in 0..shown.height {
        for x in 0..shown.width {
            frame.buffer_mut()[(area.x + x, area.y + y)] = screen.cells[(x, y)].clone();
        }
    }

    if let Some(cursor) = screen.cursor.filter(|_| app.is_nvim_keyed())
        && cursor.x < shown.width
        && cursor.y < shown.height
    {
        frame.set_cursor_position((area.x + cursor.x, area.y + cursor.y));
    }
}

//! The screen Neovim describes in its `redraw` events, and the frame each `flush` makes of it.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect, Size};
use ratatui::style::{Color, Modifier, Style};
use rmpv::Value;

/// Neovim's screen as of its last flush, at the top left of its area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub cells: Buffer,
    /// Where the cursor is; `None` while Neovim is busy.
    pub cursor: Option<Position>,
    pub shape: CursorShape,
}

/// How Neovim's mode draws the cursor.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Bar,
    Underline,
}

/// Which of the colours Neovim sends to draw with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colours {
    /// 24-bit ones.
    True,
    /// The terminal's 256.
    Indexed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cell {
    text: String,
    /// The id of its highlight; 0 is the default colours.
    highlight: u64,
}

impl Cell {
    fn blank() -> Self {
        Self {
            text: " ".to_owned(),
            highlight: 0,
        }
    }
}

#[derive(Debug)]
pub(super) struct Grid {
    colours: Colours,
    size: Size,
    /// Row after row.
    cells: Vec<Cell>,
    highlights: HashMap<u64, Style>,
    default: Style,
    cursor: Position,
    is_busy: bool,
    shapes: Vec<CursorShape>,
    mode: usize,
}

impl Grid {
    pub(super) fn new(colours: Colours) -> Self {
        Self {
            colours,
            size: Size::default(),
            cells: Vec::new(),
            highlights: HashMap::new(),
            default: Style::reset(),
            cursor: Position::default(),
            is_busy: false,
            shapes: Vec::new(),
            mode: 0,
        }
    }

    /// Takes in one `redraw` notification's events, and returns the screen when they end in a flush.
    /// Skips an event it does not know or that is not of the form Neovim documents.
    pub(super) fn redraw(&mut self, events: &[Value]) -> Option<Screen> {
        let mut is_flushed = false;
        for event in events {
            let Some((name, calls)) = event.as_array().and_then(|event| event.split_first()) else {
                continue;
            };
            let name = name.as_str().unwrap_or_default();
            is_flushed |= name == "flush";
            for call in calls {
                if let Some(call) = call.as_array() {
                    // `None` is an event of another form.
                    let _ = self.apply_event(name, call);
                }
            }
        }

        is_flushed.then(|| self.screen())
    }

    fn apply_event(&mut self, name: &str, call: &[Value]) -> Option<()> {
        let number = |at: usize| call.get(at).and_then(cell_count);
        match name {
            "grid_resize" => self.resize(Size::new(number(1)?, number(2)?)),
            "grid_clear" => self.cells.fill(Cell::blank()),
            "grid_line" => self.put_line(number(1)?, number(2)?, call.get(3)?.as_array()?),
            "grid_scroll" => {
                let area = Rect {
                    x: number(3)?,
                    y: number(1)?,
                    width: number(4)?.checked_sub(number(3)?)?,
                    height: number(2)?.checked_sub(number(1)?)?,
                };
                self.scroll(area, call.get(5)?.as_i64()?);
            }
            "grid_cursor_goto" => self.cursor = Position::new(number(2)?, number(1)?),
            "default_colors_set" => {
                let [fg, bg] = match self.colours {
                    Colours::True => [call.first()?, call.get(1)?].map(true_colour),
                    // 0 stands for none here, and each slot is one above its number.
                    Colours::Indexed => [call.get(3)?, call.get(4)?].map(|slot| {
                        let slot = u8::try_from(slot.as_u64()?.checked_sub(1)?).ok()?;
                        Some(Color::Indexed(slot))
                    }),
                };
                self.default = Style::reset()
                    .fg(fg.unwrap_or(Color::Reset))
                    .bg(bg.unwrap_or(Color::Reset));
            }
            "hl_attr_define" => {
                let attributes = match self.colours {
                    Colours::True => call.get(1)?,
                    Colours::Indexed => call.get(2)?,
                };
                self.highlights
                    .insert(call.first()?.as_u64()?, style(self.colours, attributes));
            }
            "mode_info_set" => {
                let modes = call.get(1)?.as_array()?;
                self.shapes = modes.iter().map(shape).collect();
            }
            "mode_change" => self.mode = usize::from(number(1)?),
            "busy_start" => self.is_busy = true,
            "busy_stop" => self.is_busy = false,
            _ => {}
        }

        Some(())
    }

    /// Keeps what fits the new size, which Neovim redraws in any case.
    fn resize(&mut self, size: Size) {
        let mut cells = vec![Cell::blank(); usize::from(size.width) * usize::from(size.height)];
        if self.size.width > 0 && size.width > 0 {
            let old = self.cells.chunks(usize::from(self.size.width));
            for (new, old) in cells.chunks_mut(usize::from(size.width)).zip(old) {
                let kept = new.len().min(old.len());
                new[..kept].clone_from_slice(&old[..kept]);
            }
        }

        self.size = size;
        self.cells = cells;
    }

    fn index(&self, x: u16, y: u16) -> Option<usize> {
        (x < self.size.width && y < self.size.height)
            .then(|| usize::from(y) * usize::from(self.size.width) + usize::from(x))
    }

    /// Writes `runs`, each a text, the highlight when it is not the one before's, and how often it
    /// repeats when that is not once, from column `x` of row `y` on.
    fn put_line(&mut self, y: u16, mut x: u16, runs: &[Value]) {
        let mut highlight = 0;
        for run in runs.iter().filter_map(Value::as_array) {
            let text = run.first().and_then(Value::as_str).unwrap_or(" ");
            highlight = run.get(1).and_then(Value::as_u64).unwrap_or(highlight);
            let times = run.get(2).and_then(cell_count).unwrap_or(1);
            for _ in 0..times {
                let Some(index) = self.index(x, y) else {
                    return;
                };
                self.cells[index] = Cell {
                    text: text.to_owned(),
                    highlight,
                };
                x += 1;
            }
        }
    }

    /// Moves the rows of `area` up by `rows`, or down when that is negative. Neovim fills the rows
    /// that leaves.
    fn scroll(&mut self, area: Rect, rows: i64) {
        let Ok(distance) = u16::try_from(rows.unsigned_abs()) else {
            return;
        };
        let count = area.height.saturating_sub(distance);
        let moves = (0..count).map(|row| {
            if rows > 0 {
                (area.y + row + distance, area.y + row)
            } else {
                let row = count - 1 - row;
                (area.y + row, area.y + row + distance)
            }
        });

        for (from, to) in moves {
            for x in area.left()..area.right() {
                if let (Some(from), Some(to)) = (self.index(x, from), self.index(x, to)) {
                    self.cells[to] = self.cells[from].clone();
                }
            }
        }
    }

    fn screen(&self) -> Screen {
        let mut cells = Buffer::empty(Rect::from((Position::ORIGIN, self.size)));
        for (cell, drawn) in self.cells.iter().zip(&mut cells.content) {
            let style = self.highlights.get(&cell.highlight);
            // The cell after a wide character has no text.
            let text = if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            };
            drawn
                .set_symbol(text)
                .set_style(self.default.patch(style.copied().unwrap_or_default()));
        }

        Screen {
            cells,
            cursor: (!self.is_busy).then_some(self.cursor),
            shape: self.shapes.get(self.mode).copied().unwrap_or_default(),
        }
    }
}

fn cell_count(value: &Value) -> Option<u16> {
    u16::try_from(value.as_u64()?).ok()
}

/// A 24-bit colour; `None` for the -1 that stands for the terminal's own.
fn true_colour(value: &Value) -> Option<Color> {
    let [0, red, green, blue] = u32::try_from(value.as_u64()?).ok()?.to_be_bytes() else {
        return None;
    };
    Some(Color::Rgb(red, green, blue))
}

fn style(colours: Colours, attributes: &Value) -> Style {
    let colour = |value: &Value| match colours {
        Colours::True => true_colour(value),
        Colours::Indexed => Some(Color::Indexed(u8::try_from(value.as_u64()?).ok()?)),
    };
    let mut style = Style::new();
    for (name, value) in attributes.as_map().into_iter().flatten() {
        let modifier = match name.as_str().unwrap_or_default() {
            "foreground" => {
                style.fg = colour(value);
                continue;
            }
            "background" => {
                style.bg = colour(value);
                continue;
            }
            "special" => {
                style.underline_color = colour(value);
                continue;
            }
            "reverse" => Modifier::REVERSED,
            "bold" => Modifier::BOLD,
            "dim" => Modifier::DIM,
            "italic" => Modifier::ITALIC,
            "strikethrough" => Modifier::CROSSED_OUT,
            "underline" | "undercurl" | "underdouble" | "underdotted" | "underdashed" => {
                Modifier::UNDERLINED
            }
            _ => continue,
        };
        if value.as_bool() == Some(true) {
            style = style.add_modifier(modifier);
        }
    }

    style
}

fn shape(mode: &Value) -> CursorShape {
    let named = mode
        .as_map()
        .into_iter()
        .flatten()
        .find(|(name, _)| name.as_str() == Some("cursor_shape"));
    match named.and_then(|(_, shape)| shape.as_str()) {
        Some("vertical") => CursorShape::Bar,
        Some("horizontal") => CursorShape::Underline,
        _ => CursorShape::Block,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array(items: impl IntoIterator<Item = Value>) -> Value {
        Value::Array(items.into_iter().collect())
    }

    fn event(name: &str, call: impl IntoIterator<Item = Value>) -> Value {
        array([Value::from(name), array(call)])
    }

    fn numbers(name: &str, call: &[i64]) -> Value {
        event(name, call.iter().map(|&number| Value::from(number)))
    }

    fn line(y: i64, x: i64, runs: impl IntoIterator<Item = Value>) -> Value {
        event("grid_line", [1.into(), y.into(), x.into(), array(runs)])
    }

    fn text(words: &str) -> Vec<Value> {
        let run = |c: char| array([Value::from(c.to_string())]);
        words.chars().map(run).collect()
    }

    /// The rows after `events`, on a grid of 4 columns by 3 rows that reads `ab`, `cd` and `ef`.
    fn rows_after(events: impl IntoIterator<Item = Value>) -> Vec<String> {
        let mut grid = Grid::new(Colours::True);
        let start = [
            numbers("grid_resize", &[1, 4, 3]),
            line(0, 0, text("ab")),
            line(1, 0, text("cd")),
            line(2, 0, text("ef")),
        ];
        let events: Vec<Value> = start
            .into_iter()
            .chain(events)
            .chain([event("flush", [])])
            .collect();
        let screen = grid.redraw(&events).expect("a flush");
        screen
            .cells
            .content
            .chunks(usize::from(screen.cells.area.width))
            .map(|row| row.iter().map(ratatui::buffer::Cell::symbol).collect())
            .collect()
    }

    #[test]
    fn lines_scrolls_and_resizes_move_the_text() {
        let repeated = array([Value::from("x"), 0.into(), 3.into()]);
        for (events, expected) in [
            (vec![], ["ab  ", "cd  ", "ef  "].as_slice()),
            (vec![line(1, 1, [repeated])], &["ab  ", "cxxx", "ef  "]),
            // Past the edge.
            (vec![line(0, 3, text("yz"))], &["ab y", "cd  ", "ef  "]),
            (vec![line(9, 0, text("yz"))], &["ab  ", "cd  ", "ef  "]),
            (
                vec![numbers("grid_scroll", &[1, 0, 3, 0, 4, 1, 0])],
                &["cd  ", "ef  ", "ef  "],
            ),
            (
                vec![numbers("grid_scroll", &[1, 0, 3, 0, 4, -1, 0])],
                &["ab  ", "ab  ", "cd  "],
            ),
            // Only the columns it names.
            (
                vec![numbers("grid_scroll", &[1, 0, 2, 1, 4, 1, 0])],
                &["ad  ", "cd  ", "ef  "],
            ),
            (vec![numbers("grid_resize", &[1, 2, 2])], &["ab", "cd"]),
            (vec![numbers("grid_clear", &[1])], &["    "; 3]),
            // None of these is of a form it knows.
            (
                vec![
                    Value::Nil,
                    numbers("grid_scroll", &[1, 2]),
                    event("later", []),
                ],
                &["ab  ", "cd  ", "ef  "],
            ),
        ] {
            assert_eq!(rows_after(events.clone()), expected, "{events:?}");
        }
    }

    #[test]
    fn there_is_a_screen_only_once_neovim_flushes() {
        let mut grid = Grid::new(Colours::True);

        assert_eq!(grid.redraw(&[numbers("grid_resize", &[1, 4, 3])]), None);
        assert!(grid.redraw(&[event("flush", [])]).is_some());
    }

    /// The style of the first cell, which has a highlight that sets `attributes` in both palettes.
    fn styled(colours: Colours, attributes: &[(&str, Value)]) -> Style {
        let attributes = |()| {
            let pairs = attributes.iter();
            Value::Map(
                pairs
                    .map(|(name, value)| ((*name).into(), value.clone()))
                    .collect(),
            )
        };
        let [rgb, indexed] = [(); 2].map(attributes);
        let screen = Grid::new(colours).redraw(&[
            numbers("grid_resize", &[1, 1, 1]),
            numbers("default_colors_set", &[0x01_02_03, 0x04_05_06, -1, 8, 0]),
            event("hl_attr_define", [7.into(), rgb, indexed, array([])]),
            line(0, 0, [array([Value::from("x"), 7.into()])]),
            event("flush", []),
        ]);
        screen.expect("a flush").cells[(0, 0)].style()
    }

    #[test]
    fn a_highlight_lies_over_the_default_colours() {
        let plain = styled(Colours::True, &[]);
        assert_eq!(plain.fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(plain.bg, Some(Color::Rgb(4, 5, 6)));
        let plain = styled(Colours::Indexed, &[]);
        assert_eq!(plain.fg, Some(Color::Indexed(7)));
        assert_eq!(plain.bg, Some(Color::Reset));

        let red = [("foreground", 0xff_00_00.into()), ("bold", true.into())];
        let red = styled(Colours::True, &red);
        assert_eq!(red.fg, Some(Color::Rgb(255, 0, 0)));
        assert_eq!(red.bg, Some(Color::Rgb(4, 5, 6)));
        assert!(red.add_modifier.contains(Modifier::BOLD));
        let slot = styled(Colours::Indexed, &[("background", 9.into())]);
        assert_eq!(slot.bg, Some(Color::Indexed(9)));
    }

    #[test]
    fn the_cursor_takes_its_modes_shape_and_goes_while_neovim_is_busy() {
        let mode = |shape: &str| Value::Map(vec![("cursor_shape".into(), shape.into())]);
        let mut grid = Grid::new(Colours::True);
        let modes = array([mode("block"), mode("vertical")]);
        let screen = grid.redraw(&[
            event("mode_info_set", [true.into(), modes]),
            event("mode_change", ["insert".into(), 1.into()]),
            numbers("grid_cursor_goto", &[1, 2, 5]),
            event("flush", []),
        ]);
        let screen = screen.expect("a flush");
        assert_eq!(screen.shape, CursorShape::Bar);
        assert_eq!(screen.cursor, Some(Position::new(5, 2)));

        let busy = grid.redraw(&[event("busy_start", []), event("flush", [])]);
        assert_eq!(busy.expect("a flush").cursor, None);
    }
}

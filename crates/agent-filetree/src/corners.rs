//! Rounds the corners of the grounds the UI draws, where the terminal shows Kitty graphics.
//!
//! No glyph has a slightly cut corner, so a picture lies over each cell that holds one: in the
//! colour that shows outside the corner, and clear everywhere else. It takes no cell and covers no
//! text.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crossterm::terminal::WindowSize;
use ratatui::layout::Rect;

use crate::theme::{Ground, Rgb, Shades};

/// The most bytes of a picture that go in one command, which holds 4096 of base64.
const CHUNK: usize = 3072;

/// A corner of a ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    const fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    const fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }
}

/// Where the left and the right side of a ground lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sides {
    /// At the edges of its cells.
    Flush,
    /// Half a cell past them.
    HalfOut,
}

/// One ground, round at its four corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rounded {
    /// The cells the ground lies under.
    pub cells: Rect,
    pub sides: Sides,
    /// What it lies on, which shows outside its corners.
    pub outside: Ground,
}

impl Rounded {
    /// The ground of whole rows.
    #[must_use]
    pub fn rows(cells: Rect, outside: Ground) -> Self {
        Self {
            cells,
            sides: Sides::HalfOut,
            outside,
        }
    }

    /// The column and the row of the cell that `corner` lies in.
    fn cell_of(&self, corner: Corner) -> (u16, u16) {
        let out = u16::from(self.sides == Sides::HalfOut);
        let column = if corner.is_left() {
            self.cells.x.saturating_sub(out)
        } else {
            (self.cells.right() + out).saturating_sub(1)
        };
        let row = if corner.is_top() {
            self.cells.y
        } else {
            self.cells.bottom().saturating_sub(1)
        };

        (column, row)
    }
}

/// The pictures the terminal holds and where it shows them.
#[derive(Debug, Default)]
pub struct Corners {
    /// The columns, rows, width and height of the window they were sent to.
    window: [u16; 4],
    sent: BTreeSet<Picture>,
    placed: Placements,
}

/// The column and the row of the cell that each picture's first placement lies over, and its
/// second, and on.
type Placements = BTreeMap<(Picture, u32), (u16, u16)>;

/// What covers the corners in one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Picture {
    outside: Rgb,
    sides: Sides,
    /// A bit for each [`Corner`] in the cell.
    corners: u8,
}

/// The width and height of a cell in pixels.
type CellSize = (u32, u32);

impl Corners {
    /// What to write so that `window` shows the corners of `rounded` in `shades`, and no others.
    /// Empty when it does already, or doesn't say how many pixels it has.
    pub fn show(&mut self, rounded: &[Rounded], shades: &Shades, window: &WindowSize) -> String {
        let size = [window.columns, window.rows, window.width, window.height];
        let mut out = if self.window == size {
            String::new()
        } else {
            self.window = size;
            self.clear()
        };
        let Some(cell) = cell_size(window) else {
            return out;
        };

        let wanted = place(rounded, shades);
        for (&(picture, nth), &spot) in &wanted {
            if self.sent.insert(picture) {
                picture.send(cell, &mut out);
            }
            if self.placed.get(&(picture, nth)) != Some(&spot) {
                picture.show(nth, spot, &mut out);
            }
        }
        for (picture, nth) in self.placed.keys().filter(|key| !wanted.contains_key(key)) {
            let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={},p={nth}\x1b\\", picture.id());
        }
        self.placed = wanted;

        if out.is_empty() {
            return out;
        }
        // Showing one moves the cursor, which a prompt may have on screen.
        format!("\x1b7{out}\x1b8")
    }

    /// What to write to take every picture back.
    pub fn clear(&mut self) -> String {
        let mut out = String::new();
        for picture in std::mem::take(&mut self.sent) {
            let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={}\x1b\\", picture.id());
        }
        self.placed.clear();

        out
    }
}

/// How large a cell of `window` is; `None` while it doesn't say.
fn cell_size(window: &WindowSize) -> Option<CellSize> {
    let size = |pixels: u16, cells: u16| pixels.checked_div(cells).filter(|&size| size > 0);

    Some((
        size(window.width, window.columns)?.into(),
        size(window.height, window.rows)?.into(),
    ))
}

/// Which pictures cut the corners of `rounded`, and where.
fn place(rounded: &[Rounded], shades: &Shades) -> Placements {
    let mut cells = BTreeMap::new();
    for ground in rounded {
        let Some(outside) = shades.colour(Ground::Plain, ground.outside) else {
            continue;
        };
        for corner in Corner::ALL {
            let picture = cells.entry(ground.cell_of(corner)).or_insert(Picture {
                outside,
                sides: ground.sides,
                corners: 0,
            });
            picture.corners |= 1 << corner as u8;
        }
    }

    let mut count = BTreeMap::new();
    let number = |(cell, picture)| {
        let nth = count.entry(picture).or_insert(0);
        *nth += 1;
        ((picture, *nth), cell)
    };

    cells.into_iter().map(number).collect()
}

impl Picture {
    /// Says what the picture is, so no two share one, with a bit set that keeps it off small ids.
    fn id(self) -> u32 {
        let [red, green, blue] = self.outside;
        let outside = u32::from_be_bytes([0, red, green, blue]);

        1 << 29 | outside << 5 | (self.sides as u32) << 4 | u32::from(self.corners)
    }

    /// Sends a picture the size of `cell`, in RGBA.
    fn send(self, cell: CellSize, out: &mut String) {
        let (width, height) = cell;
        let [red, green, blue] = self.outside;
        let pixels: Vec<u8> = (0..width * height)
            .map(|index| self.coverage((index % width, index / width), cell))
            .flat_map(|coverage| [red, green, blue, coverage])
            .collect();

        let mut keys = format!("a=t,q=2,f=32,s={width},v={height},i={}", self.id());
        let mut chunks = pixels.chunks(CHUNK).peekable();
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            let chunk = STANDARD.encode(chunk);
            let _ = write!(out, "\x1b_G{keys},m={more};{chunk}\x1b\\");
            "q=2".clone_into(&mut keys);
        }
    }

    /// Shows the picture over the text of the cell at `column` and `row`, moving its `nth`
    /// placement if it has one. Stretched over the cell, it stays in place on any other screen that
    /// shows the same terminal with cells of another size, which the companion is never told.
    fn show(self, nth: u32, (column, row): (u16, u16), out: &mut String) {
        let (row, column, id) = (row + 1, column + 1, self.id());
        let _ = write!(
            out,
            "\x1b[{row};{column}H\x1b_Ga=p,q=2,i={id},p={nth},z=1,C=1,c=1,r=1\x1b\\"
        );
    }

    /// How much of the pixel at `x` and `y` in a cell of `width` by `height` lies outside a corner,
    /// from 0 to 255. A corner's radius is a quarter of the cell's height, so the end of a row stays
    /// straight between its two, and at most the half cell a ground may have.
    fn coverage(self, (x, y): (u32, u32), (width, height): CellSize) -> u8 {
        let half = width.div_ceil(2);
        let radius = ((height + 2) / 4).min(half);
        let room = match self.sides {
            Sides::Flush => width,
            Sides::HalfOut => half,
        };

        let cut = |corner: Corner| {
            let across = if corner.is_left() {
                (x + room).checked_sub(width)?
            } else {
                room.checked_sub(x + 1)?
            };
            let down = if corner.is_top() { y } else { height - 1 - y };
            Some(outside_disc(
                (radius - 1).checked_sub(across)?,
                (radius - 1).checked_sub(down)?,
                radius,
            ))
        };

        Corner::ALL
            .into_iter()
            .filter(|&corner| self.corners & 1 << corner as u8 != 0)
            .filter_map(cut)
            .max()
            .unwrap_or_default()
    }
}

/// How much of the pixel `x` and `y` from a disc's centre lies outside its `radius`, from 0 to
/// 255, by 4 samples each way.
fn outside_disc(x: u32, y: u32, radius: u32) -> u8 {
    // In eighths of a pixel, so the middle of a quarter is a whole number.
    let sample = |pixel: u32, nth: u32| 8 * pixel + 2 * nth + 1;
    let outside = (0..16)
        .map(|nth| (sample(x, nth % 4), sample(y, nth / 4)))
        .filter(|(x, y)| x * x + y * y > 64 * radius * radius)
        .count();

    u8::try_from(outside * 255 / 16).expect("at most 255")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::TerminalColours;

    const DARK: Rgb = [11, 13, 15];
    const LIGHT: Rgb = [247, 245, 242];

    /// A cell's size in pixels.
    const CELL: (u16, u16) = (19, 38);

    /// What a terminal keeps of the graphics commands it reads.
    #[derive(Default)]
    struct Screen {
        /// Each picture's width in pixels, and its pixels, by its id.
        pictures: BTreeMap<u32, (u32, Vec<[u8; 4]>)>,
        /// The id of the picture whose next chunk comes.
        open: Option<u32>,
        /// The cell each placement of a picture lies over, by the two's ids.
        placements: BTreeMap<(u32, u32), (u16, u16)>,
    }

    impl Screen {
        fn after(written: &str) -> Self {
            let mut screen = Self::default();
            screen.read(written);
            screen
        }

        fn read(&mut self, written: &str) {
            let mut cursor = (0, 0);
            let mut rest = written;
            while let Some(sequence) = rest.strip_prefix('\x1b') {
                if let Some(command) = sequence.strip_prefix("_G") {
                    let (command, after) = command.split_once("\x1b\\").unwrap();
                    self.obey(command, cursor);
                    rest = after;
                } else if let Some(position) = sequence.strip_prefix('[') {
                    let (position, after) = position.split_once('H').unwrap();
                    let (row, column) = position.split_once(';').unwrap();
                    cursor = (
                        column.parse::<u16>().unwrap() - 1,
                        row.parse::<u16>().unwrap() - 1,
                    );
                    rest = after;
                } else {
                    // Saves or restores the cursor.
                    assert!(sequence.starts_with(['7', '8']), "{sequence:?}");
                    rest = &sequence[1..];
                }
            }
            assert_eq!(rest, "");
            assert_eq!(self.open, None, "a picture lacks its last chunk");
        }

        fn obey(&mut self, command: &str, cursor: (u16, u16)) {
            let (keys, payload) = command.split_once(';').unwrap_or((command, ""));
            let keys: BTreeMap<&str, &str> = keys
                .split(',')
                .map(|key| key.split_once('=').unwrap())
                .collect();
            let number = |key| keys.get(key).map_or(0, |value| value.parse().unwrap());
            let (picture, placement) = (number("i"), number("p"));
            assert_eq!(keys["q"], "2", "an answer would reach the app as keys");

            match (keys.get("a").copied(), keys.get("d").copied()) {
                (Some("t"), None) => {
                    self.pictures.insert(picture, (number("s"), Vec::new()));
                    self.add(picture, payload, number("m"));
                }
                (None, None) => self.add(self.open.unwrap(), payload, number("m")),
                (Some("p"), None) => {
                    assert!(self.pictures.contains_key(&picture), "{picture} not sent");
                    assert_eq!((keys["C"], keys["z"]), ("1", "1"));
                    assert_eq!((keys["c"], keys["r"]), ("1", "1"), "it fills a cell");
                    self.placements.insert((picture, placement), cursor);
                }
                (Some("d"), Some("i")) => {
                    self.placements.remove(&(picture, placement)).unwrap();
                }
                (Some("d"), Some("I")) => {
                    self.pictures.remove(&picture).unwrap();
                    self.placements.retain(|(of, _), _| *of != picture);
                }
                other => panic!("{other:?}"),
            }
        }

        fn add(&mut self, picture: u32, payload: &str, more: u32) {
            assert!(payload.len() <= 4096, "a terminal may drop a longer chunk");
            let bytes = STANDARD.decode(payload).unwrap();
            let (pixels, []) = bytes.as_chunks::<4>() else {
                panic!("half a pixel")
            };
            self.pictures.get_mut(&picture).unwrap().1.extend(pixels);
            self.open = (more == 1).then_some(picture);
        }

        /// Every pixel of the window that a picture covers, with its colour and opacity.
        fn covered(&self) -> BTreeMap<(u32, u32), [u8; 4]> {
            let mut covered = BTreeMap::new();
            for ((picture, _), &(column, row)) in &self.placements {
                let (width, pixels) = &self.pictures[picture];
                let height = u32::try_from(pixels.len()).unwrap() / width;
                for (index, &pixel) in (0..).zip(pixels).filter(|(_, pixel)| pixel[3] > 0) {
                    let x = u32::from(column) * width + index % width;
                    let y = u32::from(row) * height + index / width;
                    covered.insert((x, y), pixel);
                }
            }
            covered
        }

        /// Which of `tips` a picture covers whole.
        fn tips(&self, tips: [(u32, u32); 4]) -> Vec<(u32, u32)> {
            let covered = self.covered();
            tips.into_iter()
                .filter(|tip| covered.get(tip).is_some_and(|pixel| pixel[3] == 255))
                .collect()
        }
    }

    fn shades(background: Rgb) -> Shades {
        Shades::new(&TerminalColours {
            foreground: background.map(|channel| 255 - channel),
            background,
            slots: [[128; 3]; 16],
        })
    }

    /// A window of `columns` by 24 cells of `cell` pixels each.
    fn window(columns: u16, cell: (u16, u16)) -> WindowSize {
        WindowSize {
            rows: 24,
            columns,
            width: columns * cell.0,
            height: 24 * cell.1,
        }
    }

    fn row(y: u16) -> Rounded {
        Rounded::rows(Rect::new(1, y, 32, 1), Ground::Plain)
    }

    /// What a new window of 34 columns shows of `rounded`.
    fn shown(rounded: &[Rounded], background: Rgb, cell: (u16, u16)) -> Screen {
        let window = window(34, cell);
        Screen::after(&Corners::default().show(rounded, &shades(background), &window))
    }

    /// Four corner pixels, given the ground's first and last pixel each way.
    fn tips((left, right): (u32, u32), (top, bottom): (u32, u32)) -> [(u32, u32); 4] {
        [(left, top), (right, top), (left, bottom), (right, bottom)]
    }

    /// How many pixels `count` corners of `radius` cover: a square less a quarter disc each.
    fn cut(count: f64, radius: f64) -> f64 {
        count * radius * radius * (1.0 - std::f64::consts::FRAC_PI_4)
    }

    #[track_caller]
    fn assert_round(screen: &Screen, expected: &[(u32, u32)], all: [(u32, u32); 4], radius: f64) {
        assert_eq!(screen.tips(all), expected);

        let covered = screen.covered();
        let area: f64 = covered
            .values()
            .map(|pixel| f64::from(pixel[3]) / 255.0)
            .sum();
        let count = f64::from(u32::try_from(expected.len()).unwrap());
        assert!((area - cut(count, radius)).abs() < count, "{area}");
        for &(x, y) in covered.keys() {
            let is_near = |&(tip_x, tip_y): &(u32, u32)| {
                f64::from(x.abs_diff(tip_x)) < radius && f64::from(y.abs_diff(tip_y)) < radius
            };
            assert!(expected.iter().any(is_near), "{x}, {y}");
        }
    }

    #[test]
    fn a_rows_ends_are_cut_by_a_quarter_disc_half_a_cell_past_its_text() {
        // The radius is a quarter of the cell's height, and never more than the half cell.
        for (cell, half, radius) in [(CELL, 10, 10.0), ((8, 16), 4, 4.0), ((14, 60), 7, 7.0)] {
            let screen = shown(&[row(5)], DARK, cell);

            let (width, height) = (u32::from(cell.0), u32::from(cell.1));
            let tips = tips(
                (width - half, 33 * width + half - 1),
                (5 * height, 6 * height - 1),
            );
            assert_round(&screen, &tips, tips, radius);
            assert!(
                screen
                    .covered()
                    .values()
                    .all(|[r, g, b, _]| [*r, *g, *b] == DARK)
            );
        }
    }

    #[test]
    fn a_flush_grounds_corners_lie_in_its_own_cells() {
        let pill = Rounded {
            cells: Rect::new(1, 5, 32, 2),
            sides: Sides::Flush,
            ..row(5)
        };
        let tips = tips((19, 33 * 19 - 1), (5 * 38, 7 * 38 - 1));
        assert_round(&shown(&[pill], DARK, CELL), &tips, tips, 10.0);
    }

    #[test]
    fn a_pill_at_the_edge_of_its_card_leaves_the_cards_outline_whole() {
        for cell in [CELL, (8, 16)] {
            let card = Rounded::rows(Rect::new(1, 5, 32, 3), Ground::Plain);
            let pill = Rounded {
                cells: Rect::new(1, 7, 32, 1),
                sides: Sides::Flush,
                outside: Ground::Menu,
            };

            let [card_alone, pill_alone] =
                [card, pill].map(|shape| shown(&[shape], DARK, cell).covered());
            let both = shown(&[card, pill], DARK, cell).covered();

            assert!(pill_alone.keys().all(|at| !card_alone.contains_key(at)));
            assert_eq!(both, card_alone.into_iter().chain(pill_alone).collect());
        }
    }

    #[test]
    fn nothing_is_written_while_the_corners_stay() {
        let mut corners = Corners::default();
        let window = window(34, CELL);
        assert_ne!(corners.show(&[row(5)], &shades(DARK), &window), "");
        assert_eq!(corners.show(&[row(5)], &shades(DARK), &window), "");
    }

    #[test]
    fn a_moved_ground_takes_its_corners_along() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        let window = window(34, CELL);
        screen.read(&corners.show(&[row(5), row(9)], &shades(DARK), &window));

        let moved = corners.show(&[row(6), row(9)], &shades(DARK), &window);
        assert!(!moved.contains("a=t"), "the pictures are there: {moved:?}");
        screen.read(&moved);

        let expected = shown(&[row(6), row(9)], DARK, CELL);
        assert_eq!(screen.covered(), expected.covered());
    }

    #[test]
    fn a_ground_that_goes_leaves_no_corner_behind() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        let window = window(34, CELL);
        screen.read(&corners.show(&[row(5), row(9)], &shades(DARK), &window));

        screen.read(&corners.show(&[row(9)], &shades(DARK), &window));
        assert_eq!(screen.covered(), shown(&[row(9)], DARK, CELL).covered());

        screen.read(&corners.show(&[], &shades(DARK), &window));
        assert_eq!(screen.placements, BTreeMap::new());
    }

    #[test]
    fn a_switched_theme_shows_at_once() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        let window = window(34, CELL);
        screen.read(&corners.show(&[row(5)], &shades(DARK), &window));

        screen.read(&corners.show(&[row(5)], &shades(LIGHT), &window));

        assert_eq!(screen.covered(), shown(&[row(5)], LIGHT, CELL).covered());
    }

    #[test]
    fn a_window_of_another_size_gets_every_picture_again() {
        // Its cells alone change when another screen takes the pane over.
        for old in [window(40, CELL), window(34, (8, 16))] {
            let mut corners = Corners::default();
            corners.show(&[row(5)], &shades(DARK), &old);

            // A cleared screen drops the pictures too, and deleting one that is gone does nothing.
            let written = corners.show(&[row(5)], &shades(DARK), &window(34, CELL));
            let (deletes, sends) = written.split_at(written.find("\x1b_Ga=t").unwrap());
            assert_eq!(deletes.matches("d=I").count(), 2, "{deletes:?}");

            let screen = Screen::after(sends);
            assert_eq!(screen.covered(), shown(&[row(5)], DARK, CELL).covered());
        }
    }

    #[test]
    fn a_window_of_unknown_pixels_has_square_corners() {
        let unknown = window(34, (0, 0));
        let written = Corners::default().show(&[row(5)], &shades(DARK), &unknown);
        assert_eq!(written, "");
    }
}

//! Rounds the corners of the grounds the UI draws, and gives them a little room above and below
//! their text, where the terminal shows Kitty graphics.
//!
//! No glyph has a slightly cut corner, so a picture lies over each cell that holds one: in the
//! colour that shows outside the corner, and clear everywhere else. A row is as high as its cells,
//! so a ground's room is a strip of pictures along the edge of the row beside it, under that row's
//! text. They take no cell and cover no text.

use std::collections::BTreeMap;
use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crossterm::terminal::WindowSize;
use ratatui::layout::Rect;

use crate::theme::{Ground, Rgb, Shades};

/// The most bytes of a picture that go in one command, which holds 4096 of base64.
const CHUNK: usize = 3072;

/// The id of the first picture, well past the small ones other programs pick.
const FIRST_ID: u32 = 1 << 29;

/// A corner of a ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

    /// Its place in a set of corners.
    const fn bit(self) -> u8 {
        1 << self as u8
    }

    const fn edge(self) -> Edge {
        match self {
            Self::TopLeft | Self::TopRight => Edge::Top,
            Self::BottomLeft | Self::BottomRight => Edge::Bottom,
        }
    }
}

/// An edge of a ground along its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    Top,
    Bottom,
}

/// Where the left and the right side of a ground lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sides {
    /// At the edges of its cells.
    Flush,
    /// Three quarters of a cell past them, as `Glyphs::ground_start` and `ground_end` draw it.
    Out,
}

/// One ground, round at its four corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rounded {
    /// The cells the ground lies under.
    pub cells: Rect,
    pub sides: Sides,
    /// What it lies on, which shows outside its corners.
    pub outside: Ground,
    /// The step and the tint that continue into the row above; `None` where it ends with its cells.
    pub above: Option<(Ground, Ground)>,
    /// As `above`, into the row below.
    pub below: Option<(Ground, Ground)>,
}

impl Rounded {
    /// The ground of whole rows.
    #[must_use]
    pub fn rows(cells: Rect, outside: Ground) -> Self {
        Self {
            cells,
            sides: Sides::Out,
            outside,
            above: None,
            below: None,
        }
    }

    /// The column and the row of the cell that `corner` lies in.
    fn cell_of(&self, corner: Corner) -> (u16, u16) {
        let out = u16::from(self.sides == Sides::Out);
        let column = if corner.is_left() {
            self.cells.x.saturating_sub(out)
        } else {
            (self.cells.right() + out).saturating_sub(1)
        };
        let row = match corner.edge() {
            Edge::Top => self.cells.y,
            Edge::Bottom => self.cells.bottom().saturating_sub(1),
        };

        (column, row)
    }

    /// What it runs on in past `edge`, and the cells of the row there.
    fn room(&self, edge: Edge) -> Option<((Ground, Ground), Rect)> {
        let (layers, y) = match edge {
            Edge::Top => (self.above?, self.cells.y.checked_sub(1)?),
            Edge::Bottom => (self.below?, self.cells.bottom()),
        };

        Some((
            layers,
            Rect {
                y,
                height: 1,
                ..self.cells
            },
        ))
    }
}

/// The pictures the terminal holds and where it shows them.
#[derive(Debug, Default)]
pub struct Corners {
    /// The columns, rows, width and height of the window they were sent to.
    window: [u16; 4],
    /// Each picture's id.
    sent: BTreeMap<Picture, u32>,
    placed: Placements,
}

/// The cells of the row that each picture's first placement lies over, and its second, and on.
type Placements = BTreeMap<(Picture, u32), Rect>;

/// A picture as high as a cell, in one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Picture {
    colour: Rgb,
    shape: Shape,
}

/// What a picture draws, clear everywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    /// What shows outside the corners in one cell of a ground.
    Cut(Cut),
    /// A ground's room between two corners, one pixel wide to stretch over the text there.
    Strip(Edge),
    /// The end of that room, round at its corner.
    End(Corner),
}

/// The corners in one cell of a ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cut {
    sides: Sides,
    /// A bit for each [`Corner`] in the cell.
    corners: u8,
    /// A bit for each of those whose ground has room past it, so that it starts in the next row.
    roomy: u8,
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
        for (&(picture, nth), &cells) in &wanted {
            let next_id = self.sent.values().max().map_or(FIRST_ID, |last| last + 1);
            let id = *self.sent.entry(picture).or_insert_with(|| {
                picture.send(next_id, cell, &mut out);
                next_id
            });
            if self.placed.get(&(picture, nth)) != Some(&cells) {
                picture.show((id, nth), cells, &mut out);
            }
        }
        for (picture, nth) in self.placed.keys().filter(|key| !wanted.contains_key(key)) {
            let id = self.sent[picture];
            let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={id},p={nth}\x1b\\");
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
        for id in std::mem::take(&mut self.sent).into_values() {
            let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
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

/// Which pictures cut the corners of `rounded` and draw their room, and where.
fn place(rounded: &[Rounded], shades: &Shades) -> Placements {
    let mut cuts = BTreeMap::new();
    let mut pictures = Vec::new();
    for ground in rounded {
        let Some(outside) = shades.colour(Ground::Plain, ground.outside) else {
            continue;
        };
        for corner in Corner::ALL {
            let (_, cut) = cuts.entry(ground.cell_of(corner)).or_insert((
                outside,
                Cut {
                    sides: ground.sides,
                    corners: 0,
                    roomy: 0,
                },
            ));
            cut.corners |= corner.bit();
            if ground.room(corner.edge()).is_some() {
                cut.roomy |= corner.bit();
            }
        }
        pictures.extend(place_room(ground, shades));
    }
    let cut_picture = |((column, row), (colour, cut))| {
        let shape = Shape::Cut(cut);
        (Picture { colour, shape }, Rect::new(column, row, 1, 1))
    };
    pictures.extend(cuts.into_iter().map(cut_picture));

    let mut count = BTreeMap::new();
    let number = |(picture, cells)| {
        let nth = count.entry(picture).or_insert(0);
        *nth += 1;
        ((picture, *nth), cells)
    };

    pictures.into_iter().map(number).collect()
}

/// The pictures of the room `ground` has above it and below, and where they lie.
fn place_room(ground: &Rounded, shades: &Shades) -> Vec<(Picture, Rect)> {
    let mut pictures = Vec::new();
    for edge in [Edge::Top, Edge::Bottom] {
        let Some(((step, tint), cells)) = ground.room(edge) else {
            continue;
        };
        let Some(colour) = shades.colour(step, tint) else {
            continue;
        };

        let shape = Shape::Strip(edge);
        pictures.push((Picture { colour, shape }, cells));
        for corner in Corner::ALL.into_iter().filter(|it| it.edge() == edge) {
            let (column, _) = ground.cell_of(corner);
            let shape = Shape::End(corner);
            let cell = Rect::new(column, cells.y, 1, 1);
            pictures.push((Picture { colour, shape }, cell));
        }
    }

    pictures
}

impl Picture {
    /// Sends the picture as `id`, for a cell of this size, in RGBA.
    fn send(self, id: u32, cell: CellSize, out: &mut String) {
        let (cell_width, height) = cell;
        let width = match self.shape {
            Shape::Strip(_) => 1,
            Shape::Cut(_) | Shape::End(_) => cell_width,
        };
        let [red, green, blue] = self.colour;
        let pixels: Vec<u8> = (0..width * height)
            .map(|index| self.coverage((index % width, index / width), cell))
            .flat_map(|coverage| [red, green, blue, coverage])
            .collect();

        let mut keys = format!("a=t,q=2,f=32,s={width},v={height},i={id}");
        let mut chunks = pixels.chunks(CHUNK).peekable();
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            let chunk = STANDARD.encode(chunk);
            let _ = write!(out, "\x1b_G{keys},m={more};{chunk}\x1b\\");
            "q=2".clone_into(&mut keys);
        }
    }

    /// Shows the picture sent as `id` over `cells` of one row, moving its `nth` placement if it has
    /// one: under the text where there may be some, and over the block that ends a ground.
    /// Stretched over the cells, it stays in place on any other screen that shows the same terminal
    /// with cells of another size, which the companion is never told.
    fn show(self, (id, nth): (u32, u32), cells: Rect, out: &mut String) {
        let (row, column, columns) = (cells.y + 1, cells.x + 1, cells.width);
        let z = match self.shape {
            Shape::Strip(_) => -1,
            Shape::Cut(_) => 1,
            // Over the cut of a card whose own edge is not lit, which may share the cell.
            Shape::End(_) => 2,
        };
        let _ = write!(
            out,
            "\x1b[{row};{column}H\x1b_Ga=p,q=2,i={id},p={nth},z={z},C=1,c={columns},r=1\x1b\\"
        );
    }

    /// How opaque the pixel at `x` and `y` is in a cell of `width` by `height`, from 0 to 255. A
    /// corner's radius is a quarter of the cell's height, so the end of a row stays straight between
    /// its two, and at most half the cell's width.
    fn coverage(self, (x, y): (u32, u32), (width, height): CellSize) -> u8 {
        let half = width.div_ceil(2);
        let radius = ((height + 2) / 4).min(half);
        let room = room(height);

        // How far the pixel lies in from a ground's side and from the edge of its cell.
        let across = |corner: Corner, sides: Sides| {
            let from_side = if corner.is_left() { x } else { width - 1 - x };
            let covered = match sides {
                Sides::Flush => width,
                // Each rounded as a terminal rounds the block in that margin.
                Sides::Out if corner.is_left() => width - (width + 2) / 4,
                Sides::Out => (3 * width + 2) / 4,
            };
            (from_side + covered).checked_sub(width)
        };
        let from_edge = |edge: Edge| match edge {
            Edge::Top => y,
            Edge::Bottom => height - 1 - y,
        };
        let into_room = |edge: Edge| (from_edge(edge) + room).checked_sub(height);
        let outside = |across: u32, down: u32| {
            Some(outside_disc(
                (radius - 1).checked_sub(across)?,
                (radius - 1).checked_sub(down)?,
                radius,
            ))
        };

        let coverage = match self.shape {
            Shape::Cut(cut) => Corner::ALL
                .into_iter()
                .filter(|corner| cut.corners & corner.bit() != 0)
                .filter_map(|corner| {
                    let is_roomy = cut.roomy & corner.bit() != 0;
                    let past = if is_roomy { room } else { 0 };
                    outside(across(corner, cut.sides)?, from_edge(corner.edge()) + past)
                })
                .max(),
            Shape::Strip(edge) => into_room(edge).map(|_| u8::MAX),
            Shape::End(corner) => across(corner, Sides::Out)
                .zip(into_room(corner.edge()))
                .map(|(across, down)| u8::MAX - outside(across, down).unwrap_or_default()),
        };
        coverage.unwrap_or_default()
    }
}

/// How much room a ground has past its rows, in pixels, where a cell is `height` high: enough to
/// set it off its text, and little enough to clear most of the letters beside it.
const fn room(height: u32) -> u32 {
    (height + 5) / 10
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
        /// How many pixels wide a cell is.
        cell_width: u32,
        /// Where each placement of a picture lies, by the two's ids.
        placements: BTreeMap<(u32, u32), Placed>,
    }

    /// The first cell of a placement, how many it is stretched over, and its height in the stack,
    /// where text is at 0.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Placed {
        cell: (u16, u16),
        columns: u32,
        z: i32,
    }

    impl Screen {
        fn new(cell: (u16, u16)) -> Self {
            Self {
                cell_width: cell.0.into(),
                ..Self::default()
            }
        }

        fn after(written: &str, cell: (u16, u16)) -> Self {
            let mut screen = Self::new(cell);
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
                    assert_eq!((keys["C"], keys["r"]), ("1", "1"), "it fills a row");
                    let placed = Placed {
                        cell: cursor,
                        columns: number("c"),
                        z: keys["z"].parse().unwrap(),
                    };
                    self.placements.insert((picture, placement), placed);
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

        /// Every pixel of the window that a picture covers, with the colour and opacity of the top
        /// one, which is the last sent of those at one height.
        fn covered(&self) -> BTreeMap<(u32, u32), [u8; 4]> {
            let mut stack: Vec<_> = self.placements.iter().collect();
            stack.sort_by_key(|(_, placed)| placed.z);

            let mut covered = BTreeMap::new();
            for ((picture, _), placed) in stack {
                let (width, pixels) = &self.pictures[picture];
                let height = u32::try_from(pixels.len()).unwrap() / width;
                // A picture one pixel wide is stretched, and any other is as wide as its cell.
                let (column_width, shown_width) = if *width == 1 {
                    (self.cell_width, placed.columns * self.cell_width)
                } else {
                    (*width, *width)
                };
                for (y, x) in (0..height).flat_map(|y| (0..shown_width).map(move |x| (y, x))) {
                    let pixel = pixels[(y * width + x % width) as usize];
                    if pixel[3] > 0 {
                        let (column, row) = placed.cell;
                        let at = (
                            u32::from(column) * column_width + x,
                            u32::from(row) * height + y,
                        );
                        covered.insert(at, pixel);
                    }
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

    /// The band on row `y`, run on into the rows beside it.
    fn roomy(y: u16) -> Rounded {
        let band = Some((Ground::Band, Ground::Plain));
        Rounded {
            above: band,
            below: band,
            ..row(y)
        }
    }

    /// What a new window of 34 columns shows of `rounded`.
    fn shown(rounded: &[Rounded], background: Rgb, cell: (u16, u16)) -> Screen {
        let window = window(34, cell);
        Screen::after(
            &Corners::default().show(rounded, &shades(background), &window),
            cell,
        )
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
    fn a_rows_ends_are_cut_by_a_quarter_disc_three_quarters_of_a_cell_past_its_text() {
        // The radius is a quarter of the cell's height, and never more than half its width. A
        // terminal rounds each margin's block to whole pixels: at the left, the quarter left blank.
        for (cell, [start, end], radius) in [
            (CELL, [14, 14], 10.0),
            ((8, 16), [6, 6], 4.0),
            ((14, 60), [10, 11], 7.0),
        ] {
            let screen = shown(&[row(5)], DARK, cell);

            let (width, height) = (u32::from(cell.0), u32::from(cell.1));
            let tips = tips(
                (width - start, 33 * width + end - 1),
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
                sides: Sides::Flush,
                ..Rounded::rows(Rect::new(1, 7, 32, 1), Ground::Menu)
            };

            let [card_alone, pill_alone] =
                [card, pill].map(|shape| shown(&[shape], DARK, cell).covered());
            let both = shown(&[card, pill], DARK, cell).covered();

            assert!(pill_alone.keys().all(|at| !card_alone.contains_key(at)));
            assert_eq!(both, card_alone.into_iter().chain(pill_alone).collect());
        }
    }

    #[test]
    fn a_ground_runs_a_tenth_of_a_row_past_its_own_and_is_round_there() {
        for (cell, [start, end], radius, room) in [
            (CELL, [14, 14], 10.0, 4),
            ((8, 16), [6, 6], 4.0, 2),
            ((14, 60), [10, 11], 7.0, 6),
        ] {
            let covered = shown(&[roomy(5)], DARK, cell).covered();

            let (width, height) = (u32::from(cell.0), u32::from(cell.1));
            let (left, right) = (width - start, 33 * width + end);
            let (top, bottom) = (5 * height - room, 6 * height + room);
            let band = shades(DARK).colour(Ground::Plain, Ground::Band).unwrap();
            // How much of a pixel the ground fills: its own row, less what is cut from it, and what
            // is drawn of it past that.
            let filled = |x: u32, y: u32| {
                let is_own = (5 * height..6 * height).contains(&y) && (left..right).contains(&x);
                match covered.get(&(x, y)) {
                    Some([r, g, b, alpha]) if [*r, *g, *b] == band => f64::from(*alpha) / 255.0,
                    Some([r, g, b, alpha]) => {
                        assert_eq!([*r, *g, *b], DARK);
                        1.0 - f64::from(*alpha) / 255.0
                    }
                    None => f64::from(u8::from(is_own)),
                }
            };

            for (x, y) in tips((left, right - 1), (top, bottom - 1)) {
                assert!(filled(x, y) < 0.01, "{x}, {y} of {cell:?}");
            }
            let middle = 17 * width;
            assert_eq!([top - 1, top].map(|y| filled(middle, y)), [0.0, 1.0]);
            assert_eq!([bottom - 1, bottom].map(|y| filled(middle, y)), [1.0, 0.0]);
            let area: f64 = (4 * height..7 * height)
                .flat_map(|y| (0..34 * width).map(move |x| (x, y)))
                .map(|(x, y)| filled(x, y))
                .sum();
            let whole = f64::from((right - left) * (bottom - top));
            assert!((whole - cut(4.0, radius) - area).abs() < 4.0, "{area}");
        }
    }

    #[test]
    fn a_picture_among_the_names_lies_under_them() {
        for placed in shown(&[roomy(5)], DARK, CELL).placements.values() {
            let is_margin = placed.columns == 1 && [0, 33].contains(&placed.cell.0);
            assert_eq!(placed.z < 0, !is_margin, "{placed:?}");
        }
    }

    #[test]
    fn a_grounds_room_lies_whole_over_the_unlit_top_of_a_card() {
        let (mut corners, mut screen) = (Corners::default(), Screen::new(CELL));
        let window = window(34, CELL);
        let card = Rounded {
            cells: Rect::new(1, 8, 32, 3),
            above: None,
            ..roomy(8)
        };
        // The card's cut goes out after the ends of the room, so it has the higher id.
        screen.read(&corners.show(&[roomy(8)], &shades(DARK), &window));
        screen.read(&corners.show(&[roomy(7), card], &shades(DARK), &window));

        let covered = screen.covered();
        for (at, pixel) in shown(&[roomy(7)], DARK, CELL).covered() {
            assert_eq!(covered.get(&at), Some(&pixel), "{at:?}");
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
    fn a_moved_ground_takes_its_corners_and_its_room_along() {
        for ground_on in [row, roomy] {
            let (mut corners, mut screen) = (Corners::default(), Screen::new(CELL));
            let window = window(34, CELL);
            screen.read(&corners.show(&[ground_on(5), ground_on(9)], &shades(DARK), &window));

            let moved = corners.show(&[ground_on(6), ground_on(9)], &shades(DARK), &window);
            assert!(!moved.contains("a=t"), "the pictures are there: {moved:?}");
            screen.read(&moved);

            let expected = shown(&[ground_on(6), ground_on(9)], DARK, CELL);
            assert_eq!(screen.covered(), expected.covered());
        }
    }

    #[test]
    fn a_ground_that_goes_leaves_no_corner_behind() {
        let (mut corners, mut screen) = (Corners::default(), Screen::new(CELL));
        let window = window(34, CELL);
        screen.read(&corners.show(&[roomy(5), row(9)], &shades(DARK), &window));

        screen.read(&corners.show(&[row(9)], &shades(DARK), &window));
        assert_eq!(screen.covered(), shown(&[row(9)], DARK, CELL).covered());

        screen.read(&corners.show(&[], &shades(DARK), &window));
        assert_eq!(screen.placements, BTreeMap::new());
    }

    #[test]
    fn a_switched_theme_shows_at_once() {
        let (mut corners, mut screen) = (Corners::default(), Screen::new(CELL));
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

            let screen = Screen::after(sends, CELL);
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

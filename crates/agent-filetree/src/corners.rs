//! Rounds the corners of the grounds the UI draws, where the terminal shows Kitty graphics.
//!
//! No glyph has a slightly cut corner, so a small picture lies over each one: in the colour that
//! shows outside it, clear where the ground stays. It takes no cell and covers no text.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crossterm::terminal::WindowSize;
use ratatui::layout::Rect;

use crate::theme::{Ground, Shades};

/// The largest radius whose picture still goes in one command, which holds 4096 bytes of base64.
const MAX_RADIUS: u32 = 27;

/// A corner of a ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: &[Self] = &[
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }
}

/// Where the left and the right side of a ground lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    /// At the edges of its cells.
    Flush,
    /// Half a cell past them.
    HalfOut,
}

/// One ground with round corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rounded {
    /// The cells the ground lies under.
    pub cells: Rect,
    pub sides: Sides,
    pub corners: &'static [Corner],
    /// What it lies on, which shows outside its corners.
    pub outside: Ground,
}

impl Rounded {
    /// The ground of whole rows, round at every corner.
    #[must_use]
    pub fn rows(cells: Rect, outside: Ground) -> Self {
        Self {
            cells,
            sides: Sides::HalfOut,
            corners: Corner::ALL,
            outside,
        }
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

/// Where each picture's top left pixel lies in the window, for its first placement and on.
type Placements = BTreeMap<(Picture, u32), (u32, u32)>;

/// What covers one corner, in one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Picture {
    outside: [u8; 3],
    corner: Corner,
}

/// The size of a cell and the radius of a corner, in pixels.
#[derive(Debug, Clone, Copy)]
struct Scale {
    width: u32,
    height: u32,
    radius: u32,
}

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
        let Some(scale) = Scale::of(window) else {
            return out;
        };

        let wanted = place(rounded, shades, scale);
        for (&(picture, nth), &spot) in &wanted {
            if self.sent.insert(picture) {
                picture.send(scale.radius, &mut out);
            }
            if self.placed.get(&(picture, nth)) != Some(&spot) {
                picture.show(nth, spot, scale, &mut out);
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

/// Where the pictures for the corners of `rounded` go.
fn place(rounded: &[Rounded], shades: &Shades, scale: Scale) -> Placements {
    let mut placed = Placements::new();
    for ground in rounded {
        let Some(outside) = shades.colour(Ground::Plain, ground.outside) else {
            continue;
        };
        for &corner in ground.corners {
            let picture = Picture { outside, corner };
            let taken = placed.range((picture, 0)..=(picture, u32::MAX)).count();
            let nth = u32::try_from(taken).expect("fewer corners than cells") + 1;
            placed.insert((picture, nth), scale.spot(ground, corner));
        }
    }

    placed
}

impl Scale {
    fn of(window: &WindowSize) -> Option<Self> {
        let size = |pixels: u16, cells: u16| pixels.checked_div(cells).filter(|&size| size > 0);
        let width = u32::from(size(window.width, window.columns)?);
        let height = u32::from(size(window.height, window.rows)?);

        Some(Self {
            width,
            height,
            radius: ((height + 2) / 4).min(MAX_RADIUS),
        })
    }

    /// Where the picture for `corner` of `ground` starts.
    fn spot(self, ground: &Rounded, corner: Corner) -> (u32, u32) {
        let cells = ground.cells;
        let room = match ground.sides {
            Sides::Flush => 0,
            Sides::HalfOut => self.width.div_ceil(2),
        };
        let x = if corner.is_left() {
            (u32::from(cells.x) * self.width).saturating_sub(room)
        } else {
            (u32::from(cells.right()) * self.width + room).saturating_sub(self.radius)
        };
        let y = if corner.is_top() {
            u32::from(cells.y) * self.height
        } else {
            (u32::from(cells.bottom()) * self.height).saturating_sub(self.radius)
        };

        (x, y)
    }
}

impl Picture {
    /// Says what the picture is, so no two share one, with a bit set that keeps it off small ids.
    fn id(self) -> u32 {
        let [red, green, blue] = self.outside;
        1 << 26 | u32::from_be_bytes([0, red, green, blue]) << 2 | self.corner as u32
    }

    /// Sends a square of side `radius` in RGBA, clear within `radius` of the corner opposite its
    /// own.
    fn send(self, radius: u32, out: &mut String) {
        let away = |at: u32, is_near: bool| if is_near { radius - 1 - at } else { at };
        let [red, green, blue] = self.outside;
        let pixels: Vec<u8> = (0..radius * radius)
            .flat_map(|index| {
                let x = away(index % radius, self.corner.is_left());
                let y = away(index / radius, self.corner.is_top());
                [red, green, blue, coverage(x, y, radius)]
            })
            .collect();

        let (id, pixels) = (self.id(), STANDARD.encode(pixels));
        let _ = write!(
            out,
            "\x1b_Ga=t,q=2,f=32,s={radius},v={radius},i={id};{pixels}\x1b\\"
        );
    }

    /// Shows the picture over the text at `spot`, moving its `nth` placement if it has one.
    fn show(self, nth: u32, (x, y): (u32, u32), scale: Scale, out: &mut String) {
        let (row, column) = (y / scale.height + 1, x / scale.width + 1);
        let (x, y) = (x % scale.width, y % scale.height);
        let id = self.id();
        let _ = write!(
            out,
            "\x1b[{row};{column}H\x1b_Ga=p,q=2,i={id},p={nth},z=1,C=1,X={x},Y={y}\x1b\\"
        );
    }
}

/// How much of the pixel `x` and `y` from a disc's centre lies outside its `radius`, from 0 to
/// 255, by 4 samples each way.
fn coverage(x: u32, y: u32, radius: u32) -> u8 {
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

    const DARK: [u8; 3] = [11, 13, 15];
    const LIGHT: [u8; 3] = [247, 245, 242];

    /// A picture's cell and its offset in it, in pixels.
    type Spot = ((u16, u16), (u16, u16));

    /// What a terminal keeps of the graphics commands it reads.
    #[derive(Default)]
    struct Screen {
        /// Each picture's pixels, by its id.
        pictures: BTreeMap<u32, Vec<[u8; 4]>>,
        /// Where each placement of a picture lies, by the two's ids.
        placements: BTreeMap<(u32, u32), Spot>,
    }

    impl Screen {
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

            match (keys["a"], keys.get("d").copied()) {
                ("t", None) => {
                    assert!(payload.len() <= 4096, "a longer one goes in chunks");
                    let bytes = STANDARD.decode(payload).unwrap();
                    let (pixels, []) = bytes.as_chunks::<4>() else {
                        panic!("half a pixel")
                    };
                    assert_eq!(pixels.len(), (number("s") * number("v")) as usize);
                    self.pictures.insert(picture, pixels.to_vec());
                }
                ("p", None) => {
                    assert!(self.pictures.contains_key(&picture), "{picture} not sent");
                    assert_eq!((keys["C"], keys["z"]), ("1", "1"));
                    let offset = [number("X"), number("Y")].map(|px| u16::try_from(px).unwrap());
                    let spot = (cursor, (offset[0], offset[1]));
                    self.placements.insert((picture, placement), spot);
                }
                ("d", Some("i")) => {
                    self.placements.remove(&(picture, placement)).unwrap();
                }
                ("d", Some("I")) => {
                    self.pictures.remove(&picture).unwrap();
                    self.placements.retain(|(of, _), _| *of != picture);
                }
                other => panic!("{other:?}"),
            }
        }

        fn spots(&self) -> Vec<Spot> {
            let mut spots: Vec<_> = self.placements.values().copied().collect();
            spots.sort_unstable();
            spots
        }
    }

    fn shades(background: [u8; 3]) -> Shades {
        Shades::new(&TerminalColours {
            foreground: background.map(|channel| 255 - channel),
            background,
            slots: [[128; 3]; 16],
        })
    }

    /// A window of `columns` by 24 cells, each 19 by 38 pixels.
    fn window(columns: u16) -> WindowSize {
        WindowSize {
            rows: 24,
            columns,
            width: columns * 19,
            height: 24 * 38,
        }
    }

    fn row(y: u16) -> Rounded {
        Rounded {
            cells: Rect::new(1, y, 32, 1),
            sides: Sides::HalfOut,
            corners: Corner::ALL,
            outside: Ground::Plain,
        }
    }

    /// Where the pictures of `rounded` lie in a new window of 34 columns.
    fn spots(rounded: Rounded) -> Vec<Spot> {
        let mut screen = Screen::default();
        screen.read(&Corners::default().show(&[rounded], &shades(DARK), &window(34)));
        let spots = screen.spots();
        assert_eq!(spots.len(), rounded.corners.len());
        spots
    }

    #[test]
    fn a_rows_corners_lie_on_the_half_cells_past_its_text() {
        // Ten pixels each way: a quarter of the cell's height.
        let expected = [
            ((0, 5), (9, 0)),
            ((0, 5), (9, 28)),
            ((33, 5), (0, 0)),
            ((33, 5), (0, 28)),
        ];
        assert_eq!(spots(row(5)), expected);
    }

    #[test]
    fn a_flush_grounds_corners_lie_in_its_own_cells() {
        let pill = Rounded {
            cells: Rect::new(1, 5, 32, 2),
            sides: Sides::Flush,
            ..row(5)
        };
        let expected = [
            ((1, 5), (0, 0)),
            ((1, 6), (0, 28)),
            ((32, 5), (9, 0)),
            ((32, 6), (9, 28)),
        ];
        assert_eq!(spots(pill), expected);
    }

    #[test]
    fn only_the_corners_it_names_are_round() {
        let top = Rounded {
            corners: &[Corner::TopLeft, Corner::TopRight],
            ..row(5)
        };
        assert_eq!(spots(top), [((0, 5), (9, 0)), ((33, 5), (0, 0))]);
    }

    #[test]
    fn a_corner_is_the_outside_colour_where_a_quarter_disc_leaves_it() {
        let mut screen = Screen::default();
        screen.read(&Corners::default().show(&[row(5)], &shades(DARK), &window(34)));

        // Each corner's own pixel, its picture being ten pixels wide.
        let outer = BTreeMap::from([((9, 0), 0), ((0, 0), 9), ((9, 28), 90), ((0, 28), 99)]);
        assert_eq!(screen.placements.len(), 4);
        for ((picture, _), (_, offset)) in &screen.placements {
            let pixels = &screen.pictures[picture];
            assert!(pixels.iter().all(|[r, g, b, _]| [*r, *g, *b] == DARK));
            assert_eq!(pixels[outer[offset]][3], 255, "{offset:?}");
            assert_eq!(pixels[99 - outer[offset]][3], 0, "{offset:?}");

            // A square of side r less a quarter of a disc of radius r.
            let covered: f64 = pixels.iter().map(|pixel| f64::from(pixel[3]) / 255.0).sum();
            let expected = 100.0 * (1.0 - std::f64::consts::FRAC_PI_4);
            assert!((covered - expected).abs() < 0.5, "{covered}");
        }
    }

    #[test]
    fn nothing_is_written_while_the_corners_stay() {
        let mut corners = Corners::default();
        assert_ne!(corners.show(&[row(5)], &shades(DARK), &window(34)), "");
        assert_eq!(corners.show(&[row(5)], &shades(DARK), &window(34)), "");
    }

    #[test]
    fn a_moved_ground_takes_its_corners_along() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        screen.read(&corners.show(&[row(5), row(9)], &shades(DARK), &window(34)));

        let moved = corners.show(&[row(6), row(9)], &shades(DARK), &window(34));
        assert!(!moved.contains("a=t"), "the pictures are there: {moved:?}");
        screen.read(&moved);

        let mut expected = [spots(row(6)), spots(row(9))].concat();
        expected.sort_unstable();
        assert_eq!(screen.spots(), expected);
    }

    #[test]
    fn a_ground_that_goes_leaves_no_corner_behind() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        screen.read(&corners.show(&[row(5), row(9)], &shades(DARK), &window(34)));

        screen.read(&corners.show(&[row(9)], &shades(DARK), &window(34)));
        assert_eq!(screen.spots(), spots(row(9)));

        screen.read(&corners.show(&[], &shades(DARK), &window(34)));
        assert_eq!(screen.spots(), []);
    }

    #[test]
    fn a_switched_theme_shows_at_once() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        screen.read(&corners.show(&[row(5)], &shades(DARK), &window(34)));

        screen.read(&corners.show(&[row(5)], &shades(LIGHT), &window(34)));

        assert_eq!(screen.spots(), spots(row(5)));
        for (picture, _) in screen.placements.keys() {
            assert_eq!(screen.pictures[picture][0][..3], LIGHT);
        }
    }

    #[test]
    fn a_resized_window_gets_every_picture_again() {
        let (mut corners, mut screen) = (Corners::default(), Screen::default());
        corners.show(&[row(5)], &shades(DARK), &window(40));

        // A cleared screen drops the pictures too, and deleting one that is gone does nothing.
        let written = corners.show(&[row(5)], &shades(DARK), &window(34));
        let (deletes, sends) = written.split_at(written.find("\x1b_Ga=t").unwrap());
        assert_eq!(deletes.matches("d=I").count(), 4, "{deletes:?}");
        screen.read(sends);

        assert_eq!(screen.spots(), spots(row(5)));
    }

    #[test]
    fn a_window_of_unknown_pixels_has_square_corners() {
        let unknown = WindowSize {
            width: 0,
            height: 0,
            ..window(34)
        };
        assert_eq!(
            Corners::default().show(&[row(5)], &shades(DARK), &unknown),
            ""
        );
    }
}

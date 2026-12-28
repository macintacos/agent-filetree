//! A moved file on its way from its old row to its new one.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use agent_filetree::theme::flight;
use agent_filetree_core::Touch;

use super::App;
use super::cascade::Starting;

/// A file that a call moved, from its old row to its new one.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    pub from_line: usize,
    pub from_depth: usize,
    pub to: PathBuf,
    started: SystemTime,
    pub(super) takes: Duration,
}

impl Flight {
    /// How far it is at `now`; `None` once it is over, or the clock was set back.
    pub fn at(&self, now: SystemTime) -> Option<flight::Flight> {
        let age = now.duration_since(self.started).ok()?;
        let takes = self.takes;

        Some(flight::Flight { age, takes }).filter(|flight| !flight.is_over())
    }
}

impl App {
    /// The flight of the followed file whose call moved it to one of the rows in `starting`, on
    /// screen; `None` when several moved at once, and while the light cannot fade.
    pub(super) fn flight_among(
        &self,
        starting: &[Starting],
        followed: &[(&PathBuf, &Touch)],
        now: SystemTime,
    ) -> Option<Flight> {
        let mut moves = followed
            .iter()
            .filter_map(|(from, touch)| Some((from, touch, touch.moved_to.as_deref()?)))
            .filter_map(|(from, touch, to)| {
                let to = starting
                    .iter()
                    .find(|row| row.call_id == touch.call_id && row.path == to)?;
                Some((from, to))
            });
        let (from, to) = moves.next().filter(|_| self.can_fade())?;
        if moves.next().is_some() || !self.row_indexes_on_screen().any(|row| row == to.row) {
            return None;
        }

        let old_row = from.ancestors().find_map(|path| self.row_of(path))?;
        let lines = [old_row, to.row].map(|row| self.tree_lines().line_of(row));
        let first = self.view.offset();
        let last = first + self.view.height().get() - 1;
        let [leaves_at, lands_at] = lines.map(|line| line.clamp(first, last));

        Some(Flight {
            from_line: lines[0],
            from_depth: self.rows[old_row].depth,
            to: to.path.clone(),
            started: now,
            takes: flight::length(leaves_at.abs_diff(lands_at)),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_filetree::theme::Ink;
    use agent_filetree_core::{Activity, Phase, WriteKind};
    use ratatui::buffer::{Buffer, Cell};
    use ratatui::style::{Color, Modifier};

    use super::*;
    use crate::app::hands::tests::{creation_of, fs_with, rescan};
    use crate::app::shimmer::tests::touch;
    use crate::app::tests::{app, app_with_config, relative_cursor_path};
    use crate::test_fs::{self, MemFs, NOW_MS, ROOT};
    use crate::ui::tests::{render_after, van_helsing_shades};

    const WIDTH: u16 = 34;

    /// When the watcher says that the files moved, in ms after the fixture's now.
    const CAME: u64 = 200;

    fn move_of(from: &str, to: &str) -> Activity {
        Activity {
            write_kind: Some(WriteKind::Moved),
            ..creation_of(&[from, to], Phase::Succeeded, NOW_MS)
        }
    }

    /// The fixture's folders once `moves` have moved each first file to the second's place.
    fn fs_after(moves: &[[&str; 2]]) -> MemFs {
        let mut fs = fs_with(&moves.iter().map(|[_, to]| *to).collect::<Vec<_>>());
        for [from, _] in moves {
            let path = Path::new(ROOT).join(from);
            let listing = fs.dirs.get_mut(path.parent().unwrap()).unwrap();
            listing.retain(|entry| Some(&*entry.name) != path.file_name());
        }
        fs
    }

    /// `app` in the frame where the rows say that `moves` were made.
    fn moved(mut app: App, moves: &[[&str; 2]]) -> App {
        app.set_viewport(24);
        app.set_shades(&van_helsing_shades());
        for [from, to] in moves {
            touch(&mut app, move_of(from, to));
        }
        app.advance(test_fs::now(), &test_fs::fixture_fs());
        rescan(&mut app, &fs_after(moves), CAME);
        app
    }

    /// The tree `ms` after the new row came.
    fn drawn(app: &mut App, ms: u64) -> Buffer {
        let waited = Duration::from_millis(CAME + ms);
        render_after(app, (WIDTH, 24), waited)
            .backend()
            .buffer()
            .clone()
    }

    fn text(buffer: &Buffer, y: u16) -> String {
        (0..WIDTH).map(|x| buffer[(x, y)].symbol()).collect()
    }

    /// The lines that show `name` on the ground of a light, and those that show it on none.
    fn lines_with(buffer: &Buffer, name: &str) -> (Vec<u16>, Vec<u16>) {
        (0..buffer.area.height)
            .filter_map(|y| Some((y, text(buffer, y).find(name)?)))
            .map(|(y, _)| y)
            .partition(|&y| name_cells(buffer, y, name)[1].bg != Color::Reset)
    }

    fn name_cells<'b>(buffer: &'b Buffer, y: u16, name: &str) -> Vec<&'b Cell> {
        let symbols: Vec<&str> = (0..WIDTH).map(|x| buffer[(x, y)].symbol()).collect();
        let letters: Vec<String> = name.chars().map(String::from).collect();
        let start = symbols
            .windows(letters.len())
            .position(|cells| cells == letters);
        let start = u16::try_from(start.unwrap()).unwrap();
        (start..)
            .take(letters.len())
            .map(|x| &buffer[(x, y)])
            .collect()
    }

    #[test]
    fn a_moved_file_flies_from_its_old_row_to_its_new_one() {
        let mut app = moved(app(), &[["README.md", "crates/moved.md"]]);

        let places: Vec<u16> = (0..=18)
            .map(|frame| {
                let (lit, _) = lines_with(&drawn(&mut app, frame * 16), "moved.md");
                assert_eq!(lit.len(), 1, "one light on the name in frame {frame}");
                lit[0]
            })
            .collect();

        let [old, new] = ["README.md", "crates/moved.md"]
            .map(|file| app.row_of(&Path::new(ROOT).join(file)).unwrap());
        // The rows start below the root's line.
        let above = usize::from(places[0]) - old;
        assert!(places.is_sorted_by(|one, next| one >= next), "{places:?}");
        assert_eq!(usize::from(places[18]) - above, new, "{places:?}");
        assert!(places.windows(2).filter(|pair| pair[0] != pair[1]).count() > 2);
    }

    #[test]
    fn a_flying_file_hides_the_name_it_passes_for_that_frame_only() {
        let mut app = moved(app(), &[["README.md", "crates/moved.md"]]);
        let resting = drawn(&mut app, 5_000);

        for frame in 1..=6 {
            let flying = drawn(&mut app, frame * 16);
            let (lit, _) = lines_with(&flying, "moved.md");
            let passed = text(&resting, lit[0]);
            let facts = passed
                .trim()
                .split_once("  ")
                .map_or("", |(_, facts)| facts);

            let (icon, _) = app.glyphs().file_icon("moved.md");
            let words = text(&flying, lit[0]);
            let words: Vec<_> = words.split_whitespace().collect();
            assert_eq!(words[..2], [icon, "moved.md"], "over {passed}");
            assert_eq!(words[2..].join(" "), facts.trim(), "over {passed}");
        }
    }

    #[test]
    fn the_trail_is_lit_behind_the_file_and_never_ahead_of_it() {
        let mut app = moved(app(), &[["README.md", "crates/moved.md"]]);
        let flying = drawn(&mut app, 80);
        let (at, _) = lines_with(&flying, "moved.md");

        let is_lit = |y| flying[(1, y)].bg != Color::Reset;

        assert!(is_lit(at[0] + 1), "behind it");
        assert!(!is_lit(at[0] - 1), "ahead of it");
        let (start, _) = lines_with(&drawn(&mut app, 0), "moved.md");
        let landed = drawn(&mut app, 600);
        assert!((at[0]..=start[0]).all(|y| landed[(1, y)].bg == Color::Reset));
    }

    #[test]
    fn the_old_row_of_a_moved_file_is_struck_and_keeps_its_types_icon() {
        let mut app = moved(app(), &[["README.md", "crates/moved.md"]]);
        let resting = drawn(&mut app, 5_000);
        let is_struck = |cell: &&Cell| cell.modifier.contains(Modifier::CROSSED_OUT);
        let old = (0..24).find(|&y| is_struck(&&resting[(4, y)])).unwrap();

        let struck = name_cells(&resting, old, "README.md");
        let dim = app.shades().ink(Ink::Dim);
        assert!(struck.iter().all(is_struck));
        assert!(struck.iter().all(|cell| cell.fg == dim));
        let (icon, _) = app.glyphs().file_icon("README.md");
        assert_eq!(text(&resting, old).split_whitespace().next(), Some(icon));
        let (_, new) = lines_with(&resting, "moved.md");
        let green = Color::Rgb(0x8a, 0xff, 0x80);
        assert_eq!(name_cells(&resting, new[0], "moved.md")[0].fg, green);
    }

    #[test]
    fn the_cursor_goes_along_with_a_moved_file() {
        let app = moved(app(), &[["README.md", "crates/moved.md"]]);

        assert_eq!(relative_cursor_path(&app), Path::new("crates/moved.md"));
    }

    #[test]
    fn several_files_moved_at_once_are_written_in_instead() {
        let files = [
            ["README.md", "crates/README.md"],
            ["AGENTS.md", "crates/AGENTS.md"],
        ];
        let app = moved(app(), &files);

        assert_eq!(app.cascades().flight(), None);
        assert!(app.is_animating(test_fs::now() + Duration::from_millis(CAME)));
    }

    #[test]
    fn a_file_a_hidden_call_moved_does_not_fly() {
        let hidden = app_with_config("[activity]\nkinds = [\"read\"]\n");
        let app = moved(hidden, &[["docs/config.md", "moved.md"]]);

        assert_eq!(app.cascades().flight(), None);
    }

    #[test]
    fn nothing_flies_while_the_light_cannot_fade() {
        let files = [["README.md", "crates/README.md"]];
        let unlit = moved(app_with_config("[shimmer]\nenabled = false\n"), &files);
        assert_eq!(unlit.cascades().flight(), None);

        let mut colourless = app();
        colourless.set_viewport(24);
        touch(&mut colourless, move_of(files[0][0], files[0][1]));
        rescan(&mut colourless, &fs_after(&files), CAME);
        assert_eq!(colourless.cascades().flight(), None);
    }
}

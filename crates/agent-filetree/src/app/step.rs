//! Moving the cursor through a set of files in row order, opening the folders above each.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use agent_filetree::tree::Fs;

use super::{App, Cause, Flow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Next,
    Prev,
}

/// The least path after `from` in `order`, wrapping to the least overall; `Prev` mirrors it.
pub(super) fn step<'a>(
    paths: &'a [impl AsRef<Path>],
    from: &Path,
    direction: Direction,
    order: impl Fn(&Path, &Path) -> Ordering,
) -> Option<&'a Path> {
    let order = |a: &Path, b: &Path| match direction {
        Direction::Next => order(a, b),
        Direction::Prev => order(b, a),
    };
    let paths = || paths.iter().map(AsRef::as_ref);

    paths()
        .filter(|path| order(path, from).is_gt())
        .min_by(|a, b| order(a, b))
        .or_else(|| paths().min_by(|a, b| order(a, b)))
}

impl App {
    /// Puts the cursor on the path `count` steps from it among `paths`, opening the folders above
    /// it, and returns those it passed over because the tree cannot show them.
    pub(super) fn step_through(
        &mut self,
        mut paths: Vec<PathBuf>,
        direction: Direction,
        count: usize,
        fs: &impl Fs,
    ) -> (Flow, Vec<PathBuf>) {
        let from = self
            .cursor_node()
            .map_or_else(|| self.tree.root().to_path_buf(), |id| self.tree.path(id));

        let mut dropped = Vec::new();
        while let Some(target) = self.nth_from(&paths, &from, direction, count)
            && target != from
        {
            match self.tree.load_ancestors(&target, fs) {
                // A newly listed folder can change which path is `count` steps away.
                Ok(true) => continue,
                Ok(false) if self.go_to_path(&target, fs) => return (Flow::Redraw, dropped),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(path = %target.display(), %error, "listing a folder failed");
                }
            }
            paths.retain(|path| path != &target);
            dropped.push(target);
        }

        if dropped.is_empty() {
            (Flow::Continue, dropped)
        } else {
            self.refresh_rows(Cause::User(self.cursor_node()));
            (Flow::Redraw, dropped)
        }
    }

    /// Opens the folders above `path` and puts the cursor on its row, a deleted file's too, and
    /// says whether it has one.
    pub(super) fn go_to_path(&mut self, path: &Path, fs: &impl Fs) -> bool {
        self.note_opening(path);
        if let Err(error) = self.reveal(path, fs) {
            tracing::warn!(path = %path.display(), %error, "listing a folder failed");
            return false;
        }

        self.refresh_rows(Cause::User(self.cursor_node()));
        let Some(row) = self.row_of(path) else {
            return false;
        };
        self.view.move_to(row, self.tree_lines());
        self.show_folder();

        true
    }

    /// The path `count` steps from `from` in row order.
    fn nth_from(
        &self,
        paths: &[PathBuf],
        from: &Path,
        direction: Direction,
        count: usize,
    ) -> Option<PathBuf> {
        // ponytail: scans every path with row_order per step; sort once per batch if slow.
        let mut target = from;
        for _ in 0..count {
            target = step(paths, target, direction, |a, b| self.tree.row_order(a, b))?;
        }
        Some(target.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_wraps_in_both_directions() {
        let paths = [PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
        let step = |from: &str, direction| {
            step(&paths, Path::new(from), direction, Path::cmp).map(Path::to_path_buf)
        };

        assert_eq!(step("b", Direction::Next), Some(PathBuf::from("c")));
        assert_eq!(step("b", Direction::Prev), Some(PathBuf::from("a")));
        assert_eq!(step("z", Direction::Next), Some(PathBuf::from("a")));
        assert_eq!(step("0", Direction::Prev), Some(PathBuf::from("c")));
    }
}

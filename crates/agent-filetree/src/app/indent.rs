//! How deep a peek and a narrow page draw a file's lines: a hunk without the indent its lines share,
//! and each level at two columns whatever the file spends on one.

use agent_filetree::preview::{LineKind, PatchLine};
use ratatui::text::Line;

/// The columns a level takes.
const LEVEL: usize = 2;
/// The columns a file may indent a level by. A step of any other size lines something up.
const UNITS: [usize; 3] = [2, 4, 8];

/// The indent that every line of code in `hunk` has.
fn shared_indent(hunk: &[PatchLine]) -> usize {
    code_indents(hunk).min().unwrap_or(0)
}

/// The indents of the lines of code among `lines`.
fn code_indents(lines: &[PatchLine]) -> impl Iterator<Item = usize> {
    lines
        .iter()
        .filter(|line| {
            matches!(
                line.kind,
                LineKind::Context | LineKind::Added | LineKind::Removed
            )
        })
        .filter_map(|line| indent(&line.text))
}

/// The blank columns `line` starts with; `None` when nothing follows them.
fn indent(line: &Line<'_>) -> Option<usize> {
    let mut columns = 0;
    for span in &line.spans {
        let text = span.content.trim_start_matches(' ');
        columns += span.content.len() - text.len();
        if !text.is_empty() {
            return Some(columns);
        }
    }

    None
}

/// A line's indent, 0 on a blank line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Indent {
    /// The columns it takes in its file.
    pub in_file: usize,
    /// The columns to draw it at.
    pub drawn: usize,
}

/// The columns a file indents a level by.
#[derive(Debug, Clone, Copy)]
pub(super) struct Unit(usize);

impl Unit {
    /// As a page draws a level, so every line keeps its own indent.
    pub(super) const KEPT: Self = Self(LEVEL);

    pub(super) fn of_file(lines: &[Line<'_>]) -> Self {
        let indents: Vec<usize> = lines.iter().filter_map(indent).collect();
        Self::most_common(&steps(&indents))
    }

    /// Of the file whose diff is `lines`.
    pub(super) fn of_diff(lines: &[PatchLine]) -> Self {
        let steps: Vec<usize> = lines
            .chunk_by(|_, next| next.kind != LineKind::Hunk)
            .flat_map(|hunk| steps(&code_indents(hunk).collect::<Vec<_>>()))
            .collect();
        Self::most_common(&steps)
    }

    /// The unit that most of `steps` take, the smallest of several.
    fn most_common(steps: &[usize]) -> Self {
        let count = |unit: usize| steps.iter().filter(|&&step| step == unit).count();
        let unit = UNITS.into_iter().rev().max_by_key(|&unit| count(unit));

        unit.map_or(Self::KEPT, Self)
    }
}

/// How far apart each two neighbours of `indents` are.
fn steps(indents: &[usize]) -> Vec<usize> {
    indents
        .array_windows()
        .map(|&[above, below]| above.abs_diff(below))
        .collect()
}

/// How deep to draw the lines of a file, or of a hunk of it, taken in their order.
#[derive(Debug)]
pub(super) struct Depths {
    unit: Unit,
    /// The indents the next line can lie within, outermost first, each with the columns it draws at.
    around: Vec<(usize, usize)>,
}

impl Depths {
    /// For the lines of a file, or of one that keeps its indents.
    pub(super) fn of_file(unit: Unit) -> Self {
        Self::from(unit, 0)
    }

    /// For the lines of `hunk`, whose shared indent draws at the edge.
    pub(super) fn of_hunk(unit: Unit, hunk: &[PatchLine]) -> Self {
        Self::from(unit, shared_indent(hunk))
    }

    fn from(unit: Unit, edge: usize) -> Self {
        Self {
            unit,
            around: vec![(edge, 0)],
        }
    }

    /// The indents of `lines`.
    pub(super) fn indents<'a>(
        mut self,
        lines: impl IntoIterator<Item = &'a Line<'static>>,
    ) -> Vec<Indent> {
        lines
            .into_iter()
            .map(|line| {
                indent(line).map_or_default(|in_file| Indent {
                    in_file,
                    drawn: self.draw(in_file),
                })
            })
            .collect()
    }

    /// The columns to draw a line at that is indented by `indent`: two for each level it is in, and
    /// for what is between levels, as far past the line around it as the file has it.
    pub(super) fn draw(&mut self, indent: usize) -> usize {
        while self
            .around
            .pop_if(|&mut (around, _)| around > indent)
            .is_some()
        {}
        let (around, drawn) = self.around.last().copied().unwrap_or_default();

        let step = indent - around;
        let columns = drawn + step / self.unit.0 * LEVEL + step % self.unit.0;
        if step > 0 {
            self.around.push((indent, columns));
        }

        columns
    }
}

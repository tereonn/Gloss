//! Where in a diff a dialog points: a range of diff lines of a file, each line named by its side
//! and its number in the file on that side.
//!
//! A single line is a range whose first line is its last. The iteration is not here: it belongs
//! to the dialog.

use std::fmt;
use std::ops::RangeInclusive;

use crate::path::RelPath;

/// Is a side of a diff: the state of the file before the iteration or after it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Is the state before the iteration.
    Before,
    /// Is the state at the end of the iteration.
    After,
}

/// Is a line of the file on a side of the diff; the number counts from 1.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineRef {
    /// Is the side the line is on.
    pub side: Side,
    /// Is the number of the line in the file on that side.
    pub line: usize,
}

/// Is a range of diff lines of a file, from `first` to `last` in the order of the diff.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// Is the file.
    pub file: RelPath,
    /// Is the first line of the range.
    pub first: LineRef,
    /// Is the last line of the range; the same as `first` for a single line.
    pub last: LineRef,
}

/// Shows the range as `file:lines`; a line before the iteration is written with `-`, as the diff
/// shows a removed line.
impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let line = |line: LineRef| match line.side {
            Side::Before => format!("-{}", line.line),
            Side::After => line.line.to_string(),
        };

        if self.first == self.last {
            write!(f, "{}:{}", self.file, line(self.first))
        } else {
            write!(f, "{}:{}..{}", self.file, line(self.first), line(self.last))
        }
    }
}

impl Target {
    /// Returns the range from the first to the last of `lines` of `file` after the iteration.
    pub fn after(file: RelPath, lines: &RangeInclusive<usize>) -> Target {
        let line = |line| LineRef {
            side: Side::After,
            line,
        };

        Target {
            file,
            first: line(*lines.start()),
            last: line(*lines.end()),
        }
    }

    /// Returns the diff lines the range takes, as indices into `anchors`: the anchors of the
    /// diff lines in their order, `None` for a line nothing points to. `None` when an end is not
    /// found, or the last comes before the first.
    pub fn locate(&self, anchors: &[Option<LineRef>]) -> Option<RangeInclusive<usize>> {
        let position = |end: LineRef| anchors.iter().position(|anchor| *anchor == Some(end));
        let first = position(self.first)?;
        let last = position(self.last)?;

        (first <= last).then_some(first..=last)
    }

    /// Returns the lines of a view the range takes, as indices into `view`, the anchors of
    /// the view's lines: from the first to the last line of the view that is in the range.
    /// `whole` is the anchors of every line of the diff, removed ones too, in order; the range
    /// is found there, so that a view without some of its lines, as hunks are without those far
    /// from the changes, shows those it has. `None` when the view has none of them.
    pub fn locate_in(
        &self,
        view: &[Option<LineRef>],
        whole: &[Option<LineRef>],
    ) -> Option<RangeInclusive<usize>> {
        let range = self.locate(whole)?;
        let inside =
            |anchor: &Option<LineRef>| anchor.is_some() && whole[range.clone()].contains(anchor);
        let first = view.iter().position(inside)?;
        let last = view.iter().rposition(inside)?;

        Some(first..=last)
    }

    /// Returns the lines of the file after the iteration the range takes: from the first to the
    /// last line of that side among those it takes. `whole` is the anchors of every line of
    /// the diff, removed ones too, in order: a range from a removed line to an added one takes
    /// the added lines between them, which only the diff knows. `None` when the range takes no
    /// line of that side, or an end is not in `whole`.
    pub fn after_lines(&self, whole: &[Option<LineRef>]) -> Option<RangeInclusive<usize>> {
        // Between two lines of that side lies every line of it from one to the other.
        if self.first.side == Side::After && self.last.side == Side::After {
            return Some(self.first.line.min(self.last.line)..=self.first.line.max(self.last.line));
        }
        let range = self.locate(whole)?;
        let after = whole[range]
            .iter()
            .flatten()
            .filter(|anchor| anchor.side == Side::After)
            .map(|anchor| anchor.line);

        Some(after.clone().min()?..=after.max()?)
    }
}

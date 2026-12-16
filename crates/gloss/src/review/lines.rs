//! The shown lines of a file and where the reviewer is among them.
//!
//! Hides how a place in the file is found among the shown lines, when the view has only some of
//! the lines of the diff, and how the cursor and the selection move over them.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use super::list::stepped;
use crate::diff::ShownLine;
use crate::path::RelPath;
use crate::syntax::Piece;
use crate::target::{LineRef, Target};

/// Is the shown lines with the cursor and the selection.
#[derive(Default)]
pub struct Lines {
    /// Is the lines.
    list: Vec<ShownLine>,
    /// Is the code of each of `list` in pieces by kind, in the same order; empty for a line
    /// without colours.
    pieces: Vec<Vec<Piece>>,
    /// Is where a dialog on each of `list` points, in the same order; kept with them so that it
    /// is not worked out again on every key.
    anchors: Vec<Option<LineRef>>,
    /// Is where a dialog on each line of the whole diff of the file points, removed lines too,
    /// in order: the lines a range takes are found there, and shown as the view has them.
    whole: Vec<Option<LineRef>>,
    /// Is the index of the line under the cursor in `list`.
    cursor: usize,
    /// Is the line where the selection started; the cursor is its other end.
    selection_start: Option<usize>,
}

impl Lines {
    /// Returns the lines `list` with the cursor on the first one and none selected. `pieces` is
    /// the code of each of them by kind, in the same order; `whole` is where a dialog on each
    /// line of the whole diff points, removed lines too.
    pub fn new(
        list: Vec<ShownLine>,
        pieces: Vec<Vec<Piece>>,
        whole: Vec<Option<LineRef>>,
    ) -> Lines {
        Lines {
            anchors: list.iter().map(ShownLine::anchor).collect(),
            list,
            pieces,
            whole,
            cursor: 0,
            selection_start: None,
        }
    }

    /// Takes `pieces`, the code of each line by kind, anew: more of it is known.
    pub fn set_pieces(&mut self, pieces: Vec<Vec<Piece>>) {
        self.pieces = pieces;
    }

    /// Returns the lines.
    pub fn list(&self) -> &[ShownLine] {
        &self.list
    }

    /// Returns the code of the line at `index` in pieces by kind; empty for a line without
    /// colours.
    pub fn pieces(&self, index: usize) -> &[Piece] {
        self.pieces.get(index).map_or(&[], Vec::as_slice)
    }

    /// Returns the index of the line under the cursor.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Returns the selected lines, from where the selection started to the cursor.
    pub fn selection(&self) -> Option<RangeInclusive<usize>> {
        let start = self.selection_start?;

        Some(start.min(self.cursor)..=start.max(self.cursor))
    }

    /// Returns the selected lines, or the line under the cursor when none are.
    pub fn picked(&self) -> RangeInclusive<usize> {
        self.selection().unwrap_or(self.cursor..=self.cursor)
    }

    /// Starts a selection on the line under the cursor, or drops the one that was started.
    pub fn switch_selection(&mut self) {
        self.selection_start = match self.selection_start {
            Some(_) => None,
            None => Some(self.cursor),
        };
    }

    /// Drops the selection.
    pub fn drop_selection(&mut self) {
        self.selection_start = None;
    }

    /// Moves the cursor by `lines` down when `down`, up otherwise; it stops at the first and the
    /// last line.
    pub fn step(&mut self, lines: usize, down: bool) {
        self.cursor = stepped(self.cursor, lines, self.list.len(), down);
    }

    /// Puts the cursor on the line at `index`.
    pub fn put(&mut self, index: usize) {
        self.cursor = index;
    }

    /// Puts the cursor on the first line of `target`; when the view has none of its lines, on
    /// the shown line nearest to its first one in the whole diff. It stays where it is when
    /// there is no such line.
    pub fn go_to(&mut self, target: &Target) {
        let line = self
            .locate(target)
            .map(|range| *range.start())
            .or_else(|| self.nearest(target.first));
        if let Some(line) = line {
            self.cursor = line;
        }
    }

    /// Returns the shown lines `target` takes: those of its range of the whole diff that the
    /// view has.
    pub fn locate(&self, target: &Target) -> Option<RangeInclusive<usize>> {
        target.locate_in(&self.anchors, &self.whole)
    }

    /// Returns where a dialog on the picked lines of `file` points: to the first and the last of
    /// them one can point to; `None` when none can.
    pub fn pointed(&self, file: RelPath) -> Option<Target> {
        let anchor = |index: usize| self.anchors.get(index).copied().flatten();
        let first = self.picked().find_map(anchor)?;
        let last = self.picked().rev().find_map(anchor)?;

        Some(Target { file, first, last })
    }

    /// Returns where the cursor is in the file: on its line, or on the head of a hunk on the
    /// first line of the hunk; `None` when no line can be pointed to.
    pub fn here(&self) -> Option<LineRef> {
        let below = self.anchors.iter().skip(self.cursor);
        let above = self.anchors.iter().take(self.cursor).rev();

        below.chain(above).find_map(|anchor| *anchor)
    }

    /// Returns the shown line nearest to `line` in the order of the whole diff, the later one of
    /// two as near: lines added in place of a removed one follow it. `None` when the whole diff
    /// has no `line` or nothing is shown of it.
    fn nearest(&self, line: LineRef) -> Option<usize> {
        let order: HashMap<LineRef, usize> = self
            .whole
            .iter()
            .enumerate()
            .filter_map(|(at, anchor)| anchor.map(|anchor| (anchor, at)))
            .collect();
        let wanted = *order.get(&line)?;

        self.anchors
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(index, anchor)| Some((index, *order.get(anchor.as_ref()?)?)))
            .min_by_key(|(_, at)| at.abs_diff(wanted))
            .map(|(index, _)| index)
    }
}

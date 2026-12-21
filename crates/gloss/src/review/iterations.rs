//! Which iterations the reviewer looks at.
//!
//! Hides the order they are listed in, and how a range of them is selected: where its selection
//! started, and what stays selected when the list changes.

use std::ops::RangeInclusive;

use super::list::moved;
use crate::deps::storage::{ClosedIteration, IterationId, Span};

/// Is the listed iterations and the selected ones of them: one, or a range.
#[derive(Default)]
pub struct Iterations {
    /// Is the iterations, newest first; the open dialogs carried into each are counted too.
    list: Vec<ClosedIteration>,
    /// Is the index of the selected iteration in `list`; `None` only when the list is empty.
    selected: Option<usize>,
    /// Is the iteration where the selection of a range started; the selected one is its other
    /// end.
    range_start: Option<IterationId>,
}

impl Iterations {
    /// Replaces the list with `iterations`, oldest first, and returns whether other iterations
    /// are selected now.
    ///
    /// The selected iterations stay selected, so that a new one does not pull the reviewer away
    /// from what they read. When nothing was selected, the newest one is.
    pub fn set(&mut self, mut iterations: Vec<ClosedIteration>) -> bool {
        let span = self.span();
        let selected = self.selected().map(|iteration| iteration.id);
        iterations.reverse();
        self.list = iterations;

        self.range_start = self.range_start.filter(|start| self.row(*start).is_some());
        let newest = if self.list.is_empty() { None } else { Some(0) };
        self.selected = selected.and_then(|id| self.row(id)).or(newest);

        self.span() != span
    }

    /// Returns the iterations, newest first.
    pub fn list(&self) -> &[ClosedIteration] {
        &self.list
    }

    /// Returns the selected iteration; the one the selection moves with, when a range is
    /// selected.
    pub fn selected(&self) -> Option<&ClosedIteration> {
        self.list.get(self.selected?)
    }

    /// Returns the row of the selected iteration in the list.
    pub fn selected_row(&self) -> Option<usize> {
        self.selected
    }

    /// Returns the selected iterations: the range from where its selection started to the
    /// selected one, or the selected one alone.
    pub fn span(&self) -> Option<Span> {
        let rows = self.rows()?;

        Some(Span {
            first: self.list[*rows.end()].id,
            last: self.list[*rows.start()].id,
        })
    }

    /// Returns the rows of the selected iterations in the list.
    pub fn rows(&self) -> Option<RangeInclusive<usize>> {
        let selected = self.selected?;
        let start = self
            .range_start
            .and_then(|start| self.row(start))
            .unwrap_or(selected);

        Some(start.min(selected)..=start.max(selected))
    }

    /// Returns whether a range of several iterations is selected.
    pub fn over_range(&self) -> bool {
        self.span().is_some_and(|span| span.first != span.last)
    }

    /// Returns the number the reviewer sees for `iteration`; `None` when it is not listed.
    pub fn number(&self, iteration: IterationId) -> Option<usize> {
        self.row(iteration).map(|row| self.list[row].number)
    }

    /// Selects the iterations of `span`; returns whether they are listed.
    pub fn select(&mut self, span: Span) -> bool {
        let Some(last) = self.row(span.last) else {
            return false;
        };
        self.selected = Some(last);
        self.range_start = (span.first != span.last).then_some(span.first);

        true
    }

    /// Moves the selection a row down when `down`, up otherwise, widening or narrowing the
    /// range that was started; returns whether it moved.
    pub fn step(&mut self, down: bool) -> bool {
        let moved = moved(self.selected, self.list.len(), down);
        let changed = moved != self.selected;
        self.selected = moved;

        changed
    }

    /// Returns whether the selection of a range was started, of one iteration so far too.
    pub fn ranging(&self) -> bool {
        self.range_start.is_some()
    }

    /// Starts the selection of a range on the selected iteration.
    pub fn start_range(&mut self) {
        self.range_start = self.selected().map(|iteration| iteration.id);
    }

    /// Selects the range from where the selection started to the iteration `to`; returns whether
    /// other iterations are selected now. An iteration that is not listed changes nothing.
    pub fn stretch(&mut self, to: IterationId) -> bool {
        let Some(row) = self.row(to) else {
            return false;
        };
        let span = self.span();
        if !self.ranging() {
            self.start_range();
        }
        self.selected = Some(row);

        self.span() != span
    }

    /// Drops the selection of a range: the selected iteration stays selected alone. Returns
    /// whether other iterations were selected with it.
    pub fn drop_range(&mut self) -> bool {
        let range = self.over_range();
        self.range_start = None;

        range
    }

    /// Returns the row of `iteration` in the list.
    fn row(&self, iteration: IterationId) -> Option<usize> {
        self.list.iter().position(|listed| listed.id == iteration)
    }
}

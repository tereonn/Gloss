//! The dialogs on the diff the reviewer looks at.
//!
//! Hides how a dialog came to the diff and where it is there: on the lines it was started on,
//! on what a later iteration made of them, or on what a range left of them; which of the
//! dialogs are listed; and which one is selected, in the list and on a line.

use std::ops::RangeInclusive;

use super::lines::Lines;
use super::list::moved;
use crate::carry::{Carried, Change};
use crate::deps::storage::{Dialog, DialogId, DialogState, MessageId, Versions};
use crate::diff;
use crate::path::RelPath;
use crate::target::{Side, Target};

/// Is how a dialog came to the diff.
pub enum Origin {
    /// Started on it.
    Own,
    /// Started on a range that ends with the iteration of the diff.
    Range,
    /// Carried into the iteration of the diff from an earlier one, with where it is there.
    Carried(Carried),
}

/// Is a dialog on the diff.
pub struct Placed {
    /// Is the dialog, with the lines it was started on.
    pub dialog: Dialog,
    /// Is how it came to the diff.
    pub origin: Origin,
    /// Is its lines in the diff; those it was started on when the diff has none of them.
    pub target: Target,
}

impl Placed {
    /// Returns `dialog` on the diff it was started on.
    pub fn own(dialog: Dialog) -> Placed {
        Placed {
            target: dialog.data.target.clone(),
            origin: Origin::Own,
            dialog,
        }
    }

    /// Returns `dialog` on the diff of a later iteration, `carried` there.
    pub fn carried(dialog: Dialog, carried: Carried) -> Placed {
        Placed {
            target: carried.target.clone(),
            origin: Origin::Carried(carried),
            dialog,
        }
    }

    /// Returns `dialog`, started on a range, on the diff of the last iteration of it alone: on
    /// its lines after the range, which only the diff of the range knows. `versions` is its file
    /// before and after the range.
    pub fn after_range(dialog: Dialog, versions: &Versions) -> Placed {
        let target = &dialog.data.target;
        let after = target.after_lines(&diff::whole_anchors(versions));

        Placed {
            target: after.map_or_else(
                || target.clone(),
                |lines| Target::after(target.file.clone(), &lines),
            ),
            origin: Origin::Range,
            dialog,
        }
    }

    /// Returns the lines of the diff the dialog points to; `None` when it points to no line
    /// there: the lines before a range are not in the diff of its last iteration.
    pub fn place(&self) -> Option<&Target> {
        let after = self.target.first.side == Side::After && self.target.last.side == Side::After;
        let gone = matches!(self.origin, Origin::Range) && !after;

        (!gone).then_some(&self.target)
    }

    /// Returns whether the dialog was carried into the diff with some of its lines removed there,
    /// nothing in their place.
    pub fn is_removed(&self) -> bool {
        matches!(
            &self.origin,
            Origin::Carried(Carried {
                change: Change::Removed,
                ..
            })
        )
    }

    /// Returns the lines of the dialog among `lines`, those of `file`; `None` when it is on
    /// another file or they do not show it.
    pub fn among(&self, file: &RelPath, lines: &Lines) -> Option<RangeInclusive<usize>> {
        let place = self.place().filter(|place| place.file == *file)?;

        lines.locate(place)
    }
}

/// Is the dialogs on the diff and the selected one of them.
#[derive(Default)]
pub struct Dialogs {
    /// Is all of them, in the order they are listed.
    all: Vec<Placed>,
    /// Is whether the closed ones are listed; it stays when the dialogs change.
    show_closed: bool,
    /// Is the selected dialog; it is always a listed one.
    selected: Option<DialogId>,
}

impl Dialogs {
    /// Replaces the dialogs with `dialogs`. The selected one stays selected; when it is not
    /// listed any more, the first one is.
    pub fn set(&mut self, dialogs: Vec<Placed>) {
        self.all = dialogs;
        self.keep_selection();
    }

    /// Returns the listed dialogs: all of them, or the open ones only.
    pub fn list(&self) -> Vec<&Placed> {
        self.all
            .iter()
            .filter(|placed| self.show_closed || placed.dialog.data.state == DialogState::Open)
            .collect()
    }

    /// Returns the dialog `id`, listed or not.
    pub fn get(&self, id: DialogId) -> Option<&Placed> {
        self.all.iter().find(|placed| placed.dialog.data.id == id)
    }

    /// Returns the dialog that holds `message`, listed or not.
    pub fn holding(&self, message: MessageId) -> Option<&Placed> {
        self.all
            .iter()
            .find(|placed| placed.dialog.messages.iter().any(|held| held.id == message))
    }

    /// Returns whether the dialog `id` is listed.
    pub fn is_listed(&self, id: DialogId) -> bool {
        self.row(id).is_some()
    }

    /// Returns whether the closed dialogs are listed.
    pub fn show_closed(&self) -> bool {
        self.show_closed
    }

    /// Lists the closed dialogs, or hides them when they are listed.
    pub fn switch_closed(&mut self) {
        self.show_closed = !self.show_closed;
        self.keep_selection();
    }

    /// Returns the selected dialog.
    pub fn selected(&self) -> Option<&Placed> {
        self.get(self.selected?)
    }

    /// Returns the index of the selected dialog in [`Dialogs::list`].
    pub fn selected_row(&self) -> Option<usize> {
        self.row(self.selected?)
    }

    /// Selects the dialog `id`, when it is listed.
    pub fn select(&mut self, id: DialogId) {
        if self.row(id).is_some() {
            self.selected = Some(id);
        }
    }

    /// Selects the next listed dialog when `down`, the previous one otherwise; returns whether
    /// the selection moved.
    pub fn step(&mut self, down: bool) -> bool {
        let row = self.selected_row();
        let list = self.list();
        let moved = moved(row, list.len(), down);
        self.selected = moved.map(|row| list[row].dialog.data.id);

        moved != row
    }

    /// Returns the listed dialogs whose lines are among `lines`, those of `file`, with the lines
    /// they are on.
    pub fn on(&self, file: &RelPath, lines: &Lines) -> Vec<(&Placed, RangeInclusive<usize>)> {
        self.list()
            .into_iter()
            .filter_map(|placed| Some((placed, placed.among(file, lines)?)))
            .collect()
    }

    /// Returns all the dialogs of `file`, listed or not, in the order of the list, each with its
    /// lines among `lines`, those of `file`, or `None` when they do not show it.
    pub fn all_on(
        &self,
        file: &RelPath,
        lines: &Lines,
    ) -> Vec<(&Placed, Option<RangeInclusive<usize>>)> {
        self.all
            .iter()
            .filter(|placed| placed.target.file == *file)
            .map(|placed| (placed, placed.among(file, lines)))
            .collect()
    }

    /// Returns the listed dialog under the cursor of `lines`, those of `file`. Dialogs do not
    /// share lines; when old ones do, the selected one wins, then the first.
    pub fn under_cursor(&self, file: &RelPath, lines: &Lines) -> Option<DialogId> {
        let here: Vec<DialogId> = self
            .on(file, lines)
            .into_iter()
            .filter(|(_, range)| range.contains(&lines.cursor()))
            .map(|(placed, _)| placed.dialog.data.id)
            .collect();

        match self.selected {
            Some(selected) if here.contains(&selected) => Some(selected),
            _ => here.first().copied(),
        }
    }

    /// Returns the index of the dialog `id` in [`Dialogs::list`].
    fn row(&self, id: DialogId) -> Option<usize> {
        self.list()
            .iter()
            .position(|placed| placed.dialog.data.id == id)
    }

    /// Keeps the selected dialog selected while it is listed; otherwise selects the first one.
    fn keep_selection(&mut self) {
        let kept = self.selected.filter(|id| self.row(*id).is_some());
        let first = self.list().first().map(|placed| placed.dialog.data.id);

        self.selected = kept.or(first);
    }
}

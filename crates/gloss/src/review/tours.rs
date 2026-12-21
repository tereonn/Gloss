//! The tours as the reviewer walks them.
//!
//! Hides how the reviewer goes through the tours: a list of them first, then into one and
//! through its stops; which tour and stop are selected and how they stay selected when the
//! tours change; and the lines a stop points to.

use super::list;
use crate::deps::storage::{Stop, Tour, TourId};
use crate::target::Target;

/// Is the tours of the active session.
#[derive(Default)]
pub struct Tours {
    /// Is the tours, newest first.
    list: Vec<Tour>,
}

/// Is a walk through the tours, while they are shown instead of the dialogs: in the list of
/// them, or in one of them.
pub struct Walk {
    /// Is the selected tour, when there is one.
    tour: Option<TourId>,
    /// Is the index of the selected stop in the tour, once the reviewer went into it.
    stop: Option<usize>,
    /// Is the lines to go back to once the walk ends: those of the dialog whose edits it was
    /// started from.
    back: Option<Target>,
}

impl Walk {
    /// Returns the lines to go back to once the walk ends.
    pub fn back(&self) -> Option<&Target> {
        self.back.as_ref()
    }

    /// Ends the walk and returns the lines to go back to.
    pub fn into_back(self) -> Option<Target> {
        self.back
    }
}

impl Tours {
    /// Keeps `list`, the tours newest first. The tour of `walk` stays selected while it is
    /// there; when it is gone, the walk is back in the list on the tour in its row, or on the
    /// last one when the list got shorter.
    pub fn set(&mut self, list: Vec<Tour>, walk: Option<&mut Walk>) {
        let row = walk.as_deref().and_then(|walk| self.tour_row(walk));
        self.list = list;
        let Some(walk) = walk else {
            return;
        };
        if let Some(tour) = self.tour(walk) {
            let last = tour.stops.len().saturating_sub(1);
            walk.stop = walk.stop.map(|stop| stop.min(last));
            return;
        }
        let last = self.list.len().checked_sub(1);
        walk.tour = row.zip(last).map(|(row, last)| self.list[row.min(last)].id);
        walk.stop = None;
    }

    /// Returns the tours, newest first.
    pub fn list(&self) -> &[Tour] {
        &self.list
    }

    /// Returns how many tours the reviewer has not opened.
    pub fn unopened(&self) -> usize {
        self.list.iter().filter(|tour| !tour.opened).count()
    }

    /// Starts a walk in the list, on the newest tour; it goes back to `back` once it ends.
    pub fn walk(&self, back: Option<Target>) -> Walk {
        Walk {
            tour: self.list.first().map(|tour| tour.id),
            stop: None,
            back,
        }
    }

    /// Moves `walk` down when `down`, up otherwise: to another stop of the tour it is in, or to
    /// another tour in the list; returns whether it moved.
    pub fn step(&self, walk: &mut Walk, down: bool) -> bool {
        if let (Some(tour), Some(stop)) = (self.tour(walk), walk.stop) {
            let moved = list::stepped(stop, 1, tour.stops.len(), down);
            walk.stop = Some(moved);
            return moved != stop;
        }
        let row = self.tour_row(walk);
        match list::moved(row, self.list.len(), down) {
            Some(moved) if Some(moved) != row => {
                walk.tour = Some(self.list[moved].id);
                true
            }
            _ => false,
        }
    }

    /// Puts `walk` in the list on the tour `tour`; returns whether it was elsewhere. A tour that
    /// is not in the list changes nothing.
    pub fn select(&self, walk: &mut Walk, tour: TourId) -> bool {
        if self.get(tour).is_none() {
            return false;
        }
        let was = (walk.tour, walk.stop);
        walk.tour = Some(tour);
        walk.stop = None;

        was != (walk.tour, walk.stop)
    }

    /// Moves `walk` to the stop at index `stop` of the tour `tour`; returns whether it was on
    /// another one. Nothing changes when `walk` is not in that tour or it has no such stop.
    pub fn go_to_stop(&self, walk: &mut Walk, tour: TourId, stop: usize) -> bool {
        let there = self
            .entered(walk)
            .is_some_and(|entered| entered.id == tour && stop < entered.stops.len());
        if !there {
            return false;
        }

        walk.stop.replace(stop) != Some(stop)
    }

    /// Takes `walk` from the list into the selected tour, on its first stop; returns whether it
    /// went in.
    pub fn enter(&self, walk: &mut Walk) -> bool {
        let has_stops = self.tour(walk).is_some_and(|tour| !tour.stops.is_empty());
        if walk.stop.is_some() || !has_stops {
            return false;
        }
        walk.stop = Some(0);
        true
    }

    /// Takes `walk` out of the tour it is in, back to the list on that tour; returns whether
    /// it was in one.
    pub fn leave(&self, walk: &mut Walk) -> bool {
        walk.stop.take().is_some()
    }

    /// Returns the tour `walk` is in, once the reviewer went into one.
    pub fn entered<'a>(&'a self, walk: &Walk) -> Option<&'a Tour> {
        walk.stop?;
        self.tour(walk)
    }

    /// Returns the selected tour of `walk`.
    pub fn tour<'a>(&'a self, walk: &Walk) -> Option<&'a Tour> {
        self.get(walk.tour?)
    }

    /// Returns the row of the selected tour of `walk` in the list.
    pub fn tour_row(&self, walk: &Walk) -> Option<usize> {
        let id = walk.tour?;
        self.list.iter().position(|tour| tour.id == id)
    }

    /// Returns the index of the selected stop of `walk` in its tour, once the reviewer went
    /// into it.
    pub fn stop_index(&self, walk: &Walk) -> Option<usize> {
        walk.stop
    }

    /// Returns the stop `walk` shows with its tour: the selected one in the tour it is in; in
    /// the list, the first stop of the selected tour, as a look at it.
    pub fn stop<'a>(&'a self, walk: &Walk) -> Option<(&'a Tour, &'a Stop)> {
        let tour = self.tour(walk)?;

        Some((tour, tour.stops.get(walk.stop.unwrap_or(0))?))
    }

    /// Returns the tour `walk` is in when the reviewer has not opened it yet; a look at it
    /// from the list does not open it.
    pub fn unopened_at(&self, walk: &Walk) -> Option<TourId> {
        self.entered(walk)
            .filter(|tour| !tour.opened)
            .map(|tour| tour.id)
    }

    /// Returns the tour `id`, while there is one.
    pub fn get(&self, id: TourId) -> Option<&Tour> {
        self.list.iter().find(|tour| tour.id == id)
    }
}

/// Returns the lines of the file at its end that `stop` points to: its first line for a stop on
/// the whole file.
pub fn stop_target(stop: &Stop) -> Target {
    let lines = stop.lines.clone().unwrap_or(1..=1);

    Target::after(stop.file.clone(), &lines)
}

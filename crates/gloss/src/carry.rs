//! Carries a dialog through the iterations after the one it was started in.
//!
//! Hides when a later iteration shows a dialog and where its lines are in that iteration's
//! diff: the lines are followed from version to version, and an iteration shows the dialog
//! only when it rewrote or removed some of them. Once none is left, the dialog goes no
//! further.

use std::ops::RangeInclusive;

use crate::deps::storage::{IterationId, Versions};
use crate::diff::{self, ShownLine};
use crate::follow::{Followed, follow};
use crate::record::Status;
use crate::target::Target;

/// Is what a later iteration did to the lines of a dialog.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// Is some of them replaced by other lines.
    Rewritten,
    /// Is some of them removed, with nothing in their place.
    Removed,
}

/// Is a dialog in a later iteration.
#[derive(Clone)]
pub struct Carried {
    /// Is the iteration.
    pub iteration: IterationId,
    /// Is its lines in the diff of the iteration: the lines of the dialog it had, with the
    /// lines that replace them.
    pub target: Target,
    /// Is what the iteration did to them.
    pub change: Change,
}

/// Is a later iteration that changed the file of a dialog.
pub struct Later {
    /// Is the iteration.
    pub iteration: IterationId,
    /// Is what it did to the file.
    pub status: Status,
    /// Is the file before and after it.
    pub versions: Versions,
}

/// Returns the later iterations that show the dialog on `target`, started in an iteration
/// that left its file as `origin` shows after it; `later` is the iterations after it that
/// changed the file, oldest first.
///
/// Only the lines after that iteration are followed: removed lines are already gone there.
pub fn carry(target: &Target, origin: &Versions, later: &[Later]) -> Vec<Carried> {
    let mut carried = Vec::new();
    let (Some(mut lines), Ok(mut then)) = (
        target.after_lines(&diff::whole_anchors(origin)),
        diff::text_of(origin.after.as_ref()),
    ) else {
        return carried;
    };

    for step in later {
        // A side whose content is not kept cannot be followed.
        let (Ok(before), Ok(after)) = (
            diff::text_of(step.versions.before.as_ref()),
            diff::text_of(step.versions.after.as_ref()),
        ) else {
            return carried;
        };
        lines = match follow(&then, &before, lines) {
            Followed::Kept(lines) | Followed::Partly(lines) => lines,
            Followed::Gone => return carried,
        };

        let followed = follow(&before, &after, lines.clone());
        if !matches!(followed, Followed::Kept(_)) {
            let shown = diff::lines(step.status, &step.versions);
            if let Some((place, change)) = place(target, &shown, &lines) {
                carried.push(Carried {
                    iteration: step.iteration,
                    target: place,
                    change,
                });
            }
        }
        lines = match followed {
            Followed::Kept(lines) | Followed::Partly(lines) => lines,
            Followed::Gone => return carried,
        };
        then = after;
    }

    carried
}

/// Returns where `lines`, numbered in the file before the iteration, are in its diff `shown`,
/// with the added lines right after them, which replace them; and what the iteration did to
/// them. `None` when the diff shows none of them.
fn place(
    target: &Target,
    shown: &[ShownLine],
    lines: &RangeInclusive<usize>,
) -> Option<(Target, Change)> {
    let had = |line: &ShownLine| match line {
        ShownLine::Removed { old, .. } | ShownLine::Context { old, .. } => lines.contains(old),
        _ => false,
    };
    let first = shown.iter().position(had)?;
    let mut last = shown.iter().rposition(had)?;
    while matches!(shown.get(last + 1), Some(ShownLine::Added { .. })) {
        last += 1;
    }

    let change = if shown[first..=last]
        .iter()
        .any(|line| matches!(line, ShownLine::Added { .. }))
    {
        Change::Rewritten
    } else {
        Change::Removed
    };
    let place = Target {
        file: target.file.clone(),
        first: shown[first].anchor()?,
        last: shown[last].anchor()?,
    };

    Some((place, change))
}

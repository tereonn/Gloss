//! How a turn of the agent ends in the history: what of it is kept, and what is done about a
//! turn the agent did not end itself.

use std::io;
use std::path::Path;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::{Iteration, Storage};
use crate::project::Project;
use crate::reconcile;
use crate::record::Change;

/// Closes `iteration` of the database at `database` at `now_ns` with `changes`, the changes of
/// the turn not written yet. An iteration without changes is deleted with its prompts.
///
/// # Errors
///
/// Returns the error of the database; the iteration stays open then.
pub fn close(
    storage: &impl Storage,
    database: &Path,
    iteration: &Iteration,
    changes: Vec<Change>,
    now_ns: i128,
) -> io::Result<()> {
    // A take of a dialog may have written the changes of the turn already; a take left open is
    // recorded even without changes.
    if changes.is_empty()
        && iteration.taken.is_none()
        && !storage.has_edits(database, iteration.id)?
    {
        return storage.delete_iteration(database, iteration.id);
    }

    storage.close_iteration(database, iteration.id, now_ns, changes, iteration.taken)
}

/// Closes the open iteration of `project`, if there is one, for an agent that will not: an
/// interrupted agent sends no stop, and its iteration would stay open. What it changed is kept;
/// a dialog it took stays without an answer. With `only`, when the iteration was opened, one
/// opened at another time is left as it is: somebody is at work in it.
///
/// # Errors
///
/// Returns the error of the file system or the database; the iteration stays open then.
pub fn abandon(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
    only: Option<i128>,
) -> io::Result<()> {
    let database = project.database();
    let Some(iteration) = storage.open_iteration(&database)? else {
        return Ok(());
    };
    if only.is_some_and(|only| only != iteration.opened_ns) {
        return Ok(());
    }

    // Paths the walk cannot read keep their last state; the next stop of the agent reports them.
    let now = reconcile::project(fs, storage, scope, project, iteration.opened_ns)?;

    close(storage, &database, &iteration, now.changes, clock.now_ns())
}

//! What is done about a turn the agent did not end itself.

use std::io;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::project::Project;
use crate::reconcile;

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

    storage.close_iteration(&database, iteration.id, clock.now_ns(), now.changes)
}

//! When to tell the agent about a path gloss cannot read: once, until the path is readable
//! again.
//!
//! The agent cannot pass arguments to its hook, so "told already" is a mark in the database.
//! The mark is removed once the path is readable again, so that gloss tells anew if it becomes
//! unreadable later.

use std::io;
use std::path::Path;

use crate::deps::scope::Unreadable;
use crate::deps::storage::Storage;
use crate::path::RelPath;

/// Marks the paths of `unreadable` the agent was not told about yet, removes the marks of the
/// paths that are readable again, and returns the paths to tell about now.
///
/// Nothing is written when nothing changed.
///
/// # Errors
///
/// Returns the error of the database.
pub fn select<'a>(
    storage: &impl Storage,
    database: &Path,
    unreadable: &'a [Unreadable],
) -> io::Result<Vec<&'a Unreadable>> {
    let reported = storage.reported_paths(database)?;

    let new: Vec<&Unreadable> = unreadable
        .iter()
        .filter(|path| !reported.contains(&path.path))
        .collect();
    let readable: Vec<RelPath> = reported
        .into_iter()
        .filter(|marked| !unreadable.iter().any(|path| &path.path == marked))
        .collect();

    if !new.is_empty() || !readable.is_empty() {
        let add: Vec<RelPath> = new.iter().map(|path| path.path.clone()).collect();
        storage.set_reported(database, &add, &readable)?;
    }

    Ok(new)
}

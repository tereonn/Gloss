//! What changed: the files of the project now against their latest recorded states.
//!
//! Hides the rule of the snapshot and the rule of git, how an ignored file differs from a
//! deleted one, what is done about paths gloss cannot read, and that the snapshots are written
//! before the caller writes the changes.

use std::io;
use std::path::Path;

use crate::deps::fs::Fs;
use crate::deps::scope::{Scope, Unreadable, WalkedFile};
use crate::deps::storage::{Latest, NewSnapshot, Recorded, Storage};
use crate::project::Project;
use crate::record::{self, Change, Content};

/// Is the project as a look at it found it.
pub struct Found {
    /// Is the files that were added, modified, unignored, deleted or ignored since their
    /// latest recorded states.
    pub changes: Vec<Change>,
    /// Is the paths the walk could not read; what is under them keeps its last state.
    pub unreadable: Vec<Unreadable>,
}

/// Is what the reconciliation found: the changes and the new snapshots of files that did not
/// change.
#[derive(Default)]
struct Reconciled {
    changes: Vec<Change>,
    snapshots: Vec<NewSnapshot>,
}

/// Walks `project`, compares it with its record in an iteration opened at `started_ns`, and
/// writes the new snapshots of the files that did not change; the changes are the caller's to
/// write.
///
/// The snapshots go first: they are a cache, true whatever the caller does next, and when they
/// cannot be written nothing of the caller's is written yet, so that it can be done again.
///
/// # Errors
///
/// Returns the error of the file system or the database.
pub fn project(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    project: &Project,
    started_ns: i128,
) -> io::Result<Found> {
    let database = project.database();
    let recorded = storage.latest_states(&database)?;
    let walk = scope.walk(project.root(), Some(&project.ignore_file()))?;
    let reconciled = reconcile(
        fs,
        project.root(),
        started_ns,
        recorded,
        walk.files,
        &walk.unreadable,
    )?;
    storage.update_snapshots(&database, &reconciled.snapshots)?;

    Ok(Found {
        changes: reconciled.changes,
        unreadable: walk.unreadable,
    })
}

/// Compares the walked `files` of the project `root` with the states `recorded`, in an
/// iteration opened at `started_ns`; `unreadable` is the paths the walk could not read.
///
/// A walked file that was recorded as ignored is unignored; one without a recorded state is
/// added. A followed file that was not walked is ignored when it is still on disk, and deleted
/// when it is not; under a path the walk could not read it keeps its last state, since gloss
/// cannot tell. Those paths come sorted, so that the record does not depend on hash order.
///
/// # Errors
///
/// Returns the error of a file that disappeared during the reconciliation, or that could not
/// be checked on disk.
fn reconcile(
    fs: &impl Fs,
    root: &Path,
    started_ns: i128,
    recorded: Latest,
    files: Vec<WalkedFile>,
    unreadable: &[Unreadable],
) -> io::Result<Reconciled> {
    let Latest {
        mut tracked,
        ignored,
    } = recorded;
    let mut reconciled = Reconciled::default();

    for file in files {
        if let Some(before) = tracked.remove(&file.path) {
            compare(fs, root, started_ns, file, &before, &mut reconciled)?;
        } else if ignored.contains(&file.path) {
            let state = record::capture(fs, root, &file.path, file.metadata)?;
            reconciled.changes.push(Change::Unignored(state));
        } else {
            let state = record::capture(fs, root, &file.path, file.metadata)?;
            reconciled.changes.push(Change::Added(state));
        }
    }

    let mut not_walked: Vec<_> = tracked
        .into_keys()
        .filter(|path| !unreadable.iter().any(|dir| path.is_under(&dir.path)))
        .collect();
    not_walked.sort();
    for path in not_walked {
        // A file that cannot be checked lies in a directory gloss may not enter. The walk left
        // it out by a rule, not by the error, since the directory is not among the unreadable
        // ones: it counts as ignored. That is the usual way after the agent was told about it.
        let on_disk = match fs.is_file_or_link(&path.to_abs(root)) {
            Ok(on_disk) => on_disk,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => true,
            Err(error) => return Err(error),
        };
        let change = if on_disk {
            Change::Ignored(path)
        } else {
            Change::Deleted(path)
        };
        reconciled.changes.push(change);
    }

    Ok(reconciled)
}

/// Compares the walked `file` with its recorded state `before` and adds what it found to
/// `reconciled`.
///
/// A file whose type, size and times are those recorded is not read, unless it was changed
/// since the iteration started: then it could have changed again in the same tick, as git
/// knows. A read file whose type and hash are those recorded did not change; only its new
/// times are kept. A large file has no hash: once its metadata differs, it counts as modified;
/// with the same metadata it did not change, as far as can be known without reading it. A
/// file that still cannot be read, with the same metadata and the same error, did not change
/// either.
///
/// # Errors
///
/// Returns the error of a file that disappeared after the walk.
fn compare(
    fs: &impl Fs,
    root: &Path,
    started_ns: i128,
    file: WalkedFile,
    before: &Recorded,
    reconciled: &mut Reconciled,
) -> io::Result<()> {
    let same_metadata = file.metadata == before.metadata;
    let changed_this_iteration = file.metadata.snapshot.modified_ns >= started_ns;
    if same_metadata && !changed_this_iteration {
        return Ok(());
    }

    let now = record::capture(fs, root, &file.path, file.metadata)?;
    let same_content =
        now.metadata.kind == before.metadata.kind && now.hash.is_some() && now.hash == before.hash;
    // A file that was not read, then or now, has nothing to compare but its metadata.
    let same_unread = same_metadata
        && match &now.content {
            Content::Large => before.hash.is_none() && before.error.is_none(),
            Content::Unreadable(error) => before.error.as_ref() == Some(error),
            _ => false,
        };

    if same_unread {
        return Ok(());
    }
    if !same_content {
        reconciled.changes.push(Change::Modified(now));
    } else if now.metadata.snapshot != before.metadata.snapshot {
        reconciled.snapshots.push(NewSnapshot {
            path: now.path,
            snapshot: now.metadata.snapshot,
        });
    }

    Ok(())
}

//! `gloss dialog`: the agent's side of the reviewer's dialogs.

mod page;

use std::io;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::{Author, Dialog, DialogId, DialogState, Storage};
use crate::path::RelPath;
use crate::project::Project;
use crate::reconcile;
use crate::text::to_agent;

/// Is why a command of a dialog did nothing: show, take or reply; each names the ones it
/// returns.
pub enum DialogError {
    /// Is gloss not connected in the current directory or above it.
    NotConnected,
    /// Is no dialog of the active session with this number; the number is as given.
    NoDialog(String),
    /// Is the dialog closed by the reviewer.
    Closed(DialogId),
    /// Is no open iteration: the agent is not in a turn, so there is nowhere to record.
    NoTurn,
    /// Is a dialog taken and not answered yet; it may be the same one.
    Taken(DialogId),
    /// Is the text of an answer empty or only white space.
    Empty,
    /// Is a failure of the file system or the database.
    Io(io::Error),
}

impl From<io::Error> for DialogError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Returns the project gloss is connected to in the current directory or above it, and
/// dialog `number` of its active session.
///
/// # Errors
///
/// Returns [`DialogError::NotConnected`], [`DialogError::NoDialog`] or the error of the file
/// system or the database.
fn find(
    fs: &impl Fs,
    storage: &impl Storage,
    number: &str,
) -> Result<(Project, Dialog), DialogError> {
    let cwd = fs.current_dir()?;
    let project = Project::find(fs, &cwd)?.ok_or(DialogError::NotConnected)?;
    let no_dialog = || DialogError::NoDialog(number.to_owned());
    let id = DialogId::parse(number).ok_or_else(no_dialog)?;
    let found = storage
        .read_dialog(&project.database(), id)?
        .ok_or_else(no_dialog)?;

    Ok((project, found))
}

/// Returns the dialog numbered `dialog` of the project gloss is connected to in the current
/// directory or above it, as the agent reads it. Nothing is written or taken.
///
/// # Errors
///
/// Returns [`DialogError`] `NotConnected` or `NoDialog` when there is nothing to show.
pub fn show(fs: &impl Fs, storage: &impl Storage, dialog: &str) -> Result<String, DialogError> {
    let (project, found) = find(fs, storage, dialog)?;

    Ok(page::page(fs, storage, &project, &found, false)?)
}

/// Takes the dialog numbered `dialog` of the project gloss is connected to in the current
/// directory or above it, and returns the report of it with the dialog as [`show`] does: reading
/// it is what taking is for.
///
/// What the agent changes from the take until it answers the dialog is the dialog's. So the
/// project is reconciled first, and what changed before the take is written as an edit of the
/// system: it belongs to no dialog. One dialog is taken at a time, and only in a turn.
///
/// # Errors
///
/// Returns [`DialogError`] `NotConnected`, `NoDialog`, `Closed`, `NoTurn` or `Taken` when the
/// dialog was not taken; nothing is written then.
pub fn take(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    dialog: &str,
) -> Result<String, DialogError> {
    let (project, found) = find(fs, storage, dialog)?;
    let database = project.database();
    let id = found.data.id;
    if found.data.state == DialogState::Closed {
        return Err(DialogError::Closed(id));
    }
    let iteration = storage
        .open_iteration(&database)?
        .ok_or(DialogError::NoTurn)?;
    if let Some(taken) = iteration.taken {
        return Err(DialogError::Taken(taken));
    }

    // Paths the walk cannot read keep their last state; the stop of the turn reports them.
    let now = reconcile::project(fs, storage, scope, &project, iteration.opened_ns)?;
    // The reviewer may have ended the turn while the files were read.
    if !storage.take_dialog(&database, iteration.id, id, clock.now_ns(), now.changes)? {
        return Err(DialogError::NoTurn);
    }

    let page = page::page(fs, storage, &project, &found, true)?;

    Ok(format!("{}\n\n{page}", to_agent::taken(id)))
}

/// Is what an answer recorded.
pub struct Replied {
    /// Is the dialog answered.
    pub dialog: DialogId,
    /// Is the files changed from the take of the dialog to the answer, now its edit; `None`
    /// when the dialog was not taken and the answer is words only.
    pub changed: Option<Vec<RelPath>>,
}

/// Adds the agent's answer `text` to the dialog numbered `dialog` of the project gloss is
/// connected to in the current directory or above it.
///
/// The text is kept without the white space around it. A closed dialog takes no answer: closing
/// it is the reviewer's decision. When the dialog is the one taken, the answer closes its
/// window: the project is reconciled, and what changed since the take is written as the
/// agent's edit for the dialog. Any other answer is words only, and a window that is open stays
/// open; so is one that comes when the turn was ended without the agent: the window of its
/// dialog is closed by then.
///
/// # Errors
///
/// Returns [`DialogError`] `Empty`, `NotConnected`, `NoDialog` or `Closed` when nothing was
/// written.
pub fn reply(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    dialog: &str,
    text: &str,
) -> Result<Replied, DialogError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(DialogError::Empty);
    }

    let (project, found) = find(fs, storage, dialog)?;
    let database = project.database();
    let id = found.data.id;
    if found.data.state == DialogState::Closed {
        return Err(DialogError::Closed(id));
    }

    let taken = storage
        .open_iteration(&database)?
        .filter(|iteration| iteration.taken == Some(id));
    if let Some(iteration) = taken {
        let now = reconcile::project(fs, storage, scope, &project, iteration.opened_ns)?;
        let changed = now
            .changes
            .iter()
            .map(|change| change.path().clone())
            .collect();
        let answered = storage.answer_taken(
            &database,
            iteration.id,
            id,
            text,
            clock.now_ns(),
            now.changes,
        )?;
        if answered {
            return Ok(Replied {
                dialog: id,
                changed: Some(changed),
            });
        }
    }

    storage.add_message(&database, id, Author::Agent, text, clock.now_ns(), None)?;

    Ok(Replied {
        dialog: id,
        changed: None,
    })
}

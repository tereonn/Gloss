//! `gloss hook`: an event of the agent, sent by its hooks.

use std::io;
use std::path::{Path, PathBuf};

use crate::agent::{self, Answer, Event};
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::{DialogId, Storage};
use crate::log;
use crate::path::RelPath;
use crate::project::Project;
use crate::reconcile;
use crate::report_once;
use crate::text::{self, to_agent};

/// Handles the event of the agent read from `input` and returns the text for stdout, if there
/// is one.
///
/// The hook never fails: a failure goes to the log of the project and to the person as a
/// notice. Outside a connected project the hook does nothing: hooks of Codex are global and
/// fire in any directory.
///
/// The project is looked for from the `cwd` of the event. When the event cannot be read, it is
/// looked for from the current directory, so that the failure still reaches the log.
///
/// `service` is whether the event is of an agent gloss started itself.
pub fn run(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    service: bool,
    input: &[u8],
) -> Option<String> {
    let parsed = agent::parse(input);
    let cwd = match &parsed {
        Ok(input) => input.cwd.clone(),
        Err(_) => fs.current_dir().ok()?,
    };
    let project = Project::find(fs, &cwd).ok()??;

    let (name, handled) = match parsed {
        Ok(input) => {
            let name = input.event.name().to_owned();
            let handled = match input.event {
                // The agent learns how to work with gloss where its context starts.
                Event::Start => Ok(Some(Answer::Instructions(to_agent::instructions(service)))),
                Event::Prompt(text) => {
                    // The prompt of a service conversation is gloss's, not the person's.
                    let text = (!service).then_some(text.as_str());
                    prompt(fs, storage, scope, clock, &project, text)
                }
                Event::Stop => stop(fs, storage, scope, clock, &project),
                Event::Edit(paths) => edit(fs, storage, scope, clock, &project, &cwd, &paths),
                Event::Other(_) => Ok(None),
            };
            (name, handled)
        }
        Err(error) => ("-".to_owned(), Err(error)),
    };

    let answer = match handled {
        Ok(answer) => answer?,
        Err(error) => {
            let log_file = project.log_file();
            let logged = log::write(fs, clock, &log_file, &name, &error.to_string());
            Answer::Notice(text::hook_failed(&error, &log_file, logged.err().as_ref()))
        }
    };

    Some(answer.to_output())
}

/// Adds the person's prompt `text`, `None` for a prompt of gloss itself, to the open iteration of
/// `project`; opens one when there is none. Tells the agent which dialogs wait for its answer;
/// says nothing when none does.
///
/// # Errors
///
/// Returns what [`enter_turn`] returns, or the error of the database.
fn prompt(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
    text: Option<&str>,
) -> io::Result<Option<Answer>> {
    enter_turn(fs, storage, scope, clock, project, text)?;

    let pending = storage.pending_dialogs(&project.database())?;
    if pending.is_empty() {
        return Ok(None);
    }

    Ok(Some(Answer::Context(to_agent::pending_dialogs(&pending))))
}

/// Opens an iteration of `project` when there is none, and adds the prompt `text` of the person,
/// if there is one, to the open one.
///
/// What changed since the last iteration was closed is not the agent's: the person switched a
/// branch or edited files while it stood. The project is reconciled before the agent starts,
/// and those changes are recorded as made outside the turns.
///
/// # Errors
///
/// Returns the error of the database; nothing is written then. Returns the error of the
/// reconciliation when the iteration was opened without it: the turn is recorded all the same,
/// with the changes made before it.
fn enter_turn(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
    text: Option<&str>,
) -> io::Result<()> {
    let database = project.database();
    // The iteration is dated before the walk: a file changed during it is not earlier.
    let now = clock.now_ns();

    let mut failed = None;
    let mut outside = Vec::new();
    if storage.open_iteration(&database)?.is_none() {
        // Paths the walk cannot read keep their last state; the stop of the turn reports them.
        match reconcile::project(fs, storage, scope, project, now) {
            Ok(found) => outside = found.changes,
            Err(error) => failed = Some(error),
        }
    }
    storage.add_prompt(&database, text, now, outside)?;

    failed.map_or(Ok(()), Err)
}

/// Refuses the edit of `paths`, given from `cwd`, when one of them is a file of a dialog that
/// waits for the agent and no dialog is taken: the change would be recorded for no dialog.
/// Says nothing otherwise, and the edit goes on.
///
/// An agent that edits the project with no iteration open works without a prompt, or after
/// another session ended the turn: an iteration is opened for it, or its work would be taken
/// for changes made outside the turns.
///
/// # Errors
///
/// Returns what [`enter_turn`] returns, or the error of the database.
fn edit(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
    cwd: &Path,
    paths: &[PathBuf],
) -> io::Result<Option<Answer>> {
    let database = project.database();
    let open = storage.open_iteration(&database)?;
    if open.as_ref().is_some_and(|open| open.taken.is_some()) {
        return Ok(None);
    }

    // A path outside the project is not recorded: no dialog can be on it.
    let edited: Vec<RelPath> = paths
        .iter()
        .filter_map(|path| RelPath::from_abs(project.root(), &cwd.join(path)).ok())
        .collect();
    if open.is_none() && !edited.is_empty() {
        enter_turn(fs, storage, scope, clock, project, None)?;
    }
    let touched = pending_files_among(storage, &database, &edited)?;
    if touched.is_empty() {
        return Ok(None);
    }

    Ok(Some(Answer::Deny(to_agent::edit_refused(&touched))))
}

/// Returns which of `paths` are files of dialogs that wait for the agent, by dialog and path.
///
/// # Errors
///
/// Returns the error of the database.
fn pending_files_among(
    storage: &impl Storage,
    database: &Path,
    paths: &[RelPath],
) -> io::Result<Vec<(DialogId, RelPath)>> {
    Ok(storage
        .pending_dialog_files(database)?
        .into_iter()
        .filter(|(_, file)| paths.contains(file))
        .collect())
}

/// Closes the open iteration of `project` with the changes of the turn.
///
/// Without an open iteration nothing is done. When the walk meets paths it cannot read that the
/// agent was not told about, the agent is kept from stopping and told; the iteration stays open
/// then and closes on the next stop, together with what the agent does in reply.
///
/// The agent is kept from stopping once in an iteration, with every reason there is: a dialog
/// taken and not answered, and files of dialogs that wait for it changed outside the window of
/// a take. On the next stop the iteration closes; what changed since the take is the dialog's
/// edit closed by the system, without an answer.
///
/// # Errors
///
/// Returns the error of the file system or the database; the iteration stays open then.
fn stop(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
) -> io::Result<Option<Answer>> {
    let database = project.database();
    let Some(iteration) = storage.open_iteration(&database)? else {
        return Ok(None);
    };

    let now = reconcile::project(fs, storage, scope, project, iteration.opened_ns)?;
    for path in &now.unreadable {
        let line = format!("cannot read {}: {}", path.path, path.error);
        // The log is the trace, not the record: a failed line must not stop recording.
        let _ = log::write(fs, clock, &project.log_file(), Event::Stop.name(), &line);
    }
    let new = report_once::select(storage, &database, &now.unreadable)?;
    if !new.is_empty() {
        return Ok(Some(Answer::Block(to_agent::unreadable_paths(
            &new,
            &project.ignore_file(),
        ))));
    }

    if !iteration.held {
        // What changed outside a window: the edits of the system so far, and the changes of
        // the turn unless a dialog is taken, which they then belong to.
        let mut unclaimed = storage.system_edit_files(&database, iteration.id)?;
        if iteration.taken.is_none() {
            unclaimed.extend(now.changes.iter().map(|change| change.path().clone()));
        }
        let touched = pending_files_among(storage, &database, &unclaimed)?;

        let mut reasons = Vec::new();
        if let Some(dialog) = iteration.taken {
            reasons.push(to_agent::taken_unanswered(dialog));
        }
        if !touched.is_empty() {
            reasons.push(to_agent::unclaimed_changes(&touched));
        }
        if !reasons.is_empty() {
            storage.hold_stop(&database, iteration.id)?;
            return Ok(Some(Answer::Block(reasons.join("\n\n"))));
        }
    }
    storage.close_iteration(&database, iteration.id, clock.now_ns(), now.changes)?;

    Ok(None)
}

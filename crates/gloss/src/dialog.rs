//! `gloss dialog`: the agent's side of the reviewer's dialogs.

use std::collections::HashMap;
use std::fmt::Write;
use std::io;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::{
    About, Author, Dialog, DialogId, DialogState, IterationId, Span, Storage, Versions,
};
use crate::diff::{self, ShownLine};
use crate::follow::{self, Followed};
use crate::path::RelPath;
use crate::project::Project;
use crate::target::Target;
use crate::{reconcile, review};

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

/// Is a dialog as the agent reads it.
pub struct Shown {
    /// Is the dialog with its messages and the agent's edits for it.
    pub dialog: Dialog,
    /// Is the lines it points to with their hunk around, as git writes a diff, in the iteration
    /// it was started in; `None` when they are not found.
    pub code: Option<String>,
    /// Is where the lines are in the project now; `None` when it is not known: the lines were
    /// removed in that iteration, or a side of the file is not kept.
    pub now: Option<Followed>,
    /// Is the number the reviewer sees for each iteration shown to them.
    pub numbers: HashMap<IterationId, usize>,
    /// Is, for each message of the dialog in its order, what the edit alone changed in the file
    /// the message is about, as git writes a diff: the lines it points to with their hunk
    /// around, or the whole diff of the file; `None` for a message about no edit.
    pub diffs: Vec<Option<String>>,
    /// Is what the person asked the agent for in the iterations the dialog was started on,
    /// oldest first: why the lines were written.
    pub requests: Vec<String>,
}

/// Returns the dialog numbered `dialog` of the project gloss is connected to in the current
/// directory or above it, with the lines it points to. Nothing is written or taken.
///
/// # Errors
///
/// Returns [`DialogError`] `NotConnected` or `NoDialog` when there is nothing to show.
pub fn show(fs: &impl Fs, storage: &impl Storage, dialog: &str) -> Result<Shown, DialogError> {
    let (project, found) = find(fs, storage, dialog)?;

    Ok(shown(fs, storage, &project, found)?)
}

/// Takes the dialog numbered `dialog` of the project gloss is connected to in the current
/// directory or above it, and returns it as [`show`] does: reading it is what taking is for.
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
) -> Result<Shown, DialogError> {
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
    storage.take_dialog(&database, iteration.id, id, clock.now_ns(), now.changes)?;

    Ok(shown(fs, storage, &project, found)?)
}

/// Returns `dialog` of `project` as the agent reads it: the lines it points to, where they are
/// now, and what was said and done in it.
///
/// The lines are looked for in the diff of the file the dialog was started on, then in the
/// whole file at its end: a dialog started on the whole file may point outside the hunks. An
/// edit of the agent is told in brief; its diff is shown only where the reviewer wrote about
/// it, next to what they wrote: that is where the agent needs it.
///
/// # Errors
///
/// Returns the error of the file system or the database.
fn shown(
    fs: &impl Fs,
    storage: &impl Storage,
    project: &Project,
    dialog: Dialog,
) -> io::Result<Shown> {
    let database = project.database();
    let span = dialog.data.span();
    let target = &dialog.data.target;

    let files = storage.iteration_files(&database, span)?;
    let mut code = None;
    let mut now = None;
    if let Some(file) = files.iter().find(|file| file.path == target.file) {
        let versions = storage.file_versions(&database, span, &target.file)?;
        code = [
            diff::lines(file.status, &versions),
            diff::file_lines(file.status, &versions),
        ]
        .into_iter()
        .find_map(|lines| {
            let anchors: Vec<_> = lines.iter().map(ShownLine::anchor).collect();
            let range = target.locate(&anchors)?;
            Some(git(&target.file, diff::around(&lines, range)))
        });
        now = where_now(fs, project, target, &versions)?;
    }

    // The numbers of the iterations are the reviewer's, so that both name them alike.
    let numbers = review::shown(storage, &database)?
        .into_iter()
        .map(|shown| (shown.id, shown.number))
        .collect();
    let mut diffs = Vec::new();
    for message in &dialog.messages {
        // The diff the message is about: of an edit alone, or of the file in a later iteration.
        let (path, status, versions) = match &message.about {
            None => {
                diffs.push(None);
                continue;
            }
            Some(About::Edit(edited)) => (
                &edited.file.path,
                edited.file.status,
                storage.edit_versions(&database, edited.edit, &edited.file.path)?,
            ),
            Some(About::Iteration(later)) => {
                let files = storage.iteration_files(&database, Span::one(*later))?;
                let Some(file) = files.into_iter().find(|file| file.path == target.file) else {
                    diffs.push(None);
                    continue;
                };
                (
                    &target.file,
                    file.status,
                    storage.file_versions(&database, Span::one(*later), &target.file)?,
                )
            }
        };
        let lines = diff::lines(status, &versions);
        let anchors: Vec<_> = lines.iter().map(ShownLine::anchor).collect();
        let pointed = match message
            .lines
            .as_ref()
            .and_then(|lines| lines.locate(&anchors))
        {
            Some(range) => diff::around(&lines, range),
            None => &lines,
        };
        diffs.push(Some(git(path, pointed)));
    }

    let requests = storage.prompts(&database, span)?;

    Ok(Shown {
        dialog,
        code,
        now,
        numbers,
        diffs,
        requests,
    })
}

/// Returns where the lines of `target` are in the project now, from `versions`, the file
/// before and after the dialog's iterations; `None` when it is not known.
///
/// Only the lines of the file after those iterations can be followed: a dialog on removed
/// lines has none. The file is read from the project, as the agent will change it.
///
/// # Errors
///
/// Returns the error of the file system.
fn where_now(
    fs: &impl Fs,
    project: &Project,
    target: &Target,
    versions: &Versions,
) -> io::Result<Option<Followed>> {
    let Some(lines) = target.after_lines(&diff::whole_anchors(versions)) else {
        return Ok(None);
    };
    let Ok(then) = diff::text_of(versions.after.as_ref()) else {
        return Ok(None);
    };

    let Some(bytes) = fs.read(&target.file.to_abs(project.root()))? else {
        return Ok(Some(Followed::Gone));
    };
    let now = String::from_utf8_lossy(&bytes);

    Ok(Some(follow::follow(&then, &now, lines)))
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
/// open.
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
    let Some(iteration) = taken else {
        storage.add_message(&database, id, Author::Agent, text, clock.now_ns(), None)?;
        return Ok(Replied {
            dialog: id,
            changed: None,
        });
    };

    let now = reconcile::project(fs, storage, scope, &project, iteration.opened_ns)?;
    let changed = now
        .changes
        .iter()
        .map(|change| change.path().clone())
        .collect();
    storage.answer_taken(
        &database,
        iteration.id,
        id,
        text,
        clock.now_ns(),
        now.changes,
    )?;

    Ok(Replied {
        dialog: id,
        changed: Some(changed),
    })
}

/// Returns `lines` of a diff of the file `path` as git writes a diff, the form the agent reads
/// best: the heads of the file, then every hunk under a head counted from its own lines, so that
/// a part of a hunk is a hunk too. A line of the whole file is written as unchanged or added, a
/// note as a line of its own.
fn git(path: &RelPath, lines: &[ShownLine]) -> String {
    let mut written = format!("--- a/{path}\n+++ b/{path}\n");
    let hunks = lines.split(|line| matches!(line, ShownLine::Hunk(_)));

    for hunk in hunks.filter(|hunk| !hunk.is_empty()) {
        let old: Vec<usize> = hunk
            .iter()
            .filter_map(|line| match line {
                ShownLine::Context { old, .. } | ShownLine::Removed { old, .. } => Some(*old),
                _ => None,
            })
            .collect();
        let new: Vec<usize> = hunk
            .iter()
            .filter_map(|line| match line {
                ShownLine::Context { new, .. }
                | ShownLine::Added { new, .. }
                | ShownLine::File { new, .. } => Some(*new),
                _ => None,
            })
            .collect();
        let counted = |numbers: &[usize]| match numbers.first() {
            Some(first) => format!("{first},{}", numbers.len()),
            None => "0,0".to_owned(),
        };
        if !old.is_empty() || !new.is_empty() {
            let _ = writeln!(written, "@@ -{} +{} @@", counted(&old), counted(&new));
        }

        for line in hunk {
            let _ = match line {
                ShownLine::Note(text) => writeln!(written, "({text})"),
                ShownLine::Hunk(_) => Ok(()),
                ShownLine::Context { text, .. } => writeln!(written, " {text}"),
                ShownLine::Removed { text, .. } => writeln!(written, "-{text}"),
                ShownLine::Added { text, .. } => writeln!(written, "+{text}"),
                ShownLine::File { text, changed, .. } => {
                    writeln!(written, "{}{text}", if *changed { '+' } else { ' ' })
                }
            };
        }
    }

    written
}

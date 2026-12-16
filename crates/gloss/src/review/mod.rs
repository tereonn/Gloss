//! `gloss review`: the reviewer's interface in the terminal.

pub mod compose;
pub mod edits;
mod layout;
mod list;
pub mod screen;
pub mod sessions;
pub mod tours;

use std::io;
use std::marker;
use std::path::Path;
use std::time::Duration;

use self::compose::Send;
use self::edits::EditRow;
use self::screen::{IterationSummary, Outcome, Panel, Screen, View};
use self::sessions::Ask;
use crate::carry::{self, Carried, Later};
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::storage::{
    Author, Dialog, DialogId, DialogState, IterationId, Span, Storage, Versions,
};
use crate::deps::tui::Tui;
use crate::diff::{self, ShownLine};
use crate::news::News;
use crate::path::RelPath;
use crate::project::Project;
use crate::record::Status;
use crate::syntax::{self, Piece};
use crate::target::{LineRef, Side, Target};
use crate::text;

/// Is how long the screen waits for a key before it checks the database for new iterations.
const REFRESH: Duration = Duration::from_millis(500);

/// Opens the review screen of the project gloss is connected to in the current directory or
/// above it, and runs it until the reviewer leaves.
///
/// The iterations are those of the active session; its mark, numbered 0, is not shown: it is
/// the left side of the first diff.
///
/// # Errors
///
/// Returns an error when gloss is not connected, or the error of the database or the terminal.
pub fn run(
    fs: &impl Fs,
    storage: &impl Storage,
    clock: &impl Clock,
    programs: impl Programs + marker::Send + 'static,
) -> io::Result<()> {
    let cwd = fs.current_dir()?;
    let project =
        Project::find(fs, &cwd)?.ok_or_else(|| io::Error::other(text::not_connected()))?;
    let database = project.database();

    let mut last_closed = storage.last_closed_iteration(&database)?;
    let mut screen = Screen::new();
    load_iterations(storage, &database, &mut screen)?;
    load_files(storage, &database, &mut screen)?;
    refresh(storage, &database, &mut last_closed, &mut screen)?;

    let mut news = News::ask(fs, clock, programs);
    let mut tui = Tui::open()?;
    loop {
        screen.set_later(news.later(fs, clock));
        tui.draw(&screen)?;

        let Some(key) = tui.next_key(REFRESH)? else {
            refresh(storage, &database, &mut last_closed, &mut screen)?;
            continue;
        };
        match screen.handle(key) {
            Outcome::Quit => return Ok(()),
            Outcome::IterationChanged => load_files(storage, &database, &mut screen)?,
            // Leaving the edits of a dialog by the files leaves the iteration of that dialog: the
            // dialogs are those of the selected one again.
            Outcome::FileChanged => {
                load_dialogs(storage, &database, &mut screen)?;
                load_lines(storage, &database, &mut screen)?;
            }
            // The iterations are listed anew too: their rows count the open dialogs, and a new
            // dialog may be carried into later ones.
            Outcome::Send(send) => {
                send_message(storage, &database, clock.now_ns(), send, &mut screen)?;
                load_iterations(storage, &database, &mut screen)?;
            }
            Outcome::SetState(dialog, state) => {
                storage.set_dialog_state(&database, dialog, state)?;
                load_dialogs(storage, &database, &mut screen)?;
                load_iterations(storage, &database, &mut screen)?;
            }
            // The iterations are listed anew too: their rows count the reviewed files.
            Outcome::SetReviewed(iteration, file, reviewed) => {
                storage.set_reviewed(&database, iteration, &file, reviewed)?;
                screen.set_reviewed(storage.reviewed_files(&database, iteration)?);
                load_iterations(storage, &database, &mut screen)?;
            }
            Outcome::OpenSessions => screen.show_sessions(storage.sessions(&database)?),
            Outcome::Sessions(ask) => {
                change_sessions(storage, &database, clock.now_ns(), ask, &mut screen)?;
            }
            Outcome::StopChanged => load_lines(storage, &database, &mut screen)?,
            // The stop in the row of the deleted tour is selected then.
            Outcome::DeleteTour(tour) => {
                storage.delete_tour(&database, tour)?;
                screen.set_tours(storage.tours(&database)?);
                load_lines(storage, &database, &mut screen)?;
            }
            Outcome::Nothing => {}
        }
    }
}

/// Makes the change of the sessions `ask` at `now_ns` in the database at `database`. A new or
/// another active session closes the window and shows its iterations; after a deletion the
/// window shows the sessions left.
///
/// # Errors
///
/// Returns the error of the database.
fn change_sessions(
    storage: &impl Storage,
    database: &Path,
    now_ns: i128,
    ask: Ask,
    screen: &mut Screen,
) -> io::Result<()> {
    match ask {
        Ask::Create(name) => {
            let name = name.unwrap_or_else(|| text::session_name(now_ns));
            storage.create_session(database, &name, now_ns)?;
        }
        Ask::Activate(session) => storage.activate_session(database, session)?,
        Ask::Delete(session) => {
            storage.delete_session(database, session)?;
            screen.show_sessions(storage.sessions(database)?);
            return Ok(());
        }
    }

    screen.session_changed();
    screen.set_tours(storage.tours(database)?);
    load_iterations(storage, database, screen)?;
    load_files(storage, database, screen)
}

/// Writes the message of the reviewer `send` at `now_ns` to the database at `database`, or the
/// change of one, and loads the dialogs of `screen` anew; a new dialog becomes the selected
/// one.
///
/// # Errors
///
/// Returns the error of the database.
fn send_message(
    storage: &impl Storage,
    database: &Path,
    now_ns: i128,
    send: Send,
    screen: &mut Screen,
) -> io::Result<()> {
    let started = match send {
        Send::NewDialog { span, target, text } => {
            Some(storage.create_dialog(database, span, &target, &text, now_ns)?)
        }
        Send::Reply {
            dialog,
            text,
            about,
        } => {
            storage.add_message(
                database,
                dialog,
                Author::Reviewer,
                &text,
                now_ns,
                about.as_ref(),
            )?;
            None
        }
        // The agent may have answered or taken the dialog since the window offered the
        // message: then nothing changes, and the loaded dialogs show why.
        Send::Edit { message, text } => {
            storage.edit_message(database, message, &text)?;
            None
        }
        Send::Delete { message } => {
            storage.delete_message(database, message)?;
            None
        }
    };

    load_dialogs(storage, database, screen)?;
    if let Some(dialog) = started {
        screen.dialog_started(dialog);
    }
    Ok(())
}

/// Loads the dialogs `screen` asks for from the database at `database`: of the diff of the
/// selected iterations, or of the diff the dialog whose edits are shown was started on.
///
/// # Errors
///
/// Returns the error of the database.
///
/// The dialogs carried into one iteration from earlier ones come first, on their lines there;
/// nothing is carried into the diff of a range.
fn load_dialogs(storage: &impl Storage, database: &Path, screen: &mut Screen) -> io::Result<()> {
    let Some(span) = screen.dialogs_of() else {
        screen.set_dialogs(Vec::new());
        return Ok(());
    };

    let carried: Vec<(DialogId, Target)> = screen
        .carried_into(span.last)
        .filter(|_| span.first == span.last)
        .map(|(dialog, carried)| (dialog, carried.target.clone()))
        .collect();
    let mut dialogs = Vec::new();
    for (dialog, target) in carried {
        if let Some(mut dialog) = storage.read_dialog(database, dialog)? {
            dialog.data.target = target;
            dialogs.push(dialog);
        }
    }
    for mut dialog in storage.read_span_dialogs(database, span)? {
        // A dialog started on a range is shown on its last iteration alone by its lines after
        // the range, which only the diff of the range knows.
        if dialog.data.span() != span {
            let target = &dialog.data.target;
            let versions = storage.file_versions(database, dialog.data.span(), &target.file)?;
            if let Some(lines) = target.after_lines(&diff::whole_anchors(&versions)) {
                let line = |line| LineRef {
                    side: Side::After,
                    line,
                };
                dialog.data.target = Target {
                    file: target.file.clone(),
                    first: line(*lines.start()),
                    last: line(*lines.end()),
                };
            }
        }
        dialogs.push(dialog);
    }
    screen.set_dialogs(dialogs);

    Ok(())
}

/// Lists the iterations of the active session from the database at `database` on `screen`,
/// with the session's name and where every dialog is carried; returns whether another
/// iteration is selected now.
///
/// The row of an iteration counts the open dialogs carried into it too.
///
/// # Errors
///
/// Returns the error of the database.
fn load_iterations(
    storage: &impl Storage,
    database: &Path,
    screen: &mut Screen,
) -> io::Result<bool> {
    let iterations = shown(storage, database)?;
    let name = storage
        .sessions(database)?
        .into_iter()
        .find(|session| session.active)
        .and_then(|session| session.name);
    screen.set_session_name(name);
    let dialogs = storage.read_dialogs(database)?;
    let carried = carried(storage, database, &iterations, &dialogs)?;

    let open = |iteration: IterationId| {
        carried
            .iter()
            .filter(|(dialog, carried)| {
                carried.iteration == iteration
                    && dialogs.iter().any(|shown| {
                        shown.data.id == *dialog && shown.data.state == DialogState::Open
                    })
            })
            .count()
    };
    let iterations = iterations
        .into_iter()
        .map(|iteration| IterationSummary {
            open_dialogs: iteration.open_dialogs + open(iteration.id),
            ..iteration
        })
        .collect();
    screen.set_carried(carried);

    Ok(screen.set_iterations(iterations))
}

/// Returns where `dialogs` are carried in the later of `iterations`, oldest first, by dialog.
///
/// # Errors
///
/// Returns the error of the database.
fn carried(
    storage: &impl Storage,
    database: &Path,
    iterations: &[IterationSummary],
    dialogs: &[Dialog],
) -> io::Result<Vec<(DialogId, Carried)>> {
    let mut changed = Vec::new();
    for iteration in iterations {
        changed.push((
            iteration.id,
            storage.iteration_files(database, Span::one(iteration.id))?,
        ));
    }

    let mut carried = Vec::new();
    for dialog in dialogs {
        let target = &dialog.data.target;
        let Some(start) = changed
            .iter()
            .position(|(iteration, _)| *iteration == dialog.data.iteration)
        else {
            continue;
        };
        let mut later = Vec::new();
        for (iteration, files) in &changed[start + 1..] {
            if let Some(file) = files.iter().find(|file| file.path == target.file) {
                later.push(Later {
                    iteration: *iteration,
                    status: file.status,
                    versions: storage.file_versions(
                        database,
                        Span::one(*iteration),
                        &target.file,
                    )?,
                });
            }
        }
        if later.is_empty() {
            continue;
        }

        let origin = storage.file_versions(database, dialog.data.span(), &target.file)?;
        carried.extend(
            carry::carry(target, &origin, &later)
                .into_iter()
                .map(|place| (dialog.data.id, place)),
        );
    }

    Ok(carried)
}

/// Notes whether the agent is in its turn and how much the history holds; loads the dialogs
/// anew when the agent took another
/// dialog, or none, since the last look; lists the iterations anew when the database at
/// `database` has a newer closed one than `last_closed`, and loads the files when another
/// iteration is selected then.
///
/// # Errors
///
/// Returns the error of the database.
fn refresh(
    storage: &impl Storage,
    database: &Path,
    last_closed: &mut Option<IterationId>,
    screen: &mut Screen,
) -> io::Result<()> {
    // The agent is in its turn while an iteration is open; the history grows in it too.
    let open = storage.open_iteration(database)?;
    screen.set_working(open.is_some());
    screen.set_footprint(storage.footprint(database)?);
    // A tour comes when its iteration closes, or at once when the agent is not in its turn.
    screen.set_tours(storage.tours(database)?);

    // The agent takes a dialog and answers it inside its turn: the dialogs change before the
    // iteration closes, and what the reviewer can change in them with it.
    let taken = open.and_then(|iteration| iteration.taken);
    if taken != screen.taken() {
        screen.set_taken(taken);
        load_dialogs(storage, database, screen)?;
    }

    let newest = storage.last_closed_iteration(database)?;
    if newest == *last_closed {
        return Ok(());
    }
    *last_closed = newest;

    if load_iterations(storage, database, screen)? {
        load_files(storage, database, screen)?;
    }

    Ok(())
}

/// Returns the closed iterations of the database at `database` the reviewer sees, numbered
/// from 1 in their order: those after the mark of the active session, but those that changed
/// no file, whose only edits are answers or takes of the agent without changes. The iteration
/// of the mark is #0: it is not shown, its end is where the first diff starts.
///
/// The agent is told the same numbers, so that it and the reviewer name iterations alike.
///
/// # Errors
///
/// Returns the error of the database.
pub fn shown(storage: &impl Storage, database: &Path) -> io::Result<Vec<IterationSummary>> {
    let mark = storage
        .sessions(database)?
        .into_iter()
        .find(|session| session.active)
        .map(|session| session.mark);

    Ok(storage
        .closed_iterations(database)?
        .into_iter()
        .skip_while(|iteration| Some(iteration.id) != mark)
        .skip(1)
        .filter(|iteration| iteration.files != 0)
        .zip(1..)
        .map(|(iteration, number)| IterationSummary {
            id: iteration.id,
            number,
            files: iteration.files,
            reviewed: iteration.reviewed,
            open_dialogs: iteration.open_dialogs,
        })
        .collect())
}

/// Loads the files and the dialogs of the selected iterations of `screen` from the database at
/// `database`, and the lines of the first file. Files are marked reviewed in one iteration
/// only.
///
/// # Errors
///
/// Returns the error of the database.
fn load_files(storage: &impl Storage, database: &Path, screen: &mut Screen) -> io::Result<()> {
    let (files, reviewed) = match screen.selected_span() {
        Some(span) if span.first == span.last => (
            storage.iteration_files(database, span)?,
            storage.reviewed_files(database, span.last)?,
        ),
        Some(span) => (storage.iteration_files(database, span)?, Vec::new()),
        None => (Vec::new(), Vec::new()),
    };
    screen.set_files(files);
    screen.set_reviewed(reviewed);

    load_dialogs(storage, database, screen)?;
    load_lines(storage, database, screen)
}

/// Loads the lines of the selected file of `screen` from the database at `database`, in the view
/// the screen asks for: the diff or the whole file. When the screen shows the edits of a
/// dialog, the lines are of the file of the selected edit, as that edit alone changed it; none
/// for an edit that changed no file. The origin row is the dialog's file in its iteration.
///
/// # Errors
///
/// Returns the error of the database.
fn load_lines(storage: &impl Storage, database: &Path, screen: &mut Screen) -> io::Result<()> {
    let shown = match screen.panel() {
        Panel::Tours(_) => return load_stop(storage, database, screen),
        Panel::Edits(_) => match screen.selected_edit() {
            Some(EditRow {
                edit: Some(edit),
                file: Some(file),
                ..
            }) => Some((
                file.path.clone(),
                file.status,
                storage.edit_versions(database, edit.id, &file.path)?,
            )),
            // The origin: the file as its iteration changed it, where the dialog was started.
            Some(EditRow {
                edit: None,
                span,
                file: Some(file),
                ..
            }) => Some((
                file.path.clone(),
                file.status,
                storage.file_versions(database, span, &file.path)?,
            )),
            _ => None,
        },
        Panel::Dialogs => match (screen.selected_span(), screen.selected_file()) {
            (Some(span), Some(file)) => Some((
                file.path.clone(),
                file.status,
                storage.file_versions(database, span, &file.path)?,
            )),
            _ => None,
        },
    };
    let Some((path, status, versions)) = shown else {
        screen.set_lines(Vec::new(), Vec::new(), Vec::new());
        return Ok(());
    };
    let lines = match screen.view() {
        View::Diff => diff::lines(status, &versions),
        View::File => diff::file_lines(status, &versions),
    };
    let pieces = pieces(&path, &versions, &lines);
    screen.set_lines(lines, pieces, diff::whole_anchors(&versions));

    Ok(())
}

/// Loads the lines of the selected stop of `screen` from the database at `database`: the whole
/// file at the end of the iteration of its tour, nothing marked changed; none when no stop is
/// selected. The tour is opened once a stop of it is shown.
///
/// # Errors
///
/// Returns the error of the database.
fn load_stop(storage: &impl Storage, database: &Path, screen: &mut Screen) -> io::Result<()> {
    if let Some(tour) = screen.unopened_tour() {
        storage.open_tour(database, tour)?;
        screen.set_tours(storage.tours(database)?);
    }
    let Some((tour, stop)) = screen.selected_stop() else {
        screen.set_lines(Vec::new(), Vec::new(), Vec::new());
        return Ok(());
    };
    let path = stop.file.clone();
    // A tour tells where things are, not what changed: the end is set against itself.
    let after = storage
        .file_versions(database, Span::one(tour.iteration), &path)?
        .after;
    let versions = Versions {
        before: after.clone(),
        after,
    };
    let lines = diff::file_lines(Status::Modified, &versions);
    let pieces = pieces(&path, &versions, &lines);
    screen.set_lines(lines, pieces, diff::whole_anchors(&versions));

    Ok(())
}

/// Returns the code of each of `lines` of the file at `path` in pieces by kind, in the same
/// order: the line before or after takes the pieces of its number in the whole version, which
/// is read at once.
fn pieces(path: &RelPath, versions: &Versions, lines: &[ShownLine]) -> Vec<Vec<Piece>> {
    let version = |content| syntax::lines(path, &diff::text_of(content).unwrap_or_default());
    let before = version(versions.before.as_ref());
    let after = version(versions.after.as_ref());

    lines
        .iter()
        .map(|line| {
            let Some(anchor) = line.anchor() else {
                return Vec::new();
            };
            let version = match anchor.side {
                Side::Before => &before,
                Side::After => &after,
            };
            anchor
                .line
                .checked_sub(1)
                .and_then(|index| version.get(index))
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

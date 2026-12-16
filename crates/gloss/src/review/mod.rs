//! `gloss review`: the reviewer's interface in the terminal.

mod colours;
pub mod compose;
pub mod edits;
pub mod iterations;
mod layout;
pub mod lines;
mod list;
mod load;
pub mod placed;
pub mod screen;
pub mod service;
pub mod sessions;
pub mod tours;

use std::io;
use std::marker;
use std::path::Path;
use std::time::{Duration, Instant};

use self::compose::Send;
use self::load::Loader;
use self::screen::{Outcome, Screen};
use self::service::{Ended, Service};
use self::sessions::Ask;
use crate::acp::StartError;
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::scope::Scope;
use crate::deps::storage::{Author, DialogId, Storage};
use crate::deps::tui::Tui;
use crate::news::News;
use crate::project::Project;
use crate::text;
use crate::turn;

/// Is how long the screen waits for a key before it checks the database for new iterations.
const REFRESH: Duration = Duration::from_millis(500);

/// Is how long the screen waits for a key while colours of the shown code are still to come.
const COLOURS: Duration = Duration::from_millis(30);

/// Is how many times closing the iteration of a stopped agent may fail before the reviewer is
/// told: what the agent ran may still be creating and deleting files, and a file that
/// disappears while it is recorded is an error.
const CLOSE_TRIES: usize = 5;

/// Opens the review screen of the project gloss is connected to in the current directory or
/// above it, and runs it until the reviewer leaves.
///
/// The iterations are those of the active session; its mark, numbered 0, is not shown: it is
/// the left side of the first diff.
///
/// The agent gloss started ends with the review; one in its turn is stopped, and its iteration
/// is closed with what it changed.
///
/// # Errors
///
/// Returns an error when gloss is not connected, or the error of the database or the terminal.
pub fn run(
    fs: &impl Fs,
    storage: &(impl Storage + Copy + marker::Send + 'static),
    scope: &impl Scope,
    clock: &impl Clock,
    programs: impl Programs + Copy + marker::Send + 'static,
) -> io::Result<()> {
    let cwd = fs.current_dir()?;
    let project =
        Project::find(fs, &cwd)?.ok_or_else(|| io::Error::other(text::not_connected()))?;

    let news = News::ask(fs, clock, programs);
    let mut service = Service::new(programs);
    let reviewed = review(fs, storage, scope, clock, &project, news, &mut service);
    // The terminal is the person's again here, also after an error.
    let left = service.leave(storage, &project.database());
    if let Some(opened_ns) = service.unclosed() {
        let mut closed = Ok(());
        for _ in 0..CLOSE_TRIES {
            closed = turn::abandon(fs, storage, scope, clock, &project, Some(opened_ns));
            if closed.is_ok() {
                break;
            }
        }
        closed?;
    }

    reviewed.and(left)
}

/// Runs the review screen of `project` until the reviewer leaves, with the agent `service` to
/// send the dialogs to.
///
/// # Errors
///
/// Returns the error of the database or the terminal.
fn review<P: Programs>(
    fs: &impl Fs,
    storage: &(impl Storage + Copy + marker::Send + 'static),
    scope: &impl Scope,
    clock: &impl Clock,
    project: &Project,
    mut news: News,
    service: &mut Service<P>,
) -> io::Result<()> {
    let database = project.database();
    let mut loader = Loader::new(storage, &database);
    let mut screen = Screen::new();
    loader.look(&mut screen)?;

    let mut tui = Tui::open()?;
    let mut close_failures = 0;
    let mut close_at = Instant::now();
    let mut refresh_at = Instant::now() + REFRESH;
    loop {
        let ended = service.look(storage, &database, Duration::ZERO)?;
        // An interrupted or failed agent sends no stop; after a stop its iteration is closed
        // already. One that cannot be closed now is tried again later, not at every key: each
        // try walks the whole project.
        match service.unclosed() {
            None => close_failures = 0,
            Some(_) if Instant::now() < close_at => {}
            Some(opened_ns) => {
                match turn::abandon(fs, storage, scope, clock, project, Some(opened_ns)) {
                    Ok(()) => {
                        service.closed();
                        if close_failures >= CLOSE_TRIES {
                            screen.clear_notice();
                        }
                        loader.look(&mut screen)?;
                    }
                    Err(error) => {
                        close_failures += 1;
                        close_at = Instant::now() + REFRESH;
                        if close_failures == CLOSE_TRIES {
                            screen.set_notice(text::iteration_left_open(&error));
                        }
                    }
                }
            }
        }
        if let Some(ended) = ended {
            loader.look(&mut screen)?;
            let left = screen.waiting().len();
            match ended {
                Ended::Finished(said) if left > 0 => {
                    screen.set_notice(text::agent_left_dialogs(left, &said));
                }
                Ended::Finished(_) | Ended::Stopped => {}
                Ended::Lost(error) => screen.set_notice(text::agent_lost(&error)),
            }
        }
        screen.set_service(service.doing(), service.ask());
        screen.set_later(news.later(fs, clock));
        loader.colour(&mut screen);
        let hidden = tui.draw(&screen)?;
        screen.limit_question_scroll(hidden);

        let mut wait = refresh_at.saturating_duration_since(Instant::now());
        if loader.colours_come() {
            wait = wait.min(COLOURS);
        }
        let Some(key) = tui.next_key(wait)? else {
            if Instant::now() >= refresh_at {
                loader.look(&mut screen)?;
                refresh_at = Instant::now() + REFRESH;
            }
            continue;
        };
        refresh_at = Instant::now() + REFRESH;
        match screen.handle(key) {
            Outcome::Quit => return Ok(()),
            Outcome::IterationChanged => loader.load_files(&mut screen)?,
            Outcome::FileChanged => loader.load_file(&mut screen)?,
            Outcome::StopChanged => loader.load_lines(&mut screen)?,
            Outcome::Send(send) => {
                let started = write_message(storage, &database, clock.now_ns(), send)?;
                loader.load_dialogs(&mut screen)?;
                if let Some(dialog) = started {
                    screen.dialog_started(dialog);
                }
            }
            Outcome::SetState(dialog, state) => {
                storage.set_dialog_state(&database, dialog, state)?;
                loader.load_dialogs(&mut screen)?;
            }
            Outcome::SetReviewed(iteration, file, reviewed) => {
                storage.set_reviewed(&database, iteration, &file, reviewed)?;
                loader.load_reviewed(&mut screen, iteration)?;
            }
            Outcome::OpenSessions => screen.show_sessions(storage.sessions(&database)?),
            Outcome::Sessions(ask) => {
                if change_sessions(storage, &database, clock.now_ns(), ask)? {
                    screen.session_changed();
                    loader.load_session(&mut screen)?;
                } else {
                    screen.show_sessions(storage.sessions(&database)?);
                }
            }
            // The stop in the row of the deleted tour is selected then.
            Outcome::DeleteTour(tour) => {
                storage.delete_tour(&database, tour)?;
                loader.load_tours(&mut screen)?;
            }
            Outcome::SendDialogs { abandon } => {
                let closed = if abandon {
                    turn::abandon(fs, storage, scope, clock, project, None)
                } else {
                    Ok(())
                };
                match closed {
                    Ok(()) => send_dialogs(storage, project, service, &mut screen)?,
                    Err(error) => screen.set_notice(text::iteration_left_open(&error)),
                }
                loader.look(&mut screen)?;
            }
            Outcome::StopAgent => service.stop(),
            Outcome::AnswerAgent(choice) => service.answer(choice),
            Outcome::Nothing => {}
        }
    }
}

/// Sends the dialogs of `project` that wait for the agent to the agent `service`; tells the
/// reviewer on `screen` when there is none, or why the agent did not start.
///
/// Nothing is sent while an iteration is open: the changes of two agents would mix in it. The
/// reviewer is asked about it then.
///
/// # Errors
///
/// Returns the error of the database.
fn send_dialogs<P: Programs>(
    storage: &impl Storage,
    project: &Project,
    service: &mut Service<P>,
    screen: &mut Screen,
) -> io::Result<()> {
    let database = project.database();
    let waiting = storage.pending_dialogs(&database)?;
    if waiting.is_empty() {
        screen.set_notice(text::no_dialogs_to_send());
        return Ok(());
    }
    if storage.open_iteration(&database)?.is_some() {
        screen.ask_abandon();
        return Ok(());
    }

    match service.send(storage, project, &waiting) {
        Ok(()) => {}
        Err(StartError::NotInstalled(adapter)) => {
            screen.set_notice(text::adapter_missing(adapter.program, adapter.package));
        }
        Err(StartError::Io(error)) => screen.set_notice(text::agent_not_started(&error)),
    }
    Ok(())
}

/// Makes the change of the sessions `ask` at `now_ns` in the database at `database`; returns
/// whether another session is the active one now.
///
/// # Errors
///
/// Returns the error of the database.
fn change_sessions(
    storage: &impl Storage,
    database: &Path,
    now_ns: i128,
    ask: Ask,
) -> io::Result<bool> {
    match ask {
        Ask::Create(name) => {
            let name = name.unwrap_or_else(|| text::session_name(now_ns));
            storage.create_session(database, &name, now_ns)?;
            Ok(true)
        }
        Ask::Activate(session) => {
            storage.activate_session(database, session)?;
            Ok(true)
        }
        Ask::Delete(session) => {
            storage.delete_session(database, session)?;
            Ok(false)
        }
    }
}

/// Writes the message of the reviewer `send` at `now_ns` to the database at `database`, or the
/// change of one; returns the dialog the message started, if it did.
///
/// # Errors
///
/// Returns the error of the database.
fn write_message(
    storage: &impl Storage,
    database: &Path,
    now_ns: i128,
    send: Send,
) -> io::Result<Option<DialogId>> {
    match send {
        Send::NewDialog { span, target, text } => {
            return storage
                .create_dialog(database, span, &target, &text, now_ns)
                .map(Some);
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
        }
        // The agent may have answered or taken the dialog since the window offered the
        // message: then nothing changes, and the dialogs loaded after it show why.
        Send::Edit { message, text } => {
            storage.edit_message(database, message, &text)?;
        }
        Send::Delete { message } => {
            storage.delete_message(database, message)?;
        }
    }

    Ok(None)
}

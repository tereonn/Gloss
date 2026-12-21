//! The review without its interface: does what the screen asks for, and follows the history and
//! the agent.
//!
//! Hides in which order the parts of the screen are brought up to date, what is to be loaded
//! after each thing the reviewer does, and what becomes of the iteration of a stopped agent.

use std::io;
use std::marker;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::compose::Send;
use super::load::Loader;
use super::screen::{Action, Key, Outcome, Screen};
use super::service::{Ended, Service};
use super::sessions::Ask;
use crate::acp::StartError;
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::scope::Scope;
use crate::deps::storage::{Author, Dialog, DialogId, DiffOf, OnDiff, SessionId, Storage};
use crate::news::News;
use crate::project::Project;
use crate::text;
use crate::turn;

/// Is how long the screen goes without a look at the database for what is new.
const REFRESH: Duration = Duration::from_millis(500);

/// Is how long it goes while colours of the shown code are still to come.
const COLOURS: Duration = Duration::from_millis(30);

/// Is how many times closing the iteration of a stopped agent may fail before the reviewer is
/// told: what the agent ran may still be creating and deleting files, and a file that
/// disappears while it is recorded is an error.
const CLOSE_TRIES: usize = 5;

/// Is why a message of the reviewer was not written.
enum Refused {
    /// Is that the history of its file was deleted.
    File,
    /// Is that its dialog was deleted.
    Dialog,
    /// Is that it was changed or deleted since the reviewer took it to change it.
    Message,
}

/// Is a review of a project.
///
/// An error of the database leaves it whole: [`Work::refresh`] then brings what was not brought.
/// It has no thread of its own, so that any call may take as long as the database does.
pub struct Work<'a, F, S: Storage, C, K, P: Programs> {
    /// Is the file system.
    fs: &'a F,
    /// Is the storage of the history.
    storage: S,
    /// Is the walk through the files of the project.
    scope: &'a C,
    /// Is the clock.
    clock: &'a K,
    /// Is the project.
    project: Project,
    /// Is the screen.
    screen: Screen,
    /// Is what fills it.
    loader: Loader<S>,
    /// Is the agent the dialogs are sent to.
    service: Service<P>,
    /// Is the question whether there is a later version of gloss.
    news: News,
    /// Is how the turn of the agent ended, until the reviewer is told.
    ended: Option<Ended>,
    /// Is the session that was active when the dialogs were sent to the agent.
    sent_in: Option<SessionId>,
    /// Is whether another window made another session the active one while the turn of the
    /// agent was ending, until the reviewer is told how it ended: an error of the database
    /// between the two looks would lose it.
    switched: bool,
    /// Is how many times in a row the iteration of the agent was not closed.
    close_failures: usize,
    /// Is when closing it may be tried again.
    close_at: Instant,
    /// Is when the next look at the database is due.
    refresh_at: Instant,
    /// Is the dialog the last message started, until it is selected in the list.
    started: Option<DialogId>,
}

impl<'a, F, S, C, K, P> Work<'a, F, S, C, K, P>
where
    F: Fs,
    S: Storage + Copy + marker::Send + 'static,
    C: Scope,
    K: Clock,
    P: Programs + Copy + marker::Send + 'static,
{
    /// Returns the review of the project gloss is connected to in `folder` or above it, with the
    /// screen filled; `None` when there is none.
    ///
    /// The iterations are those of the active session; its mark, numbered 0, is not shown: it is
    /// the left side of the first diff.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system or the database.
    pub fn open(
        folder: &Path,
        fs: &'a F,
        storage: S,
        scope: &'a C,
        clock: &'a K,
        programs: P,
    ) -> io::Result<Option<Self>> {
        let Some(project) = Project::find(fs, folder)? else {
            return Ok(None);
        };
        let news = News::ask(fs, clock, programs);
        let mut loader = Loader::new(storage, project.database());
        let mut screen = Screen::new();
        loader.look(&mut screen)?;
        let now = Instant::now();

        Ok(Some(Work {
            fs,
            storage,
            scope,
            clock,
            project,
            screen,
            loader,
            service: Service::new(programs),
            news,
            ended: None,
            sent_in: None,
            switched: false,
            close_failures: 0,
            close_at: now,
            refresh_at: now + REFRESH,
            started: None,
        }))
    }

    /// Returns the screen.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Returns the root of the project.
    pub fn root(&self) -> &Path {
        self.project.root()
    }

    /// Brings to the screen what happened without the reviewer: to the agent, in the history and
    /// with the colours of the code. It is called before the screen is drawn.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn refresh(&mut self) -> io::Result<()> {
        let database = self.project.database();
        if self.ended.is_none() {
            self.ended = self
                .service
                .look(&self.storage, &database, Duration::ZERO)?;
        }
        if self.close_iteration()? {
            self.switched = true;
        }
        if self.ended.is_some() {
            // Only one of the two looks notices the switch.
            if self.loader.look(&mut self.screen)? {
                self.switched = true;
            }
            self.tell_ended()?;
            self.switched = false;
            self.screen.set_given(None);
        }

        self.screen
            .set_service(self.service.doing(), self.service.ask());
        self.screen.set_later(self.news.later(self.fs, self.clock));
        if Instant::now() >= self.refresh_at {
            self.loader.look(&mut self.screen)?;
            self.put_off();
        }
        // Not when it is written: when the database fails after that, the dialog is in the
        // history already, and is in the list only now.
        if let Some(dialog) = self.started.take() {
            self.screen.dialog_started(dialog);
        }
        self.loader.colour(&mut self.screen);

        Ok(())
    }

    /// Tells the reviewer how the turn of the agent ended, when they have to know. Nothing is
    /// told of the dialogs that wait when another session is the active one by now: the agent
    /// did not get those. A failure is told next to the notice that the session was just
    /// switched elsewhere.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; how the turn ended is told the next time then.
    fn tell_ended(&mut self) -> io::Result<()> {
        let left = self.screen.waiting().len();
        let mut told = false;
        if left > 0 && matches!(self.ended, Some(Ended::Finished(_))) {
            let active = self.storage.active_session(&self.project.database())?;
            told = active.map(|session| session.id) == self.sent_in;
        }
        match self.ended.take() {
            Some(Ended::Finished(said)) if told => {
                self.screen
                    .set_notice(text::agent_left_dialogs(left, &said));
            }
            Some(Ended::Lost(error)) => {
                let lost = text::agent_lost(&error);
                let notice = match self.screen.notice() {
                    Some(switch) if self.switched => format!("{switch} {lost}"),
                    _ => lost,
                };
                self.screen.set_notice(notice);
            }
            Some(Ended::Finished(_) | Ended::Stopped) | None => {}
        }

        Ok(())
    }

    /// Closes the iteration of the agent when its turn is over: an interrupted or failed agent
    /// sends no stop; after a stop the iteration is closed already. One that cannot be closed
    /// now is tried again later, not at every key: each try walks the whole project. Returns
    /// whether another session turned out to be made the active one elsewhere.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn close_iteration(&mut self) -> io::Result<bool> {
        let Some(opened_ns) = self.service.unclosed() else {
            self.close_failures = 0;
            return Ok(false);
        };
        if Instant::now() < self.close_at {
            return Ok(false);
        }

        match self.abandon(opened_ns) {
            Ok(()) => {
                self.service.closed();
                if self.close_failures >= CLOSE_TRIES {
                    self.screen.clear_notice();
                }
                self.close_failures = 0;
                return self.loader.look(&mut self.screen);
            }
            Err(error) => {
                self.close_failures += 1;
                self.close_at = Instant::now() + REFRESH;
                if self.close_failures == CLOSE_TRIES {
                    self.screen.set_notice(text::iteration_left_open(&error));
                }
            }
        }

        Ok(false)
    }

    /// Closes the iteration opened at `opened_ns`, when it is still open; another one is left as
    /// it is.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system or the database.
    fn abandon(&self, opened_ns: i128) -> io::Result<()> {
        turn::abandon(
            self.fs,
            &self.storage,
            self.scope,
            self.clock,
            &self.project,
            Some(opened_ns),
        )
    }

    /// Returns in how long [`Work::refresh`] is to be called again when the reviewer does
    /// nothing.
    pub fn wait(&self) -> Duration {
        let wait = self.refresh_at.saturating_duration_since(Instant::now());
        if self.loader.colours_come() {
            return wait.min(COLOURS);
        }

        wait
    }

    /// Puts the next look at the database off, as if one was made now.
    pub fn put_off(&mut self) {
        self.refresh_at = Instant::now() + REFRESH;
    }

    /// Does what `key` means; returns whether the reviewer leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn press(&mut self, key: Key) -> io::Result<bool> {
        let outcome = self.screen.handle(key);

        self.perform(outcome)
    }

    /// Does what `key`, pressed in the window of the program, means; `beside` when it was
    /// pressed out of the input of the open dialog. Returns whether the reviewer leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn press_in_window(&mut self, key: Key, beside: bool) -> io::Result<bool> {
        let outcome = self.screen.handle_in_window(key, beside);

        self.perform(outcome)
    }

    /// Does `action`; returns whether the reviewer leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn act(&mut self, action: Action) -> io::Result<bool> {
        let outcome = self.screen.act(action);

        self.perform(outcome)
    }

    /// Shows `notice`, which does not come from the agent.
    pub fn tell(&mut self, notice: String) {
        self.screen.set_notice(notice);
    }

    /// Keeps that `most` rows of the open window are out of sight.
    pub fn limit_scroll(&mut self, most: usize) {
        self.screen.limit_scroll(most);
    }

    /// Does what the screen asks for and loads what is out of date then; returns whether the
    /// reviewer leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn perform(&mut self, outcome: Outcome) -> io::Result<bool> {
        let done = self.carry_out(outcome);
        if done.is_err() {
            // What was not loaded comes with the next refresh, not half a second later.
            self.refresh_at = Instant::now();
        }

        done
    }

    /// Does what [`Work::perform`] does, up to the first error.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn carry_out(&mut self, outcome: Outcome) -> io::Result<bool> {
        let database = self.project.database();
        match outcome {
            Outcome::Quit => return Ok(true),
            Outcome::IterationChanged => self.loader.load_files(&mut self.screen)?,
            Outcome::FileChanged => self.loader.load_file(&mut self.screen)?,
            Outcome::StopChanged => self.loader.load_lines(&mut self.screen)?,
            Outcome::Send(send) => self.write_message(send)?,
            Outcome::SetState(dialog, state) => {
                self.storage.set_dialog_state(&database, dialog, state)?;
                // How many dialogs wait comes with a look only.
                self.refresh_at = Instant::now();
                self.loader.load_dialogs(&mut self.screen)?;
            }
            Outcome::SetReviewed(iteration, file, reviewed) => {
                self.storage
                    .set_reviewed(&database, iteration, &file, reviewed)?;
                self.loader.load_reviewed(&mut self.screen, iteration)?;
            }
            Outcome::OpenSessions => self.screen.show_sessions(self.storage.sessions(&database)?),
            Outcome::Sessions(ask) => self.change_sessions(ask)?,
            // The stop in the row of the deleted tour is selected then.
            Outcome::DeleteTour(tour) => {
                self.storage.delete_tour(&database, tour)?;
                self.loader.load_tours(&mut self.screen)?;
            }
            Outcome::SendDialogs { abandon } => {
                // Only the one that was asked about: another may be open since, and somebody is
                // at work in it. The reviewer is asked anew then.
                let closed = abandon.map_or(Ok(()), |opened_ns| self.abandon(opened_ns));
                match closed {
                    Ok(()) => self.send_dialogs()?,
                    Err(error) => self.screen.set_notice(text::iteration_left_open(&error)),
                }
                self.loader.look(&mut self.screen)?;
            }
            Outcome::StopAgent => self.service.stop(),
            Outcome::AnswerAgent(choice) => self.service.answer(choice),
            Outcome::Nothing => {}
        }

        Ok(false)
    }

    /// Writes the message of the reviewer `send` to the history, or the change of one. When it
    /// cannot be written, its window is opened again with what was written there.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn write_message(&mut self, send: Send) -> io::Result<()> {
        let refused = match self.write(send) {
            Ok(refused) => refused,
            Err(error) => {
                self.screen.restore_unsent();
                return Err(error);
            }
        };
        if refused.is_some() {
            self.screen.restore_unsent();
        }
        match refused {
            None => {}
            Some(Refused::File) => {
                self.screen.set_notice(text::file_forgotten());
                return Ok(());
            }
            Some(Refused::Dialog) => {
                // Of another session: the notice tells of that, and the text waits in its dialog.
                if !self.loader.look(&mut self.screen)? {
                    self.screen.set_notice(text::dialog_gone());
                }
                return Ok(());
            }
            Some(Refused::Message) => self.screen.set_notice(text::message_changed()),
        }
        self.refresh_at = Instant::now();

        self.loader.load_dialogs(&mut self.screen)
    }

    /// Does what [`Work::write_message`] does with the history; returns why nothing was written,
    /// when it was not.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn write(&mut self, send: Send) -> io::Result<Option<Refused>> {
        let database = self.project.database();
        match send {
            Send::NewDialog { span, target, text } => {
                let files = self.storage.iteration_files(&database, span)?;
                if files.iter().all(|file| file.path != target.file) {
                    return Ok(Some(Refused::File));
                }
                let started = self.storage.create_dialog(
                    &database,
                    span,
                    &target,
                    &text,
                    self.clock.now_ns(),
                )?;
                self.started = Some(started);
            }
            Send::Reply {
                dialog,
                text,
                about,
            } => {
                let Some(shown) = self.storage.read_dialog(&database, dialog)? else {
                    return Ok(Some(Refused::Dialog));
                };
                // Without the history of its file the reply is about the dialog alone.
                let about = about.filter(|about| is_known(&shown, about));
                self.storage.add_message(
                    &database,
                    dialog,
                    Author::Reviewer,
                    &text,
                    self.clock.now_ns(),
                    about.as_ref(),
                )?;
            }
            // The agent may have answered or taken the dialog since the window offered the
            // message: then nothing changes, and the dialogs loaded after it show why.
            Send::Edit { message, text } => {
                if !self.storage.edit_message(&database, &message, &text)? {
                    return Ok(Some(Refused::Message));
                }
            }
            Send::Delete { message } => {
                if !self.storage.delete_message(&database, &message)? {
                    return Ok(Some(Refused::Message));
                }
            }
        }

        Ok(None)
    }

    /// Makes the change of the sessions `ask`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn change_sessions(&mut self, ask: Ask) -> io::Result<()> {
        let database = self.project.database();
        match ask {
            Ask::Create(name) => {
                let now_ns = self.clock.now_ns();
                let name = name.unwrap_or_else(|| text::session_name(now_ns));
                self.storage.create_session(&database, &name, now_ns)?;
            }
            Ask::Activate(id) => {
                let list = self.storage.sessions(&database)?;
                if list.iter().all(|session| session.id != id) {
                    self.screen.show_sessions(list);
                    self.screen.set_notice(text::session_gone());
                    return Ok(());
                }
                self.storage.activate_session(&database, id)?;
            }
            Ask::Delete(id) => {
                self.storage.delete_session(&database, id)?;
                self.screen.show_sessions(self.storage.sessions(&database)?);
                return Ok(());
            }
        }
        // The dialogs that wait are others in another session.
        self.refresh_at = Instant::now();
        self.screen.session_changed();

        self.loader.load_session(&mut self.screen)
    }

    /// Sends the dialogs that wait for the agent to the agent gloss starts; tells the reviewer
    /// when there is none, or why the agent did not start.
    ///
    /// Nothing is sent while an iteration is open: the changes of two agents would mix in it. The
    /// reviewer is asked about it then.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn send_dialogs(&mut self) -> io::Result<()> {
        let database = self.project.database();
        let waiting = self.storage.pending_dialogs(&database)?;
        if waiting.is_empty() {
            self.screen.set_notice(text::no_dialogs_to_send());
            return Ok(());
        }
        if let Some(open) = self.storage.open_iteration(&database)? {
            self.screen.ask_abandon(open.opened_ns);
            return Ok(());
        }

        let active = self.storage.active_session(&database)?;
        self.sent_in = active.map(|session| session.id);
        // A switch noticed once the end of the last turn was told is not about this one.
        self.switched = false;
        match self.service.send(&self.storage, &self.project, &waiting) {
            // For the hint of the window; the terminal does not read it.
            Ok(()) => {
                let since = u64::try_from(self.clock.now_ns()).unwrap_or(0);
                let now = UNIX_EPOCH + Duration::from_nanos(since);
                self.screen.set_given(Some((waiting, now)));
            }
            Err(StartError::NotInstalled(adapter)) => {
                let missing = text::adapter_missing(adapter.program, adapter.package);
                self.screen.set_notice(missing);
            }
            Err(StartError::Io(error)) => self.screen.set_notice(text::agent_not_started(&error)),
        }

        Ok(())
    }

    /// Ends the agent gloss started; one in its turn is stopped, and its iteration is closed with
    /// what it changed. The review is not used after that.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system or the database; the agent has ended then too.
    pub fn leave(&mut self) -> io::Result<()> {
        let left = self.service.leave(&self.storage, &self.project.database());
        if let Some(opened_ns) = self.service.unclosed() {
            let mut closed = Ok(());
            for _ in 0..CLOSE_TRIES {
                closed = self.abandon(opened_ns);
                if closed.is_ok() {
                    break;
                }
            }
            closed?;
        }

        left
    }
}

/// Returns whether `dialog` still has what a reply is `about`: the file of an edit of the agent
/// goes with its history.
fn is_known(dialog: &Dialog, about: &OnDiff) -> bool {
    let DiffOf::Edit(state) = about.diff else {
        return true;
    };

    dialog.edited_file(state).is_some()
}

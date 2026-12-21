//! The thread where all the work of the window is done: the review, the manager and the pictures
//! of them for the page.
//!
//! Hides in which order the actions of the person, the news and the pictures go, and what closing
//! the window asks.

use std::env;
use std::fs;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use gloss::deps::clock::SystemClock;
use gloss::deps::fs::OsFs;
use gloss::deps::programs::OsPrograms;
use gloss::deps::scope::GitScope;
use gloss::deps::storage::SqliteStorage;
use gloss::manager;
use gloss::review::screen::{self, Action, Key, Question, Quit};
use gloss::review::service::Doing;
use gloss::review::work::Work;
use gloss::text;
use serde_json::{Value, json};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

use crate::view::{Asked, Kind, Shown, View};
use crate::{Message, WINDOW};

/// Is how long to wait for a message while there is no review to look for news of.
const IDLE: Duration = Duration::from_millis(500);

/// Is how long after it was asked whether to leave closing once more means yes: before that it is
/// the second click of a double one, or a key that is held.
const CLOSE_AGAIN: Duration = Duration::from_secs(1);

/// Is a review over the real file system, database and programs.
type Review = Work<'static, OsFs, SqliteStorage, GitScope, SystemClock, OsPrograms>;

/// Is a manager over the same.
type Files = manager::work::Work<'static, OsFs, SqliteStorage>;

/// Is the work of the window.
struct Window<'a> {
    /// Is the program, to name the window.
    app: &'a AppHandle,
    /// Is the review; `None` until a project is opened.
    review: Option<Review>,
    /// Is the manager while it is open.
    manager: Option<Files>,
    /// Is where the project was looked for.
    folder: PathBuf,
    /// Is why no project is open.
    why: Option<String>,
    /// Is the last error of the history, until the person tries again.
    error: Option<String>,
    /// Is what is shown.
    kind: Kind,
    /// Is what tells the page what is shown.
    view: View,
    /// Is the page; `None` until it loads. It lies outside of the work, to tell the page that the
    /// work broke off.
    page: &'a mut Option<Channel<Value>>,
    /// Is the number of the last done action of the page.
    done: u64,
    /// Is whether it is time to end.
    leaving: bool,
    /// Is when the question whether to leave was first shown, or when closing was last asked for
    /// under it; `None` while it does not stand.
    close_asked: Option<Instant>,
}

/// Does the work over the project in `folder` until the window closes: waits for a message of
/// `queue`, does what it asks, looks for news and shows the page what changed. In the end it asks
/// Tauri to leave. When something breaks in it, it tells the page so.
pub fn run(folder: PathBuf, queue: &mpsc::Receiver<Message>, app: &AppHandle) {
    let mut page = None;

    let ended = panic::catch_unwind(AssertUnwindSafe(|| {
        Window::new(app, &mut page).work(folder, queue)
    }));
    match ended {
        Ok(Some(code)) => app.exit(code),
        Ok(None) => {}
        Err(_) => {
            for message in queue.try_iter() {
                if let Message::Page(pictures) = message {
                    page = Some(pictures);
                }
            }
            if let Some(page) = page {
                // The page may be gone too.
                let _ = page.send(json!({ "stopped": true }));
            }
        }
    }
}

impl<'a> Window<'a> {
    /// Returns the work without a project, which tells `page`.
    fn new(app: &'a AppHandle, page: &'a mut Option<Channel<Value>>) -> Window<'a> {
        Window {
            app,
            review: None,
            manager: None,
            folder: PathBuf::new(),
            why: None,
            error: None,
            kind: Kind::Looking,
            view: View::new(),
            page,
            done: 0,
            leaving: false,
            close_asked: None,
        }
    }

    /// Does what [`run`] says; returns the code Tauri is to leave with, `None` when it is leaving
    /// already.
    fn work(&mut self, folder: PathBuf, queue: &mpsc::Receiver<Message>) -> Option<i32> {
        self.open(folder);
        loop {
            self.show(None, None);

            let wait = match &self.review {
                Some(review) if self.error.is_none() => review.wait(),
                _ => IDLE,
            };
            match queue.recv_timeout(wait) {
                Ok(Message::Page(pictures)) => {
                    *self.page = Some(pictures);
                    self.view.forget();
                    // The new page counts from 1.
                    self.done = 0;
                }
                Ok(Message::Act(action)) => {
                    let (number, asked) = self.view.read(&action);
                    match asked {
                        Ok(asked) => self.act(asked),
                        Err(error) => eprintln!("gloss-gui: {error}: {action}"),
                    }
                    self.done = number;
                }
                Ok(Message::Close) => self.ask_close(),
                Ok(Message::End(ended)) => {
                    self.leave();
                    // Tauri may have stopped waiting.
                    let _ = ended.send(());
                    return None;
                }
                #[cfg(feature = "stand")]
                Ok(Message::Panic) => panic!("a test asked for it"),
                Err(RecvTimeoutError::Timeout) => {}
                // The program is gone.
                Err(RecvTimeoutError::Disconnected) => return None,
            }
            if self.leaving {
                return Some(self.leave());
            }

            if self.error.is_none()
                && let Some(review) = &mut self.review
                && let Err(error) = review.refresh()
            {
                self.fail(&error);
            }
        }
    }

    /// Opens the review of the project in `folder` or above it; why it did not open is shown.
    fn open(&mut self, folder: PathBuf) {
        self.folder = match (folder.strip_prefix("~"), env::home_dir()) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => folder,
        };
        // A relative one is of the folder the window was started in. The project is looked for
        // above the folder itself, not above how it is written: `.` and `..` are gone, as in the
        // folder the terminal gloss starts in. One that is not there stays as it is written.
        if let Ok(absolute) = fs::canonicalize(&self.folder) {
            self.folder = absolute;
        }

        let opened = Work::open(
            &self.folder,
            &OsFs,
            SqliteStorage,
            &GitScope,
            &SystemClock,
            OsPrograms,
        );
        match opened {
            Ok(Some(review)) => {
                let name = review.root().file_name().unwrap_or_default();
                if let Some(window) = self.app.get_webview_window(WINDOW) {
                    // A window without the name is as good.
                    let _ = window.set_title(&format!("gloss — {}", name.to_string_lossy()));
                }
                // The page remembers it as the last one.
                self.folder = review.root().to_path_buf();
                self.review = Some(review);
                self.kind = Kind::Review;
                self.why = None;
            }
            Ok(None) => {
                self.kind = Kind::Closed;
                self.why = Some(text::not_connected());
            }
            Err(error) => {
                self.kind = Kind::Closed;
                self.why = Some(text::review_failed(&error));
            }
        }
    }

    /// Does `asked`, whoever it is for: the question whether to leave hears it first, then the
    /// window itself, then the manager while it is open, then the review.
    fn act(&mut self, asked: Asked) {
        if let Some(question) = self.leave_question()
            && self.hears(question, &asked)
        {
            return;
        }

        match asked {
            Asked::Open(path) => {
                if self.review.is_none() {
                    self.open(PathBuf::from(path));
                }
            }
            // Trying again is staying: the question whether to leave goes with the error.
            Asked::Retry => {
                if let Some(question) = self.leave_question() {
                    self.act_in_review(Action::Answer(question, false));
                }
                self.error = None;
            }
            Asked::Leave => self.ask_close(),
            // Nothing is done over an error, but what is being written is kept, and the question
            // beside the error is answered.
            Asked::Review(action) if self.error.is_some() => {
                if matches!(
                    action,
                    Action::SetText { .. }
                        | Action::SetName(_)
                        | Action::Answer(Question::Leave(_), _)
                ) {
                    self.act_in_review(action);
                }
            }
            _ if self.error.is_some() => {}
            asked => match self.manager.take() {
                Some(manager) => self.act_in_manager(manager, asked),
                None => self.act_outside_manager(asked),
            },
        }
    }

    /// Lets `question`, the one whether to leave, hear `asked` first and alone; returns whether
    /// that was all of it. `y` and `q` leave, `n`, `Esc` and `Enter` stay; closing once more,
    /// trying again, writing and answering go on; anything else does nothing, and the question
    /// stands.
    fn hears(&mut self, question: Question, asked: &Asked) -> bool {
        let yes = match asked {
            Asked::Key(key, _) => match screen::command(*key) {
                Key::Char('y' | 'q') => true,
                Key::Char('n') | Key::Escape | Key::Enter => false,
                _ => return true,
            },
            Asked::Leave
            | Asked::Retry
            | Asked::Review(Action::SetText { .. } | Action::SetName(_) | Action::Answer(..)) => {
                return false;
            }
            // What went before the sheet came: the page sends nothing under it.
            _ => return true,
        };
        self.act_in_review(Action::Answer(question, yes));

        true
    }

    /// Returns the question whether to leave when it stands.
    fn leave_question(&self) -> Option<Question> {
        let question = self.review.as_ref()?.screen().question();

        question.filter(|question| matches!(question, Question::Leave(_)))
    }

    /// Does `asked` while the manager is closed.
    fn act_outside_manager(&mut self, asked: Asked) {
        let Some(review) = &mut self.review else {
            return;
        };
        match asked {
            Asked::Key(key, beside)
                if !is_manager_key(key) || is_covered(review.screen(), beside) =>
            {
                let left = review.press_in_window(key, beside);
                self.acted(left);
            }
            Asked::Review(action) => self.act_in_review(action),
            Asked::Key(..) | Asked::OpenManager => self.open_manager(),
            _ => {}
        }
    }

    /// Does `action` in the review.
    fn act_in_review(&mut self, action: Action) {
        if let Some(review) = &mut self.review {
            let left = review.act(action);
            self.acted(left);
        }
    }

    /// Notes how something done in the review ended: whether the reviewer leaves, or an error.
    fn acted(&mut self, left: io::Result<bool>) {
        match left {
            Ok(left) => self.leaving |= left,
            Err(error) => self.fail(&error),
        }
    }

    /// Notes `error` of the history. The question whether to leave is dropped: the letters of a
    /// message that is being written would answer it.
    fn fail(&mut self, error: &io::Error) {
        self.error = Some(text::review_failed(error));
        if let Some(question) = self.leave_question()
            && let Some(review) = &mut self.review
        {
            // The answer is no: it asks for nothing that could fail.
            let _ = review.act(Action::Answer(question, false));
        }
    }

    /// Opens the manager over the review; what is being written waits as a draft. A question below
    /// the columns is dropped: after the manager a letter meant for something else would answer it.
    fn open_manager(&mut self) {
        let asked = self.review.as_ref().and_then(|one| one.screen().question());
        if let Some(question) = asked {
            self.act_in_review(Action::Answer(question, false));
        }
        self.act_in_review(Action::PutAway);
        self.kind = Kind::Looking;
        self.show(None, None);
        let Some(review) = &mut self.review else {
            return;
        };

        match Files::open(review.root(), &OsFs, SqliteStorage, &GitScope) {
            Ok(Some(manager)) => {
                self.manager = Some(manager);
                self.kind = Kind::Manager;
                return;
            }
            Ok(None) => review.tell(text::not_connected()),
            Err(error) => review.tell(text::manager_failed(&error)),
        }
        self.kind = Kind::Review;
    }

    /// Does `asked` while `manager` is open, and keeps it open unless the person leaves it. The
    /// question of the agent stands over it and hears first; the buttons above and their popups
    /// work over it; the help and the sessions leave it for the review and open there. Nothing
    /// else of the review is done.
    fn act_in_manager(&mut self, manager: Files, asked: Asked) {
        let choosing = self
            .review
            .as_ref()
            .is_some_and(|review| review.screen().choosing().is_some());
        match asked {
            Asked::Key(key, beside) if choosing => {
                self.manager = Some(manager);
                if let Some(review) = &mut self.review {
                    let left = review.press_in_window(key, beside);
                    self.acted(left);
                }
            }
            Asked::Review(action @ (Action::Choose(_) | Action::Give { .. } | Action::PutOff))
                if choosing =>
            {
                self.manager = Some(manager);
                self.act_in_review(action);
            }
            Asked::Review(
                action @ (Action::Answer(..) | Action::DropNotice(_) | Action::AskAgent(_)),
            ) => {
                self.manager = Some(manager);
                self.act_in_review(action);
            }
            asked => self.act_on_manager(manager, asked),
        }
    }

    /// Does `asked`, which is not for the review, while `manager` is open; see
    /// [`Window::act_in_manager`].
    fn act_on_manager(&mut self, mut manager: Files, asked: Asked) {
        let mut below = None;
        let mut progress = |screen: &manager::screen::Screen, done, total| {
            self.kind = Kind::Deleting;
            self.show(Some(screen), Some((done, total)));
            Ok(())
        };
        let left = match asked {
            Asked::Key(key, _) if is_manager_key(key) => Ok(manager.screen().warning().is_none()),
            Asked::Key(key, _) => manager.press(key, &mut progress),
            Asked::Manager(action) => manager.act(action, &mut progress),
            Asked::Review(action @ (Action::OpenHelp | Action::OpenSessions)) => {
                below = Some(action);
                Ok(true)
            }
            _ => Ok(false),
        };
        self.kind = Kind::Manager;

        let error = match left {
            Ok(false) => {
                self.manager = Some(manager);
                return;
            }
            Ok(true) => None,
            Err(error) => Some(text::manager_failed(&error)),
        };
        if manager.deleted() > 0 {
            self.kind = Kind::Shrinking;
            self.show(Some(manager.screen()), None);
        }
        let deleted = manager.leave();
        self.kind = Kind::Review;
        // What the button said comes first, in the same notice: the summary would wipe it out,
        // and it would seem that all was done.
        let mut said = None;
        if let Some(action) = below {
            self.act_in_review(action);
            said = self
                .review
                .as_ref()
                .and_then(|review| review.screen().notice().map(str::to_owned));
        }
        let deleted = deleted.map(|deleted| text::forgotten(deleted.files, &deleted.shrunk));
        let words: Vec<String> = said.into_iter().chain(error).chain(deleted).collect();
        if let Some(review) = &mut self.review
            && !words.is_empty()
        {
            review.tell(words.join("\n"));
        }
    }

    /// Sends the page what changed. `manager` is the screen of the manager while it is at work and
    /// not in its place, and `deleting` how many files it deleted and how many there are.
    fn show(
        &mut self,
        manager: Option<&manager::screen::Screen>,
        deleting: Option<(usize, usize)>,
    ) {
        // From when it is shown, not from when it was asked: asking once more could have waited
        // in the queue while the work was busy.
        self.close_asked = self
            .leave_question()
            .map(|_| self.close_asked.unwrap_or_else(Instant::now));

        let Some(page) = self.page.as_ref() else {
            return;
        };
        let shown = Shown {
            view: self.kind,
            folder: &self.folder,
            why: self.why.as_deref(),
            error: self.error.as_deref(),
            review: self.review.as_ref().map(Work::screen),
            manager: manager.or(self.manager.as_ref().map(Files::screen)),
            deleting,
        };
        if let Some(picture) = self.view.describe(&shown, self.done) {
            // The page may be loading anew: it asks for a whole picture then.
            let _ = page.send(picture);
        }
    }

    /// Closes the window when nothing is lost with it, otherwise asks. Asked for once more under
    /// the question, it closes, but not at once: the question is to be read first.
    fn ask_close(&mut self) {
        let Some(review) = &self.review else {
            self.leaving = true;
            return;
        };
        let screen = review.screen();

        if screen.service() == Doing::Nothing && screen.unsent() == 0 {
            self.leaving = true;
        } else if self.leave_question().is_none() {
            self.act_in_review(Action::AskQuit(Quit::Window));
        } else if let Some(asked) = &mut self.close_asked {
            if asked.elapsed() >= CLOSE_AGAIN {
                self.leaving = true;
            } else {
                *asked = Instant::now();
            }
        }
    }

    /// Ends the work: gives back the space of what the manager deleted, stops the agent and closes
    /// its iteration. Returns the code the program ends with.
    fn leave(&mut self) -> i32 {
        // It would hide that the window is closing.
        self.error = None;
        if let Some(manager) = self.manager.take() {
            if manager.deleted() > 0 {
                self.kind = Kind::Shrinking;
                self.show(Some(manager.screen()), None);
            }
            manager.leave();
        }

        if self.review.is_none() {
            return 0;
        }
        self.kind = Kind::Leaving;
        self.show(None, None);
        let left = self.review.as_mut().map_or(Ok(()), Work::leave);
        match left {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("{}", text::review_failed(&error));
                1
            }
        }
    }
}

/// Returns whether `key` opens the manager and closes it, in any layout.
fn is_manager_key(key: Key) -> bool {
    matches!(screen::command(key), Key::Char('m'))
}

/// Returns whether a window is open over the columns of `screen` for a key pressed `beside` the
/// input of a dialog or in it: the input stands under the lines and covers nothing beside it.
fn is_covered(screen: &screen::Screen, beside: bool) -> bool {
    (screen.modal().is_some() && !beside)
        || screen.sessions().is_some()
        || screen.choosing().is_some()
        || screen.help()
}

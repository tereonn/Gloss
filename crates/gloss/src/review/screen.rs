//! What the review screen shows and where the reviewer is on it; keys move around it.

use std::ops::RangeInclusive;

use super::compose::{Compose, Editable, Modal, Send};
use super::edits::{EditRow, Edits};
use super::iterations::Iterations;
use super::layout::latin;
use super::lines::Lines;
use super::list::{moved, stepped};
use super::placed::{Dialogs, Origin, Placed};
use super::service::Doing;
use super::sessions::{Ask, Window};
use super::tours::{Tours, Walk, stop_target};
use crate::acp::Permission;
use crate::deps::storage::{
    AgentEdit, ChangedFile, ClosedIteration, Dialog, DialogId, DialogState, DiffOf, EditedFile,
    Footprint, IterationId, Message, OnDiff, Session, Span, Stop, Tour, TourId,
};
use crate::diff::Count;
use crate::path::RelPath;
use crate::release::Version;
use crate::syntax::Piece;
use crate::target::Target;

/// Is how many lines `Ctrl-U` and `Ctrl-D` move the cursor.
const PAGE: usize = 20;

/// Is how many rows `Ctrl-U` and `Ctrl-D` scroll a window, the question of the agent or the
/// messages of a dialog: less than it shows in a common terminal, so that no row is passed over.
const WINDOW_PAGE: usize = 5;

/// Is what the column of messages shows; the lines follow it.
pub enum Panel {
    /// Is the list of dialogs; the lines are of the selected file.
    Dialogs,
    /// Is the edits of a dialog; the lines are of the selected edit alone, and its iteration
    /// and file are the selected ones. The dialogs of the diff it was started on stay loaded,
    /// whichever iterations are selected.
    Edits(Edits),
    /// Is the walk through the tours; the lines are of its stop.
    Tours(Walk),
}

/// Is one entry of a dialog as the reviewer reads it.
pub enum Entry<'a> {
    /// Is a message, with the agent's edit it closed, if any.
    Message(&'a Message),
    /// Is an edit of the agent the system closed: it took the dialog and stopped without
    /// answering.
    Unanswered(&'a AgentEdit),
}

/// Is a key as it was pressed; what it means is the screen's business, because a key means
/// different things in different places.
#[derive(Clone, Copy)]
pub enum Key {
    /// Is the up arrow.
    Up,
    /// Is the down arrow.
    Down,
    /// Is the left arrow.
    Left,
    /// Is the right arrow.
    Right,
    /// Is a character with `Ctrl`, but `Ctrl-C`.
    Ctrl(char),
    /// Is `Tab`.
    NextColumn,
    /// Is `Shift-Tab`.
    PreviousColumn,
    /// Is `Esc`.
    Escape,
    /// Is `Enter`.
    Enter,
    /// Is `Shift-Enter`, where the terminal tells it from `Enter`.
    NewLine,
    /// Is `Backspace`.
    Backspace,
    /// Is a printable character.
    Char(char),
    /// Is `Ctrl-C`: in the raw mode of the terminal it is a key, not a signal.
    Interrupt,
}

/// Is the column that takes the keys.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// Is the list of iterations.
    Iterations,
    /// Is the list of files of the selected iteration.
    Files,
    /// Is the lines of the selected file.
    Diff,
    /// Is the list of dialogs of the selected iteration.
    Messages,
}

/// Is the help on the keys: sections, each a title and rows of keys and what they do. It is
/// here, next to what the keys mean, so that the two change together.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            ("1 2 3 4", "iterations, files, lines, dialogs"),
            ("Tab l / Shift-Tab h", "next / previous column"),
            ("j k ↑ ↓", "move in the column"),
            ("T", "tours instead of dialogs; T back"),
            ("s", "sessions"),
            ("a", "send the waiting dialogs"),
            ("a while it works", "stop the agent, or answer it"),
            ("?", "this help; any key closes it"),
            ("q q / Esc Esc", "leave the review"),
            ("Ctrl-C", "leave at once"),
        ],
    ),
    (
        "Iterations",
        &[("v", "start a range, j k widen it; v or Esc drops it")],
    ),
    ("Files", &[("Space", "mark reviewed, or take the mark off")]),
    (
        "Lines",
        &[
            ("Space", "diff or the whole file"),
            ("Ctrl-D Ctrl-U", "move the cursor a page down / up"),
            ("v", "start a selection; Esc drops it"),
            (
                "Enter",
                "dialog under the cursor, or a new one on the lines",
            ),
        ],
    ),
    (
        "Dialogs",
        &[
            ("Enter", "open the dialog"),
            ("x", "close it, or open it again"),
            ("r", "show or hide the closed ones"),
            ("t", "edits of the dialog; t or Esc back"),
        ],
    ),
    (
        "Tours",
        &[
            ("Enter", "into the tour, j k through its stops"),
            ("Esc", "out to the list of tours; from it, to dialogs"),
            ("d", "delete the tour; y confirms"),
        ],
    ),
    (
        "Window of a dialog",
        &[
            ("Enter", "send"),
            ("Shift-Enter", "new line"),
            ("↑ ↓ Ctrl-U Ctrl-D", "scroll the messages"),
            (
                "Tab / Shift-Tab",
                "edit an earlier / later message of yours",
            ),
            ("Esc", "close; the draft stays"),
        ],
    ),
    (
        "Sessions",
        &[
            ("Enter", "make active"),
            ("n", "new session"),
            ("d", "delete; y confirms"),
            ("Esc s", "close"),
        ],
    ),
    (
        "",
        &[("", "Letters work on the Russian layout too: the same keys.")],
    ),
];

/// Returns `key` as a command: a character typed on the Russian layout is the Latin one of
/// the same key.
pub fn command(key: Key) -> Key {
    match key {
        Key::Char(c) => Key::Char(latin(c)),
        Key::Ctrl(c) => Key::Ctrl(latin(c)),
        key => key,
    }
}

/// Is a key that leaves the review when pressed twice.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quit {
    /// Is `q`.
    Q,
    /// Is `Esc`.
    Escape,
}

/// Is a question asked before something is done. One key does it, as the question says; any
/// other drops the question and does what it always does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Is whether to leave the review: the key that asked, pressed again, leaves.
    Leave(Quit),
    /// Is whether to delete a tour; `y` does.
    DeleteTour(TourId),
    /// Is whether to stop the agent gloss started; `y` does.
    StopAgent,
    /// Is whether to close the iteration of another agent, which may have been interrupted, and
    /// send the dialogs; `y` does.
    Abandon,
}

impl Question {
    /// Returns what is to be done when `key` says yes; `None` when it does not.
    fn answer(self, key: Key) -> Option<Outcome> {
        match (self, key) {
            (Question::Leave(Quit::Q), Key::Char('q'))
            | (Question::Leave(Quit::Escape), Key::Escape) => Some(Outcome::Quit),
            (Question::DeleteTour(tour), Key::Char('y')) => Some(Outcome::DeleteTour(tour)),
            (Question::StopAgent, Key::Char('y')) => Some(Outcome::StopAgent),
            (Question::Abandon, Key::Char('y')) => Some(Outcome::SendDialogs { abandon: true }),
            _ => None,
        }
    }
}

/// Is how the middle column shows the selected file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Is the diff between the states before and after the iteration, with a few lines around
    /// each change.
    Diff,
    /// Is the same diff with the whole file around the changes.
    File,
}

/// Is what a key asks of the loop around the screen.
pub enum Outcome {
    /// Is nothing beyond what the screen did itself.
    Nothing,
    /// Is another iteration selected: its files are to be loaded.
    IterationChanged,
    /// Is another file selected, or the file is to be shown in another view: its lines are to be
    /// loaded.
    FileChanged,
    /// Is a message of the reviewer to be written; the dialogs are to be loaded anew then.
    Send(Send),
    /// Is the state of a dialog to be set; the dialogs are to be loaded anew then.
    SetState(DialogId, DialogState),
    /// Is a file of an iteration to be marked reviewed, or the mark taken off when `false`;
    /// the marks are to be loaded anew then.
    SetReviewed(IterationId, RelPath, bool),
    /// Is the window of sessions to be opened: the sessions are to be loaded for it.
    OpenSessions,
    /// Is a change of the sessions; the sessions are to be loaded anew then, and the
    /// iterations, when the active one changed.
    Sessions(Ask),
    /// Is another stop of a tour selected: its lines are to be loaded, and its tour noted as
    /// opened when it was not.
    StopChanged,
    /// Is a tour to be deleted; the tours are to be loaded anew then.
    DeleteTour(TourId),
    /// Is the dialogs that wait for the agent to be sent to it; when `abandon`, the iteration
    /// another agent left open is closed first.
    SendDialogs {
        /// Is whether the open iteration is to be closed.
        abandon: bool,
    },
    /// Is the agent gloss started to be stopped.
    StopAgent,
    /// Is the question of that agent to be answered with its choice of this index.
    AnswerAgent(usize),
    /// Is the reviewer leaving.
    Quit,
}

/// Is the state of the review screen.
pub struct Screen {
    /// Is the iterations and which of them are selected; over a range the files and the diff are
    /// of the whole of it.
    iterations: Iterations,
    /// Is the files of the selected iteration.
    files: Vec<ChangedFile>,
    /// Is how many lines each of `files` has added and removed, in the same order; `None` for a
    /// file without a diff.
    counts: Vec<Option<Count>>,
    /// Is the files of the selected iteration the reviewer marked reviewed.
    reviewed: Vec<RelPath>,
    /// Is the index of the selected file in `files`.
    selected_file: Option<usize>,
    /// Is the lines of the selected file, in the view of `view`, with the cursor on them.
    lines: Lines,
    /// Is how the selected file is shown; it stays when another file is selected.
    view: View,
    /// Is the dialogs on the diff of the selected iterations, and which of them is selected.
    dialogs: Dialogs,
    /// Is the dialog the agent holds: it took it in its turn and has not answered.
    taken: Option<DialogId>,
    /// Is whether the agent is in its turn: an iteration is open.
    working: bool,
    /// Is the dialogs that wait for the agent, as of the last look.
    waiting: Vec<DialogId>,
    /// Is what the agent gloss started itself is doing.
    service: Doing,
    /// Is the question of that agent whether it may do something.
    permission: Option<Permission>,
    /// Is the index of the selected choice in the window of that question; `None` while the
    /// window is closed. Only the reviewer opens it: a window that came by itself would take a
    /// key meant for something else as the answer.
    choosing: Option<usize>,
    /// Is how many rows of that question are scrolled away above its window.
    question_scroll: usize,
    /// Is the question that stands.
    question: Option<Question>,
    /// Is what the reviewer has to know about the agent; it stays until `Esc` or `a`.
    notice: Option<String>,
    /// Is how many times the screen looked at the database; the spinner of the working agent
    /// steps with it.
    looks: usize,
    /// Is how much the history holds, as of the last look.
    footprint: Option<Footprint>,
    /// Is the later version of gloss that is out, if any.
    later: Option<Version>,
    /// Is the tours of the active session.
    tours: Tours,
    /// Is the open window of sessions.
    sessions: Option<Window>,
    /// Is whether the help on the keys is shown; any key closes it.
    help: bool,
    /// Is the name of the active session; `None` for the session of the whole history.
    session_name: Option<String>,
    /// Is the lines the cursor goes to once the lines of their file are set; the lines of a
    /// stop do not take it, a walk through the tours keeps its own.
    jump: Option<Target>,
    /// Is what the column of messages shows.
    panel: Panel,
    /// Is the window of a dialog and the drafts; an open window takes every key.
    compose: Compose,
    /// Is the column that takes the keys.
    focus: Focus,
}

impl Screen {
    /// Returns the screen with nothing loaded yet; the iterations come with
    /// [`Screen::set_iterations`].
    pub fn new() -> Screen {
        Screen {
            iterations: Iterations::default(),
            files: Vec::new(),
            counts: Vec::new(),
            reviewed: Vec::new(),
            selected_file: None,
            lines: Lines::default(),
            view: View::Diff,
            dialogs: Dialogs::default(),
            taken: None,
            working: false,
            waiting: Vec::new(),
            service: Doing::Nothing,
            permission: None,
            choosing: None,
            question_scroll: 0,
            question: None,
            notice: None,
            looks: 0,
            footprint: None,
            later: None,
            tours: Tours::default(),
            sessions: None,
            help: false,
            session_name: None,
            jump: None,
            panel: Panel::Dialogs,
            compose: Compose::default(),
            focus: Focus::Iterations,
        }
    }

    /// Replaces the iterations with `iterations`, oldest first, and returns whether other
    /// iterations are selected now, as [`Iterations::set`] says.
    pub fn set_iterations(&mut self, iterations: Vec<ClosedIteration>) -> bool {
        self.iterations.set(iterations)
    }

    /// Returns the iterations and which of them are selected.
    pub fn iterations(&self) -> &Iterations {
        &self.iterations
    }

    /// Shows `files` as the files of the selected iteration, with one selected: the file of the
    /// selected edit, or of the lines the cursor goes to, or of the lines a walk through the
    /// tours goes back to, or else the first one. `counts` is how many lines each of them has
    /// added and removed, in the same order.
    pub fn set_files(&mut self, files: Vec<ChangedFile>, counts: Vec<Option<Count>>) {
        self.files = files;
        self.counts = counts;
        self.find_origin();
        let wanted = match &self.panel {
            Panel::Edits(_) => self
                .selected_edit()
                .and_then(|row| row.file)
                .map(|file| &file.path),
            Panel::Dialogs => self.jump.as_ref().map(|target| &target.file),
            Panel::Tours(walk) => walk.back().map(|target| &target.file),
        };
        let wanted = wanted.cloned();
        let found = wanted.and_then(|path| self.files.iter().position(|file| file.path == path));
        self.selected_file = found.or(if self.files.is_empty() { None } else { Some(0) });
    }

    /// Shows `files` as the files of the selected iteration the reviewer marked reviewed.
    pub fn set_reviewed(&mut self, files: Vec<RelPath>) {
        self.reviewed = files;
    }

    /// Tells whether the reviewer marked `file` of the selected iteration reviewed.
    pub fn is_reviewed(&self, file: &RelPath) -> bool {
        self.reviewed.contains(file)
    }

    /// Asks to switch the reviewed mark of the selected file; over a range of iterations there
    /// is no mark to switch.
    fn switch_reviewed(&self) -> Outcome {
        let (Some(iteration), Some(file)) = (self.iterations.selected(), self.selected_file())
        else {
            return Outcome::Nothing;
        };
        if self.iterations.over_range() {
            return Outcome::Nothing;
        }

        Outcome::SetReviewed(
            iteration.id,
            file.path.clone(),
            !self.is_reviewed(&file.path),
        )
    }

    /// Shows `lines` as the lines of the selected file, with the cursor on the first one, or on
    /// the lines of the dialog that asked for this file; over an edit, on the lines of its first
    /// message; over a stop, on its lines.
    pub fn set_lines(&mut self, lines: Lines) {
        self.lines = lines;
        let target = match self.panel {
            Panel::Tours(_) => self.selected_stop().map(|(_, stop)| stop_target(stop)),
            Panel::Dialogs | Panel::Edits(_) => self.jump.take(),
        };
        if let Some(target) = target {
            self.lines.go_to(&target);
        } else if let Some(first) = self.reply_lines().first().map(|(_, lines)| *lines.start()) {
            self.lines.put(first);
        }
        self.follow_cursor();
    }

    /// Takes `pieces`, the code of each shown line by kind, anew: more of it is known.
    pub fn set_pieces(&mut self, pieces: Vec<Vec<Piece>>) {
        self.lines.set_pieces(pieces);
    }

    /// Returns the iterations of the diff whose dialogs are to be loaded: of the diff the
    /// dialog whose edits are shown was started on, or else the selected ones.
    pub fn dialogs_of(&self) -> Option<Span> {
        match &self.panel {
            Panel::Edits(edits) => Some(edits.span()),
            Panel::Dialogs | Panel::Tours(_) => self.iterations.span(),
        }
    }

    /// Keeps `taken`, the dialog the agent holds.
    pub fn set_taken(&mut self, taken: Option<DialogId>) {
        self.taken = taken;
    }

    /// Returns the dialog the agent holds.
    pub fn taken(&self) -> Option<DialogId> {
        self.taken
    }

    /// Keeps whether the agent is in its turn, and counts one more look at the database.
    pub fn set_working(&mut self, working: bool) {
        self.working = working;
        self.looks = self.looks.wrapping_add(1);
    }

    /// Returns whether the agent is in its turn.
    pub fn working(&self) -> bool {
        self.working
    }

    /// Keeps `waiting`, the dialogs that wait for the agent.
    pub fn set_waiting(&mut self, waiting: Vec<DialogId>) {
        self.waiting = waiting;
    }

    /// Returns the dialogs that wait for the agent.
    pub fn waiting(&self) -> &[DialogId] {
        &self.waiting
    }

    /// Keeps what the agent gloss started is `doing` and its question `permission`; the window
    /// of another question closes. Whether to stop an agent that is done is no question.
    pub fn set_service(&mut self, doing: Doing, permission: Option<&Permission>) {
        self.service = doing;
        if doing == Doing::Nothing && self.question == Some(Question::StopAgent) {
            self.question = None;
        }
        if self.permission.as_ref() != permission {
            self.permission = permission.cloned();
            self.choosing = None;
        }
    }

    /// Returns what the agent gloss started is doing.
    pub fn service(&self) -> Doing {
        self.service
    }

    /// Returns the question of the agent gloss started, while it waits for the answer.
    pub fn permission(&self) -> Option<&Permission> {
        self.permission.as_ref()
    }

    /// Returns the question of the agent and the index of its selected choice, while its window
    /// is open.
    pub fn choosing(&self) -> Option<(&Permission, usize)> {
        Some((self.permission.as_ref()?, self.choosing?))
    }

    /// Returns how many rows of the agent's question are scrolled away above its window.
    pub fn question_scroll(&self) -> usize {
        self.question_scroll
    }

    /// Keeps the open window, the question of the agent or a dialog, from being scrolled further
    /// than `most` rows, where nothing more is out of sight: how many rows it takes is known once
    /// it is drawn.
    pub fn limit_scroll(&mut self, most: usize) {
        self.question_scroll = self.question_scroll.min(most);
        self.compose.limit_scroll(most);
    }

    /// Returns the question that stands.
    pub fn question(&self) -> Option<Question> {
        self.question
    }

    /// Tells the reviewer `notice`.
    pub fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    /// Puts the notice away: it is not true any more.
    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    /// Returns what the reviewer has to know about the agent, until they put it away.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Does what `a` means now: opens the question of the agent gloss started, or asks whether
    /// to stop it, or sends the dialogs when it is not in its turn.
    fn agent_key(&mut self) -> Outcome {
        self.notice = None;
        if let Some(permission) = &self.permission {
            self.choosing = Some(permission.offered);
            self.question_scroll = 0;
        } else if self.service != Doing::Nothing {
            self.question = Some(Question::StopAgent);
        } else {
            return Outcome::SendDialogs { abandon: false };
        }

        Outcome::Nothing
    }

    /// Asks whether to close the iteration another agent has open, and send the dialogs.
    pub fn ask_abandon(&mut self) {
        self.question = Some(Question::Abandon);
    }

    /// Applies `key` to the window of the agent's question: `j`/`k` and the arrows select an
    /// answer, `Enter` gives it, `Ctrl-D` and `Ctrl-U` scroll what is asked, `Esc` closes the
    /// window, and the agent waits on.
    fn handle_choosing(&mut self, key: Key) -> Outcome {
        let Some((permission, selected)) = self.choosing() else {
            return Outcome::Nothing;
        };
        let count = permission.choices.len();
        match command(key) {
            Key::Interrupt => return Outcome::Quit,
            Key::Down | Key::Char('j') => {
                self.choosing = Some(stepped(selected, 1, count, true));
            }
            Key::Up | Key::Char('k') => {
                self.choosing = Some(stepped(selected, 1, count, false));
            }
            Key::Enter => {
                self.choosing = None;
                return Outcome::AnswerAgent(selected);
            }
            Key::Ctrl('d') => self.question_scroll += WINDOW_PAGE,
            Key::Ctrl('u') => {
                self.question_scroll = self.question_scroll.saturating_sub(WINDOW_PAGE);
            }
            Key::Escape => self.choosing = None,
            _ => {}
        }

        Outcome::Nothing
    }

    /// Returns how many times the screen looked at the database.
    pub fn looks(&self) -> usize {
        self.looks
    }

    /// Keeps `footprint`, how much the history holds now.
    pub fn set_footprint(&mut self, footprint: Footprint) {
        self.footprint = Some(footprint);
    }

    /// Returns how much the history holds, as of the last look; `None` before the first.
    pub fn footprint(&self) -> Option<Footprint> {
        self.footprint
    }

    /// Keeps `later`, the later version of gloss that is out, if any.
    pub fn set_later(&mut self, later: Option<Version>) {
        self.later = later;
    }

    /// Returns the later version of gloss that is out, if any.
    pub fn later(&self) -> Option<Version> {
        self.later
    }

    /// Keeps `tours`, the tours of the active session, newest first; a walk through them keeps
    /// its stop as [`Tours::set`] says.
    pub fn set_tours(&mut self, tours: Vec<Tour>) {
        let walk = match &mut self.panel {
            Panel::Tours(walk) => Some(walk),
            Panel::Dialogs | Panel::Edits(_) => None,
        };
        self.tours.set(tours, walk);
    }

    /// Returns the tours.
    pub fn tours(&self) -> &Tours {
        &self.tours
    }

    /// Returns what the column of messages shows.
    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// Returns the walk through the tours, while the tours are shown.
    fn walk(&self) -> Option<&Walk> {
        match &self.panel {
            Panel::Tours(walk) => Some(walk),
            Panel::Dialogs | Panel::Edits(_) => None,
        }
    }

    /// Returns whether the tours are shown instead of the list of dialogs.
    fn touring(&self) -> bool {
        self.walk().is_some()
    }

    /// Returns the edits of a dialog, while they are shown.
    fn edits(&self) -> Option<&Edits> {
        match &self.panel {
            Panel::Edits(edits) => Some(edits),
            Panel::Dialogs | Panel::Tours(_) => None,
        }
    }

    /// Returns where the shown stop is, while the tours are shown and there is one: the row of
    /// its tour in the list and its index in the tour.
    pub fn stop_place(&self) -> Option<(usize, usize)> {
        let walk = self.walk()?;
        self.selected_stop()?;

        Some((
            self.tours.tour_row(walk)?,
            self.tours.stop_index(walk).unwrap_or(0),
        ))
    }

    /// Returns the selected stop with its tour, while the tours are shown.
    pub fn selected_stop(&self) -> Option<(&Tour, &Stop)> {
        self.tours.stop(self.walk()?)
    }

    /// Returns the tour of the selected stop when the reviewer has not opened it yet.
    pub fn unopened_tour(&self) -> Option<TourId> {
        self.tours.unopened_at(self.walk()?)
    }

    /// Shows the list of tours on the newest one; the lines the cursor was to go to wait until
    /// they close.
    fn open_tours(&mut self) -> Outcome {
        self.panel = Panel::Tours(self.tours.walk(self.jump.take()));
        self.lines.drop_selection();

        Outcome::StopChanged
    }

    /// Takes the walk into the selected tour, or out of the tour it is in when not `into`.
    fn enter_tour(&mut self, into: bool) -> Outcome {
        let Panel::Tours(walk) = &mut self.panel else {
            return Outcome::Nothing;
        };
        let moved = if into {
            self.tours.enter(walk)
        } else {
            self.tours.leave(walk)
        };
        if !moved {
            return Outcome::Nothing;
        }
        self.lines.drop_selection();

        Outcome::StopChanged
    }

    /// Returns whether the walk through the tours is in one of them.
    fn in_tour(&self) -> bool {
        self.walk()
            .is_some_and(|walk| self.tours.entered(walk).is_some())
    }

    /// Shows the list of dialogs again, and the lines of the selected file; the cursor goes to
    /// the lines the walk went back to.
    fn close_tours(&mut self) -> Outcome {
        if let Panel::Tours(walk) = std::mem::replace(&mut self.panel, Panel::Dialogs) {
            self.jump = walk.into_back();
        }

        Outcome::FileChanged
    }

    /// Shows `dialogs`, those on the diff of [`Screen::dialogs_of`].
    pub fn set_dialogs(&mut self, dialogs: Vec<Placed>) {
        self.dialogs.set(dialogs);
    }

    /// Returns the dialogs on the diff and which of them is selected.
    pub fn dialogs(&self) -> &Dialogs {
        &self.dialogs
    }

    /// Selects in the list the new dialog `dialog`, once its first message is written.
    pub fn dialog_started(&mut self, dialog: DialogId) {
        self.dialogs.select(dialog);
    }

    /// Applies `key` and returns what the loop has to do about it.
    ///
    /// The columns go in a ring, by `Tab` and `Shift-Tab` or by `l` and `h`; `1` to `4` focus
    /// the iterations, the files, the lines and the dialogs. The arrows and `j`/`k` move in the
    /// focused list or move the cursor in the lines of the file; `Ctrl-D` and `Ctrl-U` move the
    /// cursor a page down and up. What else a key means in a column, the function of the column
    /// says. While a window is open, it takes the keys.
    ///
    /// `t` goes back from the edits of a dialog to its iterations, file and lines, and so does
    /// every other way out of the edits but a step in the iterations or the files. `T` shows the
    /// list of tours instead of the dialogs, with the first stop of the selected one in the
    /// lines, and goes back from anywhere in the tours.
    ///
    /// `s` opens the window of sessions. `?` shows the help on the keys; any key closes it.
    ///
    /// `a` sends the dialogs that wait to the agent; while the agent gloss started works, it
    /// opens its question whether it may do something, or else asks whether to stop it. When
    /// another agent has its iteration open, the loop asks whether to close that one, as gloss
    /// cannot tell an agent at work from an interrupted one, and `y` does.
    ///
    /// `q` and `Esc` ask whether to leave, the same key again leaves; any other key drops the
    /// question and does what it does. `Ctrl-C` leaves always.
    ///
    /// A command typed on the Russian layout is the command of the same key on the Latin one.
    pub fn handle(&mut self, key: Key) -> Outcome {
        if self.compose.modal().is_some() {
            return self.handle_modal(key);
        }
        if self.sessions.is_some() {
            return self.handle_sessions(key);
        }
        if self.choosing().is_some() {
            return self.handle_choosing(key);
        }
        if self.help {
            self.help = false;
            return match key {
                Key::Interrupt => Outcome::Quit,
                _ => Outcome::Nothing,
            };
        }
        let key = command(key);

        let asked = self.question.take();
        if let Some(outcome) = asked.and_then(|question| question.answer(key)) {
            return outcome;
        }
        match key {
            Key::Interrupt => Outcome::Quit,
            Key::Escape => self.escape(),
            Key::Char('a') => self.agent_key(),
            // A stray key does not close the review: leaving takes the key twice.
            Key::Char('q') => {
                self.question = Some(Question::Leave(Quit::Q));
                Outcome::Nothing
            }
            Key::Char('s') => Outcome::OpenSessions,
            Key::Char('?') => {
                self.help = true;
                Outcome::Nothing
            }
            Key::Char(digit @ '1'..='4') => {
                self.focus = match digit {
                    '1' => Focus::Iterations,
                    '2' => Focus::Files,
                    '3' => Focus::Diff,
                    _ => Focus::Messages,
                };
                Outcome::Nothing
            }
            Key::Char('T') if self.touring() => self.close_tours(),
            Key::Char('T') => self.after_edits(|screen| {
                screen.focus = Focus::Messages;
                screen.open_tours()
            }),
            Key::Char('t') if self.edits().is_some() => self.close_edits(),
            Key::NextColumn | Key::Char('l') => {
                self.focus = match self.focus {
                    Focus::Iterations => Focus::Files,
                    Focus::Files => Focus::Diff,
                    Focus::Diff => Focus::Messages,
                    Focus::Messages => Focus::Iterations,
                };
                Outcome::Nothing
            }
            Key::PreviousColumn | Key::Char('h') => {
                self.focus = match self.focus {
                    Focus::Iterations => Focus::Messages,
                    Focus::Files => Focus::Iterations,
                    Focus::Diff => Focus::Files,
                    Focus::Messages => Focus::Diff,
                };
                Outcome::Nothing
            }
            Key::Down | Key::Char('j') => self.step(true),
            Key::Up | Key::Char('k') => self.step(false),
            key => match self.focus {
                Focus::Iterations => self.handle_iterations(key),
                Focus::Files => self.handle_files(key),
                Focus::Diff => self.handle_lines(key),
                Focus::Messages => self.handle_messages(key),
            },
        }
    }

    /// Does what `Esc` means now, one thing at a time: puts the notice away, drops the selected
    /// lines, goes back from the edits of a dialog, drops the range of iterations from their
    /// column, goes out of the tour to the list of tours and from the list to the dialogs; when
    /// there is nothing to go back from, asks whether to leave.
    fn escape(&mut self) -> Outcome {
        if self.notice.is_some() {
            self.notice = None;
            Outcome::Nothing
        } else if self.lines.selection().is_some() {
            self.lines.drop_selection();
            Outcome::Nothing
        } else if self.edits().is_some() {
            self.close_edits()
        } else if self.focus == Focus::Iterations && self.iterations.ranging() {
            self.drop_range()
        } else if self.in_tour() {
            self.enter_tour(false)
        } else if self.touring() {
            self.close_tours()
        } else {
            self.question = Some(Question::Leave(Quit::Escape));
            Outcome::Nothing
        }
    }

    /// Applies `key` in the iterations: `v` starts the selection of a range, which `j`/`k` widen
    /// then, or drops it.
    fn handle_iterations(&mut self, key: Key) -> Outcome {
        match key {
            Key::Char('v') => self.after_edits(|screen| {
                if screen.iterations.ranging() {
                    screen.drop_range()
                } else {
                    screen.iterations.start_range();
                    Outcome::Nothing
                }
            }),
            _ => Outcome::Nothing,
        }
    }

    /// Applies `key` in the files: a space marks the selected one reviewed or takes the mark
    /// off.
    fn handle_files(&self, key: Key) -> Outcome {
        match key {
            Key::Char(' ') => self.switch_reviewed(),
            _ => Outcome::Nothing,
        }
    }

    /// Applies `key` in the lines: `Ctrl-D` and `Ctrl-U` move the cursor a page, a space
    /// switches between the diff and the whole file, `v` starts a selection or drops it.
    ///
    /// `Enter` opens the window of the dialog under the cursor, or of a new one on the selected
    /// lines or the line under the cursor. Over an edit it opens the window of the dialog whose
    /// edits are shown, and the message is about those lines of the edit.
    fn handle_lines(&mut self, key: Key) -> Outcome {
        match key {
            Key::Ctrl('d') => self.move_cursor(PAGE, true),
            Key::Ctrl('u') => self.move_cursor(PAGE, false),
            // A tour is read only: no dialog is started or shown over its lines, and the lines
            // are the whole file.
            _ if self.touring() => {}
            Key::Char(' ') => return self.switch_view(),
            Key::Char('v') => self.lines.switch_selection(),
            Key::Enter if self.over_edit() => self.open_edits_dialog(true),
            Key::Enter => match self.dialog_under_cursor() {
                Some(dialog) if self.lines.selection().is_none() => {
                    self.dialogs.select(dialog);
                    self.open_selected_dialog();
                }
                _ => self.open_new_dialog(),
            },
            _ => {}
        }

        Outcome::Nothing
    }

    /// Applies `key` in the column of messages.
    ///
    /// In the list of dialogs `Enter` goes to the lines of the selected one and opens its window,
    /// `x` closes it or opens it again, `r` shows the closed ones or hides them, and `t` shows
    /// the edits of the selected one instead, with the lines of the selected edit alone. In the
    /// edits `Enter` opens the window of their dialog, and the message is about the file of the
    /// selected edit. In the tours `Enter` goes into the selected one, and `d` asks whether to
    /// delete it.
    fn handle_messages(&mut self, key: Key) -> Outcome {
        match (&self.panel, key) {
            (Panel::Dialogs, Key::Enter) => {
                self.open_selected_dialog();
                // The window shows the lines of the dialog out of those of the selected file.
                return self.show_selected_dialog();
            }
            (Panel::Dialogs, Key::Char('x')) => return self.switch_state(),
            (Panel::Dialogs, Key::Char('r')) => self.dialogs.switch_closed(),
            (Panel::Dialogs, Key::Char('t')) => return self.open_edits(),
            (Panel::Edits(_), Key::Enter) => self.open_edits_dialog(false),
            (Panel::Tours(_), Key::Enter) => return self.enter_tour(true),
            (Panel::Tours(walk), Key::Char('d')) => {
                let tour = self.tours.tour(walk);
                self.question = tour.map(|tour| Question::DeleteTour(tour.id));
            }
            _ => {}
        }

        Outcome::Nothing
    }

    /// Shows the edits of the selected dialog instead of the list of dialogs, on the origin.
    fn open_edits(&mut self) -> Outcome {
        let Some(Placed { dialog, .. }) = self.dialogs.selected() else {
            return Outcome::Nothing;
        };
        self.panel = Panel::Edits(Edits::new(dialog));
        self.find_origin();

        self.show_edit()
    }

    /// Applies `key` to the window of sessions: `j`/`k` and the arrows select, `Enter` makes the
    /// selected one active, or closes the window when it is active already, `n` starts a new one and `d` deletes the selected one after `y` to
    /// the question; `Esc` and `s` close the window. While a name is written, `Enter` creates
    /// the session and `Esc` drops the name.
    fn handle_sessions(&mut self, key: Key) -> Outcome {
        let Some(window) = self.sessions.as_mut() else {
            return Outcome::Nothing;
        };
        if matches!(key, Key::Interrupt) {
            return Outcome::Quit;
        }

        let ask = if window.confirming() {
            window.confirm(matches!(command(key), Key::Char('y')))
        } else if window.naming().is_some() {
            match key {
                Key::Enter => window.create(),
                Key::Escape => {
                    window.cancel();
                    None
                }
                Key::Backspace => {
                    window.erase();
                    None
                }
                Key::Char(c) => {
                    window.type_char(c);
                    None
                }
                _ => None,
            }
        } else {
            match command(key) {
                Key::Down | Key::Char('j') => {
                    window.step(true);
                    None
                }
                Key::Up | Key::Char('k') => {
                    window.step(false);
                    None
                }
                // The active session is chosen already: there is nothing to change.
                Key::Enter => match window.activate() {
                    Some(ask) => Some(ask),
                    None => {
                        self.sessions = None;
                        None
                    }
                },
                Key::Char('n') => {
                    window.start_naming();
                    None
                }
                Key::Char('d') => {
                    window.ask_delete();
                    None
                }
                Key::Escape | Key::Char('s') => {
                    self.sessions = None;
                    None
                }
                _ => None,
            }
        };

        ask.map_or(Outcome::Nothing, Outcome::Sessions)
    }

    /// Opens the window of sessions over `list`, or shows `list` in the open one.
    pub fn show_sessions(&mut self, list: Vec<Session>) {
        match self.sessions.as_mut() {
            Some(window) => window.set_list(list),
            None => self.sessions = Some(Window::new(list)),
        }
    }

    /// Returns the open window of sessions.
    pub fn sessions(&self) -> Option<&Window> {
        self.sessions.as_ref()
    }

    /// Returns whether the help on the keys is shown.
    pub fn help(&self) -> bool {
        self.help
    }

    /// Notes that another session became the active one: the window of sessions
    /// closes, and the edits of a dialog and the tours are no longer shown, they may be out
    /// of it.
    pub fn session_changed(&mut self) {
        self.sessions = None;
        self.panel = Panel::Dialogs;
    }

    /// Keeps `name`, the name of the active session; `None` for the session of the whole
    /// history.
    pub fn set_session_name(&mut self, name: Option<String>) {
        self.session_name = name;
    }

    /// Returns the name of the active session; `None` for the session of the whole history.
    pub fn session_name(&self) -> Option<&str> {
        self.session_name.as_deref()
    }

    /// Applies `key` to the open window: `Enter` sends the message and closes the window,
    /// `Shift-Enter` breaks the line, `Esc` closes the window and keeps what is written. The
    /// arrows scroll the messages by a row, `Ctrl-U` and `Ctrl-D` by more. `Tab` and `Shift-Tab`
    /// put a message the reviewer can still change into the input, and `Enter` saves it;
    /// emptied, it is deleted after `y` to the question, any other key goes back.
    fn handle_modal(&mut self, key: Key) -> Outcome {
        if self.modal().and_then(Modal::confirming).is_some() {
            return match key {
                Key::Interrupt => Outcome::Quit,
                key => self
                    .compose
                    .confirm(matches!(command(key), Key::Char('y')))
                    .map_or(Outcome::Nothing, Outcome::Send),
            };
        }

        match key {
            Key::Interrupt => return Outcome::Quit,
            // The window closes on sending: the agent answers in its next turn, not now.
            Key::Enter => return self.compose.send().map_or(Outcome::Nothing, Outcome::Send),
            Key::Escape => self.compose.close(),
            Key::NewLine => self.compose.type_char('\n'),
            Key::Backspace => self.compose.erase(),
            Key::Char(c) => self.compose.type_char(c),
            Key::Up => self.compose.scroll(1, true),
            Key::Down => self.compose.scroll(1, false),
            Key::Ctrl(c) => match latin(c) {
                'u' => self.compose.scroll(WINDOW_PAGE, true),
                'd' => self.compose.scroll(WINDOW_PAGE, false),
                _ => {}
            },
            Key::NextColumn => self.compose.pick(&self.modal_editable(), true),
            Key::PreviousColumn => self.compose.pick(&self.modal_editable(), false),
            // The message is written at its end only.
            Key::Left | Key::Right => {}
        }

        Outcome::Nothing
    }

    /// Opens the window of a new dialog on the selected lines, or on the line under the cursor;
    /// the ends are the first and the last of them a dialog can point to. Nothing opens when
    /// none can be pointed to, or when a shown dialog is on any of them: dialogs do not share
    /// lines.
    fn open_new_dialog(&mut self) {
        let Some(span) = self.iterations.span() else {
            return;
        };
        let Some(file) = self.selected_file().map(|file| file.path.clone()) else {
            return;
        };

        let range = self.lines.picked();
        let taken = self
            .shown_dialogs()
            .into_iter()
            .any(|(_, lines)| lines.start() <= range.end() && range.start() <= lines.end());
        if taken {
            return;
        }
        let Some(target) = self.lines.pointed(file) else {
            return;
        };

        self.lines.drop_selection();
        self.compose.open(None, span, target, None);
    }

    /// Opens the window of the selected dialog; a dialog carried into the selected iteration
    /// opens on its lines there.
    fn open_selected_dialog(&mut self) {
        let Some(placed) = self.dialogs.selected() else {
            return;
        };
        let about = match &placed.origin {
            Origin::Carried(carried) => Some(OnDiff {
                diff: DiffOf::Iteration(carried.iteration),
                lines: Some(carried.target.clone()),
            }),
            Origin::Own | Origin::Range => None,
        };
        let dialog = &placed.dialog.data;

        self.compose
            .open(Some(dialog.id), dialog.span(), placed.target.clone(), about);
    }

    /// Opens the window of the dialog whose edits are shown; the message is about the file of
    /// the selected edit, when one is selected, and with `lines` about the selected lines of
    /// it, or the lines of the messages under the cursor, or else the line under the cursor.
    fn open_edits_dialog(&mut self, lines: bool) {
        let about = self.selected_edit().and_then(|row| {
            let state = row.state?;
            let lines = match (lines, self.lines.selection()) {
                (false, _) => None,
                (true, None) => self
                    .reply_target_at(self.lines.cursor())
                    .or_else(|| self.lines.pointed(row.file?.path.clone())),
                (true, Some(_)) => self.lines.pointed(row.file?.path.clone()),
            };
            Some(OnDiff {
                diff: DiffOf::Edit(state),
                lines,
            })
        });
        self.lines.drop_selection();
        let Some(dialog) = self.edits_dialog() else {
            return;
        };
        let (id, span, target) = (
            dialog.data.id,
            dialog.data.span(),
            dialog.data.target.clone(),
        );

        self.compose.open(Some(id), span, target, about);
    }

    /// Asks to close the selected dialog, or to open it again when it is closed.
    fn switch_state(&self) -> Outcome {
        let Some(Placed { dialog, .. }) = self.dialogs.selected() else {
            return Outcome::Nothing;
        };
        let state = match dialog.data.state {
            DialogState::Open => DialogState::Closed,
            DialogState::Closed => DialogState::Open,
        };

        Outcome::SetState(dialog.data.id, state)
    }

    /// Returns the files of the selected iteration.
    pub fn files(&self) -> &[ChangedFile] {
        &self.files
    }

    /// Returns how many lines the file at `index` in [`Screen::files`] has added and removed;
    /// `None` for a file without a diff.
    pub fn count(&self, index: usize) -> Option<Count> {
        self.counts.get(index).copied().flatten()
    }

    /// Returns the selected file.
    pub fn selected_file(&self) -> Option<&ChangedFile> {
        self.selected_file.and_then(|index| self.files.get(index))
    }

    /// Returns the lines of the selected file with the cursor on them.
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// Returns how the selected file is shown.
    pub fn view(&self) -> View {
        self.view
    }

    /// Returns the open window of a dialog.
    pub fn modal(&self) -> Option<&Modal> {
        self.compose.modal()
    }

    /// Returns the shown lines the message of the open window is about; `None` when it is about
    /// no lines, or they are not among the shown ones.
    pub fn modal_lines(&self) -> Option<RangeInclusive<usize>> {
        let modal = self.modal()?;
        let dialog = modal.dialog().and_then(|dialog| self.dialogs.get(dialog));
        let target = match (modal.about(), dialog) {
            (Some(_), _) => modal.about_lines()?,
            (None, Some(placed)) => placed.place()?,
            (None, None) => modal.target(),
        };
        let shown = match self.selected_edit() {
            Some(row) => &row.file?.path,
            None => &self.selected_file()?.path,
        };
        if target.file != *shown {
            return None;
        }

        self.lines.locate(target)
    }

    /// Returns what the dialog of the open window holds, oldest first: its messages and the
    /// agent's edits the system closed without an answer. Empty for a new dialog.
    pub fn modal_feed(&self) -> Vec<Entry<'_>> {
        let Some(dialog) = self.modal_dialog() else {
            return Vec::new();
        };

        let mut feed: Vec<Entry> = dialog
            .messages
            .iter()
            .map(Entry::Message)
            .chain(dialog.unanswered.iter().map(Entry::Unanswered))
            .collect();
        feed.sort_by_key(|entry| match entry {
            Entry::Message(message) => message.created_ns,
            Entry::Unanswered(edit) => edit.created_ns,
        });

        feed
    }

    /// Returns the messages of the dialog of the open window the reviewer can still change,
    /// oldest first.
    fn modal_editable(&self) -> Vec<Editable> {
        let Some(dialog) = self.modal_dialog() else {
            return Vec::new();
        };

        dialog
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.editable)
            .map(|(index, message)| Editable {
                id: message.id,
                text: message.text.clone(),
                first: index == 0,
            })
            .collect()
    }

    /// Returns whether the agent holds the dialog of the open window: it took it in its turn
    /// and has not answered.
    pub fn modal_taken(&self) -> bool {
        let dialog = self.modal().and_then(Modal::dialog);

        dialog.is_some() && dialog == self.taken
    }

    /// Returns the dialog whose edits are shown.
    fn edits_dialog(&self) -> Option<&Dialog> {
        self.dialog(self.edits()?.dialog())
    }

    /// Returns the loaded dialog `id`.
    fn dialog(&self, id: DialogId) -> Option<&Dialog> {
        self.dialogs.get(id).map(|placed| &placed.dialog)
    }

    /// Returns the dialog of the open window; `None` for a new one.
    fn modal_dialog(&self) -> Option<&Dialog> {
        self.dialog(self.modal()?.dialog()?)
    }

    /// Returns the rows of the edits of the dialog whose edits are shown: the origin first, then
    /// the edits in the order they were made; none when they are not shown.
    pub fn edit_rows(&self) -> Vec<EditRow<'_>> {
        match (self.edits(), self.edits_dialog()) {
            (Some(edits), Some(dialog)) => edits.rows(dialog),
            _ => Vec::new(),
        }
    }

    /// Returns whether the lines shown are of an edit of the agent, not of the iteration.
    fn over_edit(&self) -> bool {
        self.selected_edit().is_some_and(|row| row.edit.is_some())
    }

    /// Moves the selection of the shown edits a row down when `down`, up otherwise, and shows
    /// the selected row.
    fn step_edits(&mut self, down: bool) -> Outcome {
        let Panel::Edits(edits) = &mut self.panel else {
            return Outcome::Nothing;
        };
        let Some(Placed { dialog, .. }) = self.dialogs.get(edits.dialog()) else {
            return Outcome::Nothing;
        };
        if !edits.step(dialog, down) {
            return Outcome::Nothing;
        }

        self.show_edit()
    }

    /// Finds the file of the origin of the shown edits, when the files are those of the diff the
    /// dialog was started on.
    fn find_origin(&mut self) {
        let span = self.iterations.span();
        if let Panel::Edits(edits) = &mut self.panel
            && span == Some(edits.span())
        {
            edits.find_origin(&self.files);
        }
    }

    /// Selects the iterations and the file of the selected row of the shown edits, and asks for
    /// what is to be loaded; on the origin the cursor goes to the lines of the dialog once they
    /// are set. An edit that changed no file leaves them as they are.
    fn show_edit(&mut self) -> Outcome {
        let Some(edits) = self.edits() else {
            return Outcome::Nothing;
        };
        let (jump, place) = if edits.on_origin() {
            // The dialogs are still those of the diff it was opened from: where the dialog is
            // there is not where it was started.
            let target = self.edits_dialog().map(|dialog| dialog.data.target.clone());
            (target, Some((edits.span(), edits.path().clone())))
        } else {
            let row = self.selected_edit();
            let place = row.and_then(|row| Some((row.span, row.file?.path.clone())));
            (None, place)
        };
        self.jump = jump;
        self.lines.drop_selection();

        let Some((span, path)) = place else {
            return Outcome::FileChanged;
        };
        let before = self.iterations.span();
        if !self.iterations.select(span) {
            return Outcome::FileChanged;
        }
        if self.iterations.span() != before {
            return Outcome::IterationChanged;
        }
        if let Some(file) = self.files.iter().position(|file| file.path == path) {
            self.selected_file = Some(file);
        }
        Outcome::FileChanged
    }

    /// Shows the list of dialogs again, with the iterations, the file and the lines of the
    /// dialog whose edits were shown selected.
    fn close_edits(&mut self) -> Outcome {
        let Some((dialog, span)) = self.edits().map(|edits| (edits.dialog(), edits.span())) else {
            return Outcome::Nothing;
        };
        self.panel = Panel::Dialogs;
        self.dialogs.select(dialog);
        self.jump = self.dialog(dialog).map(|shown| shown.data.target.clone());
        self.iterations.select(span);

        Outcome::IterationChanged
    }

    /// Leaves the edits of a dialog, when they are shown, as `Esc` does: back to its
    /// iterations, file and lines; then does `then`. The selected iterations are loaded anew
    /// when the edits were shown.
    fn after_edits(&mut self, then: impl FnOnce(&mut Screen) -> Outcome) -> Outcome {
        let left = self.edits().is_some();
        self.close_edits();
        let outcome = then(self);

        if left {
            Outcome::IterationChanged
        } else {
            outcome
        }
    }

    /// Drops the selection of a range of iterations: the last one stays selected.
    fn drop_range(&mut self) -> Outcome {
        if self.iterations.drop_range() {
            Outcome::IterationChanged
        } else {
            Outcome::Nothing
        }
    }

    /// Returns the selected row of the edits, whose lines are shown.
    pub fn selected_edit(&self) -> Option<EditRow<'_>> {
        self.edits()?.selected(self.edits_dialog()?)
    }

    /// Returns the file of an edit the message of the open window is about.
    pub fn modal_about(&self) -> Option<&EditedFile> {
        let modal = self.modal()?;
        let (dialog, DiffOf::Edit(state)) = (modal.dialog()?, modal.about()?) else {
            return None;
        };
        let dialog = self.dialog(dialog)?;

        dialog
            .messages
            .iter()
            .filter_map(|message| message.edit.as_ref())
            .chain(&dialog.unanswered)
            .flat_map(|edit| &edit.files)
            .find(|edited| edited.state == state)
    }

    /// Returns the lines of the selected dialog; `None` when it is on another file or its lines
    /// are not shown.
    /// Over an edit they are the lines of the messages under the cursor.
    pub fn selected_lines(&self) -> Option<RangeInclusive<usize>> {
        match self.panel {
            Panel::Tours(_) => return self.stop_lines(),
            Panel::Edits(_) if self.over_edit() => return self.reply_at(self.lines.cursor()),
            Panel::Dialogs | Panel::Edits(_) => {}
        }

        self.dialogs
            .selected()?
            .among(&self.selected_file()?.path, &self.lines)
    }

    /// Returns, for each shown line, the state of the shown dialogs on it: `None` when there is
    /// none, `Open` when any of them is open.
    ///
    /// Over an edit only the lines of the edit the messages of the dialog whose edits are shown
    /// point to are marked: the comments on this edit, not on the iteration the dialog was
    /// started in.
    pub fn marks(&self) -> Vec<Option<DialogState>> {
        let mut marks = vec![None; self.lines.list().len()];
        match self.panel {
            // Over a stop the bar is on its lines: no dialog is shown there.
            Panel::Tours(_) => {
                if let Some(marked) = self.stop_lines().and_then(|lines| marks.get_mut(lines)) {
                    marked.fill(Some(DialogState::Open));
                }
                return marks;
            }
            Panel::Edits(_) if self.over_edit() => {
                let Some(dialog) = self.edits_dialog() else {
                    return marks;
                };
                for (_, lines) in self.reply_lines() {
                    for mark in marks.get_mut(lines).into_iter().flatten() {
                        *mark = Some(dialog.data.state);
                    }
                }
                return marks;
            }
            Panel::Dialogs | Panel::Edits(_) => {}
        }

        for (placed, range) in self.shown_dialogs() {
            for mark in &mut marks[range] {
                if *mark != Some(DialogState::Open) {
                    *mark = Some(placed.dialog.data.state);
                }
            }
        }

        marks
    }

    /// Returns, over a file of an edit, the messages of the dialog whose edits are shown that
    /// point to lines of it, with those lines among the shown ones; oldest first.
    fn reply_lines(&self) -> Vec<(&Message, RangeInclusive<usize>)> {
        let Some(row) = self.selected_edit().filter(|row| row.edit.is_some()) else {
            return Vec::new();
        };

        row.replies
            .into_iter()
            .filter_map(|reply| Some((reply, self.lines.locate(reply.lines.as_ref()?)?)))
            .collect()
    }

    /// Returns, over an edit, the lines of the messages on line `line`: of the newest of them
    /// when several point to different lines.
    fn reply_at(&self, line: usize) -> Option<RangeInclusive<usize>> {
        self.reply_target_at(line)
            .and_then(|target| self.lines.locate(&target))
    }

    /// Returns, over an edit, what the messages on line `line` point to: of the newest of them
    /// when several point to different lines.
    fn reply_target_at(&self, line: usize) -> Option<Target> {
        self.reply_lines()
            .into_iter()
            .rev()
            .find(|(_, lines)| lines.contains(&line))
            .and_then(|(reply, _)| reply.lines.clone())
    }

    /// Returns the note of the selected stop and the shown line it stands above: the first of
    /// the lines the stop points to, or the first line of the file for a stop on the whole
    /// file. `None` when the stop has no note.
    pub fn stop_note(&self) -> Option<(usize, &str)> {
        let (_, stop) = self.selected_stop()?;
        let note = stop
            .note
            .as_deref()
            .filter(|note| !note.trim().is_empty())?;
        let at = self.stop_lines().map_or(0, |lines| *lines.start());

        Some((at, note))
    }

    /// Returns the shown lines the selected stop points to; `None` for a stop on the whole file.
    fn stop_lines(&self) -> Option<RangeInclusive<usize>> {
        let (_, stop) = self.selected_stop()?;
        stop.lines.as_ref()?;

        self.lines.locate(&stop_target(stop))
    }

    /// Returns the file whose lines have the dialogs on them; `None` over an edit and over a
    /// stop, where no dialog is shown.
    fn file_with_dialogs(&self) -> Option<&RelPath> {
        self.selected_file()
            .filter(|_| !self.over_edit() && !self.touring())
            .map(|file| &file.path)
    }

    /// Returns the listed dialogs whose lines are shown, with the lines they point to.
    fn shown_dialogs(&self) -> Vec<(&Placed, RangeInclusive<usize>)> {
        self.file_with_dialogs()
            .map_or_else(Vec::new, |file| self.dialogs.on(file, &self.lines))
    }

    /// Returns the dialog on the line under the cursor.
    fn dialog_under_cursor(&self) -> Option<DialogId> {
        self.dialogs
            .under_cursor(self.file_with_dialogs()?, &self.lines)
    }

    /// Selects the dialog on the line under the cursor, if there is one.
    fn follow_cursor(&mut self) {
        if let Some(dialog) = self.dialog_under_cursor() {
            self.dialogs.select(dialog);
        }
    }

    /// Returns the column that takes the keys.
    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// Moves the selection of the focused list one row down when `down`, up otherwise, or
    /// moves the cursor by a line; it stops at the ends. A dialog selected in the list shows
    /// its lines.
    fn step(&mut self, down: bool) -> Outcome {
        match self.focus {
            // Moving in the iterations or the files leaves the edits of a dialog and the tours.
            Focus::Iterations => {
                if !self.iterations.step(down) && matches!(self.panel, Panel::Dialogs) {
                    return Outcome::Nothing;
                }
                self.panel = Panel::Dialogs;
                Outcome::IterationChanged
            }
            Focus::Files => {
                let moved = moved(self.selected_file, self.files.len(), down);
                if moved == self.selected_file && matches!(self.panel, Panel::Dialogs) {
                    return Outcome::Nothing;
                }
                self.selected_file = moved;
                self.panel = Panel::Dialogs;
                Outcome::FileChanged
            }
            Focus::Messages if self.touring() => {
                let Panel::Tours(walk) = &mut self.panel else {
                    return Outcome::Nothing;
                };
                if !self.tours.step(walk, down) {
                    return Outcome::Nothing;
                }
                self.lines.drop_selection();
                Outcome::StopChanged
            }
            Focus::Diff => {
                self.move_cursor(1, down);
                Outcome::Nothing
            }
            Focus::Messages if self.edits().is_some() => self.step_edits(down),
            Focus::Messages => {
                if !self.dialogs.step(down) {
                    return Outcome::Nothing;
                }
                self.show_selected_dialog()
            }
        }
    }

    /// Puts the cursor on the first line of the selected dialog; when the dialog is on another
    /// file, selects that file and asks for its lines, and the cursor goes there once they are
    /// set.
    fn show_selected_dialog(&mut self) -> Outcome {
        let Some(target) = self.dialogs.selected().and_then(Placed::place).cloned() else {
            return Outcome::Nothing;
        };
        let Some(file) = self.files.iter().position(|file| file.path == target.file) else {
            return Outcome::Nothing;
        };

        if self.selected_file == Some(file) {
            self.lines.go_to(&target);
            Outcome::Nothing
        } else {
            self.selected_file = Some(file);
            self.jump = Some(target);
            Outcome::FileChanged
        }
    }

    /// Shows the selected file in the other view; the cursor stays on its line of the file, or
    /// goes to the nearest one the other view has.
    fn switch_view(&mut self) -> Outcome {
        self.view = match self.view {
            View::Diff => View::File,
            View::File => View::Diff,
        };

        let file = match self.panel {
            Panel::Edits(_) => self.selected_edit().and_then(|row| row.file),
            Panel::Dialogs | Panel::Tours(_) => self.selected_file(),
        };
        self.jump = match (file, self.lines.here()) {
            (Some(file), Some(line)) => Some(Target {
                file: file.path.clone(),
                first: line,
                last: line,
            }),
            _ => None,
        };

        Outcome::FileChanged
    }

    /// Moves the cursor by `lines` down when `down`, up otherwise; a dialog on the line it stops
    /// at is selected.
    fn move_cursor(&mut self, lines: usize, down: bool) {
        self.lines.step(lines, down);
        self.follow_cursor();
    }
}

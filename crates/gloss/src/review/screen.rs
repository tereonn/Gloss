//! What the review screen shows and where the reviewer is on it; keys and other actions move
//! around it. Which key is which action is in [`keys`](super::keys), how it is said in words in
//! [`words`](super::words).

use std::ops::{ControlFlow, RangeInclusive};
use std::time::SystemTime;

use super::compose::{Compose, Draft, Editable, Modal, Send};
use super::edits::{EditKey, EditRow, Edits};
use super::iterations::Iterations;
pub use super::keys::{HELP, HELP_NOTE, HelpRow, Works, command};
use super::lines::Lines;
use super::list::{moved, stepped};
use super::placed::{Dialogs, Origin, Placed};
use super::service::Doing;
use super::sessions::{Ask, Window};
use super::tours::{Tours, Walk, stop_target};
use crate::acp::Permission;
use crate::deps::storage::{
    AgentEdit, ChangedFile, ClosedIteration, Dialog, DialogId, DialogState, DiffOf, EditedFile,
    Footprint, IterationId, Message, MessageId, OnDiff, SeenMessage, Session, SessionId, Span,
    Stop, Tour, TourId,
};
use crate::diff::Count;
use crate::path::RelPath;
use crate::release::Version;
use crate::syntax::Piece;
use crate::target::Target;

/// Is how many lines `Ctrl-U` and `Ctrl-D` move the cursor.
const PAGE: usize = 20;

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

/// Is the correspondence of a dialog on the shown file, as the window of the program draws it
/// under its lines.
pub struct Thread<'a> {
    /// Is the dialog.
    pub placed: &'a Placed,
    /// Is its lines among the shown ones; `None` when they do not show it.
    pub lines: Option<RangeInclusive<usize>>,
    /// Is what it holds, oldest first: messages and the edits the system closed unanswered.
    pub feed: Vec<Entry<'a>>,
    /// Is the messages of the reviewer they can still change, oldest first.
    pub editable: Vec<MessageId>,
    /// Is the edits of the agent for it, in the order they were made.
    pub edits: Vec<ThreadEdit>,
    /// Is whether the agent holds it.
    pub taken: bool,
    /// Is whether it waits for the agent.
    pub waiting: bool,
}

/// Is an edit of the agent for a dialog, as its thread tells of it.
pub struct ThreadEdit {
    /// Is the answer that closed it; `None` when the system closed it.
    pub answer: Option<MessageId>,
    /// Is the iteration the changes are in.
    pub iteration: IterationId,
    /// Is its rows among the edits of the dialog, one for each file it changed.
    pub files: Vec<EditKey>,
}

/// Is where a key comes from: the window of the program has the input of a dialog under the
/// lines, and a key pressed beside it is not for it.
#[derive(Clone, Copy)]
pub enum From {
    /// Is the terminal.
    Terminal,
    /// Is the window of the program; `beside` when the key was pressed out of the input.
    Window {
        /// Is whether it was pressed out of the input of the open dialog.
        beside: bool,
    },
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

/// Is what the reviewer did to leave the review; done twice, it leaves.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quit {
    /// Is `q`.
    Q,
    /// Is `Esc`.
    Escape,
    /// Is closing the window of the program.
    Window,
}

/// Is a question asked before something is done. One key does it, as the question says; any
/// other drops the question and does what it always does.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Question {
    /// Is whether to leave the review: the key that asked, pressed again, leaves.
    Leave(Quit),
    /// Is whether to delete a tour; `y` does.
    DeleteTour(TourId),
    /// Is whether to stop the agent gloss started; `y` does.
    StopAgent,
    /// Is whether to close the iteration of another agent, which may have been interrupted, and
    /// send the dialogs; `y` does. It is known by when it was opened: while the question stands,
    /// it may be closed elsewhere and another one opened.
    Abandon(i128),
}

impl Question {
    /// Returns whether `key` says yes.
    pub(super) fn is_yes(self, key: Key) -> bool {
        match self {
            Question::Leave(Quit::Q) => matches!(key, Key::Char('q')),
            Question::Leave(Quit::Escape) => matches!(key, Key::Escape),
            Question::Leave(Quit::Window) => false,
            Question::DeleteTour(_) | Question::StopAgent | Question::Abandon(_) => {
                matches!(key, Key::Char('y'))
            }
        }
    }

    /// Returns what is to be done when the answer is yes.
    fn outcome(self) -> Outcome {
        match self {
            Question::Leave(_) => Outcome::Quit,
            Question::DeleteTour(tour) => Outcome::DeleteTour(tour),
            Question::StopAgent => Outcome::StopAgent,
            Question::Abandon(opened_ns) => Outcome::SendDialogs {
                abandon: Some(opened_ns),
            },
        }
    }
}

/// Is what the reviewer can do: what a key means, or a click. An action names what the reviewer
/// saw, not what is selected: by the time it is done the screen may show something else, and
/// then nothing happens.
pub enum Action {
    /// Is nothing; it drops the question that stands, as any action does.
    Nothing,
    /// Is leaving at once.
    QuitNow,
    /// Is the answer to a question: yes when `true`.
    Answer(Question, bool),
    /// Is asking whether to leave.
    AskQuit(Quit),
    /// Is putting away the notice with these words.
    DropNotice(String),
    /// Is closing every open window; what is written waits as a draft.
    PutAway,
    /// Is going back from whatever there is to go back from, one thing at a time.
    Back,
    /// Is the same, but with nothing to go back from it does not ask whether to leave: `Esc` in
    /// the window of the program. Not the button "Cancel" of an input: that sends `Esc`.
    CancelStay,
    /// Is selecting a dialog, as [`Action::SelectDialog`] does, and opening its window.
    Reply(DialogId),
    /// Is closing the window of a dialog and forgetting what is written in it.
    Discard,
    /// Is showing a row of the edits of a dialog.
    OpenEdit(DialogId, EditKey),
    /// Is opening the window a draft was written in.
    OpenDraft {
        /// Is the dialog of the draft; `None` for a new one.
        dialog: Option<DialogId>,
        /// Is the iterations of the diff of the draft.
        span: Span,
        /// Is the lines of the draft.
        target: Target,
    },
    /// Is what the button of the agent does now; the button it was when it was pressed, `None`
    /// for the key, which promises nothing.
    AskAgent(Option<AgentButton>),
    /// Is opening the window of sessions.
    OpenSessions,
    /// Is showing the help.
    OpenHelp,
    /// Is closing the help.
    CloseHelp,
    /// Is giving the keys to a column.
    Focus(Focus),
    /// Is giving the keys to the next column, or to the previous one when `false`.
    NextColumn(bool),
    /// Is a step down, or up when `false`, in the focused column or in the open window.
    Step(bool),
    /// Is moving the cursor a page down, or up when `false`.
    Page(bool),
    /// Is selecting one iteration.
    SelectIteration(IterationId),
    /// Is selecting the range up to an iteration.
    StretchRange(IterationId),
    /// Is starting a range of iterations, or dropping the started one.
    SwitchRange,
    /// Is dropping the range of iterations.
    DropRange,
    /// Is selecting a file.
    SelectFile(RelPath),
    /// Is marking a file reviewed, or taking the mark off when not `on`.
    SetReviewed {
        /// Is the iteration the file was seen in; `None` for the selected one.
        iteration: Option<IterationId>,
        /// Is the file.
        file: RelPath,
        /// Is whether to mark it.
        on: bool,
    },
    /// Is putting the cursor on a line; the selection goes.
    PutCursor(Place),
    /// Is selecting the lines up to a line.
    StretchSelection(Place),
    /// Is starting a selection of lines, or dropping it.
    SwitchSelection,
    /// Is showing the file in a view.
    SetView {
        /// Is the view.
        view: View,
        /// Is the version of the lines it was asked over; `None` for any.
        version: Option<u64>,
    },
    /// Is opening the window [`Screen::here`] tells of.
    OpenHere {
        /// Is the version of the lines it was asked over; `None` for any.
        version: Option<u64>,
        /// Is the line it was asked on; `None` for the selected ones.
        line: Option<usize>,
    },
    /// Is selecting a dialog in the list and showing its lines.
    SelectDialog(DialogId),
    /// Is opening the window of a dialog of the list.
    OpenDialog(DialogId),
    /// Is closing a dialog or opening it again.
    SetState(DialogId, DialogState),
    /// Is showing the closed dialogs in the list, or hiding them.
    ShowClosed(bool),
    /// Is showing the edits of a dialog.
    OpenEdits(DialogId),
    /// Is selecting a row of the shown edits.
    SelectEdit(EditKey),
    /// Is opening the window of the dialog of the shown edits, to write about the selected one.
    OpenEditsDialog,
    /// Is going back from the edits to the dialogs.
    CloseEdits,
    /// Is showing the list of tours.
    OpenTours,
    /// Is going back from the tours to the dialogs.
    CloseTours,
    /// Is selecting a tour in the list.
    SelectTour(TourId),
    /// Is going into a tour.
    EnterTour(TourId),
    /// Is selecting the stop at this index of the tour the walk is in.
    SelectStop(TourId, usize),
    /// Is asking whether to delete a tour.
    AskDeleteTour(TourId),
    /// Is a character written in the message.
    Type(char),
    /// Is removing the last character of the message.
    Erase,
    /// Is the whole text of the message.
    SetText {
        /// Is the number of the input it was written in.
        field: u64,
        /// Is the text.
        text: String,
    },
    /// Is sending the message.
    Send,
    /// Is closing the window of a dialog; an unsaved edit of a message is dropped.
    CloseDialog,
    /// Is taking another message of the reviewer to edit: an `earlier` one, or a later one.
    Pick {
        /// Is whether to take an earlier one.
        earlier: bool,
    },
    /// Is taking this message of the reviewer to edit; the window of its dialog opens for it.
    EditMessage(MessageId),
    /// Is asking whether to delete this message of the reviewer; the window of its dialog opens
    /// for it.
    AskDeleteMessage(MessageId),
    /// Is the answer whether to delete the message being edited.
    Confirm(bool),
    /// Is scrolling the messages of the window.
    ScrollMessages {
        /// Is by how many rows.
        rows: usize,
        /// Is whether to the older ones.
        up: bool,
    },
    /// Is selecting a session in the window.
    SelectSession(SessionId),
    /// Is making a session the active one.
    ActivateSession(SessionId),
    /// Is starting to write the name of a new session.
    StartNaming,
    /// Is a character written in the name.
    TypeName(char),
    /// Is removing the last character of the name.
    EraseName,
    /// Is the whole name.
    SetName(String),
    /// Is creating the session with the written name.
    CreateSession,
    /// Is not creating it.
    CancelNaming,
    /// Is asking whether to delete a session.
    AskDeleteSession(SessionId),
    /// Is the answer whether to delete the session.
    ConfirmSession(bool),
    /// Is closing the window of sessions.
    CloseSessions,
    /// Is selecting the answer to the agent at this index.
    Choose(usize),
    /// Is giving the selected answer to the agent.
    Give {
        /// Is the number of the question it is an answer to.
        asked: u64,
    },
    /// Is scrolling the question of the agent.
    ScrollQuestion {
        /// Is by how many rows.
        rows: usize,
        /// Is whether to its beginning.
        up: bool,
    },
    /// Is closing the window of that question; the agent waits on.
    PutOff,
}

/// Is a shown line: its index is true only while the version of the lines is the same.
#[derive(Clone, Copy)]
pub struct Place {
    /// Is the version of the lines, as [`Screen::lines_version`] gives it.
    pub version: u64,
    /// Is the index of the line.
    pub line: usize,
}

/// Is what [`Action::OpenHere`] opens on the selected lines or the line under the cursor.
#[derive(Clone)]
pub enum Here {
    /// Is nothing, and why.
    Nothing(Why),
    /// Is the window of a new dialog on these lines.
    New(Target),
    /// Is the window of the dialog on the line.
    Dialog(DialogId),
    /// Is the window of the dialog whose edits are shown, about these lines of the edit.
    Edit,
}

/// Is why no dialog can be opened on the lines.
#[derive(Clone, Copy)]
pub enum Why {
    /// Is that a tour is shown: it is read only.
    Tour,
    /// Is that a dialog is on some of them already: the first of those in the list.
    Taken(DialogId),
    /// Is that none of them is a line of the file.
    NoLine,
}

/// Is what the button of the agent does, and the key `a`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AgentButton {
    /// Is opening the question of the agent.
    Answer,
    /// Is asking whether to stop the agent.
    Stop,
    /// Is sending the dialogs that wait.
    Send,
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

/// Is what an action asks of what runs the screen.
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
    /// Is the dialogs that wait for the agent to be sent to it; with `abandon`, the iteration
    /// another agent left open is closed first.
    SendDialogs {
        /// Is when the iteration to be closed was opened; `None` when there is none to close.
        abandon: Option<i128>,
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
    /// Is how many times the lines were set: the index of a line is of one version of them.
    lines_version: u64,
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
    /// Is the number of that question: it grows when the agent asks another one or takes it
    /// back.
    asked: u64,
    /// Is the index of the selected choice in the window of that question; `None` while the
    /// window is closed. Only the reviewer opens it: a window that came by itself would take a
    /// key meant for something else as the answer.
    choosing: Option<usize>,
    /// Is how many rows of that question are scrolled away above its window.
    question_scroll: usize,
    /// Is the question that stands.
    question: Option<Question>,
    /// Is what the reviewer has to know: of the agent, of what was changed in another window, of
    /// what could not be done. It stays until the reviewer puts it away or asks something of the
    /// agent, until another one comes, or until it is not true any more.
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
    /// Is the iterations selected when the window of a dialog was opened: the window of the
    /// program puts it away when others are selected.
    opened_over: Option<Span>,
    /// Is the dialogs given to the agent gloss started and when; `None` while it is not in its
    /// turn. Only the window of the program reads it.
    given: Option<(Vec<DialogId>, SystemTime)>,
}

impl Default for Screen {
    fn default() -> Screen {
        Screen::new()
    }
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
            lines_version: 0,
            view: View::Diff,
            dialogs: Dialogs::default(),
            taken: None,
            working: false,
            waiting: Vec::new(),
            service: Doing::Nothing,
            permission: None,
            asked: 0,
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
            opened_over: None,
            given: None,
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
        self.selected_file = found.or(self.first_file());
    }

    /// Shows `files` as the files of the same iterations, which changed, with the `counts` of
    /// [`Screen::set_files`]. The selected file stays selected while it is there, otherwise the
    /// first one is; returns whether another file is selected now.
    pub fn refresh_files(&mut self, files: Vec<ChangedFile>, counts: Vec<Option<Count>>) -> bool {
        let was = self.selected_file().map(|file| file.path.clone());
        self.files = files;
        self.counts = counts;
        self.find_origin();
        self.selected_file = was
            .as_ref()
            .and_then(|was| self.files.iter().position(|file| file.path == *was))
            .or(self.first_file());

        self.selected_file().map(|file| &file.path) != was.as_ref()
    }

    /// Returns the index of the first file; `None` without files.
    fn first_file(&self) -> Option<usize> {
        (!self.files.is_empty()).then_some(0)
    }

    /// Shows `files` as the files of the selected iteration the reviewer marked reviewed.
    pub fn set_reviewed(&mut self, files: Vec<RelPath>) {
        self.reviewed = files;
    }

    /// Tells whether the reviewer marked `file` of the selected iteration reviewed.
    pub fn is_reviewed(&self, file: &RelPath) -> bool {
        self.reviewed.contains(file)
    }

    /// Asks to mark `file` of the selected iteration reviewed, or to take the mark off when not
    /// `on`. Nothing is marked over a range of iterations, when another iteration than `seen_in`
    /// is selected, or without such a file there.
    fn review(&self, seen_in: Option<IterationId>, file: RelPath, on: bool) -> Outcome {
        let Some(iteration) = self.iterations.selected().map(|iteration| iteration.id) else {
            return Outcome::Nothing;
        };
        if self.iterations.over_range()
            || seen_in.is_some_and(|seen_in| seen_in != iteration)
            || self.files.iter().all(|listed| listed.path != file)
        {
            return Outcome::Nothing;
        }

        Outcome::SetReviewed(iteration, file, on)
    }

    /// Returns the file whose lines are shown while the tours are not: of the selected edit, or
    /// else the selected one.
    fn shown_file(&self) -> Option<&RelPath> {
        let file = match self.panel {
            Panel::Edits(_) => self.selected_edit().and_then(|row| row.file),
            Panel::Dialogs | Panel::Tours(_) => self.selected_file(),
        };

        file.map(|file| &file.path)
    }

    /// Shows `lines` as the lines of the selected file, with the cursor on the first one, or on
    /// the lines of the dialog that asked for this file; over an edit, on the lines of its first
    /// message; over a stop, on its lines.
    pub fn set_lines(&mut self, lines: Lines) {
        self.lines = lines;
        self.lines_version += 1;
        let target = match self.panel {
            Panel::Tours(_) => self.selected_stop().map(|(_, stop)| stop_target(stop)),
            // The history of the file may be deleted since: in another one the lines mean nothing.
            Panel::Dialogs | Panel::Edits(_) => self
                .jump
                .take()
                .filter(|target| self.shown_file() == Some(&target.file)),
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
        self.count_look();
    }

    /// Counts one more look at the database, one that brought nothing new too: the sign of work
    /// turns with each.
    pub fn count_look(&mut self) {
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

    /// Keeps `given`, the dialogs given to the agent gloss started and when; `None` when its
    /// turn is over.
    pub fn set_given(&mut self, given: Option<(Vec<DialogId>, SystemTime)>) {
        self.given = given;
    }

    /// Returns the dialogs given to the agent gloss started and when, while it is in its turn.
    pub fn given(&self) -> Option<(&[DialogId], SystemTime)> {
        self.given
            .as_ref()
            .map(|(dialogs, when)| (dialogs.as_slice(), *when))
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
            self.asked += 1;
            self.choosing = None;
        }
    }

    /// Returns the number of the question of the agent gloss started: another one for another
    /// question.
    pub fn asked(&self) -> u64 {
        self.asked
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

    /// Returns what the reviewer has to know, while it is shown.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Returns whether the window offers `button` now: what `a` would do, or, while the agent
    /// asks, also stopping it: the pill answers then, and the button beside it stops.
    fn offers(&self, button: AgentButton) -> bool {
        let now = self.agent_button();
        button == now || (button == AgentButton::Stop && now == AgentButton::Answer)
    }

    /// Does what the button of the agent does now, or `button` of the window: opens the question
    /// of the agent gloss started, or asks whether to stop it, or sends the dialogs when it is
    /// not in its turn.
    fn ask_agent(&mut self, button: Option<AgentButton>) -> Outcome {
        self.notice = None;
        match button.unwrap_or_else(|| self.agent_button()) {
            AgentButton::Answer => {
                self.choosing = self.permission.as_ref().map(|asked| asked.offered);
                self.question_scroll = 0;
            }
            AgentButton::Stop => self.question = Some(Question::StopAgent),
            AgentButton::Send => return Outcome::SendDialogs { abandon: None },
        }

        Outcome::Nothing
    }

    /// Asks whether to close the iteration another agent has open since `opened_ns`, and send the
    /// dialogs.
    pub fn ask_abandon(&mut self, opened_ns: i128) {
        self.question = Some(Question::Abandon(opened_ns));
    }

    /// Does `action` in the window of the agent's question, where the answer at index `selected`
    /// is selected.
    fn act_choosing(&mut self, selected: usize, action: &Action) -> Outcome {
        let count = self
            .permission
            .as_ref()
            .map_or(0, |permission| permission.choices.len());
        match *action {
            Action::Step(down) => self.choosing = Some(stepped(selected, 1, count, down)),
            Action::Choose(choice) if choice < count => self.choosing = Some(choice),
            // The agent may have asked something else since: that is not answered.
            Action::Give { asked } if asked == self.asked => {
                self.choosing = None;
                return Outcome::AnswerAgent(selected);
            }
            Action::ScrollQuestion { rows, up: false } => self.question_scroll += rows,
            Action::ScrollQuestion { rows, up: true } => {
                self.question_scroll = self.question_scroll.saturating_sub(rows);
            }
            Action::PutOff => self.choosing = None,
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
    pub(super) fn touring(&self) -> bool {
        self.walk().is_some()
    }

    /// Returns the edits of a dialog, while they are shown.
    pub(super) fn edits(&self) -> Option<&Edits> {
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

    /// Moves the walk as `go` does, which returns whether it moved. When it did not and the stop
    /// was asked for by name, not by a step, as `again` says, the cursor goes back to its lines.
    fn walk_on(&mut self, again: bool, go: impl FnOnce(&Tours, &mut Walk) -> bool) -> Outcome {
        let Panel::Tours(walk) = &mut self.panel else {
            return Outcome::Nothing;
        };
        if go(&self.tours, walk) {
            self.lines.drop_selection();
            return Outcome::StopChanged;
        }
        if again && let Some(target) = self.selected_stop().map(|(_, stop)| stop_target(stop)) {
            self.lines.go_to(&target);
        }

        Outcome::Nothing
    }

    /// Returns whether the walk through the tours is in one of them.
    pub(super) fn in_tour(&self) -> bool {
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

    /// Shows `dialogs`, those on the diff of [`Screen::dialogs_of`]. Returns whether the files are
    /// to be loaded: the shown edit of the agent is gone from the history, and the origin is
    /// selected instead; or the dialog whose edits are shown is gone, and they are closed.
    pub fn set_dialogs(&mut self, dialogs: Vec<Placed>) -> bool {
        // Left open, the lines of the edit would pass for those of the iteration, and a new
        // dialog on them would be written with their numbers.
        let gone = self.edits().is_some_and(|edits| {
            let id = edits.dialog();
            dialogs.iter().all(|placed| placed.dialog.data.id != id)
        });
        if gone {
            // Before the dialogs are replaced: it goes back to the lines of the dialog.
            self.close_edits();
        }
        self.dialogs.set(dialogs);
        if gone {
            return true;
        }

        let Panel::Edits(edits) = &mut self.panel else {
            return false;
        };
        let Some(Placed { dialog, .. }) = self.dialogs.get(edits.dialog()) else {
            return false;
        };
        if !edits.keep(dialog) {
            return false;
        }
        self.show_edit();

        true
    }

    /// Returns the dialogs on the diff and which of them is selected.
    pub fn dialogs(&self) -> &Dialogs {
        &self.dialogs
    }

    /// Selects in the list the new dialog `dialog`, once its first message is written.
    pub fn dialog_started(&mut self, dialog: DialogId) {
        self.dialogs.select(dialog);
    }

    /// Applies `key` and returns what is to be done about it: does the action it means now.
    pub fn handle(&mut self, key: Key) -> Outcome {
        self.act(self.action(key, From::Terminal))
    }

    /// Applies `key`, pressed in the window of the program, and returns what is to be done
    /// about it; `beside` when it was pressed out of the input of the open dialog.
    pub fn handle_in_window(&mut self, key: Key, beside: bool) -> Outcome {
        self.act(self.action(key, From::Window { beside }))
    }

    /// Does `action` and returns what is to be done about it: the only place where what the
    /// reviewer does changes what is selected and where they are.
    ///
    /// The windows of sessions and of the agent's question and the help take their own actions
    /// only. That of a dialog takes its own and lets the others be done as if it was not there:
    /// the terminal brings no others while it is open, the window of the program does, where
    /// the input stands under the lines. It is put away once what it let be done took its lines
    /// out of sight.
    pub fn act(&mut self, action: Action) -> Outcome {
        match &action {
            Action::QuitNow => return Outcome::Quit,
            Action::Answer(question, yes) => return self.answer(*question, *yes),
            // The window of the program is closed over whatever is open.
            Action::AskQuit(quit @ Quit::Window) => {
                self.question = Some(Question::Leave(*quit));
                return Outcome::Nothing;
            }
            Action::DropNotice(words) => {
                // Another notice may have come since: it is not read yet.
                if self.notice.as_ref() == Some(words) {
                    self.notice = None;
                }
                return Outcome::Nothing;
            }
            // Typed before the window closed: the question that stands is not about it.
            Action::SetText { .. } if self.modal().is_none() => return Outcome::Nothing,
            Action::SetName(_) if self.sessions().and_then(Window::naming).is_none() => {
                return Outcome::Nothing;
            }
            // The agent ended its turn, say, while the button that stops it was being pressed:
            // the dialogs left are not sent anew.
            Action::AskAgent(Some(button)) if !self.offers(*button) => {
                return Outcome::Nothing;
            }
            Action::PutAway => {
                self.put_away();
                return Outcome::Nothing;
            }
            // The buttons above are in sight over the windows. The input of a dialog stays: in
            // the window of the program it stands under the lines and is in nobody's way.
            Action::AskAgent(_) | Action::OpenTours | Action::OpenHelp => {
                self.sessions = None;
                self.choosing = None;
                self.help = false;
            }
            _ => {}
        }

        if self.modal().is_none() {
            return self.act_past_dialog(action);
        }
        match self.act_modal(action) {
            ControlFlow::Break(outcome) => outcome,
            ControlFlow::Continue(action) => {
                let outcome = self.act_past_dialog(action);
                if self.modal().is_some() && !self.is_field_in_place() {
                    // What is written and an unsaved edit wait as a draft.
                    self.compose.put_away();
                }
                outcome
            }
        }
    }

    /// Does `action` that no window of a dialog took: in the other windows, or in the columns.
    fn act_past_dialog(&mut self, action: Action) -> Outcome {
        if self.sessions.is_some() {
            return self.act_sessions(action);
        }
        if let Some((_, selected)) = self.choosing() {
            return self.act_choosing(selected, &action);
        }
        if self.help {
            self.help = !matches!(action, Action::CloseHelp);
            return Outcome::Nothing;
        }

        self.question = None;
        self.act_in_columns(action)
    }

    /// Answers `question`: yes when `yes`. Nothing happens when another question stands.
    fn answer(&mut self, question: Question, yes: bool) -> Outcome {
        if self.question != Some(question) {
            return Outcome::Nothing;
        }
        self.question = None;

        if yes {
            question.outcome()
        } else {
            Outcome::Nothing
        }
    }

    /// Closes every open window; what is written in that of a dialog waits as a draft.
    fn put_away(&mut self) {
        self.compose.put_away();
        self.sessions = None;
        self.choosing = None;
        self.help = false;
    }

    /// Does `action` while no window is open.
    fn act_in_columns(&mut self, action: Action) -> Outcome {
        match action {
            Action::Back => return self.escape(true),
            Action::CancelStay => return self.escape(false),
            Action::AskAgent(button) => return self.ask_agent(button),
            // A stray key does not close the review: leaving takes the key twice.
            Action::AskQuit(quit) => self.question = Some(Question::Leave(quit)),
            // The input goes as a draft, as it does from "Files": there are two inputs, and the
            // picture of the window has one. In the terminal no window of a dialog is open here.
            Action::OpenSessions => {
                self.compose.put_away();
                return Outcome::OpenSessions;
            }
            Action::OpenHelp => self.help = true,
            Action::Focus(focus) => self.focus = focus,
            Action::NextColumn(true) => {
                self.focus = match self.focus {
                    Focus::Iterations => Focus::Files,
                    Focus::Files => Focus::Diff,
                    Focus::Diff => Focus::Messages,
                    Focus::Messages => Focus::Iterations,
                };
            }
            Action::NextColumn(false) => {
                self.focus = match self.focus {
                    Focus::Iterations => Focus::Messages,
                    Focus::Files => Focus::Iterations,
                    Focus::Diff => Focus::Files,
                    Focus::Messages => Focus::Diff,
                };
            }
            Action::Step(down) => return self.step(down),
            Action::Page(down) => self.move_cursor(PAGE, down),

            Action::SelectIteration(iteration) => {
                self.focus = Focus::Iterations;
                let span = self.iterations.span();
                let listed = self.iterations.select(Span::one(iteration));
                let same = self.iterations.span() == span && matches!(self.panel, Panel::Dialogs);
                if !listed || same {
                    return Outcome::Nothing;
                }
                self.panel = Panel::Dialogs;
                return Outcome::IterationChanged;
            }
            Action::StretchRange(iteration) => {
                self.focus = Focus::Iterations;
                if !self.iterations.stretch(iteration) {
                    return Outcome::Nothing;
                }
                self.panel = Panel::Dialogs;
                return Outcome::IterationChanged;
            }
            Action::SwitchRange => {
                return self.after_edits(|screen| {
                    if screen.iterations.ranging() {
                        screen.drop_range()
                    } else {
                        screen.iterations.start_range();
                        Outcome::Nothing
                    }
                });
            }
            Action::DropRange => return self.after_edits(Screen::drop_range),
            Action::SelectFile(path) => {
                self.focus = Focus::Files;
                let found = self.files.iter().position(|file| file.path == path);
                let same = found == self.selected_file && matches!(self.panel, Panel::Dialogs);
                if found.is_none() || same {
                    return Outcome::Nothing;
                }
                self.selected_file = found;
                self.panel = Panel::Dialogs;
                return Outcome::FileChanged;
            }
            Action::SetReviewed {
                iteration,
                file,
                on,
            } => return self.review(iteration, file, on),

            Action::PutCursor(place) => {
                self.focus = Focus::Diff;
                if self.is_shown(place) {
                    self.lines.drop_selection();
                    self.lines.put(place.line);
                    self.follow_cursor();
                }
            }
            Action::StretchSelection(place) => {
                self.focus = Focus::Diff;
                if self.is_shown(place) && !self.touring() {
                    if self.lines.selection().is_none() {
                        self.lines.switch_selection();
                    }
                    self.lines.put(place.line);
                    self.follow_cursor();
                }
            }
            // A tour is read only: no dialog is started or shown over its lines, and the lines
            // are the whole file.
            Action::SwitchSelection if !self.touring() => self.lines.switch_selection(),
            Action::SetView { view, version }
                if !self.touring() && view != self.view && self.is_current(version) =>
            {
                return self.show_in(view);
            }
            Action::OpenHere { version, line } if self.is_current(version) => {
                self.open_here(line);
            }

            action => return self.act_in_messages(action),
        }

        Outcome::Nothing
    }

    /// Does `action`, which is on the column of messages, while no window is open.
    fn act_in_messages(&mut self, action: Action) -> Outcome {
        match action {
            Action::SelectDialog(dialog) => {
                return self.select_dialog(dialog).unwrap_or(Outcome::Nothing);
            }
            Action::Reply(dialog) => {
                let Some(outcome) = self.select_dialog(dialog) else {
                    return Outcome::Nothing;
                };
                self.open_selected_dialog();
                return outcome;
            }
            Action::OpenDialog(dialog) => {
                if self.pick_dialog(dialog) {
                    self.open_selected_dialog();
                    // The window shows the lines of the dialog out of those of the selected file.
                    return self.show_selected_dialog();
                }
            }
            // The window of the program reopens a closed dialog from its thread, while the
            // closed ones are not listed.
            Action::SetState(dialog, state) if self.dialogs.get(dialog).is_some() => {
                return Outcome::SetState(dialog, state);
            }
            Action::ShowClosed(show) if show != self.dialogs.show_closed() => {
                self.dialogs.switch_closed();
            }
            Action::OpenEdits(dialog) => {
                self.focus = Focus::Messages;
                if !self.touring() && self.dialogs.is_listed(dialog) {
                    return self.after_edits(|screen| {
                        screen.dialogs.select(dialog);
                        screen.open_edits(None)
                    });
                }
            }
            Action::OpenEdit(dialog, row) => return self.open_edit(dialog, &row),
            Action::EditMessage(message) => {
                if let Some(editable) = self.open_for(message) {
                    self.compose.pick_message(&editable, message);
                }
            }
            Action::AskDeleteMessage(message) => {
                if let Some(editable) = self.open_for(message) {
                    self.compose.ask_delete_message(&editable, message);
                }
            }
            Action::OpenDraft {
                dialog,
                span,
                target,
            } => return self.open_draft(dialog, span, target),
            Action::SelectEdit(row) if self.edits().is_some() => {
                self.focus = Focus::Messages;
                return self.move_edits(|edits, dialog| edits.select(dialog, &row));
            }
            Action::OpenEditsDialog if self.edits().is_some() => self.open_edits_dialog(false),
            Action::CloseEdits => return self.close_edits(),

            Action::OpenTours if self.touring() => {
                self.focus = Focus::Messages;
                return self.walk_on(false, Tours::leave);
            }
            Action::OpenTours => {
                return self.after_edits(|screen| {
                    screen.focus = Focus::Messages;
                    screen.open_tours()
                });
            }
            Action::CloseTours if self.touring() => return self.close_tours(),
            Action::SelectTour(tour) if self.touring() => {
                self.focus = Focus::Messages;
                return self.walk_on(true, |tours, walk| tours.select(walk, tour));
            }
            Action::EnterTour(tour) if self.touring() => {
                self.focus = Focus::Messages;
                return self.walk_on(false, |tours, walk| {
                    if tours.get(tour).is_none() {
                        return false;
                    }
                    let selected = tours.select(walk, tour);
                    tours.enter(walk) || selected
                });
            }
            Action::SelectStop(tour, stop) if self.touring() => {
                self.focus = Focus::Messages;
                return self.walk_on(true, |tours, walk| tours.go_to_stop(walk, tour, stop));
            }
            Action::AskDeleteTour(tour) if self.tours.get(tour).is_some() => {
                self.question = Some(Question::DeleteTour(tour));
            }
            _ => {}
        }

        Outcome::Nothing
    }

    /// Does what `Esc` means now, one thing at a time: puts the notice away, drops the selected
    /// lines, goes back from the edits of a dialog, drops the range of iterations from their
    /// column, goes out of the tour to the list of tours and from the list to the dialogs; when
    /// there is nothing to go back from, asks whether to leave when `ask`.
    fn escape(&mut self, ask: bool) -> Outcome {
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
            self.walk_on(false, Tours::leave)
        } else if self.touring() {
            self.close_tours()
        } else {
            if ask {
                self.question = Some(Question::Leave(Quit::Escape));
            }
            Outcome::Nothing
        }
    }

    /// Returns whether `version` is that of the shown lines, or none.
    fn is_current(&self, version: Option<u64>) -> bool {
        version.is_none_or(|version| version == self.lines_version)
    }

    /// Returns whether `place` is a line that is still shown.
    fn is_shown(&self, place: Place) -> bool {
        self.is_current(Some(place.version)) && place.line < self.lines.list().len()
    }

    /// Gives the keys to the column of messages and selects `dialog` in the list of dialogs;
    /// returns whether it is there and the list is shown.
    fn pick_dialog(&mut self, dialog: DialogId) -> bool {
        self.focus = Focus::Messages;
        if !matches!(self.panel, Panel::Dialogs) || !self.dialogs.is_listed(dialog) {
            return false;
        }
        self.dialogs.select(dialog);

        true
    }

    /// Gives the keys to the column of messages, selects `dialog` in the list of dialogs and
    /// shows its lines; the selected lines go, a click does not stretch them, and the edits of a
    /// dialog close. Returns what is to be loaded; `None` when the dialog is not listed or the
    /// tours are shown.
    fn select_dialog(&mut self, dialog: DialogId) -> Option<Outcome> {
        self.focus = Focus::Messages;
        if self.touring() || !self.dialogs.is_listed(dialog) {
            return None;
        }
        self.lines.drop_selection();
        // The list of dialogs is in sight over the edits in the window of the program.
        if self.edits().is_some() {
            self.close_edits();
            self.dialogs.select(dialog);
            self.jump = self.dialogs.selected().and_then(Placed::place).cloned();
            return Some(Outcome::IterationChanged);
        }
        self.dialogs.select(dialog);

        Some(self.show_selected_dialog())
    }

    /// Shows the row `row` of the edits of `dialog`, opening them first when another dialog's
    /// or none are shown.
    fn open_edit(&mut self, dialog: DialogId, row: &EditKey) -> Outcome {
        self.focus = Focus::Messages;
        if self.edits().is_some_and(|edits| edits.dialog() == dialog) {
            return self.move_edits(|edits, shown| edits.select(shown, row));
        }
        if self.touring() || !self.dialogs.is_listed(dialog) {
            return Outcome::Nothing;
        }

        self.after_edits(|screen| {
            screen.dialogs.select(dialog);
            screen.open_edits(Some(row))
        })
    }

    /// Opens the window of the dialog that holds `message`, unless it is open on it already,
    /// without touching what is selected; over the edits of that dialog it is about the
    /// selected one. Returns the messages of the dialog the reviewer can still change; `None`
    /// when no dialog holds it.
    fn open_for(&mut self, message: MessageId) -> Option<Vec<Editable>> {
        let placed = self.dialogs.holding(message)?;
        let id = placed.dialog.data.id;
        if self.modal().and_then(Modal::dialog) != Some(id) {
            if self.edits().is_some_and(|edits| edits.dialog() == id) {
                self.open_edits_dialog(false);
            } else {
                let (dialog, span, target, about) = window_of(placed);
                self.open_window(Some(dialog), span, target, about);
            }
        }

        Some(self.modal_editable())
    }

    /// Opens the window the draft of `dialog`, or of a new dialog on `target` of the diff of
    /// `span`, was written in; a new one opens on its file, which is selected for it.
    fn open_draft(&mut self, dialog: Option<DialogId>, span: Span, target: Target) -> Outcome {
        let found = self.drafts().into_iter().any(|(draft, _)| {
            draft.dialog() == dialog && draft.span() == span && *draft.target() == target
        });
        if !found {
            return Outcome::Nothing;
        }
        if let Some(dialog) = dialog {
            let Some(outcome) = self.select_dialog(dialog) else {
                return Outcome::Nothing;
            };
            self.open_selected_dialog();
            return outcome;
        }

        self.focus = Focus::Files;
        let Some(found) = self.files.iter().position(|file| file.path == target.file) else {
            return Outcome::Nothing;
        };
        let outcome = if Some(found) == self.selected_file && matches!(self.panel, Panel::Dialogs) {
            self.lines.go_to(&target);
            Outcome::Nothing
        } else {
            self.selected_file = Some(found);
            self.panel = Panel::Dialogs;
            self.jump = Some(target.clone());
            Outcome::FileChanged
        };
        self.open_window(None, span, target, None);

        outcome
    }

    /// Opens the window of `dialog`, or of a new dialog when `None`, on `target` of the diff of
    /// `span`, about `about`. One open on the same place stays as it is; one open elsewhere is
    /// put away first: one input at a time, and what is written there waits as a draft.
    fn open_window(
        &mut self,
        dialog: Option<DialogId>,
        span: Span,
        target: Target,
        about: Option<OnDiff>,
    ) {
        if let Some(modal) = self.modal()
            && modal.dialog() == dialog
            && modal.about() == about.as_ref().map(|about| about.diff)
            && modal.about_lines() == about.as_ref().and_then(|about| about.lines.as_ref())
            && (dialog.is_some() || (modal.span() == span && *modal.target() == target))
        {
            return;
        }
        self.compose.put_away();
        self.opened_over = self.iterations.span();

        self.compose.open(dialog, span, target, about);
    }

    /// Returns whether the lines of the open window of a dialog are still shown, so that the
    /// window of the program can keep it under them: not over the tours, over the edits only
    /// when it is about the selected one or, at their beginning, on the lines of the place of
    /// the dialog shown there; over the dialogs only when the iterations it was
    /// opened over are selected and its file is shown or about to be. The view and the cursor
    /// do not count: its lines are the same.
    fn is_field_in_place(&self) -> bool {
        let Some(modal) = self.modal() else {
            return true;
        };
        match &self.panel {
            Panel::Tours(_) => false,
            Panel::Edits(edits) => {
                let row = self.selected_edit();
                let about = row.as_ref().and_then(|row| row.state).map(DiffOf::Edit);
                let own = modal.dialog() == Some(edits.dialog()) && modal.about() == about;
                // The beginning shows the place of the dialog: an input on its lines is in place
                // while they are shown.
                let on_place = row.is_some_and(|row| {
                    row.key == EditKey::Origin
                        && modal.about().is_none()
                        && modal.span() == row.span
                        && modal.target().file == *edits.path()
                });
                own || on_place
            }
            Panel::Dialogs => {
                let file = match &self.jump {
                    Some(jump) => Some(&jump.file),
                    None => self.selected_file().map(|file| &file.path),
                };
                self.opened_over == self.iterations.span() && file == Some(&modal.target().file)
            }
        }
    }

    /// Returns what [`Action::OpenHere`] opens now: the window of the dialog under the cursor, or
    /// of a new one on the selected lines or the line under the cursor: dialogs do not share
    /// lines. Over an edit it is the window of the dialog whose edits are shown, and the message
    /// is about those lines of the edit.
    pub fn here(&self) -> Here {
        if self.touring() {
            return Here::Nothing(Why::Tour);
        }
        if self.over_edit() {
            return Here::Edit;
        }
        if let Some(dialog) = self.dialog_under_cursor()
            && self.lines.selection().is_none()
        {
            return Here::Dialog(dialog);
        }
        let Some(file) = self.selected_file() else {
            return Here::Nothing(Why::NoLine);
        };
        let range = self.lines.picked();
        let taken = self
            .shown_dialogs()
            .into_iter()
            .find(|(_, lines)| lines.start() <= range.end() && range.start() <= lines.end());
        if let Some((placed, _)) = taken {
            return Here::Nothing(Why::Taken(placed.dialog.data.id));
        }

        match self.lines.pointed(file.path.clone()) {
            Some(target) => Here::New(target),
            None => Here::Nothing(Why::NoLine),
        }
    }

    /// Opens the window [`Screen::here`] tells of. `line` is the line it was asked on: a line
    /// out of the selected ones takes the cursor first, one that is not shown opens nothing.
    fn open_here(&mut self, line: Option<usize>) {
        if let Some(line) = line {
            if line >= self.lines.list().len() {
                return;
            }
            if !self.lines.picked().contains(&line) {
                self.lines.drop_selection();
                self.lines.put(line);
                self.follow_cursor();
            }
        }

        match self.here() {
            Here::Nothing(_) => {}
            Here::Edit => self.open_edits_dialog(true),
            Here::Dialog(dialog) => {
                self.dialogs.select(dialog);
                self.open_selected_dialog();
            }
            Here::New(target) => self.open_new_dialog(target),
        }
    }

    /// Shows the edits of the selected dialog instead of the list of dialogs, on `row`, or on
    /// the origin when `None` or there is no such row.
    fn open_edits(&mut self, row: Option<&EditKey>) -> Outcome {
        let Some(Placed { dialog, .. }) = self.dialogs.selected() else {
            return Outcome::Nothing;
        };
        let mut edits = Edits::new(dialog);
        if let Some(row) = row {
            edits.select(dialog, row);
        }
        self.panel = Panel::Edits(edits);
        self.find_origin();

        self.show_edit()
    }

    /// Does `action` in the window of sessions.
    fn act_sessions(&mut self, action: Action) -> Outcome {
        let Some(window) = self.sessions.as_mut() else {
            return Outcome::Nothing;
        };
        let ask = match action {
            Action::Step(down) => {
                window.step(down);
                None
            }
            Action::SelectSession(session) => {
                window.select(session);
                None
            }
            Action::ActivateSession(session) if window.select(session) => {
                let ask = window.activate();
                // The active session is chosen already: there is nothing to change.
                if ask.is_none() {
                    self.sessions = None;
                }
                ask
            }
            Action::StartNaming => {
                window.start_naming();
                None
            }
            Action::CancelNaming => {
                window.cancel();
                None
            }
            Action::TypeName(c) => {
                window.type_char(c);
                None
            }
            Action::EraseName => {
                window.erase();
                None
            }
            Action::SetName(name) => {
                window.set_name(name);
                None
            }
            Action::CreateSession => window.create(),
            Action::AskDeleteSession(session) => {
                if window.select(session) {
                    window.ask_delete();
                }
                None
            }
            Action::ConfirmSession(yes) => window.confirm(yes),
            Action::CloseSessions => {
                self.sessions = None;
                None
            }
            _ => None,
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

    /// Notes that another session became the active one: the window of sessions and that of a
    /// dialog close, what is written waits as a draft, and the edits of a dialog and the tours
    /// are no longer shown, they may be out of it. The question that stands is dropped, unless it
    /// is whether to leave: it was about the other session.
    pub fn session_changed(&mut self) {
        self.compose.put_away();
        self.sessions = None;
        self.panel = Panel::Dialogs;
        if !matches!(self.question, Some(Question::Leave(_))) {
            self.question = None;
        }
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

    /// Does `action` in the window of a dialog, when it is an action of the window; any other is
    /// given back, to be done as if the window was not there.
    fn act_modal(&mut self, action: Action) -> ControlFlow<Outcome, Action> {
        match action {
            Action::Type(c) => self.compose.type_char(c),
            Action::Erase => self.compose.erase(),
            Action::SetText { field, text } => self.compose.set_text(field, text),
            // The window closes on sending: the agent answers in its next turn, not now.
            Action::Send => {
                return ControlFlow::Break(
                    self.compose.send().map_or(Outcome::Nothing, Outcome::Send),
                );
            }
            Action::CloseDialog => self.compose.close(),
            Action::Discard => self.compose.discard(),
            Action::Pick { earlier } => self.compose.pick(&self.modal_editable(), earlier),
            Action::Confirm(yes) => {
                let send = self.compose.confirm(yes);
                return ControlFlow::Break(send.map_or(Outcome::Nothing, Outcome::Send));
            }
            Action::ScrollMessages { rows, up } => self.compose.scroll(rows, up),
            Action::SetState(dialog, state)
                if self.modal().and_then(Modal::dialog) == Some(dialog) =>
            {
                // A closed dialog is settled: there is nothing more to read in its window.
                if state == DialogState::Closed {
                    self.compose.put_away();
                }
                return ControlFlow::Break(Outcome::SetState(dialog, state));
            }
            Action::Nothing => {}
            action => return ControlFlow::Continue(action),
        }

        ControlFlow::Break(Outcome::Nothing)
    }

    /// Opens again the window the last message or deletion was sent from, with what was written
    /// there: it could not be written.
    pub fn restore_unsent(&mut self) {
        self.compose.restore();
    }

    /// Returns how many messages of the reviewer are lost when they leave now.
    pub fn unsent(&self) -> usize {
        self.compose.unsent()
    }

    /// Opens the window of a new dialog on `target`, lines of the selected file.
    fn open_new_dialog(&mut self, target: Target) {
        // A file is selected, so iterations are too.
        let Some(span) = self.iterations.span() else {
            return;
        };

        self.lines.drop_selection();
        self.open_window(None, span, target, None);
    }

    /// Opens the window of the selected dialog; a dialog carried into the selected iteration
    /// opens on its lines there.
    fn open_selected_dialog(&mut self) {
        let Some(placed) = self.dialogs.selected() else {
            return;
        };
        let (dialog, span, target, about) = window_of(placed);

        self.open_window(Some(dialog), span, target, about);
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

        self.open_window(Some(id), span, target, about);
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

    /// Returns the version of the lines: another one each time they are set anew.
    pub fn lines_version(&self) -> u64 {
        self.lines_version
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
        self.modal_dialog().map_or_else(Vec::new, feed_of)
    }

    /// Returns the messages of the dialog of the open window the reviewer can still change,
    /// oldest first.
    fn modal_editable(&self) -> Vec<Editable> {
        self.modal_dialog().map_or_else(Vec::new, editable_of)
    }

    /// Returns the correspondence of each dialog of the shown file, for the window of the
    /// program to draw it under the lines: all of them, closed ones too, in the order of the
    /// list; over the edits of a dialog only that one, without lines; none over the tours.
    pub fn threads(&self) -> Vec<Thread<'_>> {
        let Some(file) = self.selected_file() else {
            return Vec::new();
        };
        let placed = match &self.panel {
            Panel::Tours(_) => return Vec::new(),
            // The lines of the dialog are not in the diff of an edit.
            Panel::Edits(edits) => self
                .dialogs
                .get(edits.dialog())
                .map(|placed| (placed, None))
                .into_iter()
                .collect(),
            Panel::Dialogs => self.dialogs.all_on(&file.path, &self.lines),
        };

        placed
            .into_iter()
            .map(|(placed, lines)| {
                let dialog = &placed.dialog;
                let id = dialog.data.id;
                Thread {
                    placed,
                    lines,
                    feed: feed_of(dialog),
                    editable: editable_of(dialog)
                        .into_iter()
                        .map(|of| of.message.id)
                        .collect(),
                    edits: thread_edits(dialog),
                    taken: self.taken == Some(id),
                    waiting: self.waiting.contains(&id),
                }
            })
            .collect()
    }

    /// Returns the drafts of the selected iterations, in the order they were kept: of new
    /// dialogs on them, and of dialogs on their diff. A new one on the shown file comes with its
    /// lines among the shown ones; the others come without: the draft of a reply is in sight on
    /// the thread of its dialog.
    pub fn drafts(&self) -> Vec<(&Draft, Option<RangeInclusive<usize>>)> {
        let shown = self.file_with_dialogs();

        self.compose
            .drafts()
            .into_iter()
            .filter(|draft| match draft.dialog() {
                None => Some(draft.span()) == self.iterations.span(),
                Some(dialog) => self.dialogs.get(dialog).is_some(),
            })
            .map(|draft| {
                let here = draft.dialog().is_none() && shown == Some(&draft.target().file);
                let lines = here.then(|| self.lines.locate(draft.target())).flatten();
                (draft, lines)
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
    pub(super) fn edit_rows(&self) -> Vec<EditRow<'_>> {
        match (self.edits(), self.edits_dialog()) {
            (Some(edits), Some(dialog)) => edits.rows(dialog),
            _ => Vec::new(),
        }
    }

    /// Returns whether the lines shown are of an edit of the agent, not of the iteration.
    fn over_edit(&self) -> bool {
        self.selected_edit().is_some_and(|row| row.edit.is_some())
    }

    /// Moves the selection of the shown edits as `go` does, which gets their dialog and returns
    /// whether it moved, and shows the selected row.
    fn move_edits(&mut self, go: impl FnOnce(&mut Edits, &Dialog) -> bool) -> Outcome {
        let Panel::Edits(edits) = &mut self.panel else {
            return Outcome::Nothing;
        };
        let Some(Placed { dialog, .. }) = self.dialogs.get(edits.dialog()) else {
            return Outcome::Nothing;
        };
        if !go(edits, dialog) {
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

        self.dialog(dialog)?.edited_file(state)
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
                self.walk_on(false, |tours, walk| tours.step(walk, down))
            }
            Focus::Diff => {
                self.move_cursor(1, down);
                Outcome::Nothing
            }
            Focus::Messages if self.edits().is_some() => {
                self.move_edits(|edits, dialog| edits.step(dialog, down))
            }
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

    /// Shows the selected file in `view`, the other one; the cursor stays on its line of the
    /// file, or goes to the nearest one that view has.
    fn show_in(&mut self, view: View) -> Outcome {
        self.view = view;

        self.jump = match (self.shown_file(), self.lines.here()) {
            (Some(file), Some(line)) => Some(Target {
                file: file.clone(),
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

/// Returns where the window of `placed` opens: its dialog, the iterations and lines it was
/// started on, and for a dialog carried into the selected iteration its lines there.
fn window_of(placed: &Placed) -> (DialogId, Span, Target, Option<OnDiff>) {
    let about = match &placed.origin {
        Origin::Carried(carried) => Some(OnDiff {
            diff: DiffOf::Iteration(carried.iteration),
            lines: Some(carried.target.clone()),
        }),
        Origin::Own | Origin::Range => None,
    };
    let dialog = &placed.dialog.data;

    (dialog.id, dialog.span(), placed.target.clone(), about)
}

/// Returns what `dialog` holds, oldest first: its messages and the agent's edits the system
/// closed without an answer.
fn feed_of(dialog: &Dialog) -> Vec<Entry<'_>> {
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

/// Returns the messages of `dialog` the reviewer can still change, oldest first.
fn editable_of(dialog: &Dialog) -> Vec<Editable> {
    dialog
        .messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.editable)
        .map(|(index, message)| Editable {
            message: SeenMessage {
                id: message.id,
                created_ns: message.created_ns,
                text: message.text.clone(),
            },
            first: index == 0,
        })
        .collect()
}

/// Returns the edits of the agent for `dialog`, in the order they were made, each with the rows
/// of its files among the edits of the dialog.
fn thread_edits(dialog: &Dialog) -> Vec<ThreadEdit> {
    let edits = Edits::new(dialog);
    let mut thread: Vec<ThreadEdit> = Vec::new();
    let mut last = None;
    for row in edits.rows(dialog) {
        let Some(edit) = row.edit else {
            continue;
        };
        let answer = row.message.map(|message| message.id);
        let file = row.file.map(|_| row.key.clone());
        match thread.last_mut() {
            // The rows of one edit come one after another, a row for each file.
            Some(same) if last == Some(edit.id) => same.files.extend(file),
            _ => thread.push(ThreadEdit {
                answer,
                iteration: edit.iteration,
                files: file.into_iter().collect(),
            }),
        }
        last = Some(edit.id);
    }

    thread
}

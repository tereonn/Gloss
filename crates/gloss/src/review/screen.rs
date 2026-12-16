//! What the review screen shows and where the reviewer is on it; keys move around it.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use super::compose::{Compose, Editable, Modal, Send};
use super::edits::{EditRow, Edits};
use super::layout::latin;
use super::list::{moved, stepped};
use super::service::Doing;
use super::sessions::{Ask, Window};
use super::tours::{Tours, Walk, stop_target};
use crate::acp::Permission;
use crate::carry::Carried;
use crate::deps::storage::{
    AgentEdit, ChangedFile, Dialog, DialogId, DialogState, DiffOf, EditedFile, Footprint,
    IterationId, Message, OnDiff, Session, Span, Stop, Tour, TourId,
};
use crate::diff::ShownLine;
use crate::path::RelPath;
use crate::release::Version;
use crate::syntax::Piece;
use crate::target::{LineRef, Side, Target};

/// Is how many lines `Ctrl-U` and `Ctrl-D` move the cursor.
const PAGE: usize = 20;

/// Is how many rows `Ctrl-U` and `Ctrl-D` scroll the question of the agent: less than its
/// window has in a common terminal, so that no row is passed over.
const QUESTION_PAGE: usize = 5;

/// Is a closed iteration as the reviewer sees it.
pub struct IterationSummary {
    /// Is the iteration.
    pub id: IterationId,
    /// Is the number the reviewer and the agent name it by: from 1 in the active session.
    pub number: usize,
    /// Is how many files it changed.
    pub files: usize,
    /// Is how many of them the reviewer marked reviewed.
    pub reviewed: usize,
    /// Is how many of its dialogs are open, those carried into it too.
    pub open_dialogs: usize,
}

/// Is how a shown dialog came to the shown diff.
pub enum Origin<'a> {
    /// Started on it.
    Own,
    /// Started on a range that ends with the shown iteration: shown on the diff of its last
    /// iteration.
    Range,
    /// Carried into the shown iteration from an earlier one, with where it is there.
    Carried(&'a Carried),
}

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
            ("↑", "edit your message"),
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
fn command(key: Key) -> Key {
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

/// Is a question about the agent, asked before `y` does it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AgentQuestion {
    /// Is whether to stop the agent gloss started.
    Stop,
    /// Is whether to close the iteration of another agent, which may have been interrupted, and
    /// send the dialogs.
    Abandon,
}

/// Is how the middle column shows the selected file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Is the diff between the states before and after the iteration.
    Diff,
    /// Is the whole file at the end of the iteration.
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
    /// Is the iterations, newest first.
    iterations: Vec<IterationSummary>,
    /// Is the index of the selected iteration in `iterations`.
    selected_iteration: Option<usize>,
    /// Is the iteration where the selection of a range of iterations started; the selected
    /// one is its other end. The files and the diff are then of the whole range.
    range_start: Option<IterationId>,
    /// Is the files of the selected iteration.
    files: Vec<ChangedFile>,
    /// Is the files of the selected iteration the reviewer marked reviewed.
    reviewed: Vec<RelPath>,
    /// Is the index of the selected file in `files`.
    selected_file: Option<usize>,
    /// Is the lines of the selected file, in the view of `view`.
    lines: Vec<ShownLine>,
    /// Is where a dialog on each of `lines` points, in the same order; kept with them so that
    /// it is not worked out again on every key.
    anchors: Vec<Option<LineRef>>,
    /// Is where a dialog on each line of the whole diff of the file points, removed lines
    /// too, in order: the lines a range takes are found there, and shown as the view has them.
    whole: Vec<Option<LineRef>>,
    /// Is the code of each of `lines` in pieces by kind, in the same order; empty for a line
    /// without colours.
    pieces: Vec<Vec<Piece>>,
    /// Is how the selected file is shown; it stays when another file is selected.
    view: View,
    /// Is the index of the line under the cursor in `lines`.
    cursor: usize,
    /// Is every dialog of the selected iteration, oldest first, shown or not.
    dialogs: Vec<Dialog>,
    /// Is every dialog carried into a later iteration, with where it is there. A dialog carried
    /// into the iteration of `dialogs` is among them, on its lines there.
    carried: Vec<(DialogId, Carried)>,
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
    /// Is the question about the agent; `y` answers it.
    agent_question: Option<AgentQuestion>,
    /// Is what the reviewer has to know about the agent; it stays until `Esc` or `a`.
    notice: Option<String>,
    /// Is how many times the screen looked at the database; the spinner of the working agent
    /// steps with it.
    looks: usize,
    /// Is how much the history holds, as of the last look.
    footprint: Option<Footprint>,
    /// Is the later version of gloss that is out, if any.
    later: Option<Version>,
    /// Is the key that asked whether to leave; pressed again, it leaves.
    quitting: Option<Quit>,
    /// Is the tours of the active session and the question whether to delete one; `y` deletes
    /// it.
    tours: Tours,
    /// Is the open window of sessions.
    sessions: Option<Window>,
    /// Is whether the help on the keys is shown; any key closes it.
    help: bool,
    /// Is the name of the active session; `None` for the session of the whole history.
    session_name: Option<String>,
    /// Is whether closed dialogs are shown; it stays when another iteration is selected.
    show_closed: bool,
    /// Is the selected dialog; it is always a shown one.
    selected_dialog: Option<DialogId>,
    /// Is the lines the cursor goes to once the lines of their file are set; the lines of a
    /// stop do not take it, a walk through the tours keeps its own.
    jump: Option<Target>,
    /// Is the line where the selection started; the cursor is its other end.
    selection_start: Option<usize>,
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
            iterations: Vec::new(),
            selected_iteration: None,
            range_start: None,
            files: Vec::new(),
            reviewed: Vec::new(),
            selected_file: None,
            lines: Vec::new(),
            anchors: Vec::new(),
            whole: Vec::new(),
            pieces: Vec::new(),
            view: View::Diff,
            cursor: 0,
            dialogs: Vec::new(),
            carried: Vec::new(),
            taken: None,
            working: false,
            waiting: Vec::new(),
            service: Doing::Nothing,
            permission: None,
            choosing: None,
            question_scroll: 0,
            agent_question: None,
            notice: None,
            looks: 0,
            footprint: None,
            later: None,
            quitting: None,
            tours: Tours::default(),
            sessions: None,
            help: false,
            session_name: None,
            show_closed: false,
            selected_dialog: None,
            jump: None,
            selection_start: None,
            panel: Panel::Dialogs,
            compose: Compose::default(),
            focus: Focus::Iterations,
        }
    }

    /// Replaces the iterations with `iterations`, oldest first, and returns whether other
    /// iterations are selected now.
    ///
    /// The selected iterations stay selected, so that a new one does not pull the reviewer away
    /// from what they read. When nothing was selected, the newest one is.
    pub fn set_iterations(&mut self, iterations: Vec<IterationSummary>) -> bool {
        let span = self.selected_span();
        let selected = self.selected_iteration().map(|iteration| iteration.id);
        self.iterations = newest_first(iterations);
        self.range_start = self
            .range_start
            .filter(|start| self.iterations.iter().any(|shown| shown.id == *start));

        let position = selected.and_then(|id| {
            self.iterations
                .iter()
                .position(|iteration| iteration.id == id)
        });
        let fallback = if self.iterations.is_empty() {
            None
        } else {
            Some(0)
        };
        self.selected_iteration = position.or(fallback);

        self.selected_span() != span
    }

    /// Returns the selected iterations: the range from where its selection started to the
    /// selected one, or the selected one alone.
    pub fn selected_span(&self) -> Option<Span> {
        let rows = self.span_rows()?;

        Some(Span {
            first: self.iterations[*rows.end()].id,
            last: self.iterations[*rows.start()].id,
        })
    }

    /// Returns the rows of the selected iterations in `iterations`, newest first.
    pub fn span_rows(&self) -> Option<RangeInclusive<usize>> {
        let selected = self
            .selected_iteration
            .filter(|index| *index < self.iterations.len())?;
        let start = self
            .range_start
            .and_then(|start| self.iterations.iter().position(|shown| shown.id == start))
            .unwrap_or(selected);

        Some(start.min(selected)..=start.max(selected))
    }

    /// Returns whether a range of several iterations is selected.
    fn over_range(&self) -> bool {
        self.selected_span()
            .is_some_and(|span| span.first != span.last)
    }

    /// Selects the iterations of `span`; returns whether they are shown.
    fn select_span(&mut self, span: Span) -> bool {
        let Some(last) = self
            .iterations
            .iter()
            .position(|shown| shown.id == span.last)
        else {
            return false;
        };
        self.selected_iteration = Some(last);
        self.range_start = (span.first != span.last).then_some(span.first);

        true
    }

    /// Shows `files` as the files of the selected iteration, with one selected: the file of the
    /// selected edit, or of the lines the cursor goes to, or of the lines a walk through the
    /// tours goes back to, or else the first one.
    pub fn set_files(&mut self, files: Vec<ChangedFile>) {
        self.files = files;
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
        let (Some(iteration), Some(file)) = (self.selected_iteration(), self.selected_file())
        else {
            return Outcome::Nothing;
        };
        if self.over_range() {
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
    /// message; over a stop, on its lines. `pieces` is the code of each line by kind, in the
    /// same order; `whole` is where a dialog on each line of the whole diff points, removed
    /// lines too.
    pub fn set_lines(
        &mut self,
        lines: Vec<ShownLine>,
        pieces: Vec<Vec<Piece>>,
        whole: Vec<Option<LineRef>>,
    ) {
        self.anchors = lines.iter().map(ShownLine::anchor).collect();
        self.whole = whole;
        self.lines = lines;
        self.pieces = pieces;
        self.cursor = 0;
        self.selection_start = None;
        let target = match self.panel {
            Panel::Tours(_) => self.selected_stop().map(|(_, stop)| stop_target(stop)),
            Panel::Dialogs | Panel::Edits(_) => self.jump.take(),
        };
        if let Some(target) = target {
            self.go_to(&target);
        } else if let Some(first) = self.reply_lines().first().map(|(_, lines)| *lines.start()) {
            self.cursor = first;
        }
        self.follow_cursor();
    }

    /// Takes `pieces`, the code of each shown line by kind, anew: more of it is known.
    pub fn set_pieces(&mut self, pieces: Vec<Vec<Piece>>) {
        self.pieces = pieces;
    }

    /// Returns the iterations of the diff whose dialogs are to be loaded: of the diff the
    /// dialog whose edits are shown was started on, or else the selected ones.
    pub fn dialogs_of(&self) -> Option<Span> {
        match &self.panel {
            Panel::Edits(edits) => Some(edits.span()),
            Panel::Dialogs | Panel::Tours(_) => self.selected_span(),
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
    /// of another question closes.
    pub fn set_service(&mut self, doing: Doing, permission: Option<&Permission>) {
        self.service = doing;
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

    /// Keeps the question of the agent from being scrolled further than `most` rows, where its
    /// end is in sight: how many rows it takes is known once it is drawn.
    pub fn limit_question_scroll(&mut self, most: usize) {
        self.question_scroll = self.question_scroll.min(most);
    }

    /// Returns the question about the agent, while it stands.
    pub fn agent_question(&self) -> Option<AgentQuestion> {
        self.agent_question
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
            self.agent_question = Some(AgentQuestion::Stop);
        } else {
            return Outcome::SendDialogs { abandon: false };
        }

        Outcome::Nothing
    }

    /// Asks whether to close the iteration another agent has open, and send the dialogs.
    pub fn ask_abandon(&mut self) {
        self.agent_question = Some(AgentQuestion::Abandon);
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
            Key::Ctrl('d') => self.question_scroll += QUESTION_PAGE,
            Key::Ctrl('u') => {
                self.question_scroll = self.question_scroll.saturating_sub(QUESTION_PAGE);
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

    /// Returns the key that asked whether to leave, while the question stands.
    pub fn quitting(&self) -> Option<Quit> {
        self.quitting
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

    /// Returns the tours and the question whether to delete one.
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
        self.selection_start = None;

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
        self.selection_start = None;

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

    /// Keeps `carried`, every dialog carried into a later iteration with where it is there.
    pub fn set_carried(&mut self, carried: Vec<(DialogId, Carried)>) {
        self.carried = carried;
    }

    /// Returns the dialogs carried into `iteration`, with where they are there.
    pub fn carried_into(
        &self,
        iteration: IterationId,
    ) -> impl Iterator<Item = (DialogId, &Carried)> {
        self.carried
            .iter()
            .filter(move |(_, carried)| carried.iteration == iteration)
            .map(|(dialog, carried)| (*dialog, carried))
    }

    /// Returns where `dialog` is in the iteration whose dialogs are shown, when it was carried
    /// there from an earlier one. Nothing is carried into the diff of a range.
    fn carried(&self, dialog: DialogId) -> Option<&Carried> {
        let span = self.dialogs_of().filter(|span| span.first == span.last)?;
        self.carried_into(span.last)
            .find(|(carried, _)| *carried == dialog)
            .map(|(_, carried)| carried)
    }

    /// Returns how the shown `dialog` came to the shown diff.
    pub fn origin(&self, dialog: &Dialog) -> Origin<'_> {
        if let Some(carried) = self.carried(dialog.data.id) {
            Origin::Carried(carried)
        } else if self.dialogs_of() == Some(dialog.data.span()) {
            Origin::Own
        } else {
            Origin::Range
        }
    }

    /// Shows `dialogs` as the dialogs of the selected iterations, oldest first; the closed ones
    /// only when they are to be shown. A dialog carried into it is on its lines there.
    ///
    /// The selected dialog stays selected; when it is not among the shown ones, the first one is.
    pub fn set_dialogs(&mut self, dialogs: Vec<Dialog>) {
        self.dialogs = dialogs;
        self.keep_selection();
    }

    /// Selects in the list the new dialog `dialog`, once its first message is written.
    pub fn dialog_started(&mut self, dialog: DialogId) {
        if self.dialogs().iter().any(|shown| shown.data.id == dialog) {
            self.selected_dialog = Some(dialog);
        }
    }

    /// Applies `key` and returns what the loop has to do about it.
    ///
    /// The columns go in a ring, by `Tab` and `Shift-Tab` or by `l` and `h`; `1` to `4` focus
    /// the iterations, the files, the lines and the dialogs. The arrows and `j`/`k` move in the
    /// focused list or move the cursor in the lines of the file; `Ctrl-D` and `Ctrl-U` move the
    /// cursor a page down and up.
    /// A space in the lines switches between the diff and the whole file.
    ///
    /// In the iterations `v` starts the selection of a range and `j`/`k` widen it; `v` or `Esc`
    /// drops it. In the files a space marks the selected file reviewed or takes the mark off;
    /// over a range there is no mark.
    ///
    /// In the lines `v` starts a selection and `Esc` drops it; `Enter` opens the window of the
    /// dialog under the cursor, or of a new dialog on the selected lines or the line under the
    /// cursor. In the list of dialogs `Enter` opens the window of the selected one, `x` closes
    /// it or opens it again and `r` shows the closed ones or hides them. While a window is open,
    /// it takes the keys.
    ///
    /// In the list of dialogs `t` shows the edits of the selected dialog instead, and the lines
    /// of the selected edit alone; `t` or `Esc` goes back to the iterations, the file and the
    /// lines of the dialog, and so does every other way out of the edits but a step in the
    /// iterations or the files. Over the lines of an edit no dialog is shown: they are not the
    /// lines of the iteration. `Enter` in the list of edits, or in the lines of an edit, opens
    /// the window of that dialog, and the message is about the file of the selected edit, or
    /// about the selected lines of it.
    ///
    /// `T` shows the list of tours instead of the dialogs, with the first stop of the selected
    /// one in the lines; `Enter` goes into it, and `j`/`k` go through its stops, the whole file
    /// at each. `Esc` goes back out to the list, and from the list to the dialogs; `T` goes
    /// back to the dialogs from anywhere. A tour is read only: no dialog is started or shown
    /// over it. In the tours `d` asks whether to delete the selected tour, and `y` deletes it;
    /// any other key keeps it.
    ///
    /// `s` opens the window of sessions; while it is open, it takes the keys. `?` shows the
    /// help on the keys; any key closes it.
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

        // A stray key does not close the review: leaving takes the key twice.
        let quitting = std::mem::take(&mut self.quitting);
        // Any key but `y` keeps the tour.
        let deleting = self.tours.take_deleting();
        // Any key but `y` leaves the agent as it is.
        let asked = self.agent_question.take();
        match key {
            Key::Interrupt => Outcome::Quit,
            Key::Char('y') if deleting.is_some() => {
                deleting.map_or(Outcome::Nothing, Outcome::DeleteTour)
            }
            Key::Char('y') if asked == Some(AgentQuestion::Stop) => Outcome::StopAgent,
            Key::Char('y') if asked == Some(AgentQuestion::Abandon) => {
                Outcome::SendDialogs { abandon: true }
            }
            Key::Char('a') => self.agent_key(),
            Key::Escape if self.notice.is_some() => {
                self.notice = None;
                Outcome::Nothing
            }
            Key::Char('q') if quitting == Some(Quit::Q) => Outcome::Quit,
            Key::Char('q') => {
                self.quitting = Some(Quit::Q);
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
            Key::Escape if self.selection_start.is_some() => {
                self.selection_start = None;
                Outcome::Nothing
            }
            Key::Escape | Key::Char('t') if self.edits().is_some() => self.close_edits(),
            Key::Escape if self.focus == Focus::Iterations && self.range_start.is_some() => {
                self.drop_range()
            }
            Key::Char('v') if self.focus == Focus::Iterations => self.after_edits(|screen| {
                if screen.range_start.is_some() {
                    screen.drop_range()
                } else {
                    screen.range_start = screen.selected_iteration().map(|iteration| iteration.id);
                    Outcome::Nothing
                }
            }),
            Key::Escape if self.in_tour() => self.enter_tour(false),
            Key::Escape if self.touring() => self.close_tours(),
            Key::Enter if self.focus == Focus::Messages && self.touring() => self.enter_tour(true),
            Key::Char('d') if self.focus == Focus::Messages && self.touring() => {
                if let Panel::Tours(walk) = &self.panel {
                    self.tours.ask_delete(walk);
                }
                Outcome::Nothing
            }
            // A tour is read only: no dialog is started or shown over its lines, and the lines
            // are the whole file.
            Key::Char('t' | 'x' | 'r' | 'v' | ' ') | Key::Enter
                if self.touring() && matches!(self.focus, Focus::Messages | Focus::Diff) =>
            {
                Outcome::Nothing
            }
            Key::Escape if quitting == Some(Quit::Escape) => Outcome::Quit,
            Key::Escape => {
                self.quitting = Some(Quit::Escape);
                Outcome::Nothing
            }
            Key::Char('t') if self.focus == Focus::Messages => {
                let Some(dialog) = self.selected_dialog() else {
                    return Outcome::Nothing;
                };
                let origin = self
                    .files
                    .iter()
                    .find(|file| file.path == dialog.data.target.file)
                    .cloned();
                self.panel = Panel::Edits(Edits::new(dialog, origin));
                self.show_edit()
            }
            Key::Char(' ') if self.focus == Focus::Diff => self.switch_view(),
            // The list of dialogs is not shown over the edits: there is no dialog to close and
            // no closed one to show.
            Key::Char('x' | 'r') if self.edits().is_some() => Outcome::Nothing,
            // A message written over an edit is about the file of that edit; from its lines,
            // about the selected lines or the line under the cursor.
            Key::Enter if self.focus == Focus::Messages && self.edits().is_some() => {
                self.open_edits_dialog(false);
                Outcome::Nothing
            }
            Key::Enter if self.focus == Focus::Diff && self.over_edit() => {
                self.open_edits_dialog(true);
                Outcome::Nothing
            }
            Key::Char('v') if self.focus == Focus::Diff => {
                self.selection_start = match self.selection_start {
                    Some(_) => None,
                    None => Some(self.cursor),
                };
                Outcome::Nothing
            }
            Key::Enter if self.focus == Focus::Diff => {
                match self.dialog_at(self.cursor) {
                    Some(dialog) if self.selection_start.is_none() => {
                        self.selected_dialog = Some(dialog);
                        self.open_selected_dialog();
                    }
                    _ => self.open_new_dialog(),
                }
                Outcome::Nothing
            }
            Key::Enter if self.focus == Focus::Messages => {
                self.open_selected_dialog();
                Outcome::Nothing
            }
            Key::Char('x') if self.focus == Focus::Messages => self.switch_state(),
            Key::Char(' ') if self.focus == Focus::Files => self.switch_reviewed(),
            Key::Char('r') if self.focus == Focus::Messages => {
                self.show_closed = !self.show_closed;
                self.keep_selection();
                Outcome::Nothing
            }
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
            Key::Ctrl('d') if self.focus == Focus::Diff => {
                self.move_cursor(PAGE, true);
                Outcome::Nothing
            }
            Key::Ctrl('u') if self.focus == Focus::Diff => {
                self.move_cursor(PAGE, false);
                Outcome::Nothing
            }
            Key::Ctrl(_) | Key::Enter | Key::NewLine | Key::Backspace | Key::Char(_) => {
                Outcome::Nothing
            }
        }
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
        self.tours.take_deleting();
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
    /// `Shift-Enter` breaks the line, `Esc` closes the window and keeps what is written. `↑`
    /// and `↓` put a message the reviewer can still change into the input, and `Enter` saves
    /// it; emptied, it is deleted after `y` to the question, any other key goes back.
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
            Key::Up => self.compose.pick(&self.modal_editable(), true),
            Key::Down => self.compose.pick(&self.modal_editable(), false),
            Key::Ctrl(_) | Key::NextColumn | Key::PreviousColumn => {}
        }

        Outcome::Nothing
    }

    /// Opens the window of a new dialog on the selected lines, or on the line under the cursor;
    /// the ends are the first and the last of them a dialog can point to. Nothing opens when
    /// none can be pointed to, or when a shown dialog is on any of them: dialogs do not share
    /// lines.
    fn open_new_dialog(&mut self) {
        let Some(span) = self.selected_span() else {
            return;
        };
        let Some(file) = self.selected_file().map(|file| file.path.clone()) else {
            return;
        };

        let range = self.selection().unwrap_or(self.cursor..=self.cursor);
        let taken = self
            .shown_dialogs()
            .into_iter()
            .any(|(_, lines)| lines.start() <= range.end() && range.start() <= lines.end());
        if taken {
            return;
        }
        let Some(target) = self.pointed(file) else {
            return;
        };

        self.selection_start = None;
        self.compose.open(None, span, target, None);
    }

    /// Returns the lines of `file` the selected lines, or the line under the cursor, point to:
    /// the first and the last of them a message can point to; `None` when none can.
    fn pointed(&self, file: RelPath) -> Option<Target> {
        let range = self.selection().unwrap_or(self.cursor..=self.cursor);
        let anchor = |index: usize| self.anchors.get(index).copied().flatten();
        let first = range.clone().find_map(anchor)?;
        let last = range.rev().find_map(anchor)?;

        Some(Target { file, first, last })
    }

    /// Opens the window of the selected dialog; a dialog carried into the selected iteration
    /// opens on its lines there.
    fn open_selected_dialog(&mut self) {
        let Some(dialog) = self.selected_dialog() else {
            return;
        };
        let (id, span, target) = (
            dialog.data.id,
            dialog.data.span(),
            dialog.data.target.clone(),
        );
        let about = self.carried(id).map(|carried| OnDiff {
            diff: DiffOf::Iteration(carried.iteration),
            lines: Some(carried.target.clone()),
        });

        self.compose.open(Some(id), span, target, about);
    }

    /// Opens the window of the dialog whose edits are shown; the message is about the file of
    /// the selected edit, when one is selected, and with `lines` about the selected lines of
    /// it, or the lines of the messages under the cursor, or else the line under the cursor.
    fn open_edits_dialog(&mut self, lines: bool) {
        let about = self.selected_edit().and_then(|row| {
            let state = row.state?;
            let lines = match (lines, self.selection_start) {
                (false, _) => None,
                (true, None) => self
                    .reply_target_at(self.cursor)
                    .or_else(|| self.pointed(row.file?.path.clone())),
                (true, Some(_)) => self.pointed(row.file?.path.clone()),
            };
            Some(OnDiff {
                diff: DiffOf::Edit(state),
                lines,
            })
        });
        self.selection_start = None;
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
        let Some(dialog) = self.selected_dialog() else {
            return Outcome::Nothing;
        };
        let state = match dialog.data.state {
            DialogState::Open => DialogState::Closed,
            DialogState::Closed => DialogState::Open,
        };

        Outcome::SetState(dialog.data.id, state)
    }

    /// Keeps the selected dialog selected while it is shown; otherwise selects the first shown
    /// one.
    fn keep_selection(&mut self) {
        let shown = self.dialogs();
        let kept = self
            .selected_dialog
            .filter(|id| shown.iter().any(|dialog| dialog.data.id == *id));

        self.selected_dialog = kept.or_else(|| shown.first().map(|dialog| dialog.data.id));
    }

    /// Returns the iterations, newest first.
    pub fn iterations(&self) -> &[IterationSummary] {
        &self.iterations
    }

    /// Returns the selected iteration.
    pub fn selected_iteration(&self) -> Option<&IterationSummary> {
        self.selected_iteration
            .and_then(|index| self.iterations.get(index))
    }

    /// Returns the files of the selected iteration.
    pub fn files(&self) -> &[ChangedFile] {
        &self.files
    }

    /// Returns the selected file.
    pub fn selected_file(&self) -> Option<&ChangedFile> {
        self.selected_file.and_then(|index| self.files.get(index))
    }

    /// Returns the lines of the selected file.
    pub fn lines(&self) -> &[ShownLine] {
        &self.lines
    }

    /// Returns the code of the line at `index` in pieces by kind; empty for a line without
    /// colours.
    pub fn pieces(&self, index: usize) -> &[Piece] {
        self.pieces.get(index).map_or(&[], Vec::as_slice)
    }

    /// Returns how the selected file is shown.
    pub fn view(&self) -> View {
        self.view
    }

    /// Returns the index of the line under the cursor.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Returns the selected lines, from where the selection started to the cursor.
    pub fn selection(&self) -> Option<RangeInclusive<usize>> {
        let start = self.selection_start?;

        Some(start.min(self.cursor)..=start.max(self.cursor))
    }

    /// Returns the open window of a dialog.
    pub fn modal(&self) -> Option<&Modal> {
        self.compose.modal()
    }

    /// Returns the shown lines the message of the open window is about; `None` when it is about
    /// no lines, or they are not among the shown ones.
    pub fn modal_lines(&self) -> Option<RangeInclusive<usize>> {
        let modal = self.modal()?;
        let target = match (modal.about(), self.modal_dialog()) {
            (Some(_), _) => modal.about_lines()?.clone(),
            (None, Some(dialog)) => self.place(dialog)?,
            (None, None) => modal.target().clone(),
        };
        let shown = match self.selected_edit() {
            Some(row) => &row.file?.path,
            None => &self.selected_file()?.path,
        };
        if target.file != *shown {
            return None;
        }

        self.locate(&target)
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
        self.dialogs.iter().find(|dialog| dialog.data.id == id)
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
        let Some(dialog) = self
            .dialogs
            .iter()
            .find(|shown| shown.data.id == edits.dialog())
        else {
            return Outcome::Nothing;
        };
        if !edits.step(dialog, down) {
            return Outcome::Nothing;
        }

        self.show_edit()
    }

    /// Selects the iterations and the file of the selected row of the shown edits, and asks for
    /// what is to be loaded; on the origin the cursor goes to the lines of the dialog once they
    /// are set. An edit that changed no file leaves them as they are.
    fn show_edit(&mut self) -> Outcome {
        let Some(edits) = self.edits() else {
            return Outcome::Nothing;
        };
        self.jump = if edits.on_origin() {
            self.edits_dialog().map(|dialog| dialog.data.target.clone())
        } else {
            None
        };
        self.selection_start = None;

        let Some((span, path)) = self
            .selected_edit()
            .and_then(|row| Some((row.span, row.file?.path.clone())))
        else {
            return Outcome::FileChanged;
        };
        let before = self.selected_span();
        if !self.select_span(span) {
            return Outcome::FileChanged;
        }
        if self.selected_span() != before {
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
        self.selected_dialog = Some(dialog);
        self.jump = self.dialog(dialog).map(|shown| shown.data.target.clone());
        self.select_span(span);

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
        let range = self.over_range();
        self.range_start = None;

        if range {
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

    /// Returns the number the reviewer sees for `iteration`; `None` when it is not shown.
    pub fn iteration_number(&self, iteration: IterationId) -> Option<usize> {
        self.iterations
            .iter()
            .find(|shown| shown.id == iteration)
            .map(|shown| shown.number)
    }

    /// Returns the lines of the selected dialog; `None` when it is on another file or its lines
    /// are not shown.
    /// Over an edit they are the lines of the messages under the cursor.
    pub fn selected_lines(&self) -> Option<RangeInclusive<usize>> {
        match self.panel {
            Panel::Tours(_) => return self.stop_lines(),
            Panel::Edits(_) if self.over_edit() => return self.reply_at(self.cursor),
            Panel::Dialogs | Panel::Edits(_) => {}
        }
        let target = self.place(self.selected_dialog()?)?;
        if target.file != self.selected_file()?.path {
            return None;
        }

        self.locate(&target)
    }

    /// Returns the lines of the shown diff `dialog` points to. A dialog started on a range,
    /// shown on the diff of its last iteration alone, points to its lines after the range,
    /// those that diff has too; the lines before the range are not in it. Its lines are found
    /// in the diff of the range when it is loaded: then both its ends are after the range.
    /// `None` when it points to no line there.
    fn place(&self, dialog: &Dialog) -> Option<Target> {
        let target = &dialog.data.target;
        let own = !matches!(self.origin(dialog), Origin::Range);
        let after = target.first.side == Side::After && target.last.side == Side::After;

        (own || after).then(|| target.clone())
    }

    /// Returns the shown dialogs of the selected iteration, oldest first: all of them, or the
    /// open ones only.
    pub fn dialogs(&self) -> Vec<&Dialog> {
        self.dialogs
            .iter()
            .filter(|dialog| self.show_closed || dialog.data.state == DialogState::Open)
            .collect()
    }

    /// Returns whether closed dialogs are shown.
    pub fn show_closed(&self) -> bool {
        self.show_closed
    }

    /// Returns the selected dialog.
    pub fn selected_dialog(&self) -> Option<&Dialog> {
        self.dialog(self.selected_dialog?)
    }

    /// Returns, for each shown line, the state of the shown dialogs on it: `None` when there is
    /// none, `Open` when any of them is open.
    ///
    /// Over an edit only the lines of the edit the messages of the dialog whose edits are shown
    /// point to are marked: the comments on this edit, not on the iteration the dialog was
    /// started in.
    pub fn marks(&self) -> Vec<Option<DialogState>> {
        let mut marks = vec![None; self.lines.len()];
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

        for (dialog, range) in self.shown_dialogs() {
            for mark in &mut marks[range] {
                if *mark != Some(DialogState::Open) {
                    *mark = Some(dialog.data.state);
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
            .filter_map(|reply| Some((reply, self.locate(reply.lines.as_ref()?)?)))
            .collect()
    }

    /// Returns, over an edit, the lines of the messages on line `line`: of the newest of them
    /// when several point to different lines.
    fn reply_at(&self, line: usize) -> Option<RangeInclusive<usize>> {
        self.reply_target_at(line)
            .and_then(|target| self.locate(&target))
    }

    /// Returns the shown lines `target` takes: those of its range of the whole diff that the
    /// view has.
    fn locate(&self, target: &Target) -> Option<RangeInclusive<usize>> {
        target.locate_in(&self.anchors, &self.whole)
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

        self.locate(&stop_target(stop))
    }

    /// Returns the shown dialogs whose lines are shown, with the lines they point to.
    fn shown_dialogs(&self) -> Vec<(&Dialog, RangeInclusive<usize>)> {
        let Some(file) = self
            .selected_file()
            .filter(|_| !self.over_edit() && !self.touring())
        else {
            return Vec::new();
        };

        self.dialogs()
            .into_iter()
            .filter(|dialog| dialog.data.target.file == file.path)
            .filter_map(|dialog| Some((dialog, self.locate(&self.place(dialog)?)?)))
            .collect()
    }

    /// Returns the shown dialog on line `line`. Dialogs do not share lines; when old ones do,
    /// the selected one wins, then the oldest.
    fn dialog_at(&self, line: usize) -> Option<DialogId> {
        let on_line: Vec<DialogId> = self
            .shown_dialogs()
            .into_iter()
            .filter(|(_, range)| range.contains(&line))
            .map(|(dialog, _)| dialog.data.id)
            .collect();

        match self.selected_dialog {
            Some(selected) if on_line.contains(&selected) => Some(selected),
            _ => on_line.first().copied(),
        }
    }

    /// Selects the dialog on the line under the cursor, if there is one.
    fn follow_cursor(&mut self) {
        if let Some(dialog) = self.dialog_at(self.cursor) {
            self.selected_dialog = Some(dialog);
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
                let moved = moved(self.selected_iteration, self.iterations.len(), down);
                if moved == self.selected_iteration && matches!(self.panel, Panel::Dialogs) {
                    return Outcome::Nothing;
                }
                self.selected_iteration = moved;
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
                self.selection_start = None;
                Outcome::StopChanged
            }
            Focus::Diff => {
                self.move_cursor(1, down);
                Outcome::Nothing
            }
            Focus::Messages if self.edits().is_some() => self.step_edits(down),
            Focus::Messages => {
                let shown: Vec<DialogId> =
                    self.dialogs().iter().map(|dialog| dialog.data.id).collect();
                let row = self
                    .selected_dialog
                    .and_then(|id| shown.iter().position(|shown| *shown == id));
                let moved = moved(row, shown.len(), down);
                if moved == row {
                    return Outcome::Nothing;
                }
                self.selected_dialog = moved.map(|row| shown[row]);
                self.show_selected_dialog()
            }
        }
    }

    /// Puts the cursor on the first line of the selected dialog; when the dialog is on another
    /// file, selects that file and asks for its lines, and the cursor goes there once they are
    /// set.
    fn show_selected_dialog(&mut self) -> Outcome {
        let Some(target) = self.selected_dialog().and_then(|dialog| self.place(dialog)) else {
            return Outcome::Nothing;
        };
        let Some(file) = self.files.iter().position(|file| file.path == target.file) else {
            return Outcome::Nothing;
        };

        if self.selected_file == Some(file) {
            self.go_to(&target);
            Outcome::Nothing
        } else {
            self.selected_file = Some(file);
            self.jump = Some(target);
            Outcome::FileChanged
        }
    }

    /// Shows the selected file in the other view; the cursor stays on its line of the file, or
    /// goes to the nearest one the other view has. On the head of a hunk it takes the first line
    /// of the hunk.
    fn switch_view(&mut self) -> Outcome {
        self.view = match self.view {
            View::Diff => View::File,
            View::File => View::Diff,
        };

        let below = self.anchors.iter().skip(self.cursor);
        let above = self.anchors.iter().take(self.cursor).rev();
        let anchor = below.chain(above).find_map(|anchor| *anchor);
        let file = match self.panel {
            Panel::Edits(_) => self.selected_edit().and_then(|row| row.file),
            Panel::Dialogs | Panel::Tours(_) => self.selected_file(),
        };
        self.jump = match (file, anchor) {
            (Some(file), Some(line)) => Some(Target {
                file: file.path.clone(),
                first: line,
                last: line,
            }),
            _ => None,
        };

        Outcome::FileChanged
    }

    /// Puts the cursor on the first line of `target`; when the view has none of its lines, on
    /// the shown line nearest to its first one in the whole diff. It stays where it is when
    /// there is no such line.
    fn go_to(&mut self, target: &Target) {
        let line = self
            .locate(target)
            .map(|range| *range.start())
            .or_else(|| self.nearest(target.first));
        if let Some(line) = line {
            self.cursor = line;
        }
    }

    /// Returns the shown line nearest to `line` in the order of the whole diff, the later one of
    /// two as near: lines added in place of a removed one follow it. `None` when the whole diff
    /// has no `line` or nothing is shown of it.
    fn nearest(&self, line: LineRef) -> Option<usize> {
        let order: HashMap<LineRef, usize> = self
            .whole
            .iter()
            .enumerate()
            .filter_map(|(at, anchor)| anchor.map(|anchor| (anchor, at)))
            .collect();
        let wanted = *order.get(&line)?;

        self.anchors
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(index, anchor)| Some((index, *order.get(anchor.as_ref()?)?)))
            .min_by_key(|(_, at)| at.abs_diff(wanted))
            .map(|(index, _)| index)
    }

    /// Moves the cursor by `lines` down when `down`, up otherwise; it stops at the first and the
    /// last line. A dialog on the line it stops at is selected.
    fn move_cursor(&mut self, lines: usize, down: bool) {
        self.cursor = stepped(self.cursor, lines, self.lines.len(), down);
        self.follow_cursor();
    }
}

/// Returns `iterations`, given oldest first, newest first.
fn newest_first(mut iterations: Vec<IterationSummary>) -> Vec<IterationSummary> {
    iterations.reverse();
    iterations
}

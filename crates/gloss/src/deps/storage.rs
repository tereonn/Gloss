//! The storage of the history in SQLite: the schema and its version, the SQL, the encodings in
//! the database, the ids of rows.
//!
//! It speaks the language of the history: an iteration (open or closed), a prompt, an edit, a
//! state of a file, a snapshot, a mark of a path, a dialog of the review and its messages. The
//! path to the database is the first
//! argument; where it lies is the business of `project`.

use std::collections::{HashMap, HashSet};
use std::io;
use std::ops::RangeInclusive;
use std::path::Path;
use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Statement, TransactionBehavior, params,
    params_from_iter,
};

use crate::agent::Agent;
use crate::path::RelPath;
use crate::record::{Change, Content, FileKind, FileState, Metadata, Snapshot, Status};
use crate::target::{LineRef, Side, Target};

/// Is the schema of the database.
///
/// The history is a chain of iterations; an iteration holds the person's prompts and edits; an
/// edit writes states of files. The open iteration has no finish time, and there is at most
/// one. The latest state of a path is its row with the greatest id; the index serves that
/// lookup. Times are in nanoseconds since the Unix epoch, as file times are kept. The agents
/// are those the project is connected for, a row each. The open iteration keeps the dialog
/// the agent took and has not answered yet, and whether a stop was held for it. An edit is the
/// system's, or the agent's for a dialog: then it names the dialog and the answer that closed
/// it; without the answer the system closed it. A dialog's id is the number the agent names
/// it by, so the id of a deleted dialog is never given again. A session keeps the id of the
/// conversation gloss itself had with the agent in it, as the agent gave it.
const SCHEMA: &str = "
CREATE TABLE agents (
    name TEXT PRIMARY KEY
);
CREATE TABLE iterations (
    id INTEGER PRIMARY KEY,
    started_ns INTEGER NOT NULL,
    finished_ns INTEGER,
    taken_dialog_id INTEGER REFERENCES dialogs(id),
    stop_held INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE prompts (
    id INTEGER PRIMARY KEY,
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    text TEXT NOT NULL,
    created_ns INTEGER NOT NULL
);
CREATE TABLE edits (
    id INTEGER PRIMARY KEY,
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    author TEXT NOT NULL,
    dialog_id INTEGER REFERENCES dialogs(id),
    message_id INTEGER REFERENCES messages(id),
    created_ns INTEGER NOT NULL
);
CREATE TABLE states (
    id INTEGER PRIMARY KEY,
    edit_id INTEGER NOT NULL REFERENCES edits(id),
    path BLOB NOT NULL,
    status TEXT NOT NULL,
    kind TEXT,
    content TEXT,
    size INTEGER,
    hash TEXT,
    modified_ns INTEGER,
    changed_ns INTEGER,
    data BLOB,
    error TEXT
);
CREATE INDEX states_path ON states(path, id);
CREATE TABLE reported_unreadable (
    path BLOB PRIMARY KEY
);
CREATE TABLE dialogs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    first_iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    path BLOB NOT NULL,
    first_side TEXT NOT NULL,
    first_line INTEGER NOT NULL,
    last_side TEXT NOT NULL,
    last_line INTEGER NOT NULL,
    state TEXT NOT NULL,
    created_ns INTEGER NOT NULL
);
CREATE TABLE messages (
    id INTEGER PRIMARY KEY,
    dialog_id INTEGER NOT NULL REFERENCES dialogs(id),
    author TEXT NOT NULL,
    text TEXT NOT NULL,
    created_ns INTEGER NOT NULL,
    state_id INTEGER REFERENCES states(id),
    iteration_id INTEGER REFERENCES iterations(id),
    first_side TEXT,
    first_line INTEGER,
    last_side TEXT,
    last_line INTEGER
);
CREATE TABLE reviewed (
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    path BLOB NOT NULL,
    PRIMARY KEY (iteration_id, path)
);
CREATE TABLE sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT,
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    active INTEGER NOT NULL,
    created_ns INTEGER NOT NULL,
    conversation TEXT
);
CREATE TABLE tours (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    iteration_id INTEGER NOT NULL REFERENCES iterations(id),
    question TEXT NOT NULL,
    list INTEGER NOT NULL,
    opened INTEGER NOT NULL DEFAULT 0,
    created_ns INTEGER NOT NULL
);
CREATE TABLE stops (
    tour_id INTEGER NOT NULL REFERENCES tours(id),
    position INTEGER NOT NULL,
    path BLOB NOT NULL,
    first_line INTEGER,
    last_line INTEGER,
    note TEXT,
    PRIMARY KEY (tour_id, position)
);
";

/// Is the version of [`SCHEMA`], kept as the `user_version` of the database. A database of the
/// version before it is brought to it by [`MIGRATION`] when it is opened; one of any other
/// version is refused, and the project is connected anew.
const SCHEMA_VERSION: i64 = 16;

/// Is how a database of version 15, that of the first releases, becomes one of version 16.
const MIGRATION: &str = "ALTER TABLE sessions ADD COLUMN conversation TEXT";

/// Is the condition on a dialog aliased `d` that it is in the active session: started in an
/// iteration after its mark. Iterations get greater ids as they come. Only these dialogs are
/// read, by the reviewer and by the agent alike.
const IN_SESSION: &str = "d.iteration_id > (SELECT iteration_id FROM sessions WHERE active = 1)";

/// Is the condition on a dialog aliased `d` that it waits for the agent: open, with the last
/// message, the one with the greatest id, by the reviewer. `?1` is the name of the open state,
/// `?2` that of the reviewer. It is used with [`IN_SESSION`].
const PENDING: &str = "d.state = ?1 AND (SELECT author FROM messages \
     WHERE dialog_id = d.id ORDER BY id DESC LIMIT 1) = ?2";

/// Is the condition on a message aliased `m` that the reviewer can still change it: the
/// reviewer's, with no answer of the agent after it in its dialog and no edit of the agent for
/// the dialog since it was written, its dialog not taken in the open iteration. The answer and
/// the edit were made for its text.
const EDITABLE: &str = "(m.author = 'reviewer' \
     AND NOT EXISTS (SELECT 1 FROM messages a \
         WHERE a.dialog_id = m.dialog_id AND a.author = 'agent' AND a.id > m.id) \
     AND NOT EXISTS (SELECT 1 FROM edits x \
         WHERE x.dialog_id = m.dialog_id AND x.created_ns >= m.created_ns) \
     AND NOT EXISTS (SELECT 1 FROM iterations t \
         WHERE t.finished_ns IS NULL AND t.taken_dialog_id = m.dialog_id))";

/// Is the columns of a dialog, in the order [`descriptor_from`] reads them.
const SELECT_DIALOG: &str = "SELECT id, iteration_id, path, first_side, first_line, last_side, \
     last_line, state, first_iteration_id FROM dialogs";

/// Is how long a call waits for a database another process holds.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Is the insert of one state; the parameters are the edit, the path, the status, then the
/// columns of [`insert_state`].
const INSERT_STATE: &str = "INSERT INTO states \
     (edit_id, path, status, kind, content, size, hash, modified_ns, changed_ns, data, error) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

/// Is an iteration.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IterationId(i64);

/// Is the iterations from `first` to `last`, both in, whose changes make one diff: from the
/// state before `first` to the state at the end of `last`. One iteration is a span whose
/// first is its last.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// Is the first iteration.
    pub first: IterationId,
    /// Is the last iteration; the same as `first` for one iteration.
    pub last: IterationId,
}

impl Span {
    /// Returns the span of `iteration` alone.
    pub fn one(iteration: IterationId) -> Span {
        Span {
            first: iteration,
            last: iteration,
        }
    }
}

/// Is an edit: the changes of files written at once. Edits are ordered as they were made.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct EditId(i64);

/// Is the state of one file written by one edit.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateId(i64);

/// Is the open iteration.
pub struct Iteration {
    /// Is the iteration.
    pub id: IterationId,
    /// Is when it was opened, in nanoseconds since the Unix epoch.
    pub opened_ns: i128,
    /// Is the dialog the agent took and has not answered yet.
    pub taken: Option<DialogId>,
    /// Is whether a stop was held for the taken dialog.
    pub held: bool,
}

/// Is a session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SessionId(i64);

/// Is a session: a mark on an iteration, from which the reviewer follows the changes.
pub struct Session {
    /// Is the session.
    pub id: SessionId,
    /// Is its name; `None` for the session of the whole history: marked on the first
    /// iteration by `create`, it is never deleted.
    pub name: Option<String>,
    /// Is the iteration it is marked on; the session is the iterations after it.
    pub mark: IterationId,
    /// Is whether it is the active one.
    pub active: bool,
    /// Is the conversation gloss itself had with the agent in it, if any, by the agent's id.
    pub conversation: Option<String>,
}

/// Is a closed iteration.
pub struct ClosedIteration {
    /// Is the iteration.
    pub id: IterationId,
    /// Is how many files it changed.
    pub files: usize,
    /// Is how many of them the reviewer marked reviewed.
    pub reviewed: usize,
    /// Is how many of its dialogs are open.
    pub open_dialogs: usize,
}

/// Is a file an iteration changed, with its latest status in that iteration.
#[derive(Clone)]
pub struct ChangedFile {
    /// Is the path from the project root.
    pub path: RelPath,
    /// Is what happened to the file in the iteration.
    pub status: Status,
}

/// Is a dialog.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DialogId(i64);

/// Shows the dialog as its number, by which the agent names it in commands.
impl std::fmt::Display for DialogId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl DialogId {
    /// Returns the dialog named by `number` as [`Display`](std::fmt::Display) shows it, or
    /// `None` when `number` cannot name one. Whether the dialog exists is not checked.
    pub fn parse(number: &str) -> Option<DialogId> {
        number.parse().ok().map(DialogId)
    }
}

/// Is who wrote a message.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Author {
    /// Is the person reviewing the work.
    Reviewer,
    /// Is the agent.
    Agent,
}

/// Is whether a dialog waits for something.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogState {
    /// Is a dialog that is not settled.
    Open,
    /// Is a dialog the reviewer closed.
    Closed,
}

/// Is what is known of a dialog without its messages.
pub struct DialogDescriptor {
    /// Is the dialog.
    pub id: DialogId,
    /// Is the iteration it was started in: the last of the diff it was started on. From it
    /// the dialog is carried through the history.
    pub iteration: IterationId,
    /// Is the first iteration of that diff; the same as `iteration` for the diff of one.
    pub first: IterationId,
    /// Is whether it is open.
    pub state: DialogState,
    /// Is the lines it points to.
    pub target: Target,
}

impl DialogDescriptor {
    /// Returns the iterations of the diff the dialog was started on.
    pub fn span(&self) -> Span {
        Span {
            first: self.first,
            last: self.iteration,
        }
    }
}

/// Is a dialog with its messages, in order; there is always at least one.
pub struct Dialog {
    /// Is what is known of the dialog.
    pub data: DialogDescriptor,
    /// Is the messages, oldest first.
    pub messages: Vec<Message>,
    /// Is the agent's edits for the dialog that the system closed: it took the dialog and
    /// stopped without answering. Oldest first.
    pub unanswered: Vec<AgentEdit>,
}

/// Is a message.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MessageId(i64);

/// Is a message of a dialog.
pub struct Message {
    /// Is the message.
    pub id: MessageId,
    /// Is whether the reviewer can still change it: theirs, not answered and its dialog not
    /// taken by the agent.
    pub editable: bool,
    /// Is who wrote it.
    pub author: Author,
    /// Is the text.
    pub text: String,
    /// Is when it was written, in nanoseconds since the Unix epoch.
    pub created_ns: i128,
    /// Is the agent's edit this answer closed: what it changed for the dialog since it took
    /// it. `None` for an answer in words and for the reviewer's messages.
    pub edit: Option<AgentEdit>,
    /// Is the diff the message is about; `None` when it is about the lines of the dialog in
    /// its own iteration.
    pub about: Option<About>,
    /// Is the lines of that diff the message points to; `None` when it is about the whole
    /// file.
    pub lines: Option<Target>,
}

/// Is the diff a message of the reviewer is about, besides the lines of its dialog.
pub enum About {
    /// Is a file of an edit of the agent, as that edit alone changed it.
    Edit(EditedFile),
    /// Is the file of the dialog as a later iteration changed it.
    Iteration(IterationId),
}

impl About {
    /// Returns which diff it is.
    pub fn diff(&self) -> DiffOf {
        match self {
            About::Edit(file) => DiffOf::Edit(file.state),
            About::Iteration(iteration) => DiffOf::Iteration(*iteration),
        }
    }
}

/// Is a diff of the file a message is about: of an edit, by the state the edit wrote, or of a
/// later iteration, on the file of the dialog.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffOf {
    /// Is the file of an edit, as that edit alone changed it.
    Edit(StateId),
    /// Is the file of the dialog as a later iteration changed it.
    Iteration(IterationId),
}

/// Is what of a diff a message of the reviewer is about.
pub struct OnDiff {
    /// Is the diff.
    pub diff: DiffOf,
    /// Is the lines of the diff; `None` for the whole file. Its file is that of the diff.
    pub lines: Option<Target>,
}

/// Is what the agent changed for a dialog between taking it and the end of the take.
pub struct AgentEdit {
    /// Is the edit.
    pub id: EditId,
    /// Is the iteration the changes are in.
    pub iteration: IterationId,
    /// Is the files changed, by path; empty when the agent changed none.
    pub files: Vec<EditedFile>,
    /// Is when the take ended, in nanoseconds since the Unix epoch.
    pub created_ns: i128,
}

/// Is a file one edit changed: its state in the edit, the edit and its iteration.
pub struct EditedFile {
    /// Is the state of the file the edit wrote.
    pub state: StateId,
    /// Is the edit.
    pub edit: EditId,
    /// Is the iteration of the edit.
    pub iteration: IterationId,
    /// Is the path and what the edit did to the file.
    pub file: ChangedFile,
}

/// Is what is kept of a file on both sides of an iteration.
pub struct Versions {
    /// Is the content before the iteration; `None` when there was none: the file did not
    /// exist, was deleted or was ignored.
    pub before: Option<Content>,
    /// Is the content at the end of the iteration; `None` when there is none.
    pub after: Option<Content>,
}

/// Is the latest recorded state of a file gloss follows.
pub struct Recorded {
    /// Is what was known of the file without reading it.
    pub metadata: Metadata,
    /// Is the hash of the content; `None` for a large or an unreadable file.
    pub hash: Option<String>,
    /// Is the text of the error of a file that could not be read.
    pub error: Option<String>,
}

/// Is the latest recorded states of the files that are not deleted.
#[derive(Default)]
pub struct Latest {
    /// Is the states of the files gloss follows, by path.
    pub tracked: HashMap<RelPath, Recorded>,
    /// Is the paths of the files recorded as ignored: gloss does not follow them.
    pub ignored: HashSet<RelPath>,
}

/// Is a tour.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TourId(i64);

/// Shows the tour as its number.
impl std::fmt::Display for TourId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Is a tour: the places in the code the agent points the reviewer to, in answer to a
/// question.
pub struct Tour {
    /// Is the tour.
    pub id: TourId,
    /// Is the iteration at whose end its lines are.
    pub iteration: IterationId,
    /// Is the question it answers.
    pub question: String,
    /// Is whether the stops are a set of places, not a route: their order says nothing.
    pub list: bool,
    /// Is whether the reviewer has opened it.
    pub opened: bool,
    /// Is the stops, in order; there is always at least one.
    pub stops: Vec<Stop>,
}

/// Is a place of a tour.
#[derive(Clone)]
pub struct Stop {
    /// Is the file.
    pub file: RelPath,
    /// Is the lines of the file, counted from 1; `None` for the whole file.
    pub lines: Option<RangeInclusive<usize>>,
    /// Is a few words on what is there.
    pub note: Option<String>,
}

/// Is how much the history holds now.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Footprint {
    /// Is how many files gloss follows: their latest state is neither deleted nor ignored.
    pub tracked: usize,
    /// Is how many paths are recorded as ignored: gloss does not follow them.
    pub ignored: usize,
    /// Is how many bytes the database takes.
    pub bytes: u64,
}

/// Is the new snapshot of a file whose content did not change.
pub struct NewSnapshot {
    /// Is the path of the file.
    pub path: RelPath,
    /// Is the times of the file now.
    pub snapshot: Snapshot,
}

/// Is the storage of the history as the rest of gloss sees it.
pub trait Storage {
    /// Creates at `database` the history of a project connected for `agent`: the first
    /// iteration, opened and closed at `now_ns`, holds one edit of the system in which every
    /// file of `files` is added; the session of the whole history, active, is marked on it.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the first error of `files`, or the error of the database.
    fn create<I>(&self, database: &Path, now_ns: i128, agent: Agent, files: I) -> io::Result<()>
    where
        I: IntoIterator<Item = io::Result<FileState>>;

    /// Returns the agents the project is connected for. A database of another version of the
    /// schema is read too: the project is disconnected by them.
    ///
    /// # Errors
    ///
    /// Returns the error of the database, also for a database created before the agents were
    /// recorded.
    fn agents(&self, database: &Path) -> io::Result<Vec<Agent>>;

    /// Returns the open iteration, if there is one; there is at most one.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn open_iteration(&self, database: &Path) -> io::Result<Option<Iteration>>;

    /// Adds the person's prompt `text`, sent at `now_ns`, to the open iteration; when there is
    /// none, opens one at `now_ns`. `None` is a prompt that is not the person's: the iteration
    /// is opened, and nothing is added to it.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn add_prompt(&self, database: &Path, text: Option<&str>, now_ns: i128) -> io::Result<()>;

    /// Closes `iteration` at `now_ns` with `changes`.
    ///
    /// With `taken`, the dialog the agent took and did not answer, the changes are written as
    /// the agent's edit for it without an answer, even when there are none: the edit was closed
    /// by the system, not by the agent. Otherwise they are one edit of the system, when there
    /// are any. When `iteration` is not open any more, nothing is done.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn close_iteration(
        &self,
        database: &Path,
        iteration: IterationId,
        now_ns: i128,
        changes: Vec<Change>,
        taken: Option<DialogId>,
    ) -> io::Result<()>;

    /// Notes that a stop of the agent in `iteration` was held for the dialog it took and did
    /// not answer; the next stop is not held.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn hold_stop(&self, database: &Path, iteration: IterationId) -> io::Result<()>;

    /// Writes `changes` to the open `iteration` as one edit of the system, when there are any,
    /// and takes `dialog` in it at `now_ns`: what the agent changes from here until it answers
    /// is the dialog's.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn take_dialog(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<()>;

    /// Adds the agent's answer `text` to `dialog`, taken in the open `iteration`, and closes its
    /// window at `now_ns`: `changes` are written as the agent's edit for the dialog, answered by
    /// this message, and the dialog is no longer taken.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn answer_taken(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        text: &str,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<()>;

    /// Removes the open `iteration` that changed nothing: its prompts, and its edits with their
    /// states, if any. Its tours move to the last closed iteration, whose files are the same.
    /// The caller checks that it changed nothing ([`Storage::has_edits`]); dialogs and marks
    /// never point to an open iteration. When `iteration` is not open any more, nothing is done.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn delete_iteration(&self, database: &Path, iteration: IterationId) -> io::Result<()>;

    /// Returns whether `iteration` has an edit, made before it is closed.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn has_edits(&self, database: &Path, iteration: IterationId) -> io::Result<bool>;

    /// Returns the closed iterations, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn closed_iterations(&self, database: &Path) -> io::Result<Vec<ClosedIteration>>;

    /// Returns the files of `iteration` the reviewer marked reviewed, by path.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn reviewed_files(&self, database: &Path, iteration: IterationId) -> io::Result<Vec<RelPath>>;

    /// Marks `file` of `iteration` reviewed, or takes the mark off when not `reviewed`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn set_reviewed(
        &self,
        database: &Path,
        iteration: IterationId,
        file: &RelPath,
        reviewed: bool,
    ) -> io::Result<()>;

    /// Returns the newest closed iteration.
    ///
    /// A closed iteration is never removed, so another answer means the list changed. The
    /// query is cheap enough to ask it often.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn last_closed_iteration(&self, database: &Path) -> io::Result<Option<IterationId>>;

    /// Returns the latest state of every file that is not deleted.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn latest_states(&self, database: &Path) -> io::Result<Latest>;

    /// Replaces the snapshot in the latest state of the files of `snapshots`. The snapshot is a
    /// cache for telling a change, not history: no edit is written.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn update_snapshots(&self, database: &Path, snapshots: &[NewSnapshot]) -> io::Result<()>;

    /// Returns how much the history at `database` holds now: the files it follows, the paths
    /// it records as ignored, the bytes of the database.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn footprint(&self, database: &Path) -> io::Result<Footprint>;

    /// Returns the texts of the person's prompts in the iterations of `span`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn prompts(&self, database: &Path, span: Span) -> io::Result<Vec<String>>;

    /// Returns the files the iterations of `span` changed, by path, each with its latest
    /// status in them.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn iteration_files(&self, database: &Path, span: Span) -> io::Result<Vec<ChangedFile>>;

    /// Returns what is kept of `file` before the first iteration of `span` and at the end of
    /// its last.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn file_versions(&self, database: &Path, span: Span, file: &RelPath) -> io::Result<Versions>;

    /// Returns what is kept of `file` right before `edit` and in it: the diff of this edit
    /// alone, without what other edits of its iteration changed.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn edit_versions(&self, database: &Path, edit: EditId, file: &RelPath) -> io::Result<Versions>;

    /// Returns the paths marked as reported.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn reported_paths(&self, database: &Path) -> io::Result<HashSet<RelPath>>;

    /// Marks the paths `add` and removes the marks of `remove`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn set_reported(&self, database: &Path, add: &[RelPath], remove: &[RelPath]) -> io::Result<()>;

    /// Starts on the diff of `span`, at `now_ns`, an open dialog on `target` with the first
    /// message, the reviewer's `text`, and returns it: only the reviewer starts dialogs. A
    /// dialog never lacks a message: either both are written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn create_dialog(
        &self,
        database: &Path,
        span: Span,
        target: &Target,
        text: &str,
        now_ns: i128,
    ) -> io::Result<DialogId>;

    /// Returns `dialog` with its messages, or `None` when the active session has no such
    /// dialog: a dialog of another session is not read.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn read_dialog(&self, database: &Path, dialog: DialogId) -> io::Result<Option<Dialog>>;

    /// Returns the dialogs of the diff of `span` with their messages, oldest first: those
    /// started on it; on the diff of one iteration, also those started on a span that ends
    /// with it.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn read_span_dialogs(&self, database: &Path, span: Span) -> io::Result<Vec<Dialog>>;

    /// Returns every dialog of the active session with its messages, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn read_dialogs(&self, database: &Path) -> io::Result<Vec<Dialog>>;

    /// Adds to `dialog` a message by `author` with `text`, written at `now_ns`; `about` is what
    /// of which diff the message is about, besides the lines of the dialog.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn add_message(
        &self,
        database: &Path,
        dialog: DialogId,
        author: Author,
        text: &str,
        now_ns: i128,
        about: Option<&OnDiff>,
    ) -> io::Result<()>;

    /// Returns the dialogs of the active session that wait for the agent, oldest first: open,
    /// with the last message by the reviewer.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn pending_dialogs(&self, database: &Path) -> io::Result<Vec<DialogId>>;

    /// Returns the files of the dialogs that wait for the agent, by dialog and path: the file
    /// each is on, and the files of the agent's edits its reviewer wrote about.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn pending_dialog_files(&self, database: &Path) -> io::Result<Vec<(DialogId, RelPath)>>;

    /// Returns the files the edits of the system in `iteration` changed, by path: what changed
    /// outside the window of a dialog taken.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn system_edit_files(
        &self,
        database: &Path,
        iteration: IterationId,
    ) -> io::Result<Vec<RelPath>>;

    /// Sets the state of `dialog` to `state`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn set_dialog_state(
        &self,
        database: &Path,
        dialog: DialogId,
        state: DialogState,
    ) -> io::Result<()>;

    /// Replaces the text of `message` with `text`, when the reviewer can still change it.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn edit_message(&self, database: &Path, message: MessageId, text: &str) -> io::Result<()>;

    /// Deletes `message`, when the reviewer can still change it; the first message of a dialog
    /// goes with the whole dialog.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn delete_message(&self, database: &Path, message: MessageId) -> io::Result<()>;

    /// Returns the sessions, in the order of their marks, then of their creation.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn sessions(&self, database: &Path) -> io::Result<Vec<Session>>;

    /// Marks the session `name` on the last closed iteration at `now_ns` and makes it the
    /// active one.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn create_session(&self, database: &Path, name: &str, now_ns: i128) -> io::Result<()>;

    /// Makes `session` the active one.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn activate_session(&self, database: &Path, session: SessionId) -> io::Result<()>;

    /// Keeps `conversation`, the one gloss itself has with the agent in `session`, by the
    /// agent's id, instead of the one before.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn set_conversation(
        &self,
        database: &Path,
        session: SessionId,
        conversation: &str,
    ) -> io::Result<()>;

    /// Deletes the mark of `session`, unless it is the active one or the session of the whole
    /// history.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn delete_session(&self, database: &Path, session: SessionId) -> io::Result<()>;

    /// Writes at `now_ns` the tour answering `question` with `stops`, a set of places when
    /// `list`, whose lines are those at the end of `iteration`; returns it.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn create_tour(
        &self,
        database: &Path,
        iteration: IterationId,
        question: &str,
        list: bool,
        stops: &[Stop],
        now_ns: i128,
    ) -> io::Result<TourId>;

    /// Returns the tours of the active session whose iteration is closed, newest first: those
    /// whose lines are at the end of its mark or later.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn tours(&self, database: &Path) -> io::Result<Vec<Tour>>;

    /// Notes that the reviewer opened `tour`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn open_tour(&self, database: &Path, tour: TourId) -> io::Result<()>;

    /// Deletes `tour` with its stops.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn delete_tour(&self, database: &Path, tour: TourId) -> io::Result<()>;
}

/// Is the storage in an SQLite file.
#[derive(Clone, Copy)]
pub struct SqliteStorage;

impl Storage for SqliteStorage {
    fn create<I>(&self, database: &Path, now_ns: i128, agent: Agent, files: I) -> io::Result<()>
    where
        I: IntoIterator<Item = io::Result<FileState>>,
    {
        let now = to_db(now_ns)?;
        let mut connection = Connection::open(database).map_err(io::Error::other)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;
        transaction
            .execute_batch(SCHEMA)
            .map_err(io::Error::other)?;
        transaction
            .pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO agents (name) VALUES (?1)",
                params![agent_name(agent)],
            )
            .map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO iterations (started_ns, finished_ns) VALUES (?1, ?1)",
                params![now],
            )
            .map_err(io::Error::other)?;
        let iteration = transaction.last_insert_rowid();

        transaction
            .execute(
                "INSERT INTO sessions (name, iteration_id, active, created_ns) \
                 VALUES (NULL, ?1, 1, ?2)",
                params![iteration, now],
            )
            .map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO edits (iteration_id, author, created_ns) VALUES (?1, 'system', ?2)",
                params![iteration, now],
            )
            .map_err(io::Error::other)?;
        let edit = transaction.last_insert_rowid();

        {
            let mut insert = transaction
                .prepare(INSERT_STATE)
                .map_err(io::Error::other)?;

            for file in files {
                insert_state(&mut insert, edit, Status::Added, file?)?;
            }
        }

        transaction.commit().map_err(io::Error::other)
    }

    fn agents(&self, database: &Path) -> io::Result<Vec<Agent>> {
        let connection = open_any_version(database)?;
        let mut select = connection
            .prepare("SELECT name FROM agents ORDER BY name")
            .map_err(io::Error::other)?;

        let names = select
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(io::Error::other)?;

        names.iter().map(|name| agent_from_name(name)).collect()
    }

    fn open_iteration(&self, database: &Path) -> io::Result<Option<Iteration>> {
        let connection = open_existing(database)?;

        let row: Option<(i64, i64, Option<i64>, bool)> = connection
            .query_row(
                "SELECT id, started_ns, taken_dialog_id, stop_held FROM iterations \
                 WHERE finished_ns IS NULL",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(io::Error::other)?;

        Ok(row.map(|(id, started_ns, taken, held)| Iteration {
            id: IterationId(id),
            opened_ns: i128::from(started_ns),
            taken: taken.map(DialogId),
            held,
        }))
    }

    fn add_prompt(&self, database: &Path, text: Option<&str>, now_ns: i128) -> io::Result<()> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        // Immediate: the write lock is taken before the lookup, so that two prompts at once
        // cannot both find no iteration and open two.
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;

        let open: Option<i64> = transaction
            .query_row(
                "SELECT id FROM iterations WHERE finished_ns IS NULL",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(io::Error::other)?;

        let iteration = if let Some(iteration) = open {
            iteration
        } else {
            transaction
                .execute(
                    "INSERT INTO iterations (started_ns) VALUES (?1)",
                    params![now],
                )
                .map_err(io::Error::other)?;
            transaction.last_insert_rowid()
        };

        if let Some(text) = text {
            transaction
                .execute(
                    "INSERT INTO prompts (iteration_id, text, created_ns) VALUES (?1, ?2, ?3)",
                    params![iteration, text, now],
                )
                .map_err(io::Error::other)?;
        }

        transaction.commit().map_err(io::Error::other)
    }

    fn close_iteration(
        &self,
        database: &Path,
        iteration: IterationId,
        now_ns: i128,
        changes: Vec<Change>,
        taken: Option<DialogId>,
    ) -> io::Result<()> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;
        if !is_open(&transaction, iteration)? {
            return Ok(());
        }

        match taken {
            Some(dialog) => insert_agent_edit(&transaction, iteration, dialog, None, now, changes)?,
            None if !changes.is_empty() => {
                insert_system_edit(&transaction, iteration, now, changes)?;
            }
            None => {}
        }
        transaction
            .execute(
                "UPDATE iterations SET finished_ns = ?1, taken_dialog_id = NULL WHERE id = ?2",
                params![now, iteration.0],
            )
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }

    fn hold_stop(&self, database: &Path, iteration: IterationId) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute(
                "UPDATE iterations SET stop_held = 1 WHERE id = ?1",
                params![iteration.0],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn take_dialog(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<()> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        // Without changes there is no edit: an empty one would only say that nothing happened.
        if !changes.is_empty() {
            insert_system_edit(&transaction, iteration, now, changes)?;
        }
        transaction
            .execute(
                "UPDATE iterations SET taken_dialog_id = ?1 WHERE id = ?2",
                params![dialog.0, iteration.0],
            )
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }

    fn delete_iteration(&self, database: &Path, iteration: IterationId) -> io::Result<()> {
        let mut connection = open_existing(database)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;
        if !is_open(&transaction, iteration)? {
            return Ok(());
        }

        transaction
            .execute(
                "DELETE FROM states WHERE edit_id IN \
                 (SELECT id FROM edits WHERE iteration_id = ?1)",
                params![iteration.0],
            )
            .map_err(io::Error::other)?;
        for table in ["edits", "prompts"] {
            transaction
                .execute(
                    &format!("DELETE FROM {table} WHERE iteration_id = ?1"),
                    params![iteration.0],
                )
                .map_err(io::Error::other)?;
        }
        // An iteration is deleted when it changed nothing: the files at its end are those at
        // the end of the last closed one, and so are the lines of its tours.
        transaction
            .execute(
                "UPDATE tours SET iteration_id = \
                 (SELECT MAX(id) FROM iterations WHERE finished_ns IS NOT NULL) \
                 WHERE iteration_id = ?1",
                params![iteration.0],
            )
            .map_err(io::Error::other)?;
        transaction
            .execute("DELETE FROM iterations WHERE id = ?1", params![iteration.0])
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }

    fn answer_taken(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        text: &str,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<()> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO messages (dialog_id, author, text, created_ns) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![dialog.0, author_name(Author::Agent), text, now],
            )
            .map_err(io::Error::other)?;
        let message = transaction.last_insert_rowid();
        insert_agent_edit(&transaction, iteration, dialog, Some(message), now, changes)?;
        transaction
            .execute(
                "UPDATE iterations SET taken_dialog_id = NULL WHERE id = ?1",
                params![iteration.0],
            )
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }

    fn has_edits(&self, database: &Path, iteration: IterationId) -> io::Result<bool> {
        let connection = open_existing(database)?;

        connection
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM edits WHERE iteration_id = ?1)",
                params![iteration.0],
                |row| row.get(0),
            )
            .map_err(io::Error::other)
    }

    fn closed_iterations(&self, database: &Path) -> io::Result<Vec<ClosedIteration>> {
        let connection = open_existing(database)?;
        // Left joins: the first iteration of an empty project has an edit without states. The
        // dialogs are counted apart: joined, they would multiply the states.
        let mut select = connection
            .prepare(
                "SELECT i.id, COUNT(DISTINCT s.path), \
                     (SELECT COUNT(*) FROM dialogs d \
                      WHERE d.iteration_id = i.id AND d.state = ?1), \
                     (SELECT COUNT(*) FROM reviewed r WHERE r.iteration_id = i.id) \
                 FROM iterations i \
                 LEFT JOIN edits e ON e.iteration_id = i.id \
                 LEFT JOIN states s ON s.edit_id = e.id \
                 WHERE i.finished_ns IS NOT NULL \
                 GROUP BY i.id ORDER BY i.id",
            )
            .map_err(io::Error::other)?;

        let rows = select
            .query_map(params![state_name(DialogState::Open)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(io::Error::other)?;

        let mut iterations = Vec::new();
        for row in rows {
            let (id, files, open_dialogs, reviewed) = row.map_err(io::Error::other)?;
            iterations.push(ClosedIteration {
                id: IterationId(id),
                files: usize::try_from(files).map_err(io::Error::other)?,
                reviewed: usize::try_from(reviewed).map_err(io::Error::other)?,
                open_dialogs: usize::try_from(open_dialogs).map_err(io::Error::other)?,
            });
        }

        Ok(iterations)
    }

    fn reviewed_files(&self, database: &Path, iteration: IterationId) -> io::Result<Vec<RelPath>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare("SELECT path FROM reviewed WHERE iteration_id = ?1 ORDER BY path")
            .map_err(io::Error::other)?;
        select
            .query_map(params![iteration.0], |row| {
                Ok(RelPath::from_bytes(row.get(0)?))
            })
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn set_reviewed(
        &self,
        database: &Path,
        iteration: IterationId,
        file: &RelPath,
        reviewed: bool,
    ) -> io::Result<()> {
        let connection = open_existing(database)?;

        let sql = if reviewed {
            "INSERT OR IGNORE INTO reviewed (iteration_id, path) VALUES (?1, ?2)"
        } else {
            "DELETE FROM reviewed WHERE iteration_id = ?1 AND path = ?2"
        };
        connection
            .execute(sql, params![iteration.0, file.as_bytes()])
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn last_closed_iteration(&self, database: &Path) -> io::Result<Option<IterationId>> {
        let connection = open_existing(database)?;

        let id: Option<i64> = connection
            .query_row(
                "SELECT MAX(id) FROM iterations WHERE finished_ns IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .map_err(io::Error::other)?;

        Ok(id.map(IterationId))
    }

    fn latest_states(&self, database: &Path) -> io::Result<Latest> {
        let connection = open_existing(database)?;
        let mut select = connection
            .prepare(
                "SELECT id, path, status, kind, size, hash, modified_ns, changed_ns, error \
                 FROM states \
                 WHERE id IN (SELECT MAX(id) FROM states GROUP BY path) \
                 AND status != 'deleted'",
            )
            .map_err(io::Error::other)?;

        // An ignored row has only its path, so the other columns are read as optional.
        let rows = select
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            })
            .map_err(io::Error::other)?;

        let mut latest = Latest::default();
        for row in rows {
            let (id, path, status, kind, size, hash, modified_ns, changed_ns, error) =
                row.map_err(io::Error::other)?;
            let path = RelPath::from_bytes(path);
            if status == "ignored" {
                latest.ignored.insert(path);
                continue;
            }

            let (Some(kind), Some(size), Some(modified_ns), Some(changed_ns)) =
                (kind, size, modified_ns, changed_ns)
            else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("state {id} in the database has no type, size or times"),
                ));
            };
            let recorded = Recorded {
                metadata: Metadata {
                    kind: kind_from_name(&kind)?,
                    size: u64::try_from(size).map_err(io::Error::other)?,
                    snapshot: Snapshot {
                        modified_ns: i128::from(modified_ns),
                        changed_ns: i128::from(changed_ns),
                    },
                },
                hash,
                error,
            };
            latest.tracked.insert(path, recorded);
        }

        Ok(latest)
    }

    fn footprint(&self, database: &Path) -> io::Result<Footprint> {
        let connection = open_existing(database)?;
        let (tracked, ignored): (i64, i64) = connection
            .query_row(
                "SELECT COUNT(*) FILTER (WHERE status != 'ignored'), \
                 COUNT(*) FILTER (WHERE status = 'ignored') FROM states \
                 WHERE id IN (SELECT MAX(id) FROM states GROUP BY path) \
                 AND status != 'deleted'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(io::Error::other)?;
        // The journal is a file of its own only while a write goes on: the database is its
        // pages.
        let bytes: i64 = connection
            .query_row(
                "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
                [],
                |row| row.get(0),
            )
            .map_err(io::Error::other)?;

        Ok(Footprint {
            tracked: usize::try_from(tracked).map_err(io::Error::other)?,
            ignored: usize::try_from(ignored).map_err(io::Error::other)?,
            bytes: u64::try_from(bytes).map_err(io::Error::other)?,
        })
    }

    fn update_snapshots(&self, database: &Path, snapshots: &[NewSnapshot]) -> io::Result<()> {
        if snapshots.is_empty() {
            return Ok(());
        }
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        {
            let mut update = transaction
                .prepare(
                    "UPDATE states SET modified_ns = ?1, changed_ns = ?2 \
                     WHERE id = (SELECT MAX(id) FROM states WHERE path = ?3)",
                )
                .map_err(io::Error::other)?;

            for file in snapshots {
                update
                    .execute(params![
                        to_db(file.snapshot.modified_ns)?,
                        to_db(file.snapshot.changed_ns)?,
                        file.path.as_bytes()
                    ])
                    .map_err(io::Error::other)?;
            }
        }

        transaction.commit().map_err(io::Error::other)
    }

    fn prompts(&self, database: &Path, span: Span) -> io::Result<Vec<String>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare("SELECT text FROM prompts WHERE iteration_id BETWEEN ?1 AND ?2 ORDER BY id")
            .map_err(io::Error::other)?;
        select
            .query_map(params![span.first.0, span.last.0], |row| row.get(0))
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn iteration_files(&self, database: &Path, span: Span) -> io::Result<Vec<ChangedFile>> {
        let connection = open_existing(database)?;
        let mut select = connection
            .prepare(
                "SELECT path, status FROM states WHERE id IN ( \
                     SELECT MAX(s.id) FROM states s JOIN edits e ON e.id = s.edit_id \
                     WHERE e.iteration_id BETWEEN ?1 AND ?2 GROUP BY s.path \
                 ) ORDER BY path",
            )
            .map_err(io::Error::other)?;

        let rows = select
            .query_map(params![span.first.0, span.last.0], |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(io::Error::other)?;

        let mut files = Vec::new();
        for row in rows {
            let (path, status) = row.map_err(io::Error::other)?;
            files.push(ChangedFile {
                path: RelPath::from_bytes(path),
                status: status_from_name(&status)?,
            });
        }

        Ok(files)
    }

    fn file_versions(&self, database: &Path, span: Span, file: &RelPath) -> io::Result<Versions> {
        let connection = open_existing(database)?;
        let content_in = |comparison: &str, iteration: IterationId| {
            latest_content(
                &connection,
                &format!("e.iteration_id {comparison} ?2"),
                file,
                iteration.0,
            )
        };

        Ok(Versions {
            before: content_in("<", span.first)?,
            after: content_in("<=", span.last)?,
        })
    }

    fn edit_versions(&self, database: &Path, edit: EditId, file: &RelPath) -> io::Result<Versions> {
        let connection = open_existing(database)?;
        // Edits are numbered in the order they are made, across iterations.
        let content_in = |comparison: &str| {
            latest_content(&connection, &format!("e.id {comparison} ?2"), file, edit.0)
        };

        Ok(Versions {
            before: content_in("<")?,
            after: content_in("=")?,
        })
    }

    fn reported_paths(&self, database: &Path) -> io::Result<HashSet<RelPath>> {
        let connection = open_existing(database)?;
        let mut select = connection
            .prepare("SELECT path FROM reported_unreadable")
            .map_err(io::Error::other)?;

        select
            .query_map([], |row| row.get::<_, Vec<u8>>(0).map(RelPath::from_bytes))
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<_>>()
            .map_err(io::Error::other)
    }

    fn set_reported(&self, database: &Path, add: &[RelPath], remove: &[RelPath]) -> io::Result<()> {
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        {
            let mut insert = transaction
                .prepare("INSERT OR IGNORE INTO reported_unreadable (path) VALUES (?1)")
                .map_err(io::Error::other)?;
            for path in add {
                insert
                    .execute(params![path.as_bytes()])
                    .map_err(io::Error::other)?;
            }

            let mut delete = transaction
                .prepare("DELETE FROM reported_unreadable WHERE path = ?1")
                .map_err(io::Error::other)?;
            for path in remove {
                delete
                    .execute(params![path.as_bytes()])
                    .map_err(io::Error::other)?;
            }
        }

        transaction.commit().map_err(io::Error::other)
    }

    fn create_dialog(
        &self,
        database: &Path,
        span: Span,
        target: &Target,
        text: &str,
        now_ns: i128,
    ) -> io::Result<DialogId> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO dialogs (first_iteration_id, iteration_id, path, first_side, \
                 first_line, last_side, last_line, state, created_ns) \
                 VALUES (?9, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    span.last.0,
                    target.file.as_bytes(),
                    side_name(target.first.side),
                    line_to_db(target.first.line)?,
                    side_name(target.last.side),
                    line_to_db(target.last.line)?,
                    state_name(DialogState::Open),
                    now,
                    span.first.0
                ],
            )
            .map_err(io::Error::other)?;
        let dialog = transaction.last_insert_rowid();

        transaction
            .execute(
                "INSERT INTO messages (dialog_id, author, text, created_ns) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![dialog, author_name(Author::Reviewer), text, now],
            )
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)?;

        Ok(DialogId(dialog))
    }

    fn read_dialog(&self, database: &Path, dialog: DialogId) -> io::Result<Option<Dialog>> {
        let connection = open_existing(database)?;

        Ok(load_dialogs(&connection, "d.id = ?1", &[dialog.0])?.pop())
    }

    fn read_span_dialogs(&self, database: &Path, span: Span) -> io::Result<Vec<Dialog>> {
        let connection = open_existing(database)?;

        load_dialogs(
            &connection,
            "d.iteration_id = ?2 AND (d.first_iteration_id = ?1 OR ?1 = ?2)",
            &[span.first.0, span.last.0],
        )
    }

    fn read_dialogs(&self, database: &Path) -> io::Result<Vec<Dialog>> {
        let connection = open_existing(database)?;

        // Ids start from 1: every dialog has one above 0.
        load_dialogs(&connection, "1", &[])
    }

    fn add_message(
        &self,
        database: &Path,
        dialog: DialogId,
        author: Author,
        text: &str,
        now_ns: i128,
        about: Option<&OnDiff>,
    ) -> io::Result<()> {
        let connection = open_existing(database)?;
        let lines = about.and_then(|about| about.lines.as_ref());
        let end = |end: Option<LineRef>| -> io::Result<(Option<&str>, Option<i64>)> {
            Ok(match end {
                Some(end) => (Some(side_name(end.side)), Some(line_to_db(end.line)?)),
                None => (None, None),
            })
        };
        let (first_side, first_line) = end(lines.map(|lines| lines.first))?;
        let (last_side, last_line) = end(lines.map(|lines| lines.last))?;
        let (state, iteration) = match about.map(|about| about.diff) {
            Some(DiffOf::Edit(state)) => (Some(state.0), None),
            Some(DiffOf::Iteration(iteration)) => (None, Some(iteration.0)),
            None => (None, None),
        };

        connection
            .execute(
                "INSERT INTO messages (dialog_id, author, text, created_ns, state_id, \
                 iteration_id, first_side, first_line, last_side, last_line) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    dialog.0,
                    author_name(author),
                    text,
                    to_db(now_ns)?,
                    state,
                    iteration,
                    first_side,
                    first_line,
                    last_side,
                    last_line
                ],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn pending_dialogs(&self, database: &Path) -> io::Result<Vec<DialogId>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare(&format!(
                "SELECT d.id FROM dialogs d WHERE {IN_SESSION} AND {PENDING} ORDER BY d.id"
            ))
            .map_err(io::Error::other)?;
        select
            .query_map(
                params![state_name(DialogState::Open), author_name(Author::Reviewer)],
                |row| row.get(0).map(DialogId),
            )
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn pending_dialog_files(&self, database: &Path) -> io::Result<Vec<(DialogId, RelPath)>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare(&format!(
                "SELECT d.id, d.path FROM dialogs d WHERE {IN_SESSION} AND {PENDING} \
                 UNION SELECT d.id, s.path FROM dialogs d \
                 JOIN messages r ON r.dialog_id = d.id AND r.author = ?2 \
                 JOIN states s ON s.id = r.state_id WHERE {IN_SESSION} AND {PENDING} \
                 ORDER BY 1, 2"
            ))
            .map_err(io::Error::other)?;
        select
            .query_map(
                params![state_name(DialogState::Open), author_name(Author::Reviewer)],
                |row| Ok((DialogId(row.get(0)?), RelPath::from_bytes(row.get(1)?))),
            )
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn system_edit_files(
        &self,
        database: &Path,
        iteration: IterationId,
    ) -> io::Result<Vec<RelPath>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare(
                "SELECT DISTINCT s.path FROM edits e JOIN states s ON s.edit_id = e.id \
                 WHERE e.iteration_id = ?1 AND e.author = 'system' ORDER BY s.path",
            )
            .map_err(io::Error::other)?;
        select
            .query_map(params![iteration.0], |row| {
                Ok(RelPath::from_bytes(row.get(0)?))
            })
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn set_dialog_state(
        &self,
        database: &Path,
        dialog: DialogId,
        state: DialogState,
    ) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute(
                "UPDATE dialogs SET state = ?1 WHERE id = ?2",
                params![state_name(state), dialog.0],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn edit_message(&self, database: &Path, message: MessageId, text: &str) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute(
                &format!("UPDATE messages AS m SET text = ?2 WHERE m.id = ?1 AND {EDITABLE}"),
                params![message.0, text],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn delete_message(&self, database: &Path, message: MessageId) -> io::Result<()> {
        let mut connection = open_existing(database)?;
        // Immediate: the agent's answer cannot come between the check and the deletion.
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;

        let found: Option<(i64, bool)> = transaction
            .query_row(
                &format!(
                    "SELECT m.dialog_id, \
                     m.id = (SELECT MIN(id) FROM messages WHERE dialog_id = m.dialog_id) \
                     FROM messages m WHERE m.id = ?1 AND {EDITABLE}"
                ),
                params![message.0],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(io::Error::other)?;
        let Some((dialog, first)) = found else {
            return Ok(());
        };

        // The agent has done nothing for a dialog whose first message can be changed: nothing
        // else points to it.
        if first {
            transaction
                .execute("DELETE FROM messages WHERE dialog_id = ?1", params![dialog])
                .map_err(io::Error::other)?;
            transaction
                .execute("DELETE FROM dialogs WHERE id = ?1", params![dialog])
                .map_err(io::Error::other)?;
        } else {
            transaction
                .execute("DELETE FROM messages WHERE id = ?1", params![message.0])
                .map_err(io::Error::other)?;
        }

        transaction.commit().map_err(io::Error::other)
    }

    fn sessions(&self, database: &Path) -> io::Result<Vec<Session>> {
        let connection = open_existing(database)?;

        let mut select = connection
            .prepare(
                "SELECT id, name, iteration_id, active, conversation FROM sessions \
                 ORDER BY iteration_id, id",
            )
            .map_err(io::Error::other)?;
        select
            .query_map([], |row| {
                Ok(Session {
                    id: SessionId(row.get(0)?),
                    name: row.get(1)?,
                    mark: IterationId(row.get(2)?),
                    active: row.get(3)?,
                    conversation: row.get(4)?,
                })
            })
            .map_err(io::Error::other)?
            .map(|row| row.map_err(io::Error::other))
            .collect()
    }

    fn create_session(&self, database: &Path, name: &str, now_ns: i128) -> io::Result<()> {
        let mut connection = open_existing(database)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io::Error::other)?;

        transaction
            .execute("UPDATE sessions SET active = 0", [])
            .map_err(io::Error::other)?;
        transaction
            .execute(
                "INSERT INTO sessions (name, iteration_id, active, created_ns) \
                 SELECT ?1, MAX(id), 1, ?2 FROM iterations WHERE finished_ns IS NOT NULL",
                params![name, to_db(now_ns)?],
            )
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }

    fn activate_session(&self, database: &Path, session: SessionId) -> io::Result<()> {
        let connection = open_existing(database)?;

        // One statement: there is exactly one active session before and after it.
        connection
            .execute(
                "UPDATE sessions SET active = (id = ?1) \
                 WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?1)",
                params![session.0],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn set_conversation(
        &self,
        database: &Path,
        session: SessionId,
        conversation: &str,
    ) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute(
                "UPDATE sessions SET conversation = ?1 WHERE id = ?2",
                params![conversation, session.0],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn delete_session(&self, database: &Path, session: SessionId) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute(
                "DELETE FROM sessions WHERE id = ?1 AND active = 0 AND name IS NOT NULL",
                params![session.0],
            )
            .map_err(io::Error::other)?;

        Ok(())
    }

    fn create_tour(
        &self,
        database: &Path,
        iteration: IterationId,
        question: &str,
        list: bool,
        stops: &[Stop],
        now_ns: i128,
    ) -> io::Result<TourId> {
        let now = to_db(now_ns)?;
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        transaction
            .execute(
                "INSERT INTO tours (iteration_id, question, list, created_ns) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![iteration.0, question, list, now],
            )
            .map_err(io::Error::other)?;
        let tour = transaction.last_insert_rowid();
        {
            let mut insert = transaction
                .prepare(
                    "INSERT INTO stops (tour_id, position, path, first_line, last_line, note) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(io::Error::other)?;
            for (position, stop) in stops.iter().enumerate() {
                let (first, last) = match &stop.lines {
                    Some(lines) => (
                        Some(line_to_db(*lines.start())?),
                        Some(line_to_db(*lines.end())?),
                    ),
                    None => (None, None),
                };
                insert
                    .execute(params![
                        tour,
                        i64::try_from(position).map_err(io::Error::other)?,
                        stop.file.as_bytes(),
                        first,
                        last,
                        stop.note
                    ])
                    .map_err(io::Error::other)?;
            }
        }

        transaction.commit().map_err(io::Error::other)?;

        Ok(TourId(tour))
    }

    fn tours(&self, database: &Path) -> io::Result<Vec<Tour>> {
        let connection = open_existing(database)?;
        let mut select = connection
            .prepare(
                "SELECT t.id, t.iteration_id, t.question, t.list, t.opened FROM tours t \
                 JOIN iterations i ON i.id = t.iteration_id \
                 WHERE i.finished_ns IS NOT NULL \
                 AND t.iteration_id >= (SELECT iteration_id FROM sessions WHERE active = 1) \
                 ORDER BY t.id DESC",
            )
            .map_err(io::Error::other)?;
        let mut tours = select
            .query_map([], |row| {
                Ok(Tour {
                    id: TourId(row.get(0)?),
                    iteration: IterationId(row.get(1)?),
                    question: row.get(2)?,
                    list: row.get(3)?,
                    opened: row.get(4)?,
                    stops: Vec::new(),
                })
            })
            .map_err(io::Error::other)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(io::Error::other)?;

        let mut select = connection
            .prepare(
                "SELECT path, first_line, last_line, note FROM stops \
                 WHERE tour_id = ?1 ORDER BY position",
            )
            .map_err(io::Error::other)?;
        for tour in &mut tours {
            let rows = select
                .query_map(params![tour.id.0], |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(io::Error::other)?;
            for row in rows {
                let (path, first, last, note) = row.map_err(io::Error::other)?;
                let line = |line: i64| usize::try_from(line).map_err(io::Error::other);
                let lines = match (first, last) {
                    (Some(first), Some(last)) => Some(line(first)?..=line(last)?),
                    _ => None,
                };
                tour.stops.push(Stop {
                    file: RelPath::from_bytes(path),
                    lines,
                    note,
                });
            }
        }

        Ok(tours)
    }

    fn open_tour(&self, database: &Path, tour: TourId) -> io::Result<()> {
        let connection = open_existing(database)?;

        connection
            .execute("UPDATE tours SET opened = 1 WHERE id = ?1", params![tour.0])
            .map(|_| ())
            .map_err(io::Error::other)
    }

    fn delete_tour(&self, database: &Path, tour: TourId) -> io::Result<()> {
        let mut connection = open_existing(database)?;
        let transaction = connection.transaction().map_err(io::Error::other)?;

        transaction
            .execute("DELETE FROM stops WHERE tour_id = ?1", params![tour.0])
            .map_err(io::Error::other)?;
        transaction
            .execute("DELETE FROM tours WHERE id = ?1", params![tour.0])
            .map_err(io::Error::other)?;

        transaction.commit().map_err(io::Error::other)
    }
}

/// Returns column `index` of `row`.
///
/// # Errors
///
/// Returns the error of the database, also for a value of another type.
fn column<T: rusqlite::types::FromSql>(row: &rusqlite::Row, index: usize) -> io::Result<T> {
    row.get(index).map_err(io::Error::other)
}

/// Returns the end of lines kept as the side named `side` and the line `line`.
///
/// # Errors
///
/// Returns an error for a side gloss does not write, or a line out of range.
fn line_ref_from(side: &str, line: i64) -> io::Result<LineRef> {
    Ok(LineRef {
        side: side_from_name(side)?,
        line: usize::try_from(line).map_err(io::Error::other)?,
    })
}

/// Returns the dialog of `row`, whose columns are those [`SELECT_DIALOG`] lists.
///
/// # Errors
///
/// Returns the error of the database, or an error for a value gloss does not write.
fn descriptor_from(row: &rusqlite::Row) -> io::Result<DialogDescriptor> {
    Ok(DialogDescriptor {
        id: DialogId(column(row, 0)?),
        iteration: IterationId(column(row, 1)?),
        target: Target {
            file: RelPath::from_bytes(column(row, 2)?),
            first: line_ref_from(&column::<String>(row, 3)?, column(row, 4)?)?,
            last: line_ref_from(&column::<String>(row, 5)?, column(row, 6)?)?,
        },
        state: state_from_name(&column::<String>(row, 7)?)?,
        first: IterationId(column(row, 8)?),
    })
}

/// Returns the file of an edit of `row`, whose columns from `from` on are the state, the edit,
/// the iteration, the path and the status; `None` when there is no file.
///
/// # Errors
///
/// Returns the error of the database, or an error for a status gloss does not write.
fn edited_from(row: &rusqlite::Row, from: usize) -> io::Result<Option<EditedFile>> {
    let Some(state) = column::<Option<i64>>(row, from)? else {
        return Ok(None);
    };

    Ok(Some(EditedFile {
        state: StateId(state),
        edit: EditId(column(row, from + 1)?),
        iteration: IterationId(column(row, from + 2)?),
        file: ChangedFile {
            path: RelPath::from_bytes(column(row, from + 3)?),
            status: status_from_name(&column::<String>(row, from + 4)?)?,
        },
    }))
}

/// Returns the row id, the dialog and the message of `row`, whose columns are: the message,
/// its dialog, the author, the text, the time; the file of an edit it is about, as
/// [`edited_from`] reads it from the sixth on; the ends of its lines from the eleventh; the
/// later iteration it is about, the file of its dialog and whether the reviewer can change it.
///
/// # Errors
///
/// Returns the error of the database, or an error for a value gloss does not write.
fn message_from(row: &rusqlite::Row) -> io::Result<(i64, DialogId, Message)> {
    let id: i64 = column(row, 0)?;
    let about = match (edited_from(row, 5)?, column::<Option<i64>>(row, 14)?) {
        (Some(edited), _) => Some(About::Edit(edited)),
        (None, Some(iteration)) => Some(About::Iteration(IterationId(iteration))),
        (None, None) => None,
    };
    // The lines are of the file of the diff: that of the edit, or that of the dialog.
    let file = match &about {
        Some(About::Edit(edited)) => Some(edited.file.path.clone()),
        Some(About::Iteration(_)) => Some(RelPath::from_bytes(column(row, 15)?)),
        None => None,
    };
    let lines = match (file, column::<Option<String>>(row, 10)?) {
        (Some(file), Some(first_side)) => Some(Target {
            file,
            first: line_ref_from(&first_side, column(row, 11)?)?,
            last: line_ref_from(&column::<String>(row, 12)?, column(row, 13)?)?,
        }),
        _ => None,
    };

    Ok((
        id,
        DialogId(column(row, 1)?),
        Message {
            id: MessageId(id),
            editable: column(row, 16)?,
            author: author_from_name(&column::<String>(row, 2)?)?,
            text: column(row, 3)?,
            created_ns: i128::from(column::<i64>(row, 4)?),
            edit: None,
            about,
            lines,
        },
    ))
}

/// Returns the content of `file` in its latest state among the edits aliased `e` that
/// `condition` selects, a condition with the parameter `?2` bound to `value`; `None` when there
/// is no such state or the file is gone in it.
///
/// # Errors
///
/// Returns the error of the database.
fn latest_content(
    connection: &Connection,
    condition: &str,
    file: &RelPath,
    value: i64,
) -> io::Result<Option<Content>> {
    let sql = format!(
        "SELECT s.content, s.data, s.error FROM states s \
         JOIN edits e ON e.id = s.edit_id \
         WHERE s.path = ?1 AND {condition} \
         ORDER BY s.id DESC LIMIT 1"
    );
    let row: Option<ContentRow> = connection
        .query_row(&sql, params![file.as_bytes(), value], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()
        .map_err(io::Error::other)?;

    match row {
        None | Some((None, _, _)) => Ok(None),
        Some((Some(content), data, error)) => content_from(&content, data, error).map(Some),
    }
}

/// Returns the dialogs of the active session that `filter` selects, a condition on the dialogs
/// aliased `d` with the parameters `values`, oldest first, with their messages and the agent's
/// edits for them.
///
/// # Errors
///
/// Returns the error of the database.
fn load_dialogs(connection: &Connection, filter: &str, values: &[i64]) -> io::Result<Vec<Dialog>> {
    let filter = format!("{IN_SESSION} AND {filter}");
    let mut select = connection
        .prepare(&format!("{SELECT_DIALOG} d WHERE {filter} ORDER BY d.id"))
        .map_err(io::Error::other)?;
    let mut dialogs = Vec::new();
    let mut rows = select
        .query(params_from_iter(values))
        .map_err(io::Error::other)?;
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        dialogs.push(Dialog {
            data: descriptor_from(row)?,
            messages: Vec::new(),
            unanswered: Vec::new(),
        });
    }
    let owner = |dialogs: &[Dialog], dialog: DialogId| {
        dialogs.iter().position(|owner| owner.data.id == dialog)
    };

    // The row of every message, to find the answer that closed an edit.
    let mut answers: HashMap<i64, (usize, usize)> = HashMap::new();
    let mut select = connection
        .prepare(&format!(
            "SELECT m.id, m.dialog_id, m.author, m.text, m.created_ns, \
             s.id, s.edit_id, e.iteration_id, s.path, s.status, \
             m.first_side, m.first_line, m.last_side, m.last_line, \
             m.iteration_id, d.path, {EDITABLE} FROM messages m \
             JOIN dialogs d ON d.id = m.dialog_id \
             LEFT JOIN states s ON s.id = m.state_id LEFT JOIN edits e ON e.id = s.edit_id \
             WHERE {filter} ORDER BY m.dialog_id, m.id"
        ))
        .map_err(io::Error::other)?;
    let mut rows = select
        .query(params_from_iter(values))
        .map_err(io::Error::other)?;
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        let (id, dialog, message) = message_from(row)?;
        if let Some(index) = owner(&dialogs, dialog) {
            answers.insert(id, (index, dialogs[index].messages.len()));
            dialogs[index].messages.push(message);
        }
    }

    // An edit comes as a row per path, in order, so the rows of one edit are together.
    let mut select = connection
        .prepare(&format!(
            "SELECT e.id, e.dialog_id, e.iteration_id, e.message_id, e.created_ns, \
             s.id, s.edit_id, e.iteration_id, s.path, s.status \
             FROM edits e JOIN dialogs d ON d.id = e.dialog_id \
             LEFT JOIN states s ON s.edit_id = e.id WHERE {filter} ORDER BY e.id, s.path"
        ))
        .map_err(io::Error::other)?;
    // The columns: the edit, the dialog, the iteration, the answer, the time, then the file as
    // `edited_from` reads it; no file for an edit without changes.
    let mut rows = select
        .query(params_from_iter(values))
        .map_err(io::Error::other)?;
    let mut edits: Vec<(i64, Option<i64>, AgentEdit)> = Vec::new();
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        let edit = EditId(column(row, 0)?);
        if edits.last().is_none_or(|last| last.2.id != edit) {
            edits.push((
                column(row, 1)?,
                column(row, 3)?,
                AgentEdit {
                    id: edit,
                    iteration: IterationId(column(row, 2)?),
                    files: Vec::new(),
                    created_ns: i128::from(column::<i64>(row, 4)?),
                },
            ));
        }
        if let (Some(file), Some(last)) = (edited_from(row, 5)?, edits.last_mut()) {
            last.2.files.push(file);
        }
    }
    for (dialog, message, edit) in edits {
        match message.and_then(|message| answers.get(&message)) {
            Some(&(index, position)) => dialogs[index].messages[position].edit = Some(edit),
            None => {
                if let Some(index) = owner(&dialogs, DialogId(dialog)) {
                    dialogs[index].unanswered.push(edit);
                }
            }
        }
    }

    Ok(dialogs)
}

/// Returns the line number `line` as the database keeps it.
///
/// # Errors
///
/// Returns an error for a number out of the range of the database.
fn line_to_db(line: usize) -> io::Result<i64> {
    i64::try_from(line).map_err(io::Error::other)
}

/// Returns the name of `side` in the database.
fn side_name(side: Side) -> &'static str {
    match side {
        Side::Before => "before",
        Side::After => "after",
    }
}

/// Returns the side named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn side_from_name(name: &str) -> io::Result<Side> {
    match name {
        "before" => Ok(Side::Before),
        "after" => Ok(Side::After),
        _ => Err(unknown("side", name)),
    }
}

/// Returns the name of `author` in the database.
fn author_name(author: Author) -> &'static str {
    match author {
        Author::Reviewer => "reviewer",
        Author::Agent => "agent",
    }
}

/// Returns the author named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn author_from_name(name: &str) -> io::Result<Author> {
    match name {
        "reviewer" => Ok(Author::Reviewer),
        "agent" => Ok(Author::Agent),
        _ => Err(unknown("author", name)),
    }
}

/// Returns the name of `state` in the database.
fn state_name(state: DialogState) -> &'static str {
    match state {
        DialogState::Open => "open",
        DialogState::Closed => "closed",
    }
}

/// Returns the dialog state named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn state_from_name(name: &str) -> io::Result<DialogState> {
    match name {
        "open" => Ok(DialogState::Open),
        "closed" => Ok(DialogState::Closed),
        _ => Err(unknown("dialog state", name)),
    }
}

/// Returns the error of a `what` named `name` that gloss does not write.
fn unknown(what: &str, name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unknown {what} in the database: {name}"),
    )
}

/// Is the columns `content`, `data` and `error` of a state's row.
type ContentRow = (Option<String>, Option<Vec<u8>>, Option<String>);

/// Returns the content named `name` in the database, with its `data` and `error` columns.
///
/// # Errors
///
/// Returns an error for a name gloss does not write, or a text without its bytes.
fn content_from(name: &str, data: Option<Vec<u8>>, error: Option<String>) -> io::Result<Content> {
    match (name, data) {
        ("text", Some(bytes)) => Ok(Content::Text(bytes)),
        ("binary", _) => Ok(Content::Binary),
        ("large", _) => Ok(Content::Large),
        ("unreadable", _) => Ok(Content::Unreadable(error.unwrap_or_default())),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("content in the database that gloss does not write: {name}"),
        )),
    }
}

/// Writes `changes` to `iteration` as one edit of the system, made at `now`, inside
/// `transaction`.
///
/// # Errors
///
/// Returns the error of the database.
fn insert_system_edit(
    transaction: &Connection,
    iteration: IterationId,
    now: i64,
    changes: Vec<Change>,
) -> io::Result<()> {
    transaction
        .execute(
            "INSERT INTO edits (iteration_id, author, created_ns) VALUES (?1, 'system', ?2)",
            params![iteration.0, now],
        )
        .map_err(io::Error::other)?;
    insert_changes(transaction, transaction.last_insert_rowid(), changes)
}

/// Writes `changes` to `iteration` as the agent's edit for `dialog`, closed by the answer
/// `message` and made at `now`, inside `transaction`; without `message` the system closed it.
/// The edit is written even without changes: it says the agent changed nothing.
///
/// # Errors
///
/// Returns the error of the database.
fn insert_agent_edit(
    transaction: &Connection,
    iteration: IterationId,
    dialog: DialogId,
    message: Option<i64>,
    now: i64,
    changes: Vec<Change>,
) -> io::Result<()> {
    transaction
        .execute(
            "INSERT INTO edits (iteration_id, author, dialog_id, message_id, created_ns) \
             VALUES (?1, 'agent', ?2, ?3, ?4)",
            params![iteration.0, dialog.0, message, now],
        )
        .map_err(io::Error::other)?;
    insert_changes(transaction, transaction.last_insert_rowid(), changes)
}

/// Writes `changes` as the states of the edit `edit`, inside `transaction`.
///
/// # Errors
///
/// Returns the error of the database.
fn insert_changes(transaction: &Connection, edit: i64, changes: Vec<Change>) -> io::Result<()> {
    let mut insert = transaction
        .prepare(INSERT_STATE)
        .map_err(io::Error::other)?;
    for change in changes {
        let status = change.status();
        match change {
            Change::Added(file) | Change::Modified(file) | Change::Unignored(file) => {
                insert_state(&mut insert, edit, status, file)?;
            }
            Change::Deleted(path) | Change::Ignored(path) => {
                insert_path(&mut insert, edit, status, &path)?;
            }
        }
    }

    Ok(())
}

/// Inserts the state `file` with `status` in the edit `edit` through the prepared
/// [`INSERT_STATE`].
///
/// # Errors
///
/// Returns the error of the database, or of a number too large for it.
fn insert_state(
    insert: &mut Statement<'_>,
    edit: i64,
    status: Status,
    file: FileState,
) -> io::Result<()> {
    let (content, data, error) = match file.content {
        Content::Text(bytes) => ("text", Some(bytes), None),
        Content::Binary => ("binary", None, None),
        Content::Large => ("large", None, None),
        Content::Unreadable(error) => ("unreadable", None, Some(error)),
    };
    let metadata = file.metadata;

    insert
        .execute(params![
            edit,
            file.path.as_bytes(),
            status_name(status),
            kind_name(metadata.kind),
            content,
            i64::try_from(metadata.size).map_err(io::Error::other)?,
            file.hash,
            to_db(metadata.snapshot.modified_ns)?,
            to_db(metadata.snapshot.changed_ns)?,
            data,
            error
        ])
        .map_err(io::Error::other)?;

    Ok(())
}

/// Inserts a state of `path` with `status` and nothing else in the edit `edit` through the
/// prepared [`INSERT_STATE`]: a deleted or ignored file has no content to keep.
///
/// # Errors
///
/// Returns the error of the database.
fn insert_path(
    insert: &mut Statement<'_>,
    edit: i64,
    status: Status,
    path: &RelPath,
) -> io::Result<()> {
    insert
        .execute(params![
            edit,
            path.as_bytes(),
            status_name(status),
            None::<&str>,
            None::<&str>,
            None::<i64>,
            None::<&str>,
            None::<i64>,
            None::<i64>,
            None::<Vec<u8>>,
            None::<&str>
        ])
        .map_err(io::Error::other)?;

    Ok(())
}

/// Opens the database at `path`, which must exist, and brings one of the version before that of
/// [`SCHEMA`] to it.
///
/// # Errors
///
/// Returns what [`open_any_version`] returns, and an error that says so when the database is
/// of another version of the schema.
fn open_existing(path: &Path) -> io::Result<Connection> {
    let mut connection = open_any_version(path)?;

    let mut version = version_of(&connection)?;
    if version == SCHEMA_VERSION - 1 {
        migrate(&mut connection)?;
        version = version_of(&connection)?;
    }
    if version != SCHEMA_VERSION {
        return Err(io::Error::other(format!(
            "the history at {} is of schema version {version}, this gloss reads version \
             {SCHEMA_VERSION}; run gloss remove and gloss init to connect the project anew",
            path.display()
        )));
    }

    Ok(connection)
}

/// Returns whether `iteration` is still open. A hook and the review may end one turn at once:
/// the one that comes second finds its iteration closed or gone.
///
/// # Errors
///
/// Returns the error of the database.
fn is_open(connection: &Connection, iteration: IterationId) -> io::Result<bool> {
    connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM iterations WHERE id = ?1 AND finished_ns IS NULL)",
            params![iteration.0],
            |row| row.get(0),
        )
        .map_err(io::Error::other)
}

/// Returns the version of the schema the database of `connection` is of.
///
/// # Errors
///
/// Returns the error of the database.
fn version_of(connection: &Connection) -> io::Result<i64> {
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(io::Error::other)
}

/// Brings the database of `connection`, of the version before that of [`SCHEMA`], to it.
/// Either all of it is done or nothing is.
///
/// # Errors
///
/// Returns the error of the database.
fn migrate(connection: &mut Connection) -> io::Result<()> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io::Error::other)?;

    // A hook and the review open the database at once: the other one may have been first.
    if version_of(&transaction)? == SCHEMA_VERSION - 1 {
        transaction
            .execute_batch(MIGRATION)
            .map_err(io::Error::other)?;
        transaction
            .pragma_update(None, "user_version", SCHEMA_VERSION)
            .map_err(io::Error::other)?;
    }

    transaction.commit().map_err(io::Error::other)
}

/// Opens the database at `path`, which must exist, whatever version of the schema it is of: a
/// missing database is an error, not a new empty one. A database another process holds is
/// waited for [`BUSY_TIMEOUT`].
///
/// # Errors
///
/// Returns the error of the database, also when there is no file at `path`.
fn open_any_version(path: &Path) -> io::Result<Connection> {
    let flags = OpenFlags::default().difference(OpenFlags::SQLITE_OPEN_CREATE);
    let connection = Connection::open_with_flags(path, flags).map_err(io::Error::other)?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(io::Error::other)?;

    Ok(connection)
}

/// Returns `ns` as the database keeps it.
///
/// # Errors
///
/// Returns an error for a time out of the range of the database.
fn to_db(ns: i128) -> io::Result<i64> {
    i64::try_from(ns).map_err(io::Error::other)
}

/// Returns the name of `agent` in the database; it is not the name on the command line, which
/// may change while written databases do not.
fn agent_name(agent: Agent) -> &'static str {
    match agent {
        Agent::ClaudeCode => "claude-code",
        Agent::Codex => "codex",
    }
}

/// Returns the agent named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn agent_from_name(name: &str) -> io::Result<Agent> {
    match name {
        "claude-code" => Ok(Agent::ClaudeCode),
        "codex" => Ok(Agent::Codex),
        _ => Err(unknown("agent", name)),
    }
}

/// Returns the name of `kind` in the database.
fn kind_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Regular => "regular",
        FileKind::Executable => "executable",
        FileKind::Symlink => "symlink",
    }
}

/// Returns the type named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn kind_from_name(name: &str) -> io::Result<FileKind> {
    match name {
        "regular" => Ok(FileKind::Regular),
        "executable" => Ok(FileKind::Executable),
        "symlink" => Ok(FileKind::Symlink),
        _ => Err(unknown("file type", name)),
    }
}

/// Returns the name of `status` in the database.
fn status_name(status: Status) -> &'static str {
    match status {
        Status::Added => "added",
        Status::Modified => "modified",
        Status::Deleted => "deleted",
        Status::Ignored => "ignored",
        Status::Unignored => "unignored",
    }
}

/// Returns the status named `name` in the database.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
fn status_from_name(name: &str) -> io::Result<Status> {
    match name {
        "added" => Ok(Status::Added),
        "modified" => Ok(Status::Modified),
        "deleted" => Ok(Status::Deleted),
        "ignored" => Ok(Status::Ignored),
        "unignored" => Ok(Status::Unignored),
        _ => Err(unknown("status", name)),
    }
}

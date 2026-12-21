//! What the history is made of, as the rest of gloss sees it. The number in an id is a row of the
//! database: only the storage knows it.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::RangeInclusive;

use crate::path::RelPath;
use crate::record::{Content, Metadata, Snapshot, Status};
use crate::target::Target;

/// Is an iteration.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IterationId(pub(super) i64);

/// Is the iterations from `first` to `last`, both in, whose changes make one diff: of each file
/// from before its first change in their turns to its last one. One iteration is a span whose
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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EditId(pub(super) i64);

/// Is the state of one file written by one edit.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateId(pub(super) i64);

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
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(pub(super) i64);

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

/// Is a closed iteration of the active session that changed files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClosedIteration {
    /// Is the iteration.
    pub id: IterationId,
    /// Is the number the reviewer and the agent name it by: from 1 in the session.
    pub number: usize,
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
pub struct DialogId(pub(super) i64);

/// Shows the dialog as its number, by which the agent names it in commands.
impl fmt::Display for DialogId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl DialogId {
    /// Returns the dialog named by `number` as [`Display`](fmt::Display) shows it, or `None` when
    /// `number` cannot name one. Whether the dialog exists is not checked.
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

impl Dialog {
    /// Returns the agent's edits for the dialog, each with the answer that closed it, then those
    /// the system closed.
    pub fn edits(&self) -> impl Iterator<Item = (&AgentEdit, Option<&Message>)> {
        let answered = self
            .messages
            .iter()
            .filter_map(|message| Some((message.edit.as_ref()?, Some(message))));

        answered.chain(self.unanswered.iter().map(|edit| (edit, None)))
    }

    /// Returns the file the agent's edits for the dialog left in `state`; `None` when there is
    /// none any more: it goes with the history of the file.
    pub fn edited_file(&self, state: StateId) -> Option<&EditedFile> {
        self.edits()
            .flat_map(|(edit, _)| &edit.files)
            .find(|file| file.state == state)
    }
}

/// Is a message.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MessageId(pub(super) i64);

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

/// Is a message of the reviewer as they saw it when they took it to change it. The id alone does
/// not name it: the database gives that of a deleted message to the next one.
#[derive(Clone, PartialEq, Eq)]
pub struct SeenMessage {
    /// Is the message.
    pub id: MessageId,
    /// Is when it was written, in nanoseconds since the Unix epoch.
    pub created_ns: i128,
    /// Is its text then.
    pub text: String,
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
#[derive(Clone)]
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
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TourId(pub(super) i64);

/// Shows the tour as its number.
impl fmt::Display for TourId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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

/// Is what the history keeps of one path, in all its iterations.
pub struct Kept {
    /// Is the path.
    pub path: RelPath,
    /// Is how many bytes the contents of the file take.
    pub bytes: u64,
    /// Is how many dialogs are on it, in every session.
    pub dialogs: usize,
}

/// Is the new snapshot of a file whose content did not change.
pub struct NewSnapshot {
    /// Is the path of the file.
    pub path: RelPath,
    /// Is the times of the file now.
    pub snapshot: Snapshot,
}

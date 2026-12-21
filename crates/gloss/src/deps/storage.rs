//! The storage of the history in SQLite: the schema and its version, the SQL, the encodings in
//! the database, the ids of rows.
//!
//! It speaks the language of the history: an iteration (open or closed), a prompt, an edit, a
//! state of a file, a snapshot, a mark of a path, a dialog of the review and its messages. The
//! path to the database is the first argument; where it lies is the business of `project`.

mod dialogs;
mod history;
mod schema;
mod sql;
mod states;
mod values;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use self::dialogs::{EDITABLE, IN_SESSION, PENDING};
pub use self::history::{
    About, AgentEdit, Author, ChangedFile, ClosedIteration, Dialog, DialogDescriptor, DialogId,
    DialogState, DiffOf, EditId, EditedFile, Footprint, Iteration, IterationId, Kept, Latest,
    Message, MessageId, NewSnapshot, OnDiff, Recorded, SeenMessage, Session, SessionId, Span,
    StateId, Stop, Tour, TourId, Versions,
};
use self::sql::column;
use self::states::{EditOf, IN_TURN};
use self::values::{
    agent_from_name, agent_name, author_name, kind_from_name, line_to_db, number_from, side_name,
    state_name, status_from_name, status_name, to_db,
};
use crate::agent::Agent;
use crate::path::RelPath;
use crate::record::{Change, FileState, Metadata, Snapshot, Status};
use crate::target::{LineRef, Target};

/// Is the storage of the history as the rest of gloss sees it.
pub trait Storage {
    /// Is a watch over a database: what it was when it was last asked about.
    type Watch;

    /// Starts watching `database`, so that [`changed`](Storage::changed) can tell when it is
    /// written to.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn watch(&self, database: &Path) -> io::Result<Self::Watch>;

    /// Returns whether the database of `watch` was written to since the last call, or since it
    /// is watched: by any program, this one included; or whether another database is in its
    /// place now, which is watched from then on. What is read after the call is at least as new
    /// as its answer.
    ///
    /// # Errors
    ///
    /// Returns the error of the database, also when there is none any more.
    fn changed(&self, watch: &mut Self::Watch) -> io::Result<Written>;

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
    /// none, opens one at `now_ns`. `None` is no prompt of the person: the iteration is opened,
    /// and no text is added to it.
    ///
    /// `outside` is what changed since the last iteration was closed. It is written to the
    /// iteration opened here as an edit made outside the turns: no diff of an iteration shows
    /// it. When an iteration is open already, `outside` is dropped: the changes are of its turn.
    ///
    /// Either everything is written or nothing is.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn add_prompt(
        &self,
        database: &Path,
        text: Option<&str>,
        now_ns: i128,
        outside: Vec<Change>,
    ) -> io::Result<()>;

    /// Closes `iteration` at `now_ns` with `changes`, those not written yet.
    ///
    /// When the agent took a dialog in it and did not answer, the changes are written as the
    /// agent's edit for the dialog without an answer, even when there are none: the edit was
    /// closed by the system, not by the agent. Otherwise they are one edit of the system, when
    /// there are any. An iteration left without an edit changed nothing and is deleted with its
    /// prompts; its tours move to the last closed iteration, whose files are the same. One with
    /// only an edit made outside the turns is closed and kept: the states of the files are in it.
    /// When `iteration` is not open any more, nothing is done.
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
    /// is the dialog's. Returns whether it did: when `iteration` is not open any more, nothing is
    /// done, for a closed iteration never changes.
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
    ) -> io::Result<bool>;

    /// Adds the agent's answer `text` to `dialog`, taken in the open `iteration`, and closes its
    /// window at `now_ns`: `changes` are written as the agent's edit for the dialog, answered by
    /// this message, and the dialog is no longer taken. Returns whether it did: when the dialog
    /// is not taken in `iteration` any more, nothing is done: the system closed its window.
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
    ) -> io::Result<bool>;

    /// Returns the closed iterations after the mark of the active session, oldest first, numbered
    /// from 1 in this order, but those that changed no file: their only edits are answers or
    /// takes of the agent without changes, or were made outside the turns. The iteration of the
    /// mark is #0: its end is where the first diff starts.
    ///
    /// The numbers are the same for the reviewer and the agent, so that both name iterations
    /// alike.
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

    /// Marks `file` of `iteration` reviewed, or takes the mark off when not `reviewed`. A file
    /// the iteration does not have, its history may be deleted, is not marked: nothing would
    /// take the mark off, and it would be counted.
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

    /// Returns what the history keeps of every path it ever recorded, in no order.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn kept(&self, database: &Path) -> io::Result<Vec<Kept>>;

    /// Deletes everything the history keeps of `files`, in all iterations and sessions: their
    /// states, the marks that they are reviewed, the dialogs on them and the stops of tours in
    /// them; a tour left without stops goes too. What the agent changed elsewhere for a deleted
    /// dialog stays as the changes of its turn. The iterations stay, and those that changed
    /// nothing else are no longer among the closed ones. The database gives the space back with
    /// [`Storage::shrink`].
    ///
    /// `progress` is told how many of `files` are done, before each of them. Either everything is
    /// deleted or nothing is, also when `progress` fails.
    ///
    /// # Errors
    ///
    /// Returns the error of the database, or that of `progress`.
    fn forget(
        &self,
        database: &Path,
        files: &[RelPath],
        progress: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<()>;

    /// Gives the space of what was deleted back to the system. Everything left is written anew,
    /// which takes as much free space for a while. Returns how many bytes the database took and
    /// takes now.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; it is as it was then.
    fn shrink(&self, database: &Path) -> io::Result<(u64, u64)>;

    /// Returns the texts of the person's prompts in the iterations of `span`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn prompts(&self, database: &Path, span: Span) -> io::Result<Vec<String>>;

    /// Returns the files the iterations of `span` changed, by path, each with its latest
    /// status in them. A file changed only outside the turns is not among them.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn iteration_files(&self, database: &Path, span: Span) -> io::Result<Vec<ChangedFile>>;

    /// Returns what is kept of `file` right before the turns of `span` first changed it and
    /// right after they last did: what changed outside the turns before and after that is not in
    /// the diff, what changed between is. For a file they did not change both are what it is at
    /// the end of `span`.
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
    /// Returns whether the message is still there as they saw it: `false` when it was deleted or
    /// changed since, and nothing is done then.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn edit_message(&self, database: &Path, message: &SeenMessage, text: &str) -> io::Result<bool>;

    /// Deletes `message`, when the reviewer can still change it; the first message of a dialog
    /// goes with the whole dialog. Returns whether the message was still there as they saw it:
    /// `false` when it was deleted or changed since, and nothing is done then.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn delete_message(&self, database: &Path, message: &SeenMessage) -> io::Result<bool>;

    /// Returns the sessions, in the order of their marks, then of their creation.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn sessions(&self, database: &Path) -> io::Result<Vec<Session>>;

    /// Returns the active session.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn active_session(&self, database: &Path) -> io::Result<Option<Session>> {
        let sessions = self.sessions(database)?;

        Ok(sessions.into_iter().find(|session| session.active))
    }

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

/// Is what was done to a watched database since the last look.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// Is nothing.
    No,
    /// Is that it was written to.
    Yes,
    /// Is that another database was put in its place: `gloss remove` and `gloss init`. Nothing
    /// read from the one before is true of it.
    Anew,
}

/// Is a watch over an SQLite file.
pub struct SqliteWatch {
    /// Is a connection that stays open: only over one connection does the version tell anything.
    connection: Connection,
    /// Is the version of the data when it was last asked.
    version: i64,
    /// Is the path of the file.
    path: PathBuf,
    /// Is which file it was when the watch began. The connection keeps a deleted file open and
    /// sees no change in the one put in its place.
    file: FileId,
}

/// Is which file a path leads to.
#[cfg(unix)]
type FileId = (u64, u64);

/// Is which file a path leads to: where an open file cannot be deleted, only that it is there.
#[cfg(not(unix))]
type FileId = ();

/// Returns which file `path` leads to.
///
/// # Errors
///
/// Returns the error of the file system, also when there is no file.
fn file_id(path: &Path) -> io::Result<FileId> {
    let metadata = std::fs::metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        drop(metadata);
        Ok(())
    }
}

impl Storage for SqliteStorage {
    type Watch = SqliteWatch;

    fn watch(&self, database: &Path) -> io::Result<SqliteWatch> {
        let connection = schema::open(database)?;
        let version = schema::data_version(&connection)?;

        Ok(SqliteWatch {
            connection,
            version,
            path: database.to_owned(),
            file: file_id(database)?,
        })
    }

    fn changed(&self, watch: &mut SqliteWatch) -> io::Result<Written> {
        if file_id(&watch.path).ok() != Some(watch.file) {
            // Without the file the error is that of opening it.
            *watch = self.watch(&watch.path)?;
            return Ok(Written::Anew);
        }
        let version = schema::data_version(&watch.connection)?;
        if std::mem::replace(&mut watch.version, version) == version {
            return Ok(Written::No);
        }

        Ok(Written::Yes)
    }

    fn create<I>(&self, database: &Path, now_ns: i128, agent: Agent, files: I) -> io::Result<()>
    where
        I: IntoIterator<Item = io::Result<FileState>>,
    {
        let now = to_db(now_ns)?;
        let mut connection = Connection::open(database).map_err(io::Error::other)?;

        sql::transaction(&mut connection, |transaction| {
            schema::create(transaction)?;
            sql::execute(
                transaction,
                "INSERT INTO agents (name) VALUES (?1)",
                params![agent_name(agent)],
            )?;
            sql::execute(
                transaction,
                "INSERT INTO iterations (started_ns, finished_ns) VALUES (?1, ?1)",
                params![now],
            )?;
            let iteration = IterationId(transaction.last_insert_rowid());
            sql::execute(
                transaction,
                "INSERT INTO sessions (name, iteration_id, active, created_ns) \
                 VALUES (NULL, ?1, 1, ?2)",
                params![iteration.0, now],
            )?;

            let edit = states::insert_empty_edit(transaction, iteration, now, EditOf::System)?;
            for file in files {
                states::insert_state(transaction, edit, Status::Added, file?)?;
            }

            Ok(())
        })
    }

    fn agents(&self, database: &Path) -> io::Result<Vec<Agent>> {
        sql::rows(
            &schema::open_any_version(database)?,
            "SELECT name FROM agents ORDER BY name",
            [],
            |row| agent_from_name(&column::<String>(row, 0)?),
        )
    }

    fn open_iteration(&self, database: &Path) -> io::Result<Option<Iteration>> {
        sql::row(
            &schema::open(database)?,
            "SELECT id, started_ns, taken_dialog_id, stop_held FROM iterations \
             WHERE finished_ns IS NULL",
            [],
            |row| {
                Ok(Iteration {
                    id: IterationId(column(row, 0)?),
                    opened_ns: i128::from(column::<i64>(row, 1)?),
                    taken: column::<Option<i64>>(row, 2)?.map(DialogId),
                    held: column(row, 3)?,
                })
            },
        )
    }

    fn add_prompt(
        &self,
        database: &Path,
        text: Option<&str>,
        now_ns: i128,
        outside: Vec<Change>,
    ) -> io::Result<()> {
        let now = to_db(now_ns)?;

        // Two prompts at once cannot both find no iteration and open two: the transaction locks
        // the database before the lookup.
        sql::transaction(&mut schema::open(database)?, |transaction| {
            let open: Option<i64> = sql::row(
                transaction,
                "SELECT id FROM iterations WHERE finished_ns IS NULL",
                [],
                |row| column(row, 0),
            )?;
            let iteration = if let Some(iteration) = open {
                iteration
            } else {
                sql::execute(
                    transaction,
                    "INSERT INTO iterations (started_ns) VALUES (?1)",
                    params![now],
                )?;
                let opened = transaction.last_insert_rowid();
                if !outside.is_empty() {
                    let iteration = IterationId(opened);
                    states::insert_edit(transaction, iteration, now, EditOf::Outside, outside)?;
                }
                opened
            };

            if let Some(text) = text {
                sql::execute(
                    transaction,
                    "INSERT INTO prompts (iteration_id, text, created_ns) VALUES (?1, ?2, ?3)",
                    params![iteration, text, now],
                )?;
            }

            Ok(())
        })
    }

    fn close_iteration(
        &self,
        database: &Path,
        iteration: IterationId,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<()> {
        let now = to_db(now_ns)?;

        sql::transaction(&mut schema::open(database)?, |transaction| {
            // A hook and the review may end one turn at once: the one that comes second finds its
            // iteration closed or gone.
            let open: Option<(Option<i64>, bool)> = sql::row(
                transaction,
                "SELECT taken_dialog_id, \
                 EXISTS (SELECT 1 FROM edits WHERE iteration_id = i.id) \
                 FROM iterations i WHERE id = ?1 AND finished_ns IS NULL",
                params![iteration.0],
                |row| Ok((column(row, 0)?, column(row, 1)?)),
            )?;
            let Some((taken, edited)) = open else {
                return Ok(());
            };

            match taken.map(DialogId) {
                Some(dialog) => {
                    let of = EditOf::Agent {
                        dialog,
                        message: None,
                    };
                    states::insert_edit(transaction, iteration, now, of, changes)?;
                }
                None if !changes.is_empty() => {
                    states::insert_edit(transaction, iteration, now, EditOf::System, changes)?;
                }
                None if !edited => return delete_unchanged(transaction, iteration),
                None => {}
            }
            sql::execute(
                transaction,
                "UPDATE iterations SET finished_ns = ?1, taken_dialog_id = NULL WHERE id = ?2",
                params![now, iteration.0],
            )
        })
    }

    fn hold_stop(&self, database: &Path, iteration: IterationId) -> io::Result<()> {
        sql::execute(
            &schema::open(database)?,
            "UPDATE iterations SET stop_held = 1 WHERE id = ?1",
            params![iteration.0],
        )
    }

    fn take_dialog(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<bool> {
        let now = to_db(now_ns)?;

        sql::transaction(&mut schema::open(database)?, |transaction| {
            let open: bool = sql::always(
                transaction,
                "SELECT EXISTS (SELECT 1 FROM iterations WHERE id = ?1 AND finished_ns IS NULL)",
                params![iteration.0],
                |row| column(row, 0),
            )?;
            if !open {
                return Ok(false);
            }

            // Without changes there is no edit: an empty one would only say that nothing happened.
            if !changes.is_empty() {
                states::insert_edit(transaction, iteration, now, EditOf::System, changes)?;
            }
            sql::execute(
                transaction,
                "UPDATE iterations SET taken_dialog_id = ?1 WHERE id = ?2",
                params![dialog.0, iteration.0],
            )?;

            Ok(true)
        })
    }

    fn answer_taken(
        &self,
        database: &Path,
        iteration: IterationId,
        dialog: DialogId,
        text: &str,
        now_ns: i128,
        changes: Vec<Change>,
    ) -> io::Result<bool> {
        let now = to_db(now_ns)?;

        sql::transaction(&mut schema::open(database)?, |transaction| {
            let taken: bool = sql::always(
                transaction,
                "SELECT EXISTS (SELECT 1 FROM iterations \
                 WHERE id = ?1 AND finished_ns IS NULL AND taken_dialog_id = ?2)",
                params![iteration.0, dialog.0],
                |row| column(row, 0),
            )?;
            if !taken {
                return Ok(false);
            }

            let answer = insert_message(transaction, dialog, Author::Agent, text, now)?;
            let of = EditOf::Agent {
                dialog,
                message: Some(answer),
            };
            states::insert_edit(transaction, iteration, now, of, changes)?;
            sql::execute(
                transaction,
                "UPDATE iterations SET taken_dialog_id = NULL WHERE id = ?1",
                params![iteration.0],
            )?;

            Ok(true)
        })
    }

    fn closed_iterations(&self, database: &Path) -> io::Result<Vec<ClosedIteration>> {
        let mut number = 0;

        // The joins leave out an iteration without states of its turn: it changed no file. The
        // dialogs are counted apart: joined, they would multiply the states.
        sql::rows(
            &schema::open(database)?,
            &format!(
                "SELECT i.id, COUNT(DISTINCT s.path), \
                     (SELECT COUNT(*) FROM dialogs d \
                      WHERE d.iteration_id = i.id AND d.state = ?1), \
                     (SELECT COUNT(*) FROM reviewed r WHERE r.iteration_id = i.id) \
                 FROM iterations i \
                 JOIN edits e ON e.iteration_id = i.id AND {IN_TURN} \
                 JOIN states s ON s.edit_id = e.id \
                 WHERE i.finished_ns IS NOT NULL \
                 AND i.id > (SELECT iteration_id FROM sessions WHERE active = 1) \
                 GROUP BY i.id ORDER BY i.id"
            ),
            params![state_name(DialogState::Open)],
            |row| {
                number += 1;
                Ok(ClosedIteration {
                    id: IterationId(column(row, 0)?),
                    number,
                    files: number_from(column(row, 1)?)?,
                    reviewed: number_from(column(row, 3)?)?,
                    open_dialogs: number_from(column(row, 2)?)?,
                })
            },
        )
    }

    fn reviewed_files(&self, database: &Path, iteration: IterationId) -> io::Result<Vec<RelPath>> {
        sql::rows(
            &schema::open(database)?,
            "SELECT path FROM reviewed WHERE iteration_id = ?1 ORDER BY path",
            params![iteration.0],
            |row| column(row, 0).map(RelPath::from_bytes),
        )
    }

    fn set_reviewed(
        &self,
        database: &Path,
        iteration: IterationId,
        file: &RelPath,
        reviewed: bool,
    ) -> io::Result<()> {
        let statement = if reviewed {
            format!(
                "INSERT OR IGNORE INTO reviewed (iteration_id, path) \
                 SELECT ?1, ?2 WHERE EXISTS ( \
                     SELECT 1 FROM states s JOIN edits e ON e.id = s.edit_id \
                     WHERE s.path = ?2 AND e.iteration_id = ?1 AND {IN_TURN})"
            )
        } else {
            "DELETE FROM reviewed WHERE iteration_id = ?1 AND path = ?2".to_owned()
        };

        sql::execute(
            &schema::open(database)?,
            &statement,
            params![iteration.0, file.as_bytes()],
        )
    }

    fn last_closed_iteration(&self, database: &Path) -> io::Result<Option<IterationId>> {
        sql::always(
            &schema::open(database)?,
            "SELECT MAX(id) FROM iterations WHERE finished_ns IS NOT NULL",
            [],
            |row| Ok(column::<Option<i64>>(row, 0)?.map(IterationId)),
        )
    }

    fn latest_states(&self, database: &Path) -> io::Result<Latest> {
        // An ignored row has only its path, so the other columns are read as optional.
        let states = sql::rows(
            &schema::open(database)?,
            "SELECT id, path, status, kind, size, hash, modified_ns, changed_ns, error \
             FROM states \
             WHERE id IN (SELECT MAX(id) FROM states GROUP BY path) \
             AND status != 'deleted'",
            [],
            |row| {
                let path = RelPath::from_bytes(column(row, 1)?);
                if column::<String>(row, 2)? == status_name(Status::Ignored) {
                    return Ok((path, None));
                }

                let (Some(kind), Some(size), Some(modified_ns), Some(changed_ns)) = (
                    column::<Option<String>>(row, 3)?,
                    column::<Option<i64>>(row, 4)?,
                    column::<Option<i64>>(row, 6)?,
                    column::<Option<i64>>(row, 7)?,
                ) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "state {} in the database has no type, size or times",
                            column::<i64>(row, 0)?
                        ),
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
                    hash: column(row, 5)?,
                    error: column(row, 8)?,
                };
                Ok((path, Some(recorded)))
            },
        )?;

        let mut latest = Latest::default();
        for (path, recorded) in states {
            match recorded {
                Some(recorded) => {
                    latest.tracked.insert(path, recorded);
                }
                None => {
                    latest.ignored.insert(path);
                }
            }
        }

        Ok(latest)
    }

    fn footprint(&self, database: &Path) -> io::Result<Footprint> {
        // The journal is a file of its own only while a write goes on: the database is its
        // pages.
        sql::always(
            &schema::open(database)?,
            "SELECT COUNT(*) FILTER (WHERE status != 'ignored'), \
             COUNT(*) FILTER (WHERE status = 'ignored'), \
             (SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()) \
             FROM states \
             WHERE id IN (SELECT MAX(id) FROM states GROUP BY path) \
             AND status != 'deleted'",
            [],
            |row| {
                Ok(Footprint {
                    tracked: number_from(column(row, 0)?)?,
                    ignored: number_from(column(row, 1)?)?,
                    bytes: u64::try_from(column::<i64>(row, 2)?).map_err(io::Error::other)?,
                })
            },
        )
    }

    fn kept(&self, database: &Path) -> io::Result<Vec<Kept>> {
        let connection = schema::open(database)?;
        let mut kept: HashMap<Vec<u8>, (i64, i64)> = HashMap::new();

        // The length of a content is known without reading it. Grouped by the database, the rows
        // would be read in the order of the paths, far from that of the file.
        let states: Vec<(Vec<u8>, i64)> = sql::rows(
            &connection,
            "SELECT path, COALESCE(LENGTH(data), 0) FROM states",
            [],
            |row| Ok((column(row, 0)?, column(row, 1)?)),
        )?;
        for (path, bytes) in states {
            kept.entry(path).or_default().0 += bytes;
        }
        let dialogs: Vec<Vec<u8>> =
            sql::rows(&connection, "SELECT path FROM dialogs", [], |row| {
                column(row, 0)
            })?;
        for path in dialogs {
            kept.entry(path).or_default().1 += 1;
        }

        kept.into_iter()
            .map(|(path, (bytes, dialogs))| {
                Ok(Kept {
                    path: RelPath::from_bytes(path),
                    bytes: u64::try_from(bytes).map_err(io::Error::other)?,
                    dialogs: number_from(dialogs)?,
                })
            })
            .collect()
    }

    fn forget(
        &self,
        database: &Path,
        files: &[RelPath],
        mut progress: impl FnMut(usize) -> io::Result<()>,
    ) -> io::Result<()> {
        sql::transaction(&mut schema::open(database)?, |transaction| {
            // A temporary table is this connection's alone and goes with it.
            sql::execute(
                transaction,
                "CREATE TEMP TABLE forgotten (path BLOB PRIMARY KEY) WITHOUT ROWID",
                [],
            )?;
            for file in files {
                sql::execute(
                    transaction,
                    "INSERT OR IGNORE INTO forgotten (path) VALUES (?1)",
                    params![file.as_bytes()],
                )?;
            }

            // What points to a row goes before the row.
            for statement in [
                "UPDATE iterations SET taken_dialog_id = NULL WHERE taken_dialog_id IN \
                 (SELECT id FROM dialogs WHERE path IN (SELECT path FROM forgotten))",
                "UPDATE edits SET author = 'system', dialog_id = NULL, message_id = NULL \
                 WHERE dialog_id IN \
                 (SELECT id FROM dialogs WHERE path IN (SELECT path FROM forgotten))",
                "DELETE FROM messages WHERE dialog_id IN \
                 (SELECT id FROM dialogs WHERE path IN (SELECT path FROM forgotten))",
                "DELETE FROM dialogs WHERE path IN (SELECT path FROM forgotten)",
                // A message of another dialog may be about an edit of a forgotten file: its words
                // stay.
                "UPDATE messages SET state_id = NULL, first_side = NULL, first_line = NULL, \
                 last_side = NULL, last_line = NULL WHERE state_id IN \
                 (SELECT id FROM states WHERE path IN (SELECT path FROM forgotten))",
                "DELETE FROM reviewed WHERE path IN (SELECT path FROM forgotten)",
                "DELETE FROM stops WHERE path IN (SELECT path FROM forgotten)",
                "DELETE FROM tours WHERE id NOT IN (SELECT tour_id FROM stops)",
            ] {
                sql::execute(transaction, statement, [])?;
            }

            // The contents are what takes the time: file by file, so that it is known how far it
            // is.
            for (done, file) in files.iter().enumerate() {
                progress(done)?;
                sql::execute(
                    transaction,
                    "DELETE FROM states WHERE path = ?1",
                    params![file.as_bytes()],
                )?;
            }

            Ok(())
        })
    }

    fn shrink(&self, database: &Path) -> io::Result<(u64, u64)> {
        let connection = schema::open(database)?;
        let size = || {
            sql::always(
                &connection,
                "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
                [],
                |row| u64::try_from(column::<i64>(row, 0)?).map_err(io::Error::other),
            )
        };

        let before = size()?;
        sql::execute(&connection, "VACUUM", [])?;

        Ok((before, size()?))
    }

    fn update_snapshots(&self, database: &Path, snapshots: &[NewSnapshot]) -> io::Result<()> {
        if snapshots.is_empty() {
            return Ok(());
        }

        sql::transaction(&mut schema::open(database)?, |transaction| {
            for file in snapshots {
                sql::execute(
                    transaction,
                    "UPDATE states SET modified_ns = ?1, changed_ns = ?2 \
                     WHERE id = (SELECT MAX(id) FROM states WHERE path = ?3)",
                    params![
                        to_db(file.snapshot.modified_ns)?,
                        to_db(file.snapshot.changed_ns)?,
                        file.path.as_bytes()
                    ],
                )?;
            }

            Ok(())
        })
    }

    fn prompts(&self, database: &Path, span: Span) -> io::Result<Vec<String>> {
        sql::rows(
            &schema::open(database)?,
            "SELECT text FROM prompts WHERE iteration_id BETWEEN ?1 AND ?2 ORDER BY id",
            params![span.first.0, span.last.0],
            |row| column(row, 0),
        )
    }

    fn iteration_files(&self, database: &Path, span: Span) -> io::Result<Vec<ChangedFile>> {
        sql::rows(
            &schema::open(database)?,
            &format!(
                "SELECT path, status FROM states WHERE id IN ( \
                     SELECT MAX(s.id) FROM states s JOIN edits e ON e.id = s.edit_id \
                     WHERE e.iteration_id BETWEEN ?1 AND ?2 AND {IN_TURN} GROUP BY s.path \
                 ) ORDER BY path"
            ),
            params![span.first.0, span.last.0],
            |row| {
                Ok(ChangedFile {
                    path: RelPath::from_bytes(column(row, 0)?),
                    status: status_from_name(&column::<String>(row, 1)?)?,
                })
            },
        )
    }

    fn file_versions(&self, database: &Path, span: Span, file: &RelPath) -> io::Result<Versions> {
        let connection = schema::open(database)?;
        let content = |condition: &str, value: i64| {
            states::latest_content(&connection, condition, file, value)
        };
        // The states of a file are numbered in the order they are written, across iterations.
        let (first, last): (Option<i64>, Option<i64>) = sql::always(
            &connection,
            &format!(
                "SELECT MIN(s.id), MAX(s.id) FROM states s JOIN edits e ON e.id = s.edit_id \
                 WHERE s.path = ?1 AND e.iteration_id BETWEEN ?2 AND ?3 AND {IN_TURN}"
            ),
            params![file.as_bytes(), span.first.0, span.last.0],
            |row| Ok((column(row, 0)?, column(row, 1)?)),
        )?;
        let (Some(first), Some(last)) = (first, last) else {
            let content = content("e.iteration_id <= ?2", span.last.0)?;
            return Ok(Versions {
                before: content.clone(),
                after: content,
            });
        };

        Ok(Versions {
            before: content("s.id < ?2", first)?,
            after: content("s.id = ?2", last)?,
        })
    }

    fn edit_versions(&self, database: &Path, edit: EditId, file: &RelPath) -> io::Result<Versions> {
        let connection = schema::open(database)?;
        // Edits are numbered in the order they are made, across iterations.
        let content_in = |comparison: &str| {
            states::latest_content(&connection, &format!("e.id {comparison} ?2"), file, edit.0)
        };

        Ok(Versions {
            before: content_in("<")?,
            after: content_in("=")?,
        })
    }

    fn reported_paths(&self, database: &Path) -> io::Result<HashSet<RelPath>> {
        let paths = sql::rows(
            &schema::open(database)?,
            "SELECT path FROM reported_unreadable",
            [],
            |row| column(row, 0).map(RelPath::from_bytes),
        )?;

        Ok(paths.into_iter().collect())
    }

    fn set_reported(&self, database: &Path, add: &[RelPath], remove: &[RelPath]) -> io::Result<()> {
        sql::transaction(&mut schema::open(database)?, |transaction| {
            for path in add {
                sql::execute(
                    transaction,
                    "INSERT OR IGNORE INTO reported_unreadable (path) VALUES (?1)",
                    params![path.as_bytes()],
                )?;
            }
            for path in remove {
                sql::execute(
                    transaction,
                    "DELETE FROM reported_unreadable WHERE path = ?1",
                    params![path.as_bytes()],
                )?;
            }

            Ok(())
        })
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

        sql::transaction(&mut schema::open(database)?, |transaction| {
            sql::execute(
                transaction,
                "INSERT INTO dialogs (first_iteration_id, iteration_id, path, first_side, \
                 first_line, last_side, last_line, state, created_ns) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    span.first.0,
                    span.last.0,
                    target.file.as_bytes(),
                    side_name(target.first.side),
                    line_to_db(target.first.line)?,
                    side_name(target.last.side),
                    line_to_db(target.last.line)?,
                    state_name(DialogState::Open),
                    now
                ],
            )?;
            let dialog = DialogId(transaction.last_insert_rowid());
            insert_message(transaction, dialog, Author::Reviewer, text, now)?;

            Ok(dialog)
        })
    }

    fn read_dialog(&self, database: &Path, dialog: DialogId) -> io::Result<Option<Dialog>> {
        Ok(dialogs::load(&schema::open(database)?, "d.id = ?1", &[dialog.0])?.pop())
    }

    fn read_span_dialogs(&self, database: &Path, span: Span) -> io::Result<Vec<Dialog>> {
        dialogs::load(
            &schema::open(database)?,
            "d.iteration_id = ?2 AND (d.first_iteration_id = ?1 OR ?1 = ?2)",
            &[span.first.0, span.last.0],
        )
    }

    fn read_dialogs(&self, database: &Path) -> io::Result<Vec<Dialog>> {
        // The condition that every dialog meets.
        dialogs::load(&schema::open(database)?, "1", &[])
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

        sql::execute(
            &schema::open(database)?,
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
    }

    fn pending_dialogs(&self, database: &Path) -> io::Result<Vec<DialogId>> {
        sql::rows(
            &schema::open(database)?,
            &format!("SELECT d.id FROM dialogs d WHERE {IN_SESSION} AND {PENDING} ORDER BY d.id"),
            params![state_name(DialogState::Open), author_name(Author::Reviewer)],
            |row| column(row, 0).map(DialogId),
        )
    }

    fn pending_dialog_files(&self, database: &Path) -> io::Result<Vec<(DialogId, RelPath)>> {
        sql::rows(
            &schema::open(database)?,
            &format!(
                "SELECT d.id, d.path FROM dialogs d WHERE {IN_SESSION} AND {PENDING} \
                 UNION SELECT d.id, s.path FROM dialogs d \
                 JOIN messages r ON r.dialog_id = d.id AND r.author = ?2 \
                 JOIN states s ON s.id = r.state_id WHERE {IN_SESSION} AND {PENDING} \
                 ORDER BY 1, 2"
            ),
            params![state_name(DialogState::Open), author_name(Author::Reviewer)],
            |row| {
                Ok((
                    DialogId(column(row, 0)?),
                    RelPath::from_bytes(column(row, 1)?),
                ))
            },
        )
    }

    fn system_edit_files(
        &self,
        database: &Path,
        iteration: IterationId,
    ) -> io::Result<Vec<RelPath>> {
        sql::rows(
            &schema::open(database)?,
            "SELECT DISTINCT s.path FROM edits e JOIN states s ON s.edit_id = e.id \
             WHERE e.iteration_id = ?1 AND e.author = 'system' ORDER BY s.path",
            params![iteration.0],
            |row| column(row, 0).map(RelPath::from_bytes),
        )
    }

    fn set_dialog_state(
        &self,
        database: &Path,
        dialog: DialogId,
        state: DialogState,
    ) -> io::Result<()> {
        sql::execute(
            &schema::open(database)?,
            "UPDATE dialogs SET state = ?1 WHERE id = ?2",
            params![state_name(state), dialog.0],
        )
    }

    fn edit_message(&self, database: &Path, message: &SeenMessage, text: &str) -> io::Result<bool> {
        // Nothing comes between the checks and the change: the transaction locks the database
        // before them.
        sql::transaction(&mut schema::open(database)?, |transaction| {
            if !is_as_seen(transaction, message)? {
                return Ok(false);
            }
            sql::execute(
                transaction,
                &format!("UPDATE messages AS m SET text = ?2 WHERE m.id = ?1 AND {EDITABLE}"),
                params![message.id.0, text],
            )?;

            Ok(true)
        })
    }

    fn delete_message(&self, database: &Path, message: &SeenMessage) -> io::Result<bool> {
        // The agent's answer cannot come between the checks and the deletion: the transaction
        // locks the database before them.
        sql::transaction(&mut schema::open(database)?, |transaction| {
            if !is_as_seen(transaction, message)? {
                return Ok(false);
            }
            let found: Option<(i64, bool)> = sql::row(
                transaction,
                &format!(
                    "SELECT m.dialog_id, \
                     m.id = (SELECT MIN(id) FROM messages WHERE dialog_id = m.dialog_id) \
                     FROM messages m WHERE m.id = ?1 AND {EDITABLE}"
                ),
                params![message.id.0],
                |row| Ok((column(row, 0)?, column(row, 1)?)),
            )?;
            let Some((dialog, first)) = found else {
                return Ok(true);
            };
            if !first {
                sql::execute(
                    transaction,
                    "DELETE FROM messages WHERE id = ?1",
                    params![message.id.0],
                )?;
                return Ok(true);
            }

            // The agent has done nothing for a dialog whose first message can be changed: nothing
            // else points to it.
            sql::execute(
                transaction,
                "DELETE FROM messages WHERE dialog_id = ?1",
                params![dialog],
            )?;
            sql::execute(
                transaction,
                "DELETE FROM dialogs WHERE id = ?1",
                params![dialog],
            )?;

            Ok(true)
        })
    }

    fn sessions(&self, database: &Path) -> io::Result<Vec<Session>> {
        sql::rows(
            &schema::open(database)?,
            "SELECT id, name, iteration_id, active, conversation FROM sessions \
             ORDER BY iteration_id, id",
            [],
            |row| {
                Ok(Session {
                    id: SessionId(column(row, 0)?),
                    name: column(row, 1)?,
                    mark: IterationId(column(row, 2)?),
                    active: column(row, 3)?,
                    conversation: column(row, 4)?,
                })
            },
        )
    }

    fn create_session(&self, database: &Path, name: &str, now_ns: i128) -> io::Result<()> {
        let now = to_db(now_ns)?;

        sql::transaction(&mut schema::open(database)?, |transaction| {
            sql::execute(transaction, "UPDATE sessions SET active = 0", [])?;
            sql::execute(
                transaction,
                "INSERT INTO sessions (name, iteration_id, active, created_ns) \
                 SELECT ?1, MAX(id), 1, ?2 FROM iterations WHERE finished_ns IS NOT NULL",
                params![name, now],
            )
        })
    }

    fn activate_session(&self, database: &Path, session: SessionId) -> io::Result<()> {
        // One statement: there is exactly one active session before and after it.
        sql::execute(
            &schema::open(database)?,
            "UPDATE sessions SET active = (id = ?1) \
             WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?1)",
            params![session.0],
        )
    }

    fn set_conversation(
        &self,
        database: &Path,
        session: SessionId,
        conversation: &str,
    ) -> io::Result<()> {
        sql::execute(
            &schema::open(database)?,
            "UPDATE sessions SET conversation = ?1 WHERE id = ?2",
            params![conversation, session.0],
        )
    }

    fn delete_session(&self, database: &Path, session: SessionId) -> io::Result<()> {
        sql::execute(
            &schema::open(database)?,
            "DELETE FROM sessions WHERE id = ?1 AND active = 0 AND name IS NOT NULL",
            params![session.0],
        )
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

        sql::transaction(&mut schema::open(database)?, |transaction| {
            sql::execute(
                transaction,
                "INSERT INTO tours (iteration_id, question, list, created_ns) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![iteration.0, question, list, now],
            )?;
            let tour = transaction.last_insert_rowid();

            for (position, stop) in stops.iter().enumerate() {
                let (first, last) = match &stop.lines {
                    Some(lines) => (
                        Some(line_to_db(*lines.start())?),
                        Some(line_to_db(*lines.end())?),
                    ),
                    None => (None, None),
                };
                sql::execute(
                    transaction,
                    "INSERT INTO stops (tour_id, position, path, first_line, last_line, note) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        tour,
                        i64::try_from(position).map_err(io::Error::other)?,
                        stop.file.as_bytes(),
                        first,
                        last,
                        stop.note
                    ],
                )?;
            }

            Ok(TourId(tour))
        })
    }

    fn tours(&self, database: &Path) -> io::Result<Vec<Tour>> {
        let connection = schema::open(database)?;
        let mut tours = sql::rows(
            &connection,
            "SELECT t.id, t.iteration_id, t.question, t.list, t.opened FROM tours t \
             JOIN iterations i ON i.id = t.iteration_id \
             WHERE i.finished_ns IS NOT NULL \
             AND t.iteration_id >= (SELECT iteration_id FROM sessions WHERE active = 1) \
             ORDER BY t.id DESC",
            [],
            |row| {
                Ok(Tour {
                    id: TourId(column(row, 0)?),
                    iteration: IterationId(column(row, 1)?),
                    question: column(row, 2)?,
                    list: column(row, 3)?,
                    opened: column(row, 4)?,
                    stops: Vec::new(),
                })
            },
        )?;

        for tour in &mut tours {
            tour.stops = sql::rows(
                &connection,
                "SELECT path, first_line, last_line, note FROM stops \
                 WHERE tour_id = ?1 ORDER BY position",
                params![tour.id.0],
                |row| {
                    let lines = match (column(row, 1)?, column(row, 2)?) {
                        (Some(first), Some(last)) => Some(number_from(first)?..=number_from(last)?),
                        _ => None,
                    };
                    Ok(Stop {
                        file: RelPath::from_bytes(column(row, 0)?),
                        lines,
                        note: column(row, 3)?,
                    })
                },
            )?;
        }

        Ok(tours)
    }

    fn open_tour(&self, database: &Path, tour: TourId) -> io::Result<()> {
        sql::execute(
            &schema::open(database)?,
            "UPDATE tours SET opened = 1 WHERE id = ?1",
            params![tour.0],
        )
    }

    fn delete_tour(&self, database: &Path, tour: TourId) -> io::Result<()> {
        sql::transaction(&mut schema::open(database)?, |transaction| {
            sql::execute(
                transaction,
                "DELETE FROM stops WHERE tour_id = ?1",
                params![tour.0],
            )?;
            sql::execute(
                transaction,
                "DELETE FROM tours WHERE id = ?1",
                params![tour.0],
            )
        })
    }
}

/// Adds to `dialog` a message by `author` with `text`, written at `now` about the lines of the
/// dialog, inside `transaction`, and returns its row.
///
/// # Errors
///
/// Returns the error of the database.
fn insert_message(
    transaction: &Connection,
    dialog: DialogId,
    author: Author,
    text: &str,
    now: i64,
) -> io::Result<i64> {
    sql::execute(
        transaction,
        "INSERT INTO messages (dialog_id, author, text, created_ns) VALUES (?1, ?2, ?3, ?4)",
        params![dialog.0, author_name(author), text, now],
    )?;

    Ok(transaction.last_insert_rowid())
}

/// Returns whether `message` is in the database of `transaction` as the reviewer saw it: of the
/// same time and with the same text, not another one under its id.
///
/// # Errors
///
/// Returns the error of the database.
fn is_as_seen(transaction: &Connection, message: &SeenMessage) -> io::Result<bool> {
    sql::always(
        transaction,
        "SELECT EXISTS (SELECT 1 FROM messages WHERE id = ?1 AND created_ns = ?2 AND text = ?3)",
        params![message.id.0, to_db(message.created_ns)?, message.text],
        |row| column(row, 0),
    )
}

/// Deletes the open `iteration`, which has no edits, inside `transaction`: its prompts go with
/// it. The files at its end are those at the end of the last closed one, and so are the lines of
/// its tours: they move there. Dialogs and marks never point to an open iteration.
///
/// # Errors
///
/// Returns the error of the database.
fn delete_unchanged(transaction: &Connection, iteration: IterationId) -> io::Result<()> {
    for statement in [
        "DELETE FROM prompts WHERE iteration_id = ?1",
        "UPDATE tours SET iteration_id = \
         (SELECT MAX(id) FROM iterations WHERE finished_ns IS NOT NULL) \
         WHERE iteration_id = ?1",
        "DELETE FROM iterations WHERE id = ?1",
    ] {
        sql::execute(transaction, statement, params![iteration.0])?;
    }

    Ok(())
}

//! The tables of the database, and how a database is opened: which versions of the tables this
//! gloss reads, and how one of the version before becomes one of this.

use std::io;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use super::sql;

/// Is the schema of the database.
///
/// The history is a chain of iterations; an iteration holds the person's prompts and edits; an
/// edit writes states of files. The open iteration has no finish time, and there is at most
/// one. The latest state of a path is its row with the greatest id; the index serves that
/// lookup. Times are in nanoseconds since the Unix epoch, as file times are kept. The agents
/// are those the project is connected for, a row each. The open iteration keeps the dialog
/// the agent took and has not answered yet, and whether a stop was held for it. An edit is the
/// system's, or the agent's for a dialog: then it names the dialog and the answer that closed
/// it; without the answer the system closed it. What changed before the iteration was opened,
/// outside the turns, is an edit from `outside`, the first one of the iteration. A dialog's id
/// is the number the agent names it by, so the id of a deleted dialog is never given again. A
/// session keeps the id of the conversation gloss itself had with the agent in it, as the agent
/// gave it.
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
const VERSION: i64 = 16;

/// Is how a database of version 15, that of the first releases, becomes one of version 16.
const MIGRATION: &str = "ALTER TABLE sessions ADD COLUMN conversation TEXT";

/// Is how long a call waits for a database another process holds.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Creates the tables in the empty database of `connection`.
///
/// # Errors
///
/// Returns the error of the database.
pub fn create(connection: &Connection) -> io::Result<()> {
    write(connection, SCHEMA)
}

/// Opens the database at `path`, which must exist, and brings one of the version before that of
/// [`SCHEMA`] to it.
///
/// # Errors
///
/// Returns what [`open_any_version`] returns, and an error that says so when the database is
/// of another version of the schema.
pub fn open(path: &Path) -> io::Result<Connection> {
    let mut connection = open_any_version(path)?;

    let mut version = version_of(&connection)?;
    if version == VERSION - 1 {
        sql::transaction(&mut connection, |transaction| {
            // A hook and the review open the database at once: the other one may have been first.
            if version_of(transaction)? == VERSION - 1 {
                write(transaction, MIGRATION)?;
            }
            Ok(())
        })?;
        version = version_of(&connection)?;
    }
    if version != VERSION {
        return Err(io::Error::other(format!(
            "the history at {} is of schema version {version}, this gloss reads version \
             {VERSION}; run gloss remove and gloss init to connect the project anew",
            path.display()
        )));
    }

    Ok(connection)
}

/// Opens the database at `path`, which must exist, whatever version of the schema it is of: a
/// missing database is an error, not a new empty one. A database another process holds is
/// waited for [`BUSY_TIMEOUT`].
///
/// # Errors
///
/// Returns the error of the database, also when there is no file at `path`.
pub fn open_any_version(path: &Path) -> io::Result<Connection> {
    let flags = OpenFlags::default().difference(OpenFlags::SQLITE_OPEN_CREATE);
    let connection = Connection::open_with_flags(path, flags).map_err(io::Error::other)?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(io::Error::other)?;

    Ok(connection)
}

/// Runs `statements`, after which the database of `connection` is of version [`VERSION`].
///
/// # Errors
///
/// Returns the error of the database.
fn write(connection: &Connection, statements: &str) -> io::Result<()> {
    connection
        .execute_batch(statements)
        .and_then(|()| connection.pragma_update(None, "user_version", VERSION))
        .map_err(io::Error::other)
}

/// Returns the version of the data in the database of `connection`: over the same connection it
/// is another one once another connection has written there.
///
/// # Errors
///
/// Returns the error of the database.
pub fn data_version(connection: &Connection) -> io::Result<i64> {
    connection
        .pragma_query_value(None, "data_version", |row| row.get(0))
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

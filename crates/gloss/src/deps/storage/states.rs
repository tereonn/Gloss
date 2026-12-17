//! The states of files: how the changes of a turn are kept as an edit, and how what a file held
//! is read back.

use std::io;

use rusqlite::{Connection, params};

use super::history::{DialogId, IterationId};
use super::sql::{self, column};
use super::values::{kind_name, status_name, to_db};
use crate::path::RelPath;
use crate::record::{Change, Content, FileState, Status};

/// Is the condition on an edit aliased `e` that it was made in a turn, not [`EditOf::Outside`]
/// the turns.
pub const IN_TURN: &str = "e.author != 'outside'";

/// Is whose an edit is.
#[derive(Clone, Copy)]
pub enum EditOf {
    /// Is the changes of a turn made for no dialog.
    System,
    /// Is the changes made outside the turns. Their edit comes before those of the turn, so that
    /// these are compared with what it wrote.
    Outside,
    /// Is the changes the agent made for `dialog`, closed by the answer `message`; without
    /// `message` the system closed the edit.
    Agent {
        dialog: DialogId,
        message: Option<i64>,
    },
}

/// Adds an edit `of` its author without states to `iteration`, made at `now`, inside
/// `transaction`, and returns its row: the states are added to it with [`insert_state`].
///
/// # Errors
///
/// Returns the error of the database.
pub fn insert_empty_edit(
    transaction: &Connection,
    iteration: IterationId,
    now: i64,
    of: EditOf,
) -> io::Result<i64> {
    let (author, dialog, message) = match of {
        EditOf::System => ("system", None, None),
        EditOf::Outside => ("outside", None, None),
        EditOf::Agent { dialog, message } => ("agent", Some(dialog.0), message),
    };
    sql::execute(
        transaction,
        "INSERT INTO edits (iteration_id, author, dialog_id, message_id, created_ns) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![iteration.0, author, dialog, message, now],
    )?;

    Ok(transaction.last_insert_rowid())
}

/// Writes `changes` to `iteration` as one edit `of` its author, made at `now`, inside
/// `transaction`. The edit is written even without changes: the agent's then says that it
/// changed nothing.
///
/// # Errors
///
/// Returns the error of the database.
pub fn insert_edit(
    transaction: &Connection,
    iteration: IterationId,
    now: i64,
    of: EditOf,
    changes: Vec<Change>,
) -> io::Result<()> {
    let edit = insert_empty_edit(transaction, iteration, now, of)?;

    for change in changes {
        let status = change.status();
        match change {
            Change::Added(file) | Change::Modified(file) | Change::Unignored(file) => {
                insert_state(transaction, edit, status, file)?;
            }
            // A deleted or an ignored file has no content to keep.
            Change::Deleted(path) | Change::Ignored(path) => sql::execute(
                transaction,
                "INSERT INTO states (edit_id, path, status) VALUES (?1, ?2, ?3)",
                params![edit, path.as_bytes(), status_name(status)],
            )?,
        }
    }

    Ok(())
}

/// Writes the state `file` with `status` in the edit `edit`, inside `transaction`.
///
/// # Errors
///
/// Returns the error of the database, or of a number too large for it.
pub fn insert_state(
    transaction: &Connection,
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

    sql::execute(
        transaction,
        "INSERT INTO states \
         (edit_id, path, status, kind, content, size, hash, modified_ns, changed_ns, data, error) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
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
        ],
    )
}

/// Returns the content of `file` in its latest state among those that `condition` selects, a
/// condition on the states aliased `s` and their edits aliased `e`, with the parameter `?2`
/// bound to `value`; `None` when there is no such state or the file is gone in it.
///
/// # Errors
///
/// Returns the error of the database.
pub fn latest_content(
    connection: &Connection,
    condition: &str,
    file: &RelPath,
    value: i64,
) -> io::Result<Option<Content>> {
    let select = format!(
        "SELECT s.content, s.data, s.error FROM states s \
         JOIN edits e ON e.id = s.edit_id \
         WHERE s.path = ?1 AND {condition} \
         ORDER BY s.id DESC LIMIT 1"
    );
    let content = sql::row(
        connection,
        &select,
        params![file.as_bytes(), value],
        |row| match column::<Option<String>>(row, 0)? {
            Some(name) => content_from(&name, column(row, 1)?, column(row, 2)?).map(Some),
            None => Ok(None),
        },
    )?;

    Ok(content.flatten())
}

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

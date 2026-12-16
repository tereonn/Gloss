//! How values are kept in the database: the names of what is one of a few, the numbers. A name
//! here is not the one on the screen or on the command line: those may change, written databases
//! do not.

use std::io;

use super::history::{Author, DialogState};
use crate::agent::Agent;
use crate::record::{FileKind, Status};
use crate::target::{LineRef, Side};

/// Returns `ns` as the database keeps it.
///
/// # Errors
///
/// Returns an error for a time out of the range of the database.
pub fn to_db(ns: i128) -> io::Result<i64> {
    i64::try_from(ns).map_err(io::Error::other)
}

/// Returns the line number `line` as the database keeps it.
///
/// # Errors
///
/// Returns an error for a number out of the range of the database.
pub fn line_to_db(line: usize) -> io::Result<i64> {
    i64::try_from(line).map_err(io::Error::other)
}

/// Returns the count or the line number `number` of the database.
///
/// # Errors
///
/// Returns an error for a number that cannot be one.
pub fn number_from(number: i64) -> io::Result<usize> {
    usize::try_from(number).map_err(io::Error::other)
}

/// Returns the end of lines kept as the side named `side` and the line `line`.
///
/// # Errors
///
/// Returns an error for a side gloss does not write, or a line out of range.
pub fn line_ref_from(side: &str, line: i64) -> io::Result<LineRef> {
    Ok(LineRef {
        side: side_from_name(side)?,
        line: number_from(line)?,
    })
}

/// Returns the name of `side`.
pub fn side_name(side: Side) -> &'static str {
    match side {
        Side::Before => "before",
        Side::After => "after",
    }
}

/// Returns the side named `name`.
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

/// Returns the name of `author`.
pub fn author_name(author: Author) -> &'static str {
    match author {
        Author::Reviewer => "reviewer",
        Author::Agent => "agent",
    }
}

/// Returns the author named `name`.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
pub fn author_from_name(name: &str) -> io::Result<Author> {
    match name {
        "reviewer" => Ok(Author::Reviewer),
        "agent" => Ok(Author::Agent),
        _ => Err(unknown("author", name)),
    }
}

/// Returns the name of `state`.
pub fn state_name(state: DialogState) -> &'static str {
    match state {
        DialogState::Open => "open",
        DialogState::Closed => "closed",
    }
}

/// Returns the dialog state named `name`.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
pub fn state_from_name(name: &str) -> io::Result<DialogState> {
    match name {
        "open" => Ok(DialogState::Open),
        "closed" => Ok(DialogState::Closed),
        _ => Err(unknown("dialog state", name)),
    }
}

/// Returns the name of `agent`.
pub fn agent_name(agent: Agent) -> &'static str {
    match agent {
        Agent::ClaudeCode => "claude-code",
        Agent::Codex => "codex",
    }
}

/// Returns the agent named `name`.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
pub fn agent_from_name(name: &str) -> io::Result<Agent> {
    match name {
        "claude-code" => Ok(Agent::ClaudeCode),
        "codex" => Ok(Agent::Codex),
        _ => Err(unknown("agent", name)),
    }
}

/// Returns the name of `kind`.
pub fn kind_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Regular => "regular",
        FileKind::Executable => "executable",
        FileKind::Symlink => "symlink",
    }
}

/// Returns the type of a file named `name`.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
pub fn kind_from_name(name: &str) -> io::Result<FileKind> {
    match name {
        "regular" => Ok(FileKind::Regular),
        "executable" => Ok(FileKind::Executable),
        "symlink" => Ok(FileKind::Symlink),
        _ => Err(unknown("file type", name)),
    }
}

/// Returns the name of `status`.
pub fn status_name(status: Status) -> &'static str {
    match status {
        Status::Added => "added",
        Status::Modified => "modified",
        Status::Deleted => "deleted",
        Status::Ignored => "ignored",
        Status::Unignored => "unignored",
    }
}

/// Returns the status named `name`.
///
/// # Errors
///
/// Returns an error for a name gloss does not write.
pub fn status_from_name(name: &str) -> io::Result<Status> {
    match name {
        "added" => Ok(Status::Added),
        "modified" => Ok(Status::Modified),
        "deleted" => Ok(Status::Deleted),
        "ignored" => Ok(Status::Ignored),
        "unignored" => Ok(Status::Unignored),
        _ => Err(unknown("status", name)),
    }
}

/// Returns the error of a `what` named `name` that gloss does not write.
fn unknown(what: &str, name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unknown {what} in the database: {name}"),
    )
}

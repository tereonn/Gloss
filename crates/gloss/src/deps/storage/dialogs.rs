//! How a dialog is put together from the rows of several tables: its lines, its messages with
//! what each is about, and the agent's edits for it; and when a dialog waits for the agent and a
//! message can still be changed.

use std::collections::HashMap;
use std::io;

use rusqlite::{Connection, Row, params_from_iter};

use super::history::{
    About, AgentEdit, ChangedFile, Dialog, DialogDescriptor, DialogId, EditId, EditedFile,
    IterationId, Message, MessageId, StateId,
};
use super::sql::{self, column};
use super::values::{author_from_name, line_ref_from, state_from_name, status_from_name};
use crate::path::RelPath;
use crate::target::Target;

/// Is the condition on a dialog aliased `d` that it is in the active session: started in an
/// iteration after its mark. Iterations get greater ids as they come. Only these dialogs are
/// read, by the reviewer and by the agent alike.
pub const IN_SESSION: &str =
    "d.iteration_id > (SELECT iteration_id FROM sessions WHERE active = 1)";

/// Is the condition on a dialog aliased `d` that it waits for the agent: open, with the last
/// message, the one with the greatest id, by the reviewer. `?1` is the name of the open state,
/// `?2` that of the reviewer. It is used with [`IN_SESSION`].
pub const PENDING: &str = "d.state = ?1 AND (SELECT author FROM messages \
     WHERE dialog_id = d.id ORDER BY id DESC LIMIT 1) = ?2";

/// Is the condition on a message aliased `m` that the reviewer can still change it: the
/// reviewer's, with no answer of the agent after it in its dialog and no edit of the agent for
/// the dialog since it was written, its dialog not taken in the open iteration. The answer and
/// the edit were made for its text.
pub const EDITABLE: &str = "(m.author = 'reviewer' \
     AND NOT EXISTS (SELECT 1 FROM messages a \
         WHERE a.dialog_id = m.dialog_id AND a.author = 'agent' AND a.id > m.id) \
     AND NOT EXISTS (SELECT 1 FROM edits x \
         WHERE x.dialog_id = m.dialog_id AND x.created_ns >= m.created_ns) \
     AND NOT EXISTS (SELECT 1 FROM iterations t \
         WHERE t.finished_ns IS NULL AND t.taken_dialog_id = m.dialog_id))";

/// Returns the dialogs of the active session that `filter` selects, a condition on the dialogs
/// aliased `d` with the parameters `values`, oldest first, with their messages and the agent's
/// edits for them.
///
/// # Errors
///
/// Returns the error of the database.
pub fn load(connection: &Connection, filter: &str, values: &[i64]) -> io::Result<Vec<Dialog>> {
    let filter = format!("{IN_SESSION} AND {filter}");
    let mut dialogs = sql::rows(
        connection,
        &format!(
            "SELECT id, iteration_id, path, first_side, first_line, last_side, last_line, \
             state, first_iteration_id FROM dialogs d WHERE {filter} ORDER BY d.id"
        ),
        params_from_iter(values),
        |row| {
            Ok(Dialog {
                data: descriptor_from(row)?,
                messages: Vec::new(),
                unanswered: Vec::new(),
            })
        },
    )?;
    let index: HashMap<DialogId, usize> = dialogs
        .iter()
        .enumerate()
        .map(|(index, dialog)| (dialog.data.id, index))
        .collect();

    let messages = sql::rows(
        connection,
        &format!(
            "SELECT m.id, m.dialog_id, m.author, m.text, m.created_ns, \
             s.id, s.edit_id, e.iteration_id, s.path, s.status, \
             m.first_side, m.first_line, m.last_side, m.last_line, \
             m.iteration_id, d.path, {EDITABLE} FROM messages m \
             JOIN dialogs d ON d.id = m.dialog_id \
             LEFT JOIN states s ON s.id = m.state_id LEFT JOIN edits e ON e.id = s.edit_id \
             WHERE {filter} ORDER BY m.dialog_id, m.id"
        ),
        params_from_iter(values),
        message_from,
    )?;
    // Where each message is, to find the answer that closed an edit.
    let mut places: HashMap<MessageId, (usize, usize)> = HashMap::new();
    for (dialog, message) in messages {
        if let Some(&index) = index.get(&dialog) {
            places.insert(message.id, (index, dialogs[index].messages.len()));
            dialogs[index].messages.push(message);
        }
    }

    for (dialog, answer, edit) in edits(connection, &filter, values)? {
        match answer.and_then(|answer| places.get(&answer)) {
            Some(&(index, position)) => dialogs[index].messages[position].edit = Some(edit),
            None => {
                if let Some(&index) = index.get(&dialog) {
                    dialogs[index].unanswered.push(edit);
                }
            }
        }
    }

    Ok(dialogs)
}

/// Returns the agent's edits for the dialogs aliased `d` that `filter` selects with the
/// parameters `values`, oldest first, each with its dialog and the answer that closed it.
///
/// # Errors
///
/// Returns the error of the database.
fn edits(
    connection: &Connection,
    filter: &str,
    values: &[i64],
) -> io::Result<Vec<(DialogId, Option<MessageId>, AgentEdit)>> {
    // An edit comes as a row per path, in order, so the rows of one edit are together; one
    // without changes is a row without a file. The file is as `edited_from` reads it.
    let rows = sql::rows(
        connection,
        &format!(
            "SELECT e.id, e.dialog_id, e.iteration_id, e.message_id, e.created_ns, \
             s.id, s.edit_id, e.iteration_id, s.path, s.status \
             FROM edits e JOIN dialogs d ON d.id = e.dialog_id \
             LEFT JOIN states s ON s.edit_id = e.id WHERE {filter} ORDER BY e.id, s.path"
        ),
        params_from_iter(values),
        |row| {
            let edit = AgentEdit {
                id: EditId(column(row, 0)?),
                iteration: IterationId(column(row, 2)?),
                files: Vec::new(),
                created_ns: i128::from(column::<i64>(row, 4)?),
            };
            let answer = column::<Option<i64>>(row, 3)?.map(MessageId);
            Ok((
                (DialogId(column(row, 1)?), answer, edit),
                edited_from(row, 5)?,
            ))
        },
    )?;

    let mut edits: Vec<(DialogId, Option<MessageId>, AgentEdit)> = Vec::new();
    for (edit, file) in rows {
        if edits.last().is_none_or(|last| last.2.id != edit.2.id) {
            edits.push(edit);
        }
        if let (Some(file), Some(last)) = (file, edits.last_mut()) {
            last.2.files.push(file);
        }
    }

    Ok(edits)
}

/// Returns the dialog of `row`, whose columns are those [`load`] selects.
///
/// # Errors
///
/// Returns the error of the database, or an error for a value gloss does not write.
fn descriptor_from(row: &Row) -> io::Result<DialogDescriptor> {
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
fn edited_from(row: &Row, from: usize) -> io::Result<Option<EditedFile>> {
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

/// Returns the dialog and the message of `row`, whose columns are: the message, its dialog, the
/// author, the text, the time; the file of an edit it is about, as [`edited_from`] reads it from
/// the sixth on; the ends of its lines from the eleventh; the later iteration it is about, the
/// file of its dialog and whether the reviewer can change it.
///
/// # Errors
///
/// Returns the error of the database, or an error for a value gloss does not write.
fn message_from(row: &Row) -> io::Result<(DialogId, Message)> {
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
        DialogId(column(row, 1)?),
        Message {
            id: MessageId(column(row, 0)?),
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

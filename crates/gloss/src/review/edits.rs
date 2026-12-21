//! The edits of a dialog, as the reviewer goes through them.
//!
//! Hides how the edits line up in rows: the origin first, the file the dialog is on as the
//! diff it was started on changed it; then each file of each edit of the agent for it, in the
//! order they were made, an edit that changed no file as one row; and which messages of the
//! reviewer each row has.

use super::list;
use crate::deps::storage::{
    About, AgentEdit, ChangedFile, Dialog, DialogId, DiffOf, EditId, EditedFile, Message, Span,
    StateId,
};
use crate::path::RelPath;

/// Is which row of the edits of a dialog it is, whatever rows are above it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum EditKey {
    /// Is the origin.
    Origin,
    /// Is a file of an edit; `None` for an edit that changed no file.
    Edit(EditId, Option<RelPath>),
}

/// Is a row of the edits of a dialog: the origin, or one file of an edit of the agent for it,
/// or an edit that changed no file.
pub struct EditRow<'a> {
    /// Is which row it is.
    pub key: EditKey,
    /// Is the edit; `None` for the origin.
    pub edit: Option<&'a AgentEdit>,
    /// Is the iterations the file is changed in: of the dialog's diff for the origin, of the
    /// edit for an edit.
    pub span: Span,
    /// Is the file; `None` when the edit changed none, or the iteration of the origin did not
    /// change the file.
    pub file: Option<&'a ChangedFile>,
    /// Is the state of the file the edit wrote; `None` for the origin and without a file.
    pub state: Option<StateId>,
    /// Is the first message of the dialog for the origin; for an edit the answer that closed
    /// it, `None` when the system closed it.
    pub message: Option<&'a Message>,
    /// Is the messages of the reviewer about the file of the edit, oldest first.
    pub replies: Vec<&'a Message>,
}

/// Is the edits of a dialog shown instead of the list of dialogs, with one row selected.
pub struct Edits {
    /// Is the dialog.
    dialog: DialogId,
    /// Is the iterations of the diff it was started on.
    span: Span,
    /// Is the file the dialog is on.
    path: RelPath,
    /// Is that file as that diff changed it, once the files of the diff are known.
    origin: Option<ChangedFile>,
    /// Is the selected row.
    selected: EditKey,
}

impl Edits {
    /// Returns the edits of `dialog`, with the origin selected; its file comes with
    /// [`Edits::find_origin`].
    pub fn new(dialog: &Dialog) -> Edits {
        Edits {
            dialog: dialog.data.id,
            span: dialog.data.span(),
            path: dialog.data.target.file.clone(),
            origin: None,
            selected: EditKey::Origin,
        }
    }

    /// Finds the file the dialog is on among `files`, those of the diff it was started on.
    pub fn find_origin(&mut self, files: &[ChangedFile]) {
        self.origin = files.iter().find(|file| file.path == self.path).cloned();
    }

    /// Returns the file the dialog is on.
    pub fn path(&self) -> &RelPath {
        &self.path
    }

    /// Returns the dialog whose edits these are.
    pub fn dialog(&self) -> DialogId {
        self.dialog
    }

    /// Returns the iterations of the diff the dialog was started on.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Returns the index of the selected row among those of the edits of `dialog`; 0, that of
    /// the origin, when it is gone.
    pub fn row(&self, dialog: &Dialog) -> usize {
        self.rows(dialog)
            .iter()
            .position(|row| row.key == self.selected)
            .unwrap_or(0)
    }

    /// Returns whether the origin is selected.
    pub fn on_origin(&self) -> bool {
        self.selected == EditKey::Origin
    }

    /// Selects the next row of the edits of `dialog` when `down`, the previous one otherwise;
    /// returns whether the selection moved.
    pub fn step(&mut self, dialog: &Dialog, down: bool) -> bool {
        let rows = self.rows(dialog);
        let Some(row) = rows.get(list::stepped(self.row(dialog), 1, rows.len(), down)) else {
            return false;
        };
        let key = row.key.clone();

        self.select(dialog, &key)
    }

    /// Selects `row` of the edits of `dialog`; returns whether the selection moved: it does not
    /// when there is no such row any more.
    pub fn select(&mut self, dialog: &Dialog, row: &EditKey) -> bool {
        if self.selected == *row || self.rows(dialog).iter().all(|other| other.key != *row) {
            return false;
        }
        self.selected = row.clone();

        true
    }

    /// Selects the origin when the selected row of the edits of `dialog` is gone; returns
    /// whether it was.
    pub fn keep(&mut self, dialog: &Dialog) -> bool {
        if self.rows(dialog).iter().any(|row| row.key == self.selected) {
            return false;
        }
        self.selected = EditKey::Origin;

        true
    }

    /// Returns the selected row of the edits of `dialog`.
    pub fn selected<'a>(&'a self, dialog: &'a Dialog) -> Option<EditRow<'a>> {
        self.rows(dialog).into_iter().nth(self.row(dialog))
    }

    /// Returns the rows of the edits of `dialog`, the dialog these edits are of.
    pub fn rows<'a>(&'a self, dialog: &'a Dialog) -> Vec<EditRow<'a>> {
        let mut edits: Vec<_> = dialog.edits().collect();
        edits.sort_by_key(|(edit, _)| edit.id);

        let origin = EditRow {
            key: EditKey::Origin,
            edit: None,
            span: dialog.data.span(),
            file: self.origin.as_ref(),
            state: None,
            message: dialog.messages.first(),
            replies: Vec::new(),
        };
        let replies = |state: StateId| -> Vec<&Message> {
            dialog
                .messages
                .iter()
                .filter(|message| {
                    message.about.as_ref().map(About::diff) == Some(DiffOf::Edit(state))
                })
                .collect()
        };
        let rows = edits.into_iter().flat_map(|(edit, answer)| {
            let files: Vec<Option<&EditedFile>> = if edit.files.is_empty() {
                vec![None]
            } else {
                edit.files.iter().map(Some).collect()
            };
            files.into_iter().map(move |edited| EditRow {
                key: EditKey::Edit(edit.id, edited.map(|edited| edited.file.path.clone())),
                edit: Some(edit),
                span: Span::one(edit.iteration),
                file: edited.map(|edited| &edited.file),
                state: edited.map(|edited| edited.state),
                message: answer,
                replies: edited.map_or_else(Vec::new, |edited| replies(edited.state)),
            })
        });

        std::iter::once(origin).chain(rows).collect()
    }
}

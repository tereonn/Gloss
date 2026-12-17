//! How the reviewer writes a message: the window of a dialog with the text being written, and
//! the drafts of windows closed unsent. What the keys mean is the screen's business; here are
//! only the edits they ask for.

use std::collections::HashMap;

use crate::deps::storage::{DialogId, DiffOf, Message, MessageId, OnDiff, Span};
use crate::target::Target;

/// Is a message of the reviewer to be written.
pub enum Send {
    /// Is the first message of a new dialog on `target` of the diff of `span`.
    NewDialog {
        span: Span,
        target: Target,
        text: String,
    },
    /// Is a message in an existing dialog; `about` is what of which diff it is about, besides
    /// the lines of the dialog.
    Reply {
        dialog: DialogId,
        text: String,
        about: Option<OnDiff>,
    },
    /// Is a new text of a message of the reviewer.
    Edit { message: MessageId, text: String },
    /// Is a message of the reviewer to be deleted; its dialog goes with its first message.
    Delete { message: MessageId },
}

/// Is a message of the reviewer they can still change, as the window offers it for editing.
#[derive(Clone)]
pub struct Editable {
    /// Is the message.
    pub id: MessageId,
    /// Is its text.
    pub text: String,
    /// Is whether it is the first of its dialog: the dialog goes when it is deleted.
    pub first: bool,
}

/// Is the message the window edits instead of writing a new one.
struct Editing {
    /// Is the message as it was offered.
    message: Editable,
    /// Is whether the window asks to confirm its deletion.
    confirming: bool,
}

/// Is the window over the diff where the reviewer reads a dialog and writes to it.
pub struct Modal {
    /// Is the dialog; `None` for a new one, which is written when the window sends.
    dialog: Option<DialogId>,
    /// Is the iterations of the diff the dialog was started on.
    span: Span,
    /// Is the lines the dialog points to.
    target: Target,
    /// Is what of which diff the message is about, besides the lines of the dialog.
    about: Option<OnDiff>,
    /// Is the message being written.
    input: String,
    /// Is the message being edited; `None` while a new one is written.
    editing: Option<Editing>,
    /// Is how many rows the messages are scrolled up from their end, where the newest are.
    scroll: usize,
}

impl Modal {
    /// Returns how many rows the messages are scrolled up from their end.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Returns the message being edited; `None` while a new one is written.
    pub fn editing(&self) -> Option<MessageId> {
        self.editing.as_ref().map(|editing| editing.message.id)
    }

    /// Returns whether the window asks to confirm the deletion of the message being edited,
    /// and then whether the dialog goes with it.
    pub fn confirming(&self) -> Option<bool> {
        let editing = self.editing.as_ref()?;

        editing.confirming.then_some(editing.message.first)
    }

    /// Returns the dialog; `None` for a new one.
    pub fn dialog(&self) -> Option<DialogId> {
        self.dialog
    }

    /// Returns the diff the message is about, besides the lines of the dialog.
    pub fn about(&self) -> Option<DiffOf> {
        self.about.as_ref().map(|about| about.diff)
    }

    /// Returns the lines of that diff the message points to; `None` for the whole file.
    pub fn about_lines(&self) -> Option<&Target> {
        self.about.as_ref()?.lines.as_ref()
    }

    /// Returns whether `message` is about the place the window is open on: the lines of the
    /// dialog, or a diff, whole or its lines.
    pub fn is_on_place(&self, message: &Message) -> bool {
        message.about.as_ref().map(|about| about.diff()) == self.about()
            && message.lines.as_ref() == self.about_lines()
    }

    /// Returns the iterations of the diff the dialog was started on.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Returns the lines the dialog points to.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// Returns the message being written.
    pub fn input(&self) -> &str {
        &self.input
    }

    /// Returns whose unsent message the input is.
    fn draft(&self) -> Draft {
        match self.dialog {
            Some(dialog) => Draft::Dialog(
                dialog,
                self.about
                    .as_ref()
                    .map(|about| (about.diff, about.lines.clone())),
            ),
            None => Draft::New(self.span, self.target.clone()),
        }
    }
}

/// Is whose unsent message a draft is.
#[derive(PartialEq, Eq, Hash)]
enum Draft {
    /// Is an existing dialog, about a diff, whole or its lines, or not.
    Dialog(DialogId, Option<(DiffOf, Option<Target>)>),
    /// Is a new dialog on lines of the diff of a span.
    New(Span, Target),
}

/// Is the open window, if any, and the drafts of the closed ones; drafts live while the review
/// is open.
#[derive(Default)]
pub struct Compose {
    /// Is the open window.
    modal: Option<Modal>,
    /// Is the unsent messages of closed windows.
    drafts: HashMap<Draft, String>,
}

impl Compose {
    /// Opens the window of `dialog`, or of a new dialog when `None`, on `target` of the diff of
    /// `span`, with what was written in it before and not sent; the message is about the place
    /// of a diff `about`, when there is one.
    pub fn open(
        &mut self,
        dialog: Option<DialogId>,
        span: Span,
        target: Target,
        about: Option<OnDiff>,
    ) {
        let mut modal = Modal {
            dialog,
            span,
            target,
            about,
            input: String::new(),
            editing: None,
            scroll: 0,
        };
        modal.input = self.drafts.remove(&modal.draft()).unwrap_or_default();

        self.modal = Some(modal);
    }

    /// Returns the open window.
    pub fn modal(&self) -> Option<&Modal> {
        self.modal.as_ref()
    }

    /// Scrolls the messages of the window by `rows`, to the older ones when `up`.
    pub fn scroll(&mut self, rows: usize, up: bool) {
        if let Some(modal) = self.modal.as_mut() {
            modal.scroll = if up {
                modal.scroll.saturating_add(rows)
            } else {
                modal.scroll.saturating_sub(rows)
            };
        }
    }

    /// Keeps the messages of the window from being scrolled further than `most` rows, where the
    /// first of them is in sight.
    pub fn limit_scroll(&mut self, most: usize) {
        if let Some(modal) = self.modal.as_mut() {
            modal.scroll = modal.scroll.min(most);
        }
    }

    /// Adds `c` to the message being written; `\n` breaks the line.
    pub fn type_char(&mut self, c: char) {
        if let Some(modal) = self.modal.as_mut() {
            modal.input.push(c);
        }
    }

    /// Removes the last character of the message being written.
    pub fn erase(&mut self) {
        if let Some(modal) = self.modal.as_mut() {
            modal.input.pop();
        }
    }

    /// Puts another message of `editable`, the reviewer's messages they can still change, oldest
    /// first, into the input: an `earlier` one, or a later one. From an empty input the earlier
    /// one is the last; past the last the input is empty again, for a new message. Nothing
    /// changes while the input holds text other than that of the message being edited: it
    /// would be lost.
    pub fn pick(&mut self, editable: &[Editable], earlier: bool) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let current = match &modal.editing {
            None if modal.input.is_empty() => None,
            Some(editing) if modal.input == editing.message.text => {
                editable.iter().position(|m| m.id == editing.message.id)
            }
            _ => return,
        };

        let next = match (current, earlier) {
            (None, true) => editable.len().checked_sub(1),
            (None, false) => None,
            (Some(index), true) => Some(index.saturating_sub(1)),
            (Some(index), false) => Some(index + 1).filter(|next| *next < editable.len()),
        };
        modal.editing = next.map(|index| Editing {
            message: editable[index].clone(),
            confirming: false,
        });
        modal.input = modal
            .editing
            .as_ref()
            .map(|editing| editing.message.text.clone())
            .unwrap_or_default();
    }

    /// Answers the question whether to delete the message being edited: `yes` closes the
    /// window and returns the deletion; otherwise the window goes back to editing it.
    pub fn confirm(&mut self, yes: bool) -> Option<Send> {
        let editing = self.modal.as_mut()?.editing.as_mut()?;
        if !yes {
            editing.confirming = false;
            return None;
        }

        let message = editing.message.id;
        self.modal = None;

        Some(Send::Delete { message })
    }

    /// Closes the window and keeps what is written in it as a draft; an unsaved edit of a
    /// message is dropped.
    pub fn close(&mut self) {
        let Some(modal) = self.modal.take() else {
            return;
        };

        // The draft the window was opened with was taken out then.
        if !modal.input.is_empty() && modal.editing.is_none() {
            self.drafts.insert(modal.draft(), modal.input);
        }
    }

    /// Closes the window and returns its message to be written; `None` when nothing but blanks
    /// is written: then nothing is sent and no draft is kept. An edited message gets the new
    /// text; emptied, it is to be deleted, and the window stays to ask whether to.
    pub fn send(&mut self) -> Option<Send> {
        let modal = self.modal.as_mut()?;
        let text = modal.input.trim().to_owned();
        if let Some(editing) = modal.editing.as_mut() {
            if text.is_empty() {
                editing.confirming = true;
                return None;
            }
            let message = editing.message.id;
            self.modal = None;
            return Some(Send::Edit { message, text });
        }

        let modal = self.modal.take()?;
        if text.is_empty() {
            return None;
        }

        Some(match modal.dialog {
            Some(dialog) => Send::Reply {
                dialog,
                text,
                about: modal.about,
            },
            None => Send::NewDialog {
                span: modal.span,
                target: modal.target,
                text,
            },
        })
    }
}

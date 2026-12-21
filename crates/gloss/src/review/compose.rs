//! How the reviewer writes a message: the window of a dialog with the text being written, and
//! the drafts of windows closed unsent. What the keys mean is the screen's business; here are
//! only the edits they ask for.

use crate::deps::storage::{DialogId, DiffOf, Message, MessageId, OnDiff, SeenMessage, Span};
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
    Edit { message: SeenMessage, text: String },
    /// Is a message of the reviewer to be deleted; its dialog goes with its first message.
    Delete { message: SeenMessage },
}

/// Is a message of the reviewer they can still change, as the window offers it for editing.
#[derive(Clone)]
pub struct Editable {
    /// Is the message.
    pub message: SeenMessage,
    /// Is whether it is the first of its dialog: the dialog goes when it is deleted.
    pub first: bool,
}

/// Is the message the window edits instead of writing a new one.
struct Editing {
    /// Is the message as it was offered.
    of: Editable,
    /// Is whether the window asks to confirm its deletion.
    confirming: bool,
    /// Is whether it was taken only to ask that: the window then was not editing it, and
    /// "Keep" closes the window instead of starting to edit it. Only the window of the
    /// program asks so.
    for_question: bool,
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
    /// Is the number of the input: another one when its text is not what was typed there.
    field: u64,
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
        self.editing.as_ref().map(|editing| editing.of.message.id)
    }

    /// Returns whether the window asks to confirm the deletion of the message being edited,
    /// and then whether the dialog goes with it.
    pub fn confirming(&self) -> Option<bool> {
        let editing = self.editing.as_ref()?;

        editing.confirming.then_some(editing.of.first)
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

    /// Returns the number of the input: it grows when the text there is changed by something
    /// else than typing, and when the window asks whether to delete or is told not to.
    pub fn field(&self) -> u64 {
        self.field
    }

    /// Returns the message being written.
    pub fn input(&self) -> &str {
        &self.input
    }

    /// Returns whether what is written would be lost with the window: a new message, or an edit
    /// that changed the text.
    fn is_unsent(&self) -> bool {
        match &self.editing {
            None => !self.input.is_empty(),
            Some(editing) => self.input != editing.of.message.text,
        }
    }

    /// Returns whose unsent message the input is.
    fn whose(&self) -> Whose {
        whose(self.dialog, self.span, &self.target, self.about.as_ref())
    }
}

/// Returns whose unsent message one of `dialog`, or of a new dialog on `target` of the diff of
/// `span`, about `about`, is.
fn whose(dialog: Option<DialogId>, span: Span, target: &Target, about: Option<&OnDiff>) -> Whose {
    match dialog {
        Some(dialog) => Whose::Dialog(dialog, about.map(|about| (about.diff, about.lines.clone()))),
        None => Whose::New(span, target.clone()),
    }
}

/// Is whose unsent message a draft is.
#[derive(PartialEq, Eq)]
enum Whose {
    /// Is an existing dialog, about a diff, whole or its lines, or not.
    Dialog(DialogId, Option<(DiffOf, Option<Target>)>),
    /// Is a new dialog on lines of the diff of a span.
    New(Span, Target),
}

/// Is what was written in a closed window and not sent, with the place of the window.
pub struct Draft {
    /// Is the dialog; `None` for a new one.
    dialog: Option<DialogId>,
    /// Is the iterations of the diff of the window.
    span: Span,
    /// Is the lines of the window.
    target: Target,
    /// Is what of which diff the message is about, besides the lines of the dialog.
    about: Option<OnDiff>,
    /// Is the text.
    input: String,
    /// Is the message it is a new text of; `None` for a new message.
    editing: Option<Editing>,
}

impl Draft {
    /// Returns the dialog; `None` for a new one.
    pub fn dialog(&self) -> Option<DialogId> {
        self.dialog
    }

    /// Returns the iterations of the diff of the window.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Returns the lines of the window.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// Returns what of which diff the message is about, besides the lines of the dialog.
    pub fn about(&self) -> Option<&OnDiff> {
        self.about.as_ref()
    }

    /// Returns the text.
    pub fn text(&self) -> &str {
        &self.input
    }

    /// Returns whether it is an unsaved new text of a message.
    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Returns whose unsent message it is.
    fn whose(&self) -> Whose {
        whose(self.dialog, self.span, &self.target, self.about.as_ref())
    }
}

/// Is the open window, if any, and the drafts of the closed ones; drafts live while the review
/// is open.
#[derive(Default)]
pub struct Compose {
    /// Is the open window.
    modal: Option<Modal>,
    /// Is the number given to an input last.
    field: u64,
    /// Is the window the last message or deletion was sent from, as it was then.
    sent: Option<Modal>,
    /// Is the unsent messages of closed windows, in the order they were kept.
    drafts: Vec<Draft>,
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
        self.field += 1;
        let mut modal = Modal {
            dialog,
            span,
            target,
            about,
            field: self.field,
            input: String::new(),
            editing: None,
            scroll: 0,
        };
        let whose = modal.whose();
        if let Some(index) = self.drafts.iter().position(|draft| draft.whose() == whose) {
            let draft = self.drafts.remove(index);
            modal.input = draft.input;
            modal.editing = draft.editing;
        }

        self.modal = Some(modal);
    }

    /// Returns the open window.
    pub fn modal(&self) -> Option<&Modal> {
        self.modal.as_ref()
    }

    /// Returns the drafts, in the order they were kept.
    pub fn drafts(&self) -> Vec<&Draft> {
        self.drafts.iter().collect()
    }

    /// Returns how many written messages are lost when the review ends: the drafts, and that of
    /// the open window.
    pub fn unsent(&self) -> usize {
        self.drafts.len() + usize::from(self.modal.as_ref().is_some_and(Modal::is_unsent))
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

    /// Replaces the message being written with `text`, typed in the input number `field`. Typed
    /// in another one, or while the window asks whether to delete, it is dropped.
    pub fn set_text(&mut self, field: u64, text: String) {
        if let Some(modal) = self.modal.as_mut()
            && modal.field == field
            && modal.confirming().is_none()
        {
            modal.input = text;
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
        let Some(modal) = self.modal.as_ref().filter(|modal| !modal.is_unsent()) else {
            return;
        };
        let current = modal
            .editing()
            .and_then(|id| editable.iter().position(|of| of.message.id == id));

        let next = match (current, earlier) {
            (None, true) => editable.len().checked_sub(1),
            (None, false) => None,
            (Some(index), true) => Some(index.saturating_sub(1)),
            (Some(index), false) => Some(index + 1).filter(|next| *next < editable.len()),
        };
        self.edit(next.map(|index| &editable[index]));
    }

    /// Puts `message` of `editable`, the reviewer's messages they can still change, into the
    /// input. Nothing changes while the input holds text that would be lost.
    pub fn pick_message(&mut self, editable: &[Editable], message: MessageId) {
        let found = editable.iter().find(|of| of.message.id == message);
        if let (Some(of), Some(modal)) = (found, &self.modal)
            && !modal.is_unsent()
        {
            self.edit(Some(of));
        }
    }

    /// Puts `of` into the input of the window, or empties it for a new message when `None`; the
    /// one already there stays, and so does the number of the input.
    fn edit(&mut self, of: Option<&Editable>) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let there = modal.editing.as_ref().map(|editing| &editing.of.message);
        if there == of.map(|of| &of.message) {
            return;
        }

        self.field += 1;
        modal.field = self.field;
        modal.input = of.map(|of| of.message.text.clone()).unwrap_or_default();
        modal.editing = of.map(|of| Editing {
            of: of.clone(),
            confirming: false,
            for_question: false,
        });
    }

    /// Asks whether to delete `message` of `editable`, the reviewer's messages they can still
    /// change, even when it is not being edited; then "Keep" closes the window. Nothing
    /// changes when the window is closed, or while its input holds text that would be lost.
    pub fn ask_delete_message(&mut self, editable: &[Editable], message: MessageId) {
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let Some(of) = editable.iter().find(|of| of.message.id == message) else {
            return;
        };
        if modal.editing() == Some(message) {
            self.ask_delete();
            return;
        }
        if modal.is_unsent() {
            return;
        }

        modal.input = of.message.text.clone();
        modal.editing = Some(Editing {
            of: of.clone(),
            confirming: false,
            for_question: true,
        });
        self.ask_delete();
    }

    /// Asks whether to delete the message being edited; what is written stays.
    pub fn ask_delete(&mut self) {
        if let Some(modal) = self.modal.as_mut()
            && let Some(editing) = modal.editing.as_mut()
        {
            editing.confirming = true;
            self.field += 1;
            modal.field = self.field;
        }
    }

    /// Answers the question whether to delete the message being edited: `yes` closes the
    /// window and returns the deletion; otherwise the window goes back to editing it. Nothing
    /// happens when the question is not asked.
    pub fn confirm(&mut self, yes: bool) -> Option<Send> {
        let modal = self.modal.as_mut()?;
        let editing = modal
            .editing
            .as_mut()
            .filter(|editing| editing.confirming)?;
        editing.confirming = false;
        if !yes && editing.for_question {
            self.modal = None;
            return None;
        }
        if !yes {
            self.field += 1;
            modal.field = self.field;
            return None;
        }

        let message = editing.of.message.clone();
        self.sent = self.modal.take();

        Some(Send::Delete { message })
    }

    /// Closes the window and keeps what is written in it as a draft; an unsaved edit of a
    /// message is dropped.
    pub fn close(&mut self) {
        if let Some(modal) = self.modal.take()
            && modal.editing.is_none()
        {
            self.keep(modal);
        }
    }

    /// Closes the window because its place is needed, not because the reviewer gave up writing:
    /// keeps what is written in it as a draft, an unsaved edit of a message too.
    pub fn put_away(&mut self) {
        if let Some(modal) = self.modal.take() {
            self.keep(modal);
        }
    }

    /// Closes the window and forgets what is written in it.
    pub fn discard(&mut self) {
        // The draft the window was opened with was taken out then.
        self.modal = None;
    }

    /// Keeps what is written in the closed window `modal` as a draft, unless nothing would be
    /// lost.
    fn keep(&mut self, modal: Modal) {
        // The draft the window was opened with was taken out then.
        if modal.is_unsent() {
            let whose = modal.whose();
            self.drafts.retain(|draft| draft.whose() != whose);
            let editing = modal.editing.map(|editing| Editing {
                confirming: false,
                ..editing
            });
            self.drafts.push(Draft {
                dialog: modal.dialog,
                span: modal.span,
                target: modal.target,
                about: modal.about,
                input: modal.input,
                editing,
            });
        }
    }

    /// Closes the window and returns its message to be written; `None` when nothing but blanks
    /// is written: then nothing is sent and no draft is kept. An edited message gets the new
    /// text; emptied, it is to be deleted, and the window stays to ask whether to.
    pub fn send(&mut self) -> Option<Send> {
        let modal = self.modal.as_ref()?;
        let text = modal.input.trim().to_owned();
        if text.is_empty() && modal.editing.is_some() {
            self.ask_delete();
            return None;
        }

        let modal = self.sent.insert(self.modal.take()?);
        if let Some(editing) = &modal.editing {
            return Some(Send::Edit {
                message: editing.of.message.clone(),
                text,
            });
        }
        if text.is_empty() {
            return None;
        }

        Some(match modal.dialog {
            Some(dialog) => Send::Reply {
                dialog,
                text,
                about: modal.about.clone(),
            },
            None => Send::NewDialog {
                span: modal.span,
                target: modal.target.clone(),
                text,
            },
        })
    }

    /// Opens again the window the last message or deletion was sent from, with what was written
    /// there: it could not be written.
    pub fn restore(&mut self) {
        if self.modal.is_some() {
            return;
        }
        if let Some(mut modal) = self.sent.take() {
            self.field += 1;
            modal.field = self.field;
            self.modal = Some(modal);
        }
    }
}

//! The window of sessions: their list with one selected, the name of a new one being written,
//! the question whether to delete one. What the keys mean is the screen's business; here are
//! only the changes they ask for.

use super::list;
use crate::deps::storage::{Session, SessionId};

/// Is what the reviewer asks of the sessions.
pub enum Ask {
    /// Is a new session, named, or by the time when `None`.
    Create(Option<String>),
    /// Is the session to make the active one.
    Activate(SessionId),
    /// Is the session whose mark is to be deleted.
    Delete(SessionId),
}

/// Is the window of sessions.
pub struct Window {
    /// Is the sessions, as the storage orders them.
    list: Vec<Session>,
    /// Is the index of the selected one in `list`.
    selected: usize,
    /// Is the name of a new session being written; `None` while none is.
    naming: Option<String>,
    /// Is the number of the input of the name: another one each time a name is started.
    field: u64,
    /// Is whether the window asks to confirm deleting the selected session.
    confirming: bool,
}

impl Window {
    /// Returns the window over `list`, with the active session selected.
    pub fn new(list: Vec<Session>) -> Window {
        let selected = list.iter().position(|session| session.active).unwrap_or(0);

        Window {
            list,
            selected,
            naming: None,
            field: 0,
            confirming: false,
        }
    }

    /// Shows `list` instead, keeping the selection where it can.
    pub fn set_list(&mut self, list: Vec<Session>) {
        let selected = self.selected_session().map(|session| session.id);
        self.list = list;
        self.selected = selected
            .and_then(|id| self.list.iter().position(|session| session.id == id))
            .or_else(|| self.list.iter().position(|session| session.active))
            .unwrap_or(0);
        self.confirming = false;
    }

    /// Returns the sessions.
    pub fn list(&self) -> &[Session] {
        &self.list
    }

    /// Returns the selected session.
    pub fn selected_session(&self) -> Option<&Session> {
        self.list.get(self.selected)
    }

    /// Returns the name of a new session being written.
    pub fn naming(&self) -> Option<&str> {
        self.naming.as_deref()
    }

    /// Returns the number of the input of the name: it grows when a name is started.
    pub fn field(&self) -> u64 {
        self.field
    }

    /// Returns whether the window asks to confirm deleting the selected session.
    pub fn confirming(&self) -> bool {
        self.confirming
    }

    /// Selects the next session, or the previous one when not `forward`; the ends stay.
    pub fn step(&mut self, forward: bool) {
        self.selected = list::stepped(self.selected, 1, self.list.len(), forward);
    }

    /// Selects `session`, and stops writing a name or asking whether to delete; returns whether
    /// it is in the list: nothing changes when it is not.
    pub fn select(&mut self, session: SessionId) -> bool {
        let Some(index) = self.list.iter().position(|other| other.id == session) else {
            return false;
        };
        self.selected = index;
        self.cancel();

        true
    }

    /// Starts writing the name of a new session.
    pub fn start_naming(&mut self) {
        self.naming = Some(String::new());
        self.field += 1;
        self.confirming = false;
    }

    /// Replaces the name being written with `name`, in one line.
    pub fn set_name(&mut self, name: String) {
        if let Some(naming) = self.naming.as_mut() {
            *naming = name;
            naming.retain(|c| c != '\n' && c != '\r');
        }
    }

    /// Adds `c` to the name being written.
    pub fn type_char(&mut self, c: char) {
        if let Some(name) = self.naming.as_mut() {
            name.push(c);
        }
    }

    /// Removes the last character of the name being written.
    pub fn erase(&mut self) {
        if let Some(name) = self.naming.as_mut() {
            name.pop();
        }
    }

    /// Stops writing the name, or asking whether to delete: nothing is asked of the sessions.
    pub fn cancel(&mut self) {
        self.naming = None;
        self.confirming = false;
    }

    /// Returns the new session with the name written; `None` for a blank name, so that it is
    /// named by the time.
    pub fn create(&mut self) -> Option<Ask> {
        let name = self.naming.take()?;
        let name = name.trim();

        Some(Ask::Create((!name.is_empty()).then(|| name.to_owned())))
    }

    /// Returns the selected session to be made the active one; `None` when it already is.
    pub fn activate(&self) -> Option<Ask> {
        let session = self.selected_session()?;

        (!session.active).then_some(Ask::Activate(session.id))
    }

    /// Asks whether to delete the selected session; the active one and that of the whole
    /// history cannot be deleted, so then nothing is asked.
    pub fn ask_delete(&mut self) {
        self.confirming = self
            .selected_session()
            .is_some_and(|session| !session.active && session.name.is_some());
    }

    /// Answers the question whether to delete: `yes` returns the deletion of the selected
    /// session; otherwise the question goes.
    pub fn confirm(&mut self, yes: bool) -> Option<Ask> {
        let asked = std::mem::take(&mut self.confirming);
        let session = self.selected_session()?;

        (asked && yes).then_some(Ask::Delete(session.id))
    }
}

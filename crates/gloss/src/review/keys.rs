//! What the keys of the review mean, and the help on them.
//!
//! Hides which key is which action in each column and in each window; what an action does is in
//! [`screen`](super::screen).

use super::compose::Modal;
use super::layout::latin;
use super::screen::{Action, Focus, From, Key, Panel, Quit, Screen, View};
use super::sessions::Window;
use crate::deps::storage::{Dialog, DialogState};

/// Is how many rows `Ctrl-U` and `Ctrl-D` scroll a window, the question of the agent or the
/// messages of a dialog: less than it shows in a common terminal, so that no row is passed over.
const WINDOW_PAGE: usize = 5;

/// Is where a row of the help is true.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Works {
    /// Is in the terminal and in the window of the program.
    Everywhere,
    /// Is in the terminal only: in the window the keys mean something else, or the browser does
    /// what they do.
    Terminal,
}

/// Is a row of the help: where it is true, the keys and what they do.
pub type HelpRow = (Works, &'static str, &'static str);

/// Is the help on the keys: sections, each a title and its rows. It is here, next to what the
/// keys mean, so that the two change together.
pub const HELP: &[(&str, &[HelpRow])] = &[
    (
        "Everywhere",
        &[
            (
                Works::Everywhere,
                "1 2 3 4",
                "iterations, files, lines, dialogs",
            ),
            (
                Works::Everywhere,
                "Tab l / Shift-Tab h",
                "next / previous column",
            ),
            (Works::Everywhere, "j k ↑ ↓", "move in the column"),
            (Works::Everywhere, "T", "tours instead of dialogs; T back"),
            (Works::Everywhere, "s", "sessions"),
            (Works::Everywhere, "a", "send the waiting dialogs"),
            (
                Works::Everywhere,
                "a while it works",
                "stop the agent, or answer it",
            ),
            (Works::Everywhere, "?", "this help; any key closes it"),
            // In the window the second `Esc` is the answer no.
            (Works::Terminal, "q q / Esc Esc", "leave the review"),
            // In the window it copies.
            (Works::Terminal, "Ctrl-C", "leave at once"),
        ],
    ),
    (
        "Iterations",
        &[(
            Works::Everywhere,
            "v",
            "start a range, j k widen it; v or Esc drops it",
        )],
    ),
    (
        "Files",
        &[(
            Works::Everywhere,
            "Space",
            "mark reviewed, or take the mark off",
        )],
    ),
    (
        "Lines",
        &[
            (Works::Everywhere, "Space", "diff or the whole file"),
            (
                Works::Everywhere,
                "Ctrl-D Ctrl-U",
                "move the cursor a page down / up",
            ),
            (Works::Everywhere, "v", "start a selection; Esc drops it"),
            (
                Works::Everywhere,
                "Enter",
                "dialog under the cursor, or a new one on the lines",
            ),
        ],
    ),
    (
        "Dialogs",
        &[
            (Works::Everywhere, "Enter", "open the dialog"),
            (Works::Everywhere, "x", "close it, or open it again"),
            (Works::Everywhere, "r", "show or hide the closed ones"),
            (Works::Everywhere, "t", "edits of the dialog; t or Esc back"),
        ],
    ),
    (
        "Tours",
        &[
            (
                Works::Everywhere,
                "Enter",
                "into the tour, j k through its stops",
            ),
            (
                Works::Everywhere,
                "Esc",
                "out to the list of tours; from it, to dialogs",
            ),
            (Works::Everywhere, "d", "delete the tour; y confirms"),
        ],
    ),
    (
        "Window of a dialog",
        &[
            (Works::Everywhere, "Enter", "send"),
            (Works::Everywhere, "Shift-Enter", "new line"),
            // In the window the browser scrolls.
            (Works::Terminal, "↑ ↓ Ctrl-U Ctrl-D", "scroll the messages"),
            (
                Works::Everywhere,
                "Tab / Shift-Tab",
                "edit an earlier / later message of yours",
            ),
            (Works::Everywhere, "Esc", "close; the draft stays"),
        ],
    ),
    (
        "Sessions",
        &[
            (Works::Everywhere, "Enter", "make active"),
            (Works::Everywhere, "n", "new session"),
            (Works::Everywhere, "d", "delete; y confirms"),
            (Works::Everywhere, "Esc s", "close"),
        ],
    ),
];

/// Is what the help says of all the keys, after the sections.
pub const HELP_NOTE: &str = "Letters work on the Russian layout too: the same keys.";

/// Returns `key` as a command: a character typed on the Russian layout is the Latin one of
/// the same key.
pub fn command(key: Key) -> Key {
    match key {
        Key::Char(c) => Key::Char(latin(c)),
        Key::Ctrl(c) => Key::Ctrl(latin(c)),
        key => key,
    }
}

impl Screen {
    /// Returns the action `key` means now; nothing is changed.
    ///
    /// The columns go in a ring, by `Tab` and `Shift-Tab` or by `l` and `h`; `1` to `4` focus
    /// the iterations, the files, the lines and the dialogs. The arrows and `j`/`k` move in the
    /// focused list or move the cursor in the lines of the file; `Ctrl-D` and `Ctrl-U` move the
    /// cursor a page down and up. What else a key means in a column, the function of the column
    /// says. While a window is open, it takes the keys.
    ///
    /// `t` goes back from the edits of a dialog to its iterations, file and lines, and so does
    /// every other way out of the edits but a step in the iterations or the files. `T` shows the
    /// list of tours instead of the dialogs, with the first stop of the selected one in the
    /// lines, and goes back from anywhere in the tours.
    ///
    /// `s` opens the window of sessions. `?` shows the help on the keys; any key closes it.
    ///
    /// `a` sends the dialogs that wait to the agent; while the agent gloss started works, it
    /// opens its question whether it may do something, or else asks whether to stop it. When
    /// another agent has its iteration open, the review asks whether to close that one, as gloss
    /// cannot tell an agent at work from an interrupted one, and `y` does.
    ///
    /// `q` and `Esc` ask whether to leave, the same key again leaves; any other key drops the
    /// question and does what it does. `Ctrl-C` leaves always.
    ///
    /// A command typed on the Russian layout is the command of the same key on the Latin one.
    ///
    /// In the window of the program, `from` says so, the window of a dialog takes only the keys
    /// pressed in its input: pressed beside it, in the lines or a list, they mean what they mean
    /// without it. Pressed in it while the question of the agent, the help or a question stands
    /// over it, they go to those; and `Esc` with nothing to go back from does not ask whether to
    /// leave.
    pub(super) fn action(&self, key: Key, from: From) -> Action {
        if matches!(key, Key::Interrupt) {
            return Action::QuitNow;
        }
        let in_field = matches!(from, From::Window { beside: false });
        if let Some(modal) = self.modal() {
            // In the window these stand by the buttons above, and the focus stays in the input.
            if in_field && self.choosing().is_some() {
                return self.choosing_action(key);
            }
            if in_field && self.help() {
                return Action::CloseHelp;
            }
            if in_field && let Some(question) = self.question() {
                // The input does not get the key: any other than yes is no, and does nothing
                // of its own.
                return Action::Answer(question, question.is_yes(command(key)));
            }
            if !matches!(from, From::Window { beside: true }) || modal.confirming().is_some() {
                return modal_action(modal, key);
            }
        }
        if let Some(window) = self.sessions() {
            return sessions_action(window, key);
        }
        if self.choosing().is_some() {
            return self.choosing_action(key);
        }
        if self.help() {
            return Action::CloseHelp;
        }

        let key = command(key);
        if let Some(question) = self.question().filter(|question| question.is_yes(key)) {
            return Action::Answer(question, true);
        }
        match key {
            Key::Escape if matches!(from, From::Window { .. }) => Action::CancelStay,
            Key::Escape => Action::Back,
            Key::Char('a') => Action::AskAgent(None),
            Key::Char('q') => Action::AskQuit(Quit::Q),
            Key::Char('s') => Action::OpenSessions,
            Key::Char('?') => Action::OpenHelp,
            Key::Char('1') => Action::Focus(Focus::Iterations),
            Key::Char('2') => Action::Focus(Focus::Files),
            Key::Char('3') => Action::Focus(Focus::Diff),
            Key::Char('4') => Action::Focus(Focus::Messages),
            Key::Char('T') if self.touring() => Action::CloseTours,
            Key::Char('T') => Action::OpenTours,
            Key::Char('t') if self.edits().is_some() => Action::CloseEdits,
            Key::NextColumn | Key::Char('l') => Action::NextColumn(true),
            Key::PreviousColumn | Key::Char('h') => Action::NextColumn(false),
            Key::Down | Key::Char('j') => Action::Step(true),
            Key::Up | Key::Char('k') => Action::Step(false),
            key => match self.focus() {
                Focus::Iterations => iterations_action(key),
                Focus::Files => self.files_action(key),
                Focus::Diff => self.lines_action(key),
                Focus::Messages => self.messages_action(key),
            },
        }
    }

    /// Returns what `key` means in the window of the agent's question: `j`/`k` and the arrows
    /// select an answer, `Enter` gives it, `Ctrl-D` and `Ctrl-U` scroll what is asked, `Esc`
    /// closes the window, and the agent waits on.
    fn choosing_action(&self, key: Key) -> Action {
        let scroll = |up| Action::ScrollQuestion {
            rows: WINDOW_PAGE,
            up,
        };
        match command(key) {
            Key::Down | Key::Char('j') => Action::Step(true),
            Key::Up | Key::Char('k') => Action::Step(false),
            Key::Enter => Action::Give {
                asked: self.asked(),
            },
            Key::Ctrl('d') => scroll(false),
            Key::Ctrl('u') => scroll(true),
            Key::Escape => Action::PutOff,
            _ => Action::Nothing,
        }
    }

    /// Returns what `key` means in the files: a space marks the selected one reviewed or takes
    /// the mark off.
    fn files_action(&self, key: Key) -> Action {
        match (key, self.selected_file()) {
            (Key::Char(' '), Some(file)) => Action::SetReviewed {
                iteration: None,
                file: file.path.clone(),
                on: !self.is_reviewed(&file.path),
            },
            _ => Action::Nothing,
        }
    }

    /// Returns what `key` means in the lines: `Ctrl-D` and `Ctrl-U` move the cursor a page, a
    /// space switches between the diff and the whole file, `v` starts a selection or drops it,
    /// and `Enter` opens the window [`Screen::here`] tells of. In a tour only the cursor moves.
    fn lines_action(&self, key: Key) -> Action {
        match key {
            Key::Ctrl('d') => Action::Page(true),
            Key::Ctrl('u') => Action::Page(false),
            _ if self.touring() => Action::Nothing,
            Key::Char(' ') => Action::SetView {
                view: match self.view() {
                    View::Diff => View::File,
                    View::File => View::Diff,
                },
                version: None,
            },
            Key::Char('v') => Action::SwitchSelection,
            Key::Enter => Action::OpenHere {
                version: None,
                line: None,
            },
            _ => Action::Nothing,
        }
    }

    /// Returns what `key` means in the column of messages.
    ///
    /// In the list of dialogs `Enter` goes to the lines of the selected one and opens its window,
    /// `x` closes it or opens it again, `r` shows the closed ones or hides them, and `t` shows
    /// the edits of the selected one instead, with the lines of the selected edit alone. In the
    /// edits `Enter` opens the window of their dialog, and the message is about the file of the
    /// selected edit. In the tours `Enter` goes into the selected one, and `d` asks whether to
    /// delete it.
    fn messages_action(&self, key: Key) -> Action {
        let action = match (self.panel(), key) {
            (Panel::Dialogs, Key::Char('r')) => {
                Some(Action::ShowClosed(!self.dialogs().show_closed()))
            }
            (Panel::Dialogs, key) => self
                .dialogs()
                .selected()
                .and_then(|placed| dialog_action(&placed.dialog, key)),
            (Panel::Edits(_), Key::Enter) => Some(Action::OpenEditsDialog),
            (Panel::Tours(walk), key) => {
                let tour = self.tours().tour(walk).map(|tour| tour.id);
                match key {
                    Key::Enter if !self.in_tour() => tour.map(Action::EnterTour),
                    Key::Char('d') => tour.map(Action::AskDeleteTour),
                    _ => None,
                }
            }
            (Panel::Edits(_), _) => None,
        };

        action.unwrap_or(Action::Nothing)
    }
}

/// Returns what `key` means in the iterations: `v` starts the selection of a range, which
/// `j`/`k` widen then, or drops it.
fn iterations_action(key: Key) -> Action {
    match key {
        Key::Char('v') => Action::SwitchRange,
        _ => Action::Nothing,
    }
}

/// Returns what `key` does with the selected `dialog` of the list.
fn dialog_action(dialog: &Dialog, key: Key) -> Option<Action> {
    let id = dialog.data.id;

    match key {
        Key::Enter => Some(Action::OpenDialog(id)),
        Key::Char('x') => {
            let state = match dialog.data.state {
                DialogState::Open => DialogState::Closed,
                DialogState::Closed => DialogState::Open,
            };
            Some(Action::SetState(id, state))
        }
        Key::Char('t') => Some(Action::OpenEdits(id)),
        _ => None,
    }
}

/// Returns what `key` means in the window `modal`: `Enter` sends the message and closes the
/// window, `Shift-Enter` breaks the line, `Esc` closes the window and keeps what is written. The
/// arrows scroll the messages by a row, `Ctrl-U` and `Ctrl-D` by more. `Tab` and `Shift-Tab`
/// put a message the reviewer can still change into the input, and `Enter` saves it; emptied, it
/// is deleted after `y` to the question, any other key goes back.
fn modal_action(modal: &Modal, key: Key) -> Action {
    if modal.confirming().is_some() {
        return Action::Confirm(matches!(command(key), Key::Char('y')));
    }

    let scroll = |rows, up| Action::ScrollMessages { rows, up };
    match key {
        Key::Enter => Action::Send,
        Key::Escape => Action::CloseDialog,
        Key::NewLine => Action::Type('\n'),
        Key::Backspace => Action::Erase,
        Key::Char(c) => Action::Type(c),
        Key::Up => scroll(1, true),
        Key::Down => scroll(1, false),
        Key::Ctrl(c) => match latin(c) {
            'u' => scroll(WINDOW_PAGE, true),
            'd' => scroll(WINDOW_PAGE, false),
            _ => Action::Nothing,
        },
        Key::NextColumn => Action::Pick { earlier: true },
        Key::PreviousColumn => Action::Pick { earlier: false },
        // The message is written at its end only.
        Key::Left | Key::Right | Key::Interrupt => Action::Nothing,
    }
}

/// Returns what `key` means in the window of sessions: `j`/`k` and the arrows select, `Enter`
/// makes the selected one active, or closes the window when it is active already, `n` starts a
/// new one and `d` deletes the selected one after `y` to the question; `Esc` and `s` close the
/// window. While a name is written, `Enter` creates the session and `Esc` drops the name.
fn sessions_action(window: &Window, key: Key) -> Action {
    if window.confirming() {
        return Action::ConfirmSession(matches!(command(key), Key::Char('y')));
    }
    if window.naming().is_some() {
        return match key {
            Key::Enter => Action::CreateSession,
            Key::Escape => Action::CancelNaming,
            Key::Backspace => Action::EraseName,
            Key::Char(c) => Action::TypeName(c),
            _ => Action::Nothing,
        };
    }

    let selected = window.selected_session().map(|session| session.id);
    let action = match command(key) {
        Key::Down | Key::Char('j') => Some(Action::Step(true)),
        Key::Up | Key::Char('k') => Some(Action::Step(false)),
        Key::Enter => selected.map(Action::ActivateSession),
        Key::Char('n') => Some(Action::StartNaming),
        Key::Char('d') => selected.map(Action::AskDeleteSession),
        Key::Escape | Key::Char('s') => Some(Action::CloseSessions),
        _ => None,
    };

    action.unwrap_or(Action::Nothing)
}

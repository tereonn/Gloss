//! The wording of the messages to the agent. How the agent types a command is written here once.

use std::fmt::{Display, Write};
use std::io;
use std::path::Path;

use super::{dialogs_wait, not_connected};
use crate::deps::scope::Unreadable;
use crate::deps::storage::{DialogId, TourId};
use crate::path::RelPath;
use crate::tour::{Refused, Why};

/// Is a command of the agent, as its messages name it.
#[derive(Clone, Copy)]
pub enum AgentCommand {
    /// Is `gloss dialog show`.
    Show,
    /// Is `gloss dialog take`.
    Take,
    /// Is `gloss dialog reply`.
    Reply,
    /// Is `gloss tour new`.
    Tour,
}

impl AgentCommand {
    /// Returns the command as the agent types it, without its arguments.
    fn name(self) -> &'static str {
        match self {
            AgentCommand::Show => "gloss dialog show",
            AgentCommand::Take => "gloss dialog take",
            AgentCommand::Reply => "gloss dialog reply",
            AgentCommand::Tour => "gloss tour new",
        }
    }
}

/// Returns how the agent shows dialog `id`, quoted as code.
fn show_command(id: impl Display) -> String {
    format!("`{} {id}`", AgentCommand::Show.name())
}

/// Returns how the agent takes dialog `id`, quoted as code.
pub fn take_command(id: impl Display) -> String {
    format!("`{} {id}`", AgentCommand::Take.name())
}

/// Returns how the agent answers dialog `id`, quoted as code.
pub fn reply_command(id: impl Display) -> String {
    format!("`{} {id} -m \"<text>\"`", AgentCommand::Reply.name())
}

/// Returns what an agent that gloss started itself has to know first: what the conversation is
/// for and who reads it.
fn service_conversation() -> &'static str {
    "This is a service conversation: gloss, the review tool of this project, started you to \
     answer the reviewer's dialogs. Nobody reads this chat. The reviewer sees only your answers \
     in the dialogs and your changes in the code, so say everything there, questions to the \
     reviewer too.\n\
     You start with no memory of the work under review: other conversations wrote it. Read the \
     dialog and the code before you judge either; when the history does not say why something \
     was done, say so instead of guessing.\n\
     Do what the dialogs ask and nothing else. Answer every dialog that waits, then stop.\n\n"
}

/// Returns how the agent works with gloss: what it records, the dialogs and the tours; before
/// it, in a conversation gloss started itself, a `service` one, what that conversation is. The
/// agent reads it at the start of its session and whenever its context starts anew.
pub fn instructions(service: bool) -> String {
    let first = if service { service_conversation() } else { "" };

    format!(
        "{first}gloss records your work in this project for a reviewer: each of your turns becomes an \
     iteration they read as a diff. Edit files with your editing tools, not through the shell: \
     an edit through the shell is seen only when your turn ends.\n\
     \n\
     Dialogs. The reviewer talks to you about lines of your work in dialogs; gloss tells you \
     when one waits for your answer. Read it with {}. Before changing code for it, take it \
     with {}, one at a time; what you change until you answer is the dialog's. Answer with \
     {}; answer before taking the next one. A dialog that needs words only is answered \
     without taking it.\n\
     \n\
     Tours. A tour is places in the code the reviewer walks in their interface instead of \
     copying paths from the chat. Make one only when the reviewer explicitly asks for a tour, \
     or agrees to one you offered. A question is not a request for a tour, also one on how \
     something works or where it is used: answer it in words. When a tour would make the \
     answer clearer, offer it in one line at the end of the answer, and make it only after the \
     reviewer says yes.\n\
     `{} \"<question>\" <stop>...` makes a route: one place leading to the next, \
     numbered. A route follows the calls: each stop includes the line that calls the next \
     stop, and its note says what is called there. When the route comes back to a caller, the \
     stop shows that caller at the line of its next call. Never step into a function without \
     the stop that calls it. With `--list` the stops are a set of places without order.\n\
     A stop is `path`, `path:line` or `path:first-last`, the path from the project root, with \
     an optional note after `=`: `\"src/auth.rs:41-58=login(): builds the token\"`. Quote a \
     stop whose note has spaces.\n\
     Read the line numbers off the file as it is now, never from memory: gloss checks every \
     stop and refuses the whole tour when one points past the end of a file or at a file it \
     does not follow; fix the stops and run it again. Make the tour at the end of your turn, \
     after your edits: its lines are those of the files when your turn ends. A tour answers \
     one question; what else is asked does not go into it.",
        show_command("<id>"),
        take_command("<id>"),
        reply_command("<id>"),
        AgentCommand::Tour.name()
    )
}

/// Returns what gloss says to the agent it started, so that it answers `dialogs`.
pub fn answer_dialogs(dialogs: &[DialogId]) -> String {
    let list: Vec<String> = dialogs.iter().map(ToString::to_string).collect();

    format!(
        "Answer the reviewer's dialogs that wait for you: {}.",
        list.join(", ")
    )
}

/// Returns the message that the dialogs `dialogs` wait for the agent's answer.
pub fn pending_dialogs(dialogs: &[DialogId]) -> String {
    let list: Vec<String> = dialogs.iter().map(ToString::to_string).collect();

    format!(
        "gloss: {} for your answer: {}. Each is the reviewer's talk about lines of \
         your work. Read one with {}. Before changing code for one, take it with {}, one at a \
         time; answer with {}.",
        dialogs_wait(dialogs.len()),
        list.join(", "),
        show_command("<id>"),
        take_command("<id>"),
        reply_command("<id>")
    )
}

/// Returns the message about the paths `paths` gloss cannot read, and the file `ignore_file` the
/// agent can list them in.
pub fn unreadable_paths(paths: &[&Unreadable], ignore_file: &Path) -> String {
    let list: Vec<String> = paths
        .iter()
        .map(|path| format!("- {}: {}", path.path, path.error))
        .collect();

    format!(
        "gloss cannot read these paths of the project, so the files under them are not \
         recorded in the history of your work:\n{}\n\
         Add them to {} (the syntax of .gitignore, paths from the project root), fix their \
         permissions, or tell the person. gloss will not stop you again for these paths.",
        list.join("\n"),
        ignore_file.display()
    )
}

/// Returns the refusal of `command` where gloss is not connected.
pub fn agent_not_connected(command: AgentCommand) -> String {
    format!("{}: {}", command.name(), not_connected())
}

/// Returns the refusal of `command` given `number`, which names no dialog of the session.
pub fn no_dialog(command: AgentCommand, number: &str) -> String {
    format!(
        "{}: there is no dialog {number} in the active session",
        command.name()
    )
}

/// Returns the refusal of `command` given `dialog`, which the reviewer closed.
pub fn dialog_closed(command: AgentCommand, dialog: DialogId) -> String {
    format!(
        "{}: dialog {dialog} is closed by the reviewer; it takes no answer",
        command.name()
    )
}

/// Returns the failure of `command` with `error`.
pub fn agent_failed(command: AgentCommand, error: &io::Error) -> String {
    format!("{}: {error}", command.name())
}

/// Returns the report that `dialog` is taken; the dialog itself follows it.
pub fn taken(dialog: DialogId) -> String {
    format!(
        "gloss: you took dialog {dialog}. What you change until you answer it is recorded for \
         it; take no other dialog before that."
    )
}

/// Returns the refusal of take outside a turn of the agent.
pub fn take_no_turn() -> String {
    format!(
        "{}: no turn of the agent is in progress, there is nothing to record into",
        AgentCommand::Take.name()
    )
}

/// Returns the refusal of take while `dialog` is taken and not answered.
pub fn take_taken(dialog: DialogId) -> String {
    format!(
        "{}: dialog {dialog} is taken and not answered; answer it first with {}",
        AgentCommand::Take.name(),
        reply_command(dialog)
    )
}

/// Returns the report that the answer to `dialog` was written.
///
/// `changed` is the files recorded as the dialog's edit when the answer closed its take; `None`
/// when the dialog was not taken and the answer is words only.
pub fn replied(dialog: DialogId, changed: Option<&[RelPath]>) -> String {
    let head = format!(
        "{}: the answer is added to dialog {dialog}",
        AgentCommand::Reply.name()
    );
    match changed {
        None => format!("{head}, as words: the dialog was not taken, no changes are its"),
        Some([]) => format!("{head}; the dialog is released, you changed no file for it"),
        Some(files) => {
            let list: Vec<String> = files.iter().map(ToString::to_string).collect();
            format!(
                "{head}; the dialog is released, your changes for it: {}",
                list.join(", ")
            )
        }
    }
}

/// Returns the refusal of reply with an empty text.
pub fn reply_empty() -> String {
    format!("{}: the answer is empty", AgentCommand::Reply.name())
}

/// Returns the message to the agent kept from stopping: it took `dialog` and did not answer.
pub fn taken_unanswered(dialog: DialogId) -> String {
    format!(
        "gloss: you took dialog {dialog} and did not answer it. Answer it before you stop: \
         {}. If you stop again without answering, gloss records your changes since the take \
         for the dialog without an answer, and the reviewer sees that the dialog was left \
         unanswered.",
        reply_command(dialog)
    )
}

/// Returns the reason the edit is refused: it writes `touched`, files of dialogs that wait for
/// the agent, by dialog and path, and no dialog is taken.
pub fn edit_refused(touched: &[(DialogId, RelPath)]) -> String {
    let first = touched
        .first()
        .map_or_else(String::new, |(dialog, _)| dialog.to_string());

    format!(
        "gloss: the edit is refused. It changes a file a dialog that waits for your answer is \
         on ({}), and you took no dialog: the change would be recorded for none. Take the \
         dialog first, {}, then make the change, and answer with {}.",
        files_of_dialogs(touched),
        take_command(first),
        reply_command("<id>")
    )
}

/// Returns the reason the agent is kept from stopping: it changed `touched`, files of dialogs
/// that wait for it, by dialog and path, outside the window of a take.
pub fn unclaimed_changes(touched: &[(DialogId, RelPath)]) -> String {
    format!(
        "gloss: you changed files dialogs that wait for your answer are on ({}) without \
         taking them, so the change is recorded for no dialog. If it answers a dialog, say so \
         in it: {}. If you stop again, gloss lets you.",
        files_of_dialogs(touched),
        reply_command("<id>")
    )
}

/// Returns `touched`, files by dialog and path, as a sentence names them: each dialog with its
/// files.
fn files_of_dialogs(touched: &[(DialogId, RelPath)]) -> String {
    let mut groups: Vec<(DialogId, Vec<String>)> = Vec::new();
    for (dialog, path) in touched {
        match groups.last_mut() {
            Some((last, paths)) if last == dialog => paths.push(path.to_string()),
            _ => groups.push((*dialog, vec![path.to_string()])),
        }
    }

    groups
        .iter()
        .map(|(dialog, paths)| format!("{} — dialog {dialog}", paths.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Returns the report that `tour` with `stops` stops was written; `in_turn` when it is of the
/// iteration in progress.
pub fn tour_made(tour: TourId, stops: usize, in_turn: bool) -> String {
    let stops = if stops == 1 {
        "1 stop".to_owned()
    } else {
        format!("{stops} stops")
    };
    let when = if in_turn {
        "the reviewer sees it once your turn ends"
    } else {
        "the reviewer sees it now"
    };

    format!(
        "{}: tour {tour} is written, {stops}; {when}",
        AgentCommand::Tour.name()
    )
}

/// Returns the refusal of a tour without a question.
pub fn tour_no_question() -> String {
    format!(
        "{}: the question is empty; give the question the tour answers",
        AgentCommand::Tour.name()
    )
}

/// Returns the refusal of a tour when the history has no iteration its lines could be of.
pub fn tour_no_iteration() -> String {
    format!(
        "{}: the history has no iteration yet",
        AgentCommand::Tour.name()
    )
}

/// Returns the refusal of a tour whose stops point nowhere: each of them with why.
pub fn tour_refused(refused: &[Refused]) -> String {
    let mut text = format!(
        "{}: nothing is written, these stops point nowhere:",
        AgentCommand::Tour.name()
    );
    for stop in refused {
        let why = match stop.why {
            Why::Syntax => "not `path`, `path:line` or `path:first-last` with `=note` after; \
                            lines count from 1, the first not after the last"
                .to_owned(),
            Why::NotFollowed => "gloss does not follow this file: it is not there, or it is \
                                 ignored; paths are from the project root"
                .to_owned(),
            Why::NotText => {
                "the file is not text gloss keeps (binary, large or unreadable); give it \
                 without lines"
                    .to_owned()
            }
            Why::PastEnd { lines } => format!("the file has {lines} lines"),
        };
        // Writing to a `String` cannot fail.
        let _ = write!(text, "\n  {}: {why}", stop.stop);
    }

    text
}

//! The wording of every message gloss shows to the person and to the agent.
//!
//! The arguments are facts, not pieces of text; the stops a tour refused come as the tour
//! feature names them. Features and the router call this module, it calls none of them.
//! Nothing here prints. How the agent types a command is written here once.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use crate::agent::{Agent, Registration};
use crate::deps::scope::Unreadable;
use crate::deps::storage::{
    About, AgentEdit, Author, Dialog, DialogId, DialogState, IterationId, TourId,
};
use crate::follow::Followed;
use crate::path::RelPath;
use crate::release::Version;
use crate::tour::{Refused, Why};

/// Is how many characters of a person's request a dialog shows: a log pasted into it must not
/// bury the dialog.
const REQUEST: usize = 4000;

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
fn take_command(id: impl Display) -> String {
    format!("`{} {id}`", AgentCommand::Take.name())
}

/// Returns how the agent answers dialog `id`, quoted as code.
fn reply_command(id: impl Display) -> String {
    format!("`{} {id} -m \"<text>\"`", AgentCommand::Reply.name())
}

/// Returns the question that asks the person to pick one of `agents` by its number.
pub fn agent_question(agents: &[Agent]) -> String {
    let mut question = String::from("Which agent to connect gloss for?\n");
    for (number, agent) in (1..).zip(agents) {
        // Writing to a `String` cannot fail.
        let _ = writeln!(question, "  {number}) {}", agent.name());
    }
    question.push_str("> ");

    question
}

/// Returns the question that shows the hooks of `registration` and their file and asks the
/// person to agree.
pub fn consent_question(registration: &Registration) -> String {
    let mut question = format!(
        "gloss will add hooks to {}:\n",
        registration.config.display()
    );
    for hook in &registration.hooks {
        // Writing to a `String` cannot fail.
        let _ = writeln!(question, "  {} -> {}", hook.event, hook.command);
    }
    question.push_str("Continue? [y/N] ");

    question
}

/// Returns what init did: the agent, how many files it recorded and how many of them without
/// content, and where the hooks are; `hooks_added` is `false` when they were already there.
pub fn init_summary(
    agent: Agent,
    files: usize,
    binary: usize,
    large: usize,
    unreadable: usize,
    hooks_file: &Path,
    hooks_added: bool,
) -> String {
    let hooks = if hooks_added {
        format!("Hooks added to {}.", hooks_file.display())
    } else {
        format!("Hooks were already in {}.", hooks_file.display())
    };

    format!(
        "gloss is connected for {}.\n\
         Indexed {files} files; without content: {binary} binary, {large} large, \
         {unreadable} unreadable.\n\
         {hooks}\n",
        agent.name()
    )
}

/// Returns the refusal of init when another init runs in the same directory.
pub fn another_init() -> String {
    "gloss init: another init is running in this directory".to_owned()
}

/// Returns the refusal of init when gloss is already connected to `project`.
pub fn already_connected(project: &Path) -> String {
    format!(
        "gloss init: gloss is already connected to {}",
        project.display()
    )
}

/// Returns the refusal of init when there is no terminal to ask in; `agent` and `consent` tell
/// which answers are missing.
pub fn missing_flags(agent: bool, consent: bool) -> String {
    let flags: Vec<&str> = [(agent, "--agent"), (consent, "--yes")]
        .into_iter()
        .filter_map(|(missing, flag)| missing.then_some(flag))
        .collect();

    format!(
        "gloss init: no terminal to ask in, pass {}",
        flags.join(" and ")
    )
}

/// Returns the refusal of init when the person did not agree.
pub fn declined() -> String {
    "gloss init: cancelled, nothing was changed".to_owned()
}

/// Returns the failure of init with `error`.
pub fn init_failed(error: &io::Error) -> String {
    format!("gloss init: {error}")
}

/// Returns the message to the agent about the paths `paths` gloss cannot read, and the file
/// `ignore_file` it can list them in.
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
     Tours. When the reviewer asks you to find, trace or locate something (how something \
     works, where something is used, what calls something), answer with a tour as well as \
     with words: the reviewer walks its stops in their interface instead of copying paths \
     from the chat.\n\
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
     after your edits: its lines are those of the files when your turn ends. One tour per \
     question.",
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

/// Returns that `count` dialogs wait, as "1 dialog waits".
pub fn dialogs_wait(count: usize) -> String {
    let noun = if count == 1 {
        "dialog waits"
    } else {
        "dialogs wait"
    };

    format!("{count} {noun}")
}

/// Returns the notice that there is nothing to send to the agent.
pub fn no_dialogs_to_send() -> String {
    "No dialog waits for the agent: write a message first.".to_owned()
}

/// Returns the notice that the agent ended its turn with `waiting` dialogs still not answered;
/// `said` is its last words, which may say why.
pub fn agent_left_dialogs(waiting: usize, said: &str) -> String {
    /// Is how many characters of the last words are shown.
    const WORDS: usize = 300;
    let said = said.trim();
    let mut notice = format!("The agent stopped; {} still.", dialogs_wait(waiting));
    if !said.is_empty() {
        notice.push_str(" It said: ");
        notice.extend(said.chars().take(WORDS));
        if said.chars().count() > WORDS {
            notice.push('…');
        }
    }

    notice
}

/// Returns the notice that the conversation with the agent broke off with `error`; empty when
/// the agent did not say why.
pub fn agent_lost(error: &str) -> String {
    let error = error.trim();
    if error.is_empty() {
        return "The agent's program ended without a word.".to_owned();
    }

    format!("The agent failed: {error}")
}

/// Returns the notice that `program`, which gloss talks to the agent through, is not installed,
/// with how to install its npm `package` and where the rest of it is told.
pub fn adapter_missing(program: &str, package: &str) -> String {
    format!(
        "To send dialogs, gloss needs {program}. Install it: npm install -g {package} — more at \
         https://github.com/tereonn/Gloss#sending-dialogs-from-the-review"
    )
}

/// Returns the notice that the program of the agent did not start.
pub fn agent_not_started(error: &io::Error) -> String {
    format!("The agent did not start: {error}")
}

/// Returns how the question about a tool call the agent did not name is titled, by the `kind`
/// the agent gave it.
pub fn unnamed_call(kind: Option<&str>) -> String {
    match kind {
        Some(kind) => format!("a tool ({kind})"),
        None => "a tool".to_owned(),
    }
}

/// Returns the warning that the agent asks to allow something and does not say what.
pub fn undescribed_call() -> String {
    "The agent did not say what the tool is about to do.".to_owned()
}

/// Returns the notice that the iteration an agent left open could not be closed.
pub fn iteration_left_open(error: &io::Error) -> String {
    format!("The iteration the agent left open could not be closed: {error}")
}

/// Returns that the agent speaks version `theirs` of the protocol and gloss `ours`.
pub fn other_protocol(theirs: &str, ours: u64) -> String {
    format!("it speaks version {theirs} of the protocol, gloss speaks {ours}")
}

/// Returns that the agent broke the protocol: it opened a conversation and did not name it.
pub fn conversation_without_id() -> String {
    "it opened a conversation without an id".to_owned()
}

/// Returns the message to the agent that the dialogs `dialogs` wait for its answer.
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

/// Returns `dialog` as the agent reads it, with how to take it and answer it.
///
/// See [`dialog_text`] for the rest of the arguments.
pub fn dialog_shown(
    dialog: &Dialog,
    code: Option<&str>,
    now: Option<&Followed>,
    numbers: &HashMap<IterationId, usize>,
    diffs: &[Option<String>],
    requests: &[String],
) -> String {
    dialog_text(dialog, code, now, numbers, diffs, requests, false)
}

/// Returns the report that `dialog` is taken, then the dialog as the agent reads it, with how
/// to answer it.
///
/// See [`dialog_text`] for the rest of the arguments.
pub fn dialog_taken(
    dialog: &Dialog,
    code: Option<&str>,
    now: Option<&Followed>,
    numbers: &HashMap<IterationId, usize>,
    diffs: &[Option<String>],
    requests: &[String],
) -> String {
    format!(
        "gloss: you took dialog {}. What you change until you answer it is recorded for it; \
         take no other dialog before that.\n\n{}",
        dialog.data.id,
        dialog_text(dialog, code, now, numbers, diffs, requests, true)
    )
}

/// Returns `dialog` as the agent reads it: where it points and where those lines are `now`,
/// the lines `code` with their hunk around as git writes a diff, the `requests` of the person
/// those lines were written for, then what was said and done, oldest first, and last what to
/// do, as `taken` or not.
///
/// An edit of the agent is told in brief, by the number of its iteration in `numbers` and its
/// files. Where the reviewer wrote about a file of an edit or lines of it, its diff from
/// `diffs`, one for each message in order, stands next to what they wrote: that is where it is
/// needed. What to do comes last, where the agent reads
/// it best.
fn dialog_text(
    dialog: &Dialog,
    code: Option<&str>,
    now: Option<&Followed>,
    numbers: &HashMap<IterationId, usize>,
    diffs: &[Option<String>],
    requests: &[String],
    taken: bool,
) -> String {
    let data = &dialog.data;
    let state = match data.state {
        DialogState::Open => "open",
        DialogState::Closed => "closed",
    };
    let file = &data.target.file;
    let now = match now {
        None => String::new(),
        Some(Followed::Kept(lines)) => format!(" (now {file}:{})", line_span(lines)),
        Some(Followed::Partly(lines)) => format!(
            " (partly rewritten since; what is left is at {file}:{})",
            line_span(lines)
        ),
        Some(Followed::Gone) => " (rewritten or removed since)".to_owned(),
    };
    // Writing to a `String` cannot fail.
    let mut shown = format!("Dialog {}, {state}, on {}{now}\n\n", data.id, data.target);

    // A dialog started on a range of iterations points to lines of their changes together.
    let place = if data.first == data.iteration {
        "in the iteration the dialog was started in".to_owned()
    } else {
        match (numbers.get(&data.first), numbers.get(&data.iteration)) {
            (Some(first), Some(last)) => {
                format!("in the changes of iterations {first} to {last} taken together")
            }
            _ => "in the changes of several iterations taken together".to_owned(),
        }
    };
    match code {
        Some(code) => {
            let _ = write!(
                shown,
                "The lines the reviewer pointed to, {place}:\n```diff\n{code}```\n"
            );
        }
        None => shown.push_str("(the lines are not found in the history)\n"),
    }
    if !requests.is_empty() {
        // Quoted, so that it is read as what was asked then, not as what to do now.
        shown.push_str("\nWhat the person asked the agent for there:\n");
        for (index, request) in requests.iter().enumerate() {
            if index > 0 {
                shown.push('\n');
            }
            let request = request.trim();
            let start: String = request.chars().take(REQUEST).collect();
            for line in start.lines() {
                let _ = writeln!(shown, "> {line}");
            }
            let left = request.chars().count().saturating_sub(REQUEST);
            if left > 0 {
                let _ = writeln!(shown, "(cut here: {left} more characters)");
            }
        }
    }

    let edit_brief = |edit: &AgentEdit| {
        if edit.files.is_empty() {
            return "that changed no file".to_owned();
        }
        let files: Vec<String> = edit
            .files
            .iter()
            .map(|edited| edited.file.path.to_string())
            .collect();
        match numbers.get(&edit.iteration) {
            Some(number) => format!("in iteration {number} ({})", files.join(", ")),
            None => format!("({})", files.join(", ")),
        }
    };
    let mut feed: Vec<(i128, String)> = Vec::new();
    for (index, message) in dialog.messages.iter().enumerate() {
        let head = match (message.author, &message.edit, &message.about) {
            (Author::Reviewer, _, Some(about)) => {
                let place = match about {
                    About::Edit(edited) => {
                        let edit = match numbers.get(&edited.iteration) {
                            Some(number) => format!("your edit in iteration {number}"),
                            None => "your edit".to_owned(),
                        };
                        match &message.lines {
                            Some(lines) => format!("about lines {lines} of {edit}"),
                            None => format!("about {edit}, {}", edited.file.path),
                        }
                    }
                    About::Iteration(later) => {
                        let iteration = match numbers.get(later) {
                            Some(number) => format!("iteration {number}"),
                            None => "a later iteration".to_owned(),
                        };
                        match &message.lines {
                            Some(lines) => format!("about lines {lines} as {iteration} left them"),
                            None => format!("about the file as {iteration} left it"),
                        }
                    }
                };
                let diff = diffs
                    .get(index)
                    .and_then(Option::as_ref)
                    .map_or_else(String::new, |diff| format!("```diff\n{diff}```\n"));
                format!("Reviewer, {place}:\n{diff}")
            }
            (Author::Reviewer, _, None) => "Reviewer:\n".to_owned(),
            (Author::Agent, Some(edit), _) => {
                format!("Agent, closing your edit {}:\n", edit_brief(edit))
            }
            (Author::Agent, None, _) => "Agent:\n".to_owned(),
        };
        feed.push((message.created_ns, format!("{head}{}\n", message.text)));
    }
    for edit in &dialog.unanswered {
        feed.push((
            edit.created_ns,
            format!(
                "You took it and stopped without answering; your edit {} has no answer.\n",
                edit_brief(edit)
            ),
        ));
    }
    feed.sort_by_key(|(created_ns, _)| *created_ns);
    for (_, entry) in feed {
        let _ = write!(shown, "\n{entry}");
    }

    shown.push('\n');
    let id = data.id;
    match data.state {
        DialogState::Open if taken => {
            let _ = writeln!(shown, "Answer with {}.", reply_command(id));
        }
        DialogState::Open => {
            let _ = writeln!(
                shown,
                "Before changing code for it, take it with {}; answer with {}.",
                take_command(id),
                reply_command(id)
            );
        }
        DialogState::Closed => shown.push_str("The reviewer closed it; it takes no answer.\n"),
    }
    shown
}

/// Returns `lines` as a target writes them: one number, or the first and the last.
fn line_span(lines: &RangeInclusive<usize>) -> String {
    if lines.start() == lines.end() {
        lines.start().to_string()
    } else {
        format!("{}-{}", lines.start(), lines.end())
    }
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

/// Returns the message to the person that the hook failed with `error`; it was written to
/// `log_file`, unless writing failed with `log_error`.
pub fn hook_failed(error: &io::Error, log_file: &Path, log_error: Option<&io::Error>) -> String {
    match log_error {
        None => format!(
            "gloss: the history is not recorded: {error}; see {}",
            log_file.display()
        ),
        Some(log_error) => {
            format!("gloss: the history is not recorded: {error}; the log failed too: {log_error}")
        }
    }
}

/// Returns why a command of gloss does nothing outside a connected project: the review, and
/// within their refusals the commands of the agent.
pub fn not_connected() -> String {
    "gloss is not connected here; run gloss init".to_owned()
}

/// Returns the failure of the review with `error`.
pub fn review_failed(error: &io::Error) -> String {
    format!("gloss review: {error}")
}

/// Returns the refusal of remove outside the project root: there is no service directory
/// `service_dir` here.
pub fn remove_not_root(service_dir: &Path) -> String {
    format!(
        "gloss remove: there is no {} here; run it in the project root",
        service_dir.display()
    )
}

/// Returns the question that shows the configuration files of `registrations` and that the
/// service directory `service_dir` goes with the whole history, and asks to agree.
pub fn remove_question(service_dir: &Path, registrations: &[Registration]) -> String {
    let mut question = String::from("gloss will be disconnected:\n");
    for registration in registrations {
        // Writing to a `String` cannot fail.
        let _ = writeln!(
            question,
            "  hooks removed from {}",
            registration.config.display()
        );
    }
    let _ = writeln!(
        question,
        "  {} deleted with the whole history",
        service_dir.display()
    );
    question.push_str("Continue? [y/N] ");

    question
}

/// Returns the question whether to remove the hooks from the configuration of `registration`,
/// which every project connected for `agent` shares.
pub fn shared_hooks_question(agent: Agent, registration: &Registration) -> String {
    format!(
        "{} is shared by every project connected for {}: removing the hooks disconnects gloss \
         in all of them.\nRemove the hooks? [y/N] ",
        registration.config.display(),
        agent.name()
    )
}

/// Returns what remove did: the project `root` is disconnected, the hooks are removed from
/// `hooks_removed_from` and kept in the shared `hooks_kept_in`.
pub fn remove_summary(
    root: &Path,
    hooks_removed_from: &[PathBuf],
    hooks_kept_in: &[PathBuf],
) -> String {
    let mut summary = format!("gloss is disconnected from {}.\n", root.display());
    for config in hooks_removed_from {
        // Writing to a `String` cannot fail.
        let _ = writeln!(summary, "Hooks removed from {}.", config.display());
    }
    for config in hooks_kept_in {
        let _ = writeln!(
            summary,
            "Hooks kept in {}: other projects share it; outside a connected project they do \
             nothing.",
            config.display()
        );
    }

    summary
}

/// Returns the refusal of remove when there is no terminal to ask in.
pub fn remove_missing_yes() -> String {
    "gloss remove: no terminal to ask in, pass --yes or --forced".to_owned()
}

/// Returns the refusal of remove when the person did not agree.
pub fn remove_declined() -> String {
    "gloss remove: cancelled, nothing was changed".to_owned()
}

/// Returns the failure of remove with `error`.
pub fn remove_failed(error: &io::Error) -> String {
    format!("gloss remove: {error}")
}

/// Returns the note that update found the release `version` and fetches it.
pub fn update_started(version: Version) -> String {
    format!("Downloading gloss {version}...\n")
}

/// Returns what update did to the gloss of version `from`: `to` is the version in its place now,
/// `None` when there is no later one.
pub fn updated(from: Version, to: Option<Version>) -> String {
    match to {
        Some(to) => format!("gloss is updated from {from} to {to}."),
        None => format!("gloss {from} is the latest version."),
    }
}

/// Returns the refusal of update on a system releases have no build for.
pub fn update_no_builds() -> String {
    "gloss update: there are no ready builds for this system; build it with Rust instead:\n  \
     cargo install --locked --git https://github.com/tereonn/Gloss gloss"
        .to_owned()
}

/// Returns the refusal of update while the release `version` has no build for this system.
pub fn update_not_built(version: Version) -> String {
    format!("gloss update: {version} is out, but has no build for this system yet; try again later")
}

/// Returns the refusal of update to use an archive with another SHA-256 than published.
pub fn update_damaged() -> String {
    "gloss update: the download is damaged: its SHA-256 does not match; nothing was changed"
        .to_owned()
}

/// Returns the refusal of update to use a program that fails to start with `error`.
pub fn update_does_not_start(error: &io::Error) -> String {
    format!(
        "gloss update: the new version does not start on this system; nothing was changed\n  \
         {error}"
    )
}

/// Returns the failure of update with `error`.
pub fn update_failed(error: &io::Error) -> String {
    format!("gloss update: {error}")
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
        let _ = write!(text, "\n  {}: {why}", stop.stop);
    }

    text
}

/// Returns the name of a session created at `now_ns` that the reviewer did not name: the date
/// and the time there in the time zone of the system.
pub fn session_name(now_ns: i128) -> String {
    jiff::Timestamp::from_nanosecond(now_ns).map_or_else(
        |_| "session".to_owned(),
        |time| {
            time.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

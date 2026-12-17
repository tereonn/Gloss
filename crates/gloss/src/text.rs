//! The wording of the messages gloss shows to the person; those to the agent are in [`to_agent`].
//!
//! The arguments are facts, not pieces of text; the stops a tour refused come as the tour
//! feature names them. Features and the router call this module, it calls none of them.
//! Nothing here prints.

pub mod to_agent;

use std::fmt::Write;
use std::io;
use std::path::{Path, PathBuf};

use crate::agent::{Agent, Registration};
use crate::path::RelPath;
use crate::release::{REPOSITORY, Version};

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

/// Returns what init is doing while it looks for the files to record.
pub fn looking_for_files() -> &'static str {
    "Looking for files…"
}

/// Returns how far init is: `done` files of `total` are recorded.
pub fn indexing(done: usize, total: usize) -> String {
    format!("Indexing  {}", progress(done, total))
}

/// Returns a bar of how many files of `total` are `done`, with the numbers after it.
pub fn progress(done: usize, total: usize) -> String {
    /// Is how many cells the bar takes.
    const BAR: usize = 20;
    let filled = (done * BAR).checked_div(total).unwrap_or(BAR);

    format!(
        "[{}{}]  {} / {} files",
        "█".repeat(filled),
        "░".repeat(BAR.saturating_sub(filled)),
        grouped(done),
        grouped(total)
    )
}

/// Returns `number` with its digits in groups of three, as "1 234 567".
pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }

    text
}

/// Returns `bytes` in the largest unit that keeps the number at 1 or more, with one decimal
/// above bytes: "512 B", "64.0 KB", "1.2 MB".
pub fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    // Precision is lost only far beyond any database.
    #[allow(clippy::cast_precision_loss)]
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// Returns `number` with `noun`, in the plural unless there is one: "1 file", "1 234 files".
fn counted(number: usize, noun: &str) -> String {
    let end = if number == 1 { "" } else { "s" };

    format!("{} {noun}{end}", grouped(number))
}

/// Returns the warning before everything the history keeps of `path` is deleted: `files` files
/// of `size` bytes with `dialogs` dialogs on them. While gloss still follows it, when
/// `followed`, its files are recorded anew. A line for each thing to know.
pub fn forget_question(
    path: &RelPath,
    files: usize,
    size: u64,
    dialogs: usize,
    followed: bool,
) -> String {
    let dialogs = match dialogs {
        0 => String::new(),
        dialogs => format!(" and {}", counted(dialogs, "dialog")),
    };
    let mut question = format!(
        "Delete the whole history of {path}?\n{}, {}{dialogs}.\nThis cannot be undone. The files \
         themselves stay.",
        counted(files, "file"),
        bytes(size)
    );
    if followed {
        question.push_str("\ngloss still follows it and will record it anew at the next turn.");
    }

    question
}

/// Returns what the manager is doing while the space of what it deleted is given back.
pub fn shrinking() -> &'static str {
    "Shrinking the database…"
}

/// Returns what the manager deleted: the history of `files` files; `shrunk` is how many bytes the
/// database took and takes now, or why it still takes as many.
pub fn forgotten(files: usize, shrunk: &io::Result<(u64, u64)>) -> String {
    let deleted = format!("Deleted the history of {}", counted(files, "file"));

    match shrunk {
        Ok((before, after)) => format!(
            "{deleted}; the database was {}, now {}.",
            bytes(*before),
            bytes(*after)
        ),
        Err(error) => format!(
            "{deleted}, but the database could not be made smaller: {error}. gloss will reuse \
             the space."
        ),
    }
}

/// Returns the failure of the manager with `error`.
pub fn manager_failed(error: &io::Error) -> String {
    format!("gloss manager: {error}")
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
         {hooks}",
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
         {REPOSITORY}#sending-dialogs-from-the-review"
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

/// Returns the message that the hook failed with `error`; it was written to `log_file`, unless
/// writing failed with `log_error`.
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
    let mut summary = format!("gloss is disconnected from {}.", root.display());
    for config in hooks_removed_from {
        // Writing to a `String` cannot fail.
        let _ = write!(summary, "\nHooks removed from {}.", config.display());
    }
    for config in hooks_kept_in {
        let _ = write!(
            summary,
            "\nHooks kept in {}: other projects share it; outside a connected project they do \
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
    format!(
        "gloss update: there are no ready builds for this system; build it with Rust instead:\n  \
         cargo install --locked --git {REPOSITORY} gloss"
    )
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

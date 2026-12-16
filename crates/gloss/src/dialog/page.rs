//! How a dialog looks for the agent that reads it: what is told of the lines and of what was said
//! and done, in which order and words.

use std::collections::HashMap;
use std::fmt::Write;
use std::io;
use std::ops::RangeInclusive;
use std::path::Path;

use crate::deps::fs::Fs;
use crate::deps::storage::{
    About, AgentEdit, Author, Dialog, DialogDescriptor, DialogState, IterationId, Message, Span,
    Storage, Versions,
};
use crate::diff::{self, ShownLine};
use crate::follow::{self, Followed};
use crate::path::RelPath;
use crate::project::Project;
use crate::target::Target;
use crate::text::to_agent::{reply_command, take_command};

/// Is how many characters of a person's request a dialog shows: a log pasted into it must not
/// bury the dialog.
const REQUEST: usize = 4000;

/// Is the number the reviewer sees for each iteration shown to them: both name them alike.
type Numbers = HashMap<IterationId, usize>;

/// Returns `dialog` of `project` as the agent reads it: where it points and where those lines are
/// now, the lines with their hunk around as git writes a diff, the requests of the person those
/// lines were written for, then what was said and done, oldest first. What to do comes last, as
/// the dialog is `taken` or not: there the agent reads it best.
///
/// An edit of the agent is told in brief; its diff is shown only where the reviewer wrote about
/// it, next to what they wrote: that is where the agent needs it.
///
/// # Errors
///
/// Returns the error of the file system or the database.
pub fn page(
    fs: &impl Fs,
    storage: &impl Storage,
    project: &Project,
    dialog: &Dialog,
    taken: bool,
) -> io::Result<String> {
    let database = project.database();
    let data = &dialog.data;
    let target = &data.target;
    let span = data.span();

    let numbers: Numbers = storage
        .closed_iterations(&database)?
        .into_iter()
        .map(|iteration| (iteration.id, iteration.number))
        .collect();
    let files = storage.iteration_files(&database, span)?;
    let (code, now) = match files.iter().find(|file| file.path == target.file) {
        Some(file) => {
            let versions = storage.file_versions(&database, span, &target.file)?;
            // The lines are looked for in the diff, then in the whole file at its end: a dialog
            // started on the whole file may point outside the hunks.
            let code = [
                diff::lines(file.status, &versions),
                diff::file_lines(file.status, &versions),
            ]
            .iter()
            .find_map(|lines| hunk_around(&target.file, lines, target));
            (code, where_now(fs, project, target, &versions)?)
        }
        None => (None, None),
    };

    let state = match data.state {
        DialogState::Open => "open",
        DialogState::Closed => "closed",
    };
    let now = now.map_or_else(String::new, |now| now_words(&target.file, &now));
    let mut page = format!("Dialog {}, {state}, on {target}{now}\n\n", data.id);
    // Writing to a `String` cannot fail.
    let _ = match code {
        Some(code) => writeln!(
            page,
            "The lines the reviewer pointed to, {}:\n```diff\n{code}```",
            place_words(data, &numbers)
        ),
        None => writeln!(page, "(the lines are not found in the history)"),
    };
    write_requests(&mut page, &storage.prompts(&database, span)?);
    for entry in feed(storage, &database, dialog, &numbers)? {
        let _ = write!(page, "\n{entry}");
    }

    let id = data.id;
    let _ = match data.state {
        DialogState::Open if taken => write!(page, "\nAnswer with {}.", reply_command(id)),
        DialogState::Open => write!(
            page,
            "\nBefore changing code for it, take it with {}; answer with {}.",
            take_command(id),
            reply_command(id)
        ),
        DialogState::Closed => write!(page, "\nThe reviewer closed it; it takes no answer."),
    };

    Ok(page)
}

/// Returns where the lines of `target` are in the project now, from `versions`, the file
/// before and after the dialog's iterations; `None` when it is not known: the lines were removed
/// in those iterations, or a side of the file is not kept.
///
/// Only the lines of the file after those iterations can be followed: a dialog on removed
/// lines has none. The file is read from the project, as the agent will change it.
///
/// # Errors
///
/// Returns the error of the file system.
fn where_now(
    fs: &impl Fs,
    project: &Project,
    target: &Target,
    versions: &Versions,
) -> io::Result<Option<Followed>> {
    let Some(lines) = target.after_lines(&diff::whole_anchors(versions)) else {
        return Ok(None);
    };
    let Ok(then) = diff::text_of(versions.after.as_ref()) else {
        return Ok(None);
    };

    let Some(bytes) = fs.read(&target.file.to_abs(project.root()))? else {
        return Ok(Some(Followed::Gone));
    };
    let now = String::from_utf8_lossy(&bytes);

    Ok(Some(follow::follow(&then, &now, lines)))
}

/// Returns where the lines of `file` are `now`, as the first line of the page ends.
fn now_words(file: &RelPath, now: &Followed) -> String {
    match now {
        Followed::Kept(lines) => format!(" (now {file}:{})", line_span(lines)),
        Followed::Partly(lines) => format!(
            " (partly rewritten since; what is left is at {file}:{})",
            line_span(lines)
        ),
        Followed::Gone => " (rewritten or removed since)".to_owned(),
    }
}

/// Returns `lines` as a target writes them: one number, or the first and the last.
fn line_span(lines: &RangeInclusive<usize>) -> String {
    if lines.start() == lines.end() {
        lines.start().to_string()
    } else {
        format!("{}-{}", lines.start(), lines.end())
    }
}

/// Returns in which changes the lines of the dialog `data` are. A dialog started on a range of
/// iterations points to lines of their changes together.
fn place_words(data: &DialogDescriptor, numbers: &Numbers) -> String {
    if data.first == data.iteration {
        return "in the iteration the dialog was started in".to_owned();
    }

    match (numbers.get(&data.first), numbers.get(&data.iteration)) {
        (Some(first), Some(last)) => {
            format!("in the changes of iterations {first} to {last} taken together")
        }
        _ => "in the changes of several iterations taken together".to_owned(),
    }
}

/// Writes to `page` the `requests` of the person, oldest first, when there are any: quoted, so
/// that they are read as what was asked then, not as what to do now.
fn write_requests(page: &mut String, requests: &[String]) {
    if requests.is_empty() {
        return;
    }

    page.push_str("\nWhat the person asked the agent for there:\n");
    for (index, request) in requests.iter().enumerate() {
        if index > 0 {
            page.push('\n');
        }
        let request = request.trim();
        let start: String = request.chars().take(REQUEST).collect();
        for line in start.lines() {
            // Writing to a `String` cannot fail.
            let _ = writeln!(page, "> {line}");
        }
        let left = request.chars().count().saturating_sub(REQUEST);
        if left > 0 {
            let _ = writeln!(page, "(cut here: {left} more characters)");
        }
    }
}

/// Returns what was said and done in `dialog`, oldest first: the messages, and the edits the
/// agent left without an answer.
///
/// # Errors
///
/// Returns the error of the database.
fn feed(
    storage: &impl Storage,
    database: &Path,
    dialog: &Dialog,
    numbers: &Numbers,
) -> io::Result<Vec<String>> {
    let mut feed: Vec<(i128, String)> = Vec::new();
    for message in &dialog.messages {
        let head = match (message.author, &message.edit, &message.about) {
            (Author::Reviewer, _, Some(about)) => {
                let diff = diff_about(storage, database, &dialog.data.target.file, message, about)?
                    .map_or_else(String::new, |diff| format!("```diff\n{diff}```\n"));
                let about = about_words(about, message.lines.as_ref(), numbers);
                format!("Reviewer, {about}:\n{diff}")
            }
            (Author::Reviewer, _, None) => "Reviewer:\n".to_owned(),
            (Author::Agent, Some(edit), _) => {
                format!("Agent, closing your edit {}:\n", edit_words(edit, numbers))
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
                edit_words(edit, numbers)
            ),
        ));
    }
    feed.sort_by_key(|(created_ns, _)| *created_ns);

    Ok(feed.into_iter().map(|(_, entry)| entry).collect())
}

/// Returns `edit` in brief: the number of its iteration and its files.
fn edit_words(edit: &AgentEdit, numbers: &Numbers) -> String {
    if edit.files.is_empty() {
        return "that changed no file".to_owned();
    }

    let files: Vec<String> = edit
        .files
        .iter()
        .map(|edited| edited.file.path.to_string())
        .collect();
    let files = files.join(", ");
    match numbers.get(&edit.iteration) {
        Some(number) => format!("in iteration {number} ({files})"),
        None => format!("({files})"),
    }
}

/// Returns what a message of the reviewer is `about`: which diff, and which `lines` of it.
fn about_words(about: &About, lines: Option<&Target>, numbers: &Numbers) -> String {
    match about {
        About::Edit(edited) => {
            let edit = match numbers.get(&edited.iteration) {
                Some(number) => format!("your edit in iteration {number}"),
                None => "your edit".to_owned(),
            };
            match lines {
                Some(lines) => format!("about lines {lines} of {edit}"),
                None => format!("about {edit}, {}", edited.file.path),
            }
        }
        About::Iteration(later) => {
            let iteration = match numbers.get(later) {
                Some(number) => format!("iteration {number}"),
                None => "a later iteration".to_owned(),
            };
            match lines {
                Some(lines) => format!("about lines {lines} as {iteration} left them"),
                None => format!("about the file as {iteration} left it"),
            }
        }
    }
}

/// Returns the diff `message` is `about`, as git writes a diff: the lines it points to with their
/// hunk around, or the whole diff of the file. The diff is of an edit alone, or of `file`, that
/// of the dialog, in a later iteration; `None` when that iteration did not change it.
///
/// # Errors
///
/// Returns the error of the database.
fn diff_about(
    storage: &impl Storage,
    database: &Path,
    file: &RelPath,
    message: &Message,
    about: &About,
) -> io::Result<Option<String>> {
    let (path, status, versions) = match about {
        About::Edit(edited) => (
            &edited.file.path,
            edited.file.status,
            storage.edit_versions(database, edited.edit, &edited.file.path)?,
        ),
        About::Iteration(later) => {
            let span = Span::one(*later);
            let files = storage.iteration_files(database, span)?;
            let Some(changed) = files.into_iter().find(|changed| changed.path == *file) else {
                return Ok(None);
            };
            (
                file,
                changed.status,
                storage.file_versions(database, span, file)?,
            )
        }
    };

    let lines = diff::lines(status, &versions);
    let pointed = message
        .lines
        .as_ref()
        .and_then(|target| hunk_around(path, &lines, target));

    Ok(Some(pointed.unwrap_or_else(|| git(path, &lines))))
}

/// Returns the lines of `target` among `lines`, a diff of the file `path`, with their hunk around,
/// as git writes a diff; `None` when they are not there.
fn hunk_around(path: &RelPath, lines: &[ShownLine], target: &Target) -> Option<String> {
    let anchors: Vec<_> = lines.iter().map(ShownLine::anchor).collect();
    let range = target.locate(&anchors)?;

    Some(git(path, diff::around(lines, range)))
}

/// Returns `lines` of a diff of the file `path` as git writes a diff, the form the agent reads
/// best: the heads of the file, then every hunk under a head counted from its own lines, so that
/// a part of a hunk is a hunk too. A note is written as a line of its own.
fn git(path: &RelPath, lines: &[ShownLine]) -> String {
    let mut written = format!("--- a/{path}\n+++ b/{path}\n");
    let hunks = lines.split(|line| matches!(line, ShownLine::Hunk(_)));

    for hunk in hunks.filter(|hunk| !hunk.is_empty()) {
        let old: Vec<usize> = hunk
            .iter()
            .filter_map(|line| match line {
                ShownLine::Context { old, .. } | ShownLine::Removed { old, .. } => Some(*old),
                _ => None,
            })
            .collect();
        let new: Vec<usize> = hunk
            .iter()
            .filter_map(|line| match line {
                ShownLine::Context { new, .. } | ShownLine::Added { new, .. } => Some(*new),
                _ => None,
            })
            .collect();
        let counted = |numbers: &[usize]| match numbers.first() {
            Some(first) => format!("{first},{}", numbers.len()),
            None => "0,0".to_owned(),
        };
        if !old.is_empty() || !new.is_empty() {
            // Writing to a `String` cannot fail.
            let _ = writeln!(written, "@@ -{} +{} @@", counted(&old), counted(&new));
        }

        for line in hunk {
            let _ = match line {
                ShownLine::Note(text) => writeln!(written, "({text})"),
                ShownLine::Hunk(_) => Ok(()),
                ShownLine::Context { text, .. } => writeln!(written, " {text}"),
                ShownLine::Removed { text, .. } => writeln!(written, "-{text}"),
                ShownLine::Added { text, .. } => writeln!(written, "+{text}"),
            };
        }
    }

    written
}

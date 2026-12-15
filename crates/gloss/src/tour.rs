//! `gloss tour`: the agent points the reviewer to places in the code, in answer to a question.

use std::io;
use std::ops::RangeInclusive;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::{Stop, Storage, TourId};
use crate::path::RelPath;
use crate::project::Project;
use crate::record::{self, Content};

/// Is the separator of a stop's place and its note, as in `src/a.rs:4-9=entry`: explicit, so
/// that a note that looks like a path is not taken for the next stop.
const NOTE: char = '=';

/// Is why the tour was not written.
pub enum TourError {
    /// Is gloss not connected in the current directory or above it.
    NotConnected,
    /// Is the question empty or only white space.
    NoQuestion,
    /// Is no iteration the lines could be of.
    NoIteration,
    /// Is the stops that point nowhere, every one of them, in their order.
    Stops(Vec<Refused>),
    /// Is a failure of the file system or the database.
    Io(io::Error),
}

impl From<io::Error> for TourError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Is a stop that points nowhere.
pub struct Refused {
    /// Is the stop as given.
    pub stop: String,
    /// Is why.
    pub why: Why,
}

/// Is why a stop points nowhere.
pub enum Why {
    /// Is a stop not written as `path`, `path:line` or `path:first-last`, with lines counted
    /// from 1 and the first not after the last.
    Syntax,
    /// Is a file gloss does not follow: it is not there, or it is ignored.
    NotFollowed,
    /// Is lines of a file whose content gloss does not keep: binary, large or unreadable.
    NotText,
    /// Is lines past the end of the file; `lines` is how many it has.
    PastEnd { lines: usize },
}

/// Is a written tour.
pub struct Made {
    /// Is the tour.
    pub tour: TourId,
    /// Is how many stops it has.
    pub stops: usize,
    /// Is whether it is of the iteration in progress: the reviewer sees it once the turn
    /// closes.
    pub in_turn: bool,
}

/// Writes the tour answering `question` with `stops`, as given, a set of places without order
/// when `list`, in the project gloss is connected to in the current directory or above it.
///
/// A stop is `path`, `path:line` or `path:first-last` from the project root, with `=note`
/// after it. Its lines are those of the file as it is now: the tour is of the iteration in
/// progress, or of the last closed one when there is none. Each stop is checked; when one
/// points nowhere, nothing is written, and every such stop is told.
///
/// # Errors
///
/// Returns [`TourError`] when the tour was not written.
pub fn new(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    question: &str,
    list: bool,
    stops: &[String],
) -> Result<Made, TourError> {
    let cwd = fs.current_dir()?;
    let project = Project::find(fs, &cwd)?.ok_or(TourError::NotConnected)?;
    let database = project.database();
    let question = question.trim();
    if question.is_empty() {
        return Err(TourError::NoQuestion);
    }

    let walk = scope.walk(project.root(), Some(&project.ignore_file()))?;
    let mut parsed = Vec::new();
    let mut refused = Vec::new();
    for given in stops {
        let refuse = |why| Refused {
            stop: given.clone(),
            why,
        };
        let Some(place) = parse(given) else {
            refused.push(refuse(Why::Syntax));
            continue;
        };
        let file = RelPath::from_abs(project.root(), &project.root().join(place.path)).ok();
        let Some(walked) = walk
            .files
            .iter()
            .find(|walked| Some(&walked.path) == file.as_ref())
        else {
            refused.push(refuse(Why::NotFollowed));
            continue;
        };
        if let Some(lines) = &place.lines {
            let state = record::capture(fs, project.root(), &walked.path, walked.metadata)?;
            let Content::Text(bytes) = state.content else {
                refused.push(refuse(Why::NotText));
                continue;
            };
            let count = line_count(&bytes);
            if *lines.end() > count {
                refused.push(refuse(Why::PastEnd { lines: count }));
                continue;
            }
        }
        parsed.push(Stop {
            file: walked.path.clone(),
            lines: place.lines,
            note: place.note,
        });
    }
    if !refused.is_empty() {
        return Err(TourError::Stops(refused));
    }

    let open = storage.open_iteration(&database)?;
    let iteration = match &open {
        Some(open) => open.id,
        None => storage
            .last_closed_iteration(&database)?
            .ok_or(TourError::NoIteration)?,
    };
    let tour = storage.create_tour(
        &database,
        iteration,
        question,
        list,
        &parsed,
        clock.now_ns(),
    )?;

    Ok(Made {
        tour,
        stops: parsed.len(),
        in_turn: open.is_some(),
    })
}

/// Is a stop as the agent wrote it, before the file is looked at.
struct Place<'a> {
    /// Is the path, as given.
    path: &'a str,
    /// Is the lines, counted from 1; `None` for the whole file.
    lines: Option<RangeInclusive<usize>>,
    /// Is the note.
    note: Option<String>,
}

/// Returns the stop `given`; `None` when it is not written as a stop.
fn parse(given: &str) -> Option<Place<'_>> {
    let (place, note) = match given.split_once(NOTE) {
        Some((place, note)) => (place, Some(note.trim()).filter(|note| !note.is_empty())),
        None => (given, None),
    };
    // A colon followed by something other than lines is a part of the path.
    let (path, lines) = match place.rsplit_once(':') {
        Some((path, lines)) if lines.starts_with(|c: char| c.is_ascii_digit()) => {
            let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
            let (first, last) = (first.parse().ok()?, last.parse().ok()?);
            if first == 0 || first > last {
                return None;
            }
            (path, Some(first..=last))
        }
        _ => (place, None),
    };
    if path.is_empty() {
        return None;
    }

    Some(Place {
        path,
        lines,
        note: note.map(str::to_owned),
    })
}

/// Returns how many lines `bytes` has: the last one may have no line end.
fn line_count(bytes: &[u8]) -> usize {
    let ends = bytes.iter().filter(|byte| **byte == b'\n').count();

    match bytes.last() {
        Some(b'\n') | None => ends,
        Some(_) => ends + 1,
    }
}

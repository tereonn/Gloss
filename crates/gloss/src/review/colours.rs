//! The colours of the code the reviewer looks at.
//!
//! Hides that telling them is slow: a file is read aside from the screen, which shows it at once
//! and gets the colours as they come. What is shown is read first, then the other files of the
//! selected iterations, before they are opened. What was read is remembered: a version of a file
//! in the history never changes.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::deps::storage::{ChangedFile, Span, Storage, Versions};
use crate::diff::{self, ShownLine};
use crate::path::RelPath;
use crate::record;
use crate::syntax::{Piece, Reader};
use crate::target::Side;

/// Is how long a file is read before what came of it is given to the screen, and before the
/// reader looks whether another file is wanted by now.
const PORTION: Duration = Duration::from_millis(15);

/// Is how many pieces are remembered before nothing more is read ahead, and before they are
/// forgotten when other iterations are selected: of some 300,000 lines, tens of megabytes.
const REMEMBERED: usize = 3_000_000;

/// Is what a version of a file is known by: the extension, which tells the language, and the
/// hash of the text.
type Key = String;

/// Is what is known of the colours of a version.
#[derive(Default)]
struct Coloured {
    /// Is the pieces of its lines, from the first one.
    lines: Vec<Vec<Piece>>,
    /// Is how many pieces these are.
    pieces: usize,
    /// Is whether these are all.
    whole: bool,
}

/// Is what was read so far, for the screen and for the reader.
#[derive(Clone, Default)]
struct Known(Arc<Mutex<HashMap<Key, Coloured>>>);

impl Known {
    /// Returns what was read, for this thread alone while it is held.
    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Coloured>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Is a version of a file to be read.
struct Version {
    /// Is what it is known by.
    key: Key,
    /// Is the path of the file.
    path: RelPath,
    /// Is its text.
    text: String,
}

/// Is what the reader is asked for.
enum Ask {
    /// Is versions the screen shows, to be read before anything else.
    Shown(Vec<Version>),
    /// Is the files changed in a span, to be read when nothing else is; those asked for before
    /// are not wanted any more.
    Ahead(Span, Vec<ChangedFile>),
}

/// Is the colours of the code.
pub struct Colours {
    /// Is where the reader is asked.
    asks: Sender<Ask>,
    /// Is the reader.
    reader: JoinHandle<()>,
    /// Is what was read so far.
    known: Known,
    /// Is the shown version before the change; `None` when no line of it is shown.
    before: Option<Key>,
    /// Is the shown version after the change; `None` when no line of it is shown.
    after: Option<Key>,
    /// Is how many lines of the shown versions the screen has the colours of.
    taken: usize,
}

impl Colours {
    /// Returns the colours of files of the database at `database`, none read yet.
    pub fn new(storage: impl Storage + Send + 'static, database: &Path) -> Colours {
        let (asks, asked) = mpsc::channel();
        let known = Known::default();
        let reader = {
            let (database, known) = (database.to_owned(), known.clone());
            thread::spawn(move || read(&storage, &database, &asked, &known))
        };

        Colours {
            asks,
            reader,
            known,
            before: None,
            after: None,
            taken: 0,
        }
    }

    /// Asks to read the `files` changed in `span` while nothing else is to be read.
    pub fn ahead(&self, span: Span, files: Vec<ChangedFile>) {
        // Without the reader the code goes without colours.
        let _ = self.asks.send(Ask::Ahead(span, files));
    }

    /// Notes that the screen shows `lines` of the file at `path` in its `versions`, and returns
    /// their pieces, as far as they are known.
    pub fn show(
        &mut self,
        path: &RelPath,
        versions: &Versions,
        lines: &[ShownLine],
    ) -> Vec<Vec<Piece>> {
        let [before, after] = wanted(path, versions, lines);
        self.before = before.as_ref().map(|version| version.key.clone());
        self.after = after.as_ref().map(|version| version.key.clone());
        let versions = after.into_iter().chain(before).collect();
        let _ = self.asks.send(Ask::Shown(versions));

        self.pieces(lines)
    }

    /// Notes that the screen shows no file.
    pub fn show_none(&mut self) {
        self.before = None;
        self.after = None;
    }

    /// Returns the pieces of each of `lines` of the shown versions, in the same order, as far as
    /// they are known; none for a line whose pieces are not.
    pub fn pieces(&mut self, lines: &[ShownLine]) -> Vec<Vec<Piece>> {
        let known = self.known.lock();
        let version = |key: &Option<Key>| key.as_ref().and_then(|key| known.get(key));
        let (before, after) = (version(&self.before), version(&self.after));
        let pieces = lines
            .iter()
            .map(|line| {
                let anchor = line.anchor()?;
                let version = match anchor.side {
                    Side::Before => before,
                    Side::After => after,
                };
                version?.lines.get(anchor.line.checked_sub(1)?).cloned()
            })
            .map(Option::unwrap_or_default)
            .collect();
        // Counted while the reader is held: what it reads next is not among the pieces.
        self.taken = self.count(&known);

        pieces
    }

    /// Returns whether more of the shown versions is known than the screen has.
    pub fn came(&self) -> bool {
        self.count(&self.known.lock()) != self.taken
    }

    /// Returns whether more of the shown versions is still to come.
    pub fn waits(&self) -> bool {
        let known = self.known.lock();
        let whole = [&self.before, &self.after]
            .into_iter()
            .flatten()
            .all(|key| known.get(key).is_some_and(|version| version.whole));

        !whole && !self.reader.is_finished()
    }

    /// Returns how many lines of the shown versions `known` holds.
    fn count(&self, known: &HashMap<Key, Coloured>) -> usize {
        [&self.before, &self.after]
            .into_iter()
            .flatten()
            .filter_map(|key| known.get(key))
            .map(|version| version.lines.len())
            .sum()
    }
}

/// Returns the versions of the file at `path` that have any of the shown `lines`: the one before
/// the change and the one after it.
fn wanted(path: &RelPath, versions: &Versions, lines: &[ShownLine]) -> [Option<Version>; 2] {
    let wanted = |side, content| {
        lines
            .iter()
            .filter_map(ShownLine::anchor)
            .any(|anchor| anchor.side == side)
            .then(|| {
                let text = diff::text_of(content).unwrap_or_default();
                let extension = path.extension().unwrap_or_default();
                Version {
                    key: format!("{extension} {}", record::hash(text.as_bytes())),
                    path: path.clone(),
                    text,
                }
            })
    };

    [
        wanted(Side::Before, versions.before.as_ref()),
        wanted(Side::After, versions.after.as_ref()),
    ]
}

/// Is a version being read.
struct Reading {
    /// Is what it is known by.
    key: Key,
    /// Is the lines not read yet.
    lines: Reader,
    /// Is how many lines were read.
    count: usize,
}

/// Reads the versions `asks` tells of into `known` until nobody can ask any more; the files to be
/// read ahead are in the database at `database`. What cannot be taken from it stays without
/// colours: the screen tells of the error when the file is opened.
fn read(storage: &impl Storage, database: &Path, asks: &Receiver<Ask>, known: &Known) {
    let mut reading: VecDeque<Reading> = VecDeque::new();
    let mut ahead: VecDeque<(Span, ChangedFile)> = VecDeque::new();
    loop {
        let ask = if reading.is_empty() && ahead.is_empty() {
            match asks.recv() {
                Ok(ask) => Some(ask),
                Err(_) => return,
            }
        } else {
            match asks.try_recv() {
                Ok(ask) => Some(ask),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        };

        match ask {
            Some(Ask::Shown(versions)) => {
                for version in versions.into_iter().rev() {
                    // One begun before goes on from where it was left.
                    let begun = reading.iter().position(|begun| begun.key == version.key);
                    let next = match begun {
                        Some(index) => reading.remove(index),
                        None => begin(version, known),
                    };
                    if let Some(next) = next {
                        reading.push_front(next);
                    }
                }
            }
            Some(Ask::Ahead(span, files)) => {
                reading.clear();
                ahead = files.into_iter().map(|file| (span, file)).collect();
                let mut known = known.lock();
                if remembered(&known) > REMEMBERED {
                    known.clear();
                }
            }
            None => {
                if let Some(first) = reading.front_mut() {
                    if read_portion(first, known) {
                        reading.pop_front();
                    }
                } else if let Some((span, file)) = ahead.pop_front() {
                    if remembered(&known.lock()) > REMEMBERED {
                        ahead.clear();
                    } else if let Ok(versions) = storage.file_versions(database, span, &file.path) {
                        let lines = diff::lines(file.status, &versions);
                        let [before, after] = wanted(&file.path, &versions, &lines);
                        let versions = after.into_iter().chain(before);
                        reading.extend(versions.filter_map(|version| begin(version, known)));
                    }
                }
            }
        }
    }
}

/// Returns `version` to be read from its start; `None` when all that can be known of it is in
/// `known`.
fn begin(version: Version, known: &Known) -> Option<Reading> {
    if known
        .lock()
        .get(&version.key)
        .is_some_and(|known| known.whole)
    {
        return None;
    }

    let Some(lines) = Reader::new(&version.path, diff::broken(&version.text)) else {
        known.lock().entry(version.key).or_default().whole = true;
        return None;
    };
    Some(Reading {
        key: version.key,
        lines,
        count: 0,
    })
}

/// Reads on in `reading` for [`PORTION`] and puts what came into `known`; returns whether that was
/// the end of it.
fn read_portion(reading: &mut Reading, known: &Known) -> bool {
    let until = Instant::now() + PORTION;
    let mut portion = Vec::new();
    let mut whole = false;
    while !whole && Instant::now() < until {
        match reading.lines.next() {
            Some(pieces) => portion.push(pieces),
            None => whole = true,
        }
    }

    let mut known = known.lock();
    let version = known.entry(reading.key.clone()).or_default();
    // A version left unread and begun anew is known up to some line already.
    let read_before = version.lines.len().saturating_sub(reading.count);
    reading.count += portion.len();
    for pieces in portion.into_iter().skip(read_before) {
        version.pieces += pieces.len();
        version.lines.push(pieces);
    }
    version.whole = whole;

    whole
}

/// Returns how many pieces `known` holds.
fn remembered(known: &HashMap<Key, Coloured>) -> usize {
    known.values().map(|version| version.pieces).sum()
}

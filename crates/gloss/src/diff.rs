//! How a file changed in an iteration is shown, as lines: the diff between the states before and
//! after it, with a few lines around each change or with the whole file; and where a dialog on
//! each of those lines points. Where lines went later is `follow`; the form the agent reads
//! them in is `dialog`'s.

use std::ops::{Range, RangeInclusive};
use std::time::{Duration, Instant};

use similar::{ChangeTag, DiffOp, DiffTag, DiffableStr, InlineChangeOptions, TextDiff};

use crate::deps::storage::Versions;
use crate::record::{self, Content, Status};
use crate::target::{LineRef, Side};

/// Is how many unchanged lines are shown around a change, as git does.
const CONTEXT: usize = 3;

/// Is how much replaced lines and those put in their place must have in common, from 0 to 1,
/// for the words that differ to be told: in lines that share next to nothing they say nothing.
const ALIKE: f32 = 0.25;

/// Is how long the words that differ are looked for in one diff: a file rewritten whole must
/// not hold the screen. Past it they are told less precisely.
const WORDS_TIME: Duration = Duration::from_millis(100);

/// Is the note in place of a file that became ignored.
const IGNORED: &str = "ignored from this iteration on: gloss no longer follows the file";

/// Is a line shown for a file.
///
/// The text of a line of the file is as the file has it, without its line break: the agent
/// copies it into its edits.
pub enum ShownLine {
    /// Is a line in place of the diff, telling why there is none.
    Note(String),
    /// Is the head of a hunk, as git writes it.
    Hunk(String),
    /// Is a line both states have, with its numbers in each.
    Context {
        old: usize,
        new: usize,
        text: String,
    },
    /// Is a line only the state before has, with its number there and the parts of its text, in
    /// bytes, that are not in the lines put in its place; none when it was not replaced, little
    /// is left of it, or they were not asked for.
    Removed {
        old: usize,
        text: String,
        words: Vec<Range<usize>>,
    },
    /// Is a line only the state after has, with its number there and the parts of its text, in
    /// bytes, that are not in the lines it replaced; none when it replaced none, took little
    /// from them, or they were not asked for.
    Added {
        new: usize,
        text: String,
        words: Vec<Range<usize>>,
    },
}

impl ShownLine {
    /// Returns where a dialog on this line points: a removed line by its number before the
    /// iteration; an added line and a line both states have by their number after it. A note
    /// and the head of a hunk give `None`: nothing points to them.
    pub fn anchor(&self) -> Option<LineRef> {
        match self {
            ShownLine::Note(_) | ShownLine::Hunk(_) => None,
            ShownLine::Removed { old, .. } => Some(LineRef {
                side: Side::Before,
                line: *old,
            }),
            ShownLine::Context { new, .. } | ShownLine::Added { new, .. } => Some(LineRef {
                side: Side::After,
                line: *new,
            }),
        }
    }
}

/// Is how many lines a diff has of each kind; a line changed in place is one added and one
/// removed.
#[derive(Clone, Copy)]
pub struct Count {
    /// Is how many are added.
    pub added: usize,
    /// Is how many are removed.
    pub removed: usize,
}

/// Returns how many lines the diff [`lines`] returns has added and removed; `None` when it has a
/// note in place of lines, because the file became ignored or a side's content is not kept.
pub fn count(status: Status, versions: &Versions) -> Option<Count> {
    if matches!(status, Status::Ignored) {
        return None;
    }
    let before = text_of(versions.before.as_ref()).ok()?;
    let after = text_of(versions.after.as_ref()).ok()?;

    let diff = TextDiff::from_lines(&before, &after);
    let changed = diff.ops().iter().filter(|op| op.tag() != DiffTag::Equal);
    Some(changed.fold(
        Count {
            added: 0,
            removed: 0,
        },
        |count, op| Count {
            added: count.added + op.new_range().len(),
            removed: count.removed + op.old_range().len(),
        },
    ))
}

/// Returns the diff of a file with `status` between its `versions`.
///
/// A missing side is empty: an added file is all added lines, a deleted one all removed. A file
/// that became ignored is not deleted, so it gets a note instead. A side whose content is not
/// kept (binary, large, unreadable) gets a note too. The words that differ are not told: see
/// [`lines_with_words`].
pub fn lines(status: Status, versions: &Versions) -> Vec<ShownLine> {
    lines_of(status, versions, false)
}

/// Returns what [`lines`] returns, with the words that differ told in the replaced lines: that
/// is many times slower.
pub fn lines_with_words(status: Status, versions: &Versions) -> Vec<ShownLine> {
    lines_of(status, versions, true)
}

/// Returns what [`lines`] returns, and what [`lines_with_words`] does when `with_words`.
fn lines_of(status: Status, versions: &Versions, with_words: bool) -> Vec<ShownLine> {
    if matches!(status, Status::Ignored) {
        return vec![ShownLine::Note(IGNORED.to_owned())];
    }

    let before = text_of(versions.before.as_ref());
    let after = text_of(versions.after.as_ref());
    match (before, after) {
        (Ok(before), Ok(after)) => hunks(&before, &after, with_words),
        (before, after) => [("before", before), ("after", after)]
            .into_iter()
            .filter_map(|(side, text)| {
                text.err()
                    .map(|note| ShownLine::Note(format!("{side}: {note}")))
            })
            .collect(),
    }
}

/// Returns where a dialog on each line of the whole diff of `versions` points, in order: every
/// line of both sides, removed ones too, without hunks; empty when a side's content is not
/// kept. A shown line has its anchor among them.
pub fn whole_anchors(versions: &Versions) -> Vec<Option<LineRef>> {
    let (Ok(before), Ok(after)) = (
        text_of(versions.before.as_ref()),
        text_of(versions.after.as_ref()),
    ) else {
        return Vec::new();
    };

    TextDiff::from_lines(&before, &after)
        .iter_all_changes()
        .map(|change| match change.tag() {
            ChangeTag::Delete => change.old_index().map(|old| LineRef {
                side: Side::Before,
                line: old + 1,
            }),
            ChangeTag::Equal | ChangeTag::Insert => change.new_index().map(|new| LineRef {
                side: Side::After,
                line: new + 1,
            }),
        })
        .collect()
}

/// Returns what [`lines_with_words`] returns, but with the whole file around the changes instead
/// of a few lines, and so without the heads of hunks.
///
/// When only the end is kept, all its lines are added ones.
pub fn file_lines(status: Status, versions: &Versions) -> Vec<ShownLine> {
    if matches!(status, Status::Ignored) {
        return vec![ShownLine::Note(IGNORED.to_owned())];
    }

    let after = match text_of(versions.after.as_ref()) {
        Ok(after) => after,
        Err(note) => return vec![ShownLine::Note(note)],
    };
    let before = text_of(versions.before.as_ref()).unwrap_or_default();

    let diff = TextDiff::from_lines(&before, &after);
    let words_until = Some(Instant::now() + WORDS_TIME);
    let lines: Vec<ShownLine> = diff
        .ops()
        .iter()
        .flat_map(|op| op_lines(&diff, op, words_until))
        .collect();

    if lines.is_empty() {
        return vec![ShownLine::Note("the file is empty".to_owned())];
    }
    lines
}

/// Returns the text of `content`, empty when there is none; `.ok()` of it is the text where
/// only a kept one is of use.
///
/// # Errors
///
/// Returns the note to show instead when the content is not kept.
pub fn text_of(content: Option<&Content>) -> Result<String, String> {
    match content {
        None => Ok(String::new()),
        Some(Content::Text(bytes)) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        Some(Content::Binary) => Err("binary file, its content is not kept".to_owned()),
        Some(Content::Large) => Err(format!(
            "file over {} KB, its content is not kept",
            record::LARGE_FILE / 1024
        )),
        Some(Content::Unreadable(error)) => Err(format!("gloss could not read the file: {error}")),
    }
}

/// Returns `text` in lines, each with its line break, as the diff numbers them: a `\r` alone
/// breaks a line too.
pub fn broken(text: &str) -> Vec<String> {
    text.tokenize_lines()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// Returns the hunks of the line diff between `before` and `after`, with numbers from 1, and
/// with the words that differ in the replaced lines when `with_words`.
fn hunks(before: &str, after: &str, with_words: bool) -> Vec<ShownLine> {
    let diff = TextDiff::from_lines(before, after);
    let mut lines = Vec::new();
    let words_until = with_words.then(|| Instant::now() + WORDS_TIME);

    for group in diff.grouped_ops(CONTEXT) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old = first.old_range().start..last.old_range().end;
        let new = first.new_range().start..last.new_range().end;
        lines.push(ShownLine::Hunk(format!(
            "@@ -{} +{} @@",
            hunk_range(&old),
            hunk_range(&new)
        )));

        lines.extend(group.iter().flat_map(|op| op_lines(&diff, op, words_until)));
    }

    if lines.is_empty() {
        lines.push(ShownLine::Note("no change in the content".to_owned()));
    }
    lines
}

/// Returns the lines of `op`, a step of `diff`: lines kept, removed, added or replaced by others.
/// The words that differ in the replaced ones are looked for until `words_until`, or not at all
/// when there is no such time.
fn op_lines(
    diff: &TextDiff<'_, '_, str>,
    op: &DiffOp,
    words_until: Option<Instant>,
) -> Vec<ShownLine> {
    if words_until.is_none() || op.tag() != DiffTag::Replace {
        return diff
            .iter_changes(op)
            .map(|change| {
                let numbers = (change.old_index(), change.new_index());
                changed_line(change.tag(), numbers, change.value(), Vec::new())
            })
            .collect();
    }

    let mut words_of = InlineChangeOptions::new();
    words_of.min_ratio(ALIKE).semantic_cleanup(true);
    diff.iter_inline_changes_with_options_deadline(op, words_of, words_until)
        .map(|change| {
            let mut text = String::new();
            let mut words = Vec::new();
            for (differs, part) in change.values() {
                let start = text.len();
                text.push_str(part);
                if *differs {
                    words.push(start..text.len());
                }
            }
            let numbers = (change.old_index(), change.new_index());
            changed_line(change.tag(), numbers, &text, words)
        })
        .collect()
}

/// Returns the line of a diff with `text`, of the kind `tag`, with its `numbers` from 0 before and
/// after, and the parts of it that differ, `words`.
fn changed_line(
    tag: ChangeTag,
    numbers: (Option<usize>, Option<usize>),
    text: &str,
    words: Vec<Range<usize>>,
) -> ShownLine {
    let text = unbroken(text);
    let old = numbers.0.map_or(0, |index| index + 1);
    let new = numbers.1.map_or(0, |index| index + 1);

    match tag {
        ChangeTag::Equal => ShownLine::Context { old, new, text },
        ChangeTag::Delete => ShownLine::Removed { old, text, words },
        ChangeTag::Insert => ShownLine::Added { new, text, words },
    }
}

/// Returns the hunks of the line diff between `before` and `after` as git writes them.
pub fn changed(before: &str, after: &str) -> String {
    hunks(before, after, false)
        .iter()
        .map(|line| match line {
            ShownLine::Hunk(text) | ShownLine::Note(text) => format!("{text}\n"),
            ShownLine::Context { text, .. } => format!(" {text}\n"),
            ShownLine::Removed { text, .. } => format!("-{text}\n"),
            ShownLine::Added { text, .. } => format!("+{text}\n"),
        })
        .collect()
}

/// Returns `lines` of the range `range` of a diff, with up to as many lines of their hunk around
/// them as git shows: what was pointed to, in its place.
pub fn around(lines: &[ShownLine], range: RangeInclusive<usize>) -> &[ShownLine] {
    let in_hunk = |line: &ShownLine| !matches!(line, ShownLine::Hunk(_) | ShownLine::Note(_));
    let mut start = *range.start();
    while start > 0 && range.start() - start < CONTEXT && lines.get(start - 1).is_some_and(in_hunk)
    {
        start -= 1;
    }
    let mut end = *range.end();
    while end - range.end() < CONTEXT && lines.get(end + 1).is_some_and(in_hunk) {
        end += 1;
    }

    lines.get(start..=end).unwrap_or_default()
}

/// Returns `range` of line indexes as a hunk head writes it: the first line from 1 and the
/// count; an empty range names the line before it, as git does.
fn hunk_range(range: &Range<usize>) -> String {
    if range.is_empty() {
        format!("{},0", range.start)
    } else {
        format!("{},{}", range.start + 1, range.len())
    }
}

/// Returns `line` without its line break.
fn unbroken(line: &str) -> String {
    line.trim_end_matches(['\n', '\r']).to_owned()
}

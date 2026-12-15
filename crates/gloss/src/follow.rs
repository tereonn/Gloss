//! Where lines of a file went in another version of it.
//!
//! Hides how lines are followed: by the line diff between the two versions, a line found when
//! the diff keeps it unchanged.

use std::ops::RangeInclusive;

use similar::{ChangeTag, TextDiff};

/// Is where lines of a file are in another version of it.
pub enum Followed {
    /// Is every line found, unchanged, at these lines, from 1.
    Kept(RangeInclusive<usize>),
    /// Is some of the lines found unchanged, the others rewritten; the found ones span these
    /// lines, from 1.
    Partly(RangeInclusive<usize>),
    /// Is none of the lines found: rewritten or removed.
    Gone,
}

/// Returns where `lines`, numbered from 1 in `then`, are in `now`.
pub fn follow(then: &str, now: &str, lines: RangeInclusive<usize>) -> Followed {
    let diff = TextDiff::from_lines(then, now);
    let found: Vec<usize> = diff
        .iter_all_changes()
        .filter(|change| change.tag() == ChangeTag::Equal)
        .filter_map(|change| {
            let old = change.old_index()? + 1;
            let new = change.new_index()? + 1;
            lines.contains(&old).then_some(new)
        })
        .collect();

    match (found.first(), found.last()) {
        (Some(&first), Some(&last)) if found.len() == lines.clone().count() => {
            Followed::Kept(first..=last)
        }
        (Some(&first), Some(&last)) => Followed::Partly(first..=last),
        _ => Followed::Gone,
    }
}

//! How a selection moves in a list on the review screen.
//!
//! Hides what moving does at an end of a list: the selection stays on the first or the last
//! row, it does not go round.

/// Returns `selected` moved one row down when `down`, up otherwise, in a list of `len` rows;
/// nothing selected stays so.
pub fn moved(selected: Option<usize>, len: usize, down: bool) -> Option<usize> {
    Some(stepped(selected?, 1, len, down))
}

/// Returns `index` moved `by` rows down when `down`, up otherwise, in a list of `len` rows; it
/// stops at the first and the last row.
pub fn stepped(index: usize, by: usize, len: usize, down: bool) -> usize {
    if down {
        (index + by).min(len.saturating_sub(1))
    } else {
        index.saturating_sub(by)
    }
}

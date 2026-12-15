//! The log of the hook: the format of its line.

use std::io;
use std::path::Path;

use crate::deps::clock::Clock;
use crate::deps::fs::Fs;

/// Adds to the log `path` a line with the time in UTC, the `event` and the `text`.
///
/// # Errors
///
/// Returns the error of the file system.
pub fn write(
    fs: &impl Fs,
    clock: &impl Clock,
    path: &Path,
    event: &str,
    text: &str,
) -> io::Result<()> {
    let time = jiff::Timestamp::from_nanosecond(clock.now_ns())
        .map_or_else(|_| "-".to_owned(), |time| time.to_string());

    fs.append(path, format!("{time} {event} {text}\n").as_bytes())
}

//! `gloss manager`: which files gloss follows, chosen in a tree of them, and what the history
//! keeps of a file or a directory deleted from it.

pub mod screen;
pub mod tree;
pub mod work;

use std::io;
use std::time::Duration;

use self::work::{Deleted, Work};
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::deps::terminal::Terminal;
use crate::deps::tui::Tui;
use crate::text;

/// Is how long the screen waits for a key before it is drawn anew, for a terminal that changed
/// its size.
const REDRAW: Duration = Duration::from_millis(500);

/// Opens the manager of the project gloss is connected to in the current directory or above it,
/// and runs it until the person leaves. Returns what was deleted from the history, if anything.
///
/// # Errors
///
/// Returns an error when gloss is not connected or its ignore rules are not valid, or the error
/// of the file system, the database or the terminal.
pub fn run(
    fs: &impl Fs,
    terminal: &impl Terminal,
    storage: &(impl Storage + Copy),
    scope: &impl Scope,
) -> io::Result<Option<Deleted>> {
    let cwd = fs.current_dir()?;
    terminal.show_passing(text::looking_for_files());
    let work = Work::open(&cwd, fs, *storage, scope);
    terminal.show_passing("");
    let mut work = work?.ok_or_else(|| io::Error::other(text::not_connected()))?;

    let managed = manage(&mut work);
    // The terminal is the person's again here, also after an error.
    if work.deleted() > 0 {
        terminal.show_passing(text::shrinking());
    }
    let deleted = work.leave();
    if deleted.is_some() {
        terminal.show_passing("");
    }

    managed.map(|()| deleted)
}

/// Runs the manager `work` in the terminal until the person leaves.
///
/// # Errors
///
/// Returns the error of the file system, the database or the terminal.
fn manage(work: &mut Work<'_, impl Fs, impl Storage + Copy>) -> io::Result<()> {
    let mut tui = Tui::open()?;
    loop {
        tui.draw_manager(work.screen(), None)?;
        let Some(key) = tui.next_key(REDRAW)? else {
            continue;
        };
        let left = work.press(key, &mut |screen, done, total| {
            tui.draw_manager(screen, Some((done, total)))
        })?;
        if left {
            return Ok(());
        }
    }
}

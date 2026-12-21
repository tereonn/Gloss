//! `gloss review`: the reviewer's interface in the terminal.

mod colours;
pub mod compose;
pub mod edits;
pub mod iterations;
mod keys;
mod layout;
pub mod lines;
mod list;
mod load;
pub mod placed;
pub mod screen;
pub mod service;
pub mod sessions;
pub mod tours;
pub mod words;
pub mod work;

use std::io;
use std::marker;

use self::work::Work;
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::deps::tui::Tui;
use crate::text;

/// Opens the review screen of the project gloss is connected to in the current directory or
/// above it, and runs it until the reviewer leaves.
///
/// The agent gloss started ends with the review; one in its turn is stopped, and its iteration
/// is closed with what it changed.
///
/// # Errors
///
/// Returns an error when gloss is not connected, or the error of the database or the terminal.
pub fn run(
    fs: &impl Fs,
    storage: &(impl Storage + Copy + marker::Send + 'static),
    scope: &impl Scope,
    clock: &impl Clock,
    programs: impl Programs + Copy + marker::Send + 'static,
) -> io::Result<()> {
    let cwd = fs.current_dir()?;
    let mut work = Work::open(&cwd, fs, *storage, scope, clock, programs)?
        .ok_or_else(|| io::Error::other(text::not_connected()))?;

    let reviewed = review(&mut work);
    // The terminal is the person's again here, also after an error.
    let left = work.leave();

    reviewed.and(left)
}

/// Runs the review `work` in the terminal until the reviewer leaves.
///
/// # Errors
///
/// Returns the error of the database or the terminal.
fn review<F, S, C, K, P>(work: &mut Work<'_, F, S, C, K, P>) -> io::Result<()>
where
    F: Fs,
    S: Storage + Copy + marker::Send + 'static,
    C: Scope,
    K: Clock,
    P: Programs + Copy + marker::Send + 'static,
{
    let mut tui = Tui::open()?;
    loop {
        work.refresh()?;
        let hidden = tui.draw(work.screen())?;
        work.limit_scroll(hidden);

        let Some(key) = tui.next_key(work.wait())? else {
            continue;
        };
        work.put_off();
        if work.press(key)? {
            return Ok(());
        }
    }
}

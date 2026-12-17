//! `gloss manager`: which files gloss follows, chosen in a tree of them, and what the history
//! keeps of a file or a directory deleted from it.

pub mod screen;
pub mod tree;

use std::io;
use std::time::Duration;

use self::screen::{Outcome, Screen};
use self::tree::Tree;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::deps::terminal::Terminal;
use crate::deps::tui::Tui;
use crate::project::Project;
use crate::rules::Rules;
use crate::text;

/// Is how long the screen waits for a key before it is drawn anew, for a terminal that changed
/// its size.
const REDRAW: Duration = Duration::from_millis(500);

/// Is how many times at most the progress of a deletion is drawn: at every file, it would take
/// longer than the deletion.
const PROGRESS_STEPS: usize = 200;

/// Is what the manager deleted from the history.
pub struct Deleted {
    /// Is how many files.
    pub files: usize,
    /// Is how many bytes the database took and takes now, or why it still takes as many: what
    /// was deleted is deleted then too.
    pub shrunk: io::Result<(u64, u64)>,
}

/// Opens the manager of the project gloss is connected to in the current directory or above it,
/// and runs it until the person leaves. Returns what was deleted from the history, if anything.
///
/// A changed rule is written at once: it can be changed back. The space of what was deleted is
/// given back once, at the end: that writes all that is left anew.
///
/// # Errors
///
/// Returns an error when gloss is not connected or its ignore rules are not valid, or the error
/// of the file system, the database or the terminal.
pub fn run(
    fs: &impl Fs,
    terminal: &impl Terminal,
    storage: &impl Storage,
    scope: &impl Scope,
) -> io::Result<Option<Deleted>> {
    let cwd = fs.current_dir()?;
    let project =
        Project::find(fs, &cwd)?.ok_or_else(|| io::Error::other(text::not_connected()))?;

    terminal.show_passing(text::looking_for_files());
    let screen = look(fs, storage, scope, &project);
    terminal.show_passing("");
    let mut screen = screen?;

    let mut files = 0;
    let managed = manage(fs, storage, &project, &mut screen, &mut files);
    // The terminal is the person's again here, also after an error.
    if files == 0 {
        return managed.map(|()| None);
    }

    terminal.show_passing(text::shrinking());
    let shrunk = storage.shrink(&project.database());
    terminal.show_passing("");

    managed.map(|()| Some(Deleted { files, shrunk }))
}

/// Returns the screen of `project`: all files git does not ignore, those gloss's own rules leave
/// out too, and all the history keeps something of.
///
/// # Errors
///
/// Returns the error of the rules, the walk or the database.
fn look(
    fs: &impl Fs,
    storage: &impl Storage,
    scope: &impl Scope,
    project: &Project,
) -> io::Result<Screen> {
    let text = fs.read(&project.ignore_file())?.unwrap_or_default();
    let rules = String::from_utf8(text)
        .map_err(io::Error::other)
        .and_then(|text| Rules::parse(&text))
        .map_err(|error| {
            io::Error::other(format!("{}: {error}", project.ignore_file().display()))
        })?;

    let walk = scope.walk(project.root(), None)?;
    let files = walk.files.into_iter().map(|file| file.path).collect();
    let kept = storage.kept(&project.database())?;

    Ok(Screen::new(Tree::new(files, kept, &rules), rules))
}

/// Runs `screen` of `project` until the person leaves; adds to `deleted` how many files were
/// deleted from the history.
///
/// # Errors
///
/// Returns the error of the file system, the database or the terminal.
fn manage(
    fs: &impl Fs,
    storage: &impl Storage,
    project: &Project,
    screen: &mut Screen,
    deleted: &mut usize,
) -> io::Result<()> {
    let mut tui = Tui::open()?;
    loop {
        tui.draw_manager(screen, None)?;
        let Some(key) = tui.next_key(REDRAW)? else {
            continue;
        };

        match screen.handle(key)? {
            Outcome::Nothing => {}
            Outcome::Save => {
                fs.write(&project.ignore_file(), screen.rules().text().as_bytes())?;
            }
            Outcome::Delete(files) => {
                let total = files.len();
                let shown_every = total.div_ceil(PROGRESS_STEPS).max(1);
                storage.forget(&project.database(), &files, |done| {
                    if done.is_multiple_of(shown_every) {
                        tui.draw_manager(screen, Some((done, total)))?;
                    }
                    Ok(())
                })?;
                *deleted += total;
                screen.deleted();
            }
            Outcome::Leave => return Ok(()),
        }
    }
}

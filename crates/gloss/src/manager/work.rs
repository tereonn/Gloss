//! The manager without its interface: looks through the project, writes the rules and deletes
//! from the history.
//!
//! Hides when the rules are written and when the space of what was deleted is given back.

use std::io;
use std::path::Path;

use super::screen::{Action, Outcome, Screen};
use super::tree::Tree;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::project::Project;
use crate::review::screen::Key;
use crate::rules::Rules;

/// Is how many times at most the progress of a deletion is told: at every file, it would take
/// longer than the deletion.
const PROGRESS_STEPS: usize = 200;

/// Is who is told how far a deletion is: the screen, how many files are done and how many there
/// are. Its error calls the deletion off.
pub type Progress<'p> = &'p mut dyn FnMut(&Screen, usize, usize) -> io::Result<()>;

/// Is what the manager deleted from the history.
pub struct Deleted {
    /// Is how many files.
    pub files: usize,
    /// Is how many bytes the database took and takes now, or why it still takes as many: what
    /// was deleted is deleted then too.
    pub shrunk: io::Result<(u64, u64)>,
}

/// Is the manager of a project. After an error it is only left.
pub struct Work<'a, F, S> {
    /// Is the file system.
    fs: &'a F,
    /// Is the storage of the history.
    storage: S,
    /// Is the project.
    project: Project,
    /// Is the screen.
    screen: Screen,
    /// Is how many files were deleted from the history.
    deleted: usize,
}

impl<'a, F: Fs, S: Storage + Copy> Work<'a, F, S> {
    /// Returns the manager of the project gloss is connected to in `folder` or above it, with all
    /// files git does not ignore, those gloss's own rules leave out too, and all the history keeps
    /// something of; `None` when there is no project.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system, the rules, the walk or the database.
    pub fn open(
        folder: &Path,
        fs: &'a F,
        storage: S,
        scope: &impl Scope,
    ) -> io::Result<Option<Work<'a, F, S>>> {
        let Some(project) = Project::find(fs, folder)? else {
            return Ok(None);
        };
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

        Ok(Some(Work {
            fs,
            storage,
            project,
            screen: Screen::new(Tree::new(files, kept, &rules), rules),
            deleted: 0,
        }))
    }

    /// Returns the screen.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Does what `key` means, telling `progress` how far a deletion is; returns whether the person
    /// leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of a rule, the file system, the database or `progress`.
    pub fn press(&mut self, key: Key, progress: Progress) -> io::Result<bool> {
        let outcome = self.screen.handle(key)?;

        self.perform(outcome, progress)
    }

    /// Does `action`, telling `progress` how far a deletion is; returns whether the person leaves.
    ///
    /// # Errors
    ///
    /// Returns the error of a rule, the file system, the database or `progress`.
    pub fn act(&mut self, action: Action, progress: Progress) -> io::Result<bool> {
        let outcome = self.screen.act(action)?;

        self.perform(outcome, progress)
    }

    /// Does what the screen asks for, telling `progress` how far a deletion is; returns whether
    /// the person leaves.
    ///
    /// A changed rule is written at once: it can be changed back.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system, the database or `progress`.
    fn perform(&mut self, outcome: Outcome, progress: Progress) -> io::Result<bool> {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Save => {
                let rules = self.screen.rules().text();
                self.fs
                    .write(&self.project.ignore_file(), rules.as_bytes())?;
            }
            Outcome::Delete(files) => {
                let total = files.len();
                let told_every = total.div_ceil(PROGRESS_STEPS).max(1);
                // Before the database, which may be busy: the warning would stay in sight all
                // that time, and what is pressed meanwhile would wait to be taken for it.
                progress(&self.screen, 0, total)?;
                self.storage
                    .forget(&self.project.database(), &files, |done| {
                        if done > 0 && done.is_multiple_of(told_every) {
                            progress(&self.screen, done, total)?;
                        }
                        Ok(())
                    })?;
                self.deleted += total;
                self.screen.deleted();
            }
            Outcome::Leave => return Ok(true),
        }

        Ok(false)
    }

    /// Returns how many files were deleted from the history so far.
    pub fn deleted(&self) -> usize {
        self.deleted
    }

    /// Ends the manager and gives back the space of what was deleted, once for all of it: that
    /// writes all that is left anew. Returns what was deleted, if anything.
    pub fn leave(self) -> Option<Deleted> {
        (self.deleted > 0).then(|| Deleted {
            files: self.deleted,
            shrunk: self.storage.shrink(&self.project.database()),
        })
    }
}

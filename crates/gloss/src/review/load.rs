//! Fills the screen from the history.
//!
//! Hides which queries make each part of the screen, what else is out of date when a part
//! changes, and that the colours of the code come later than its lines.

use std::io;
use std::marker;
use std::path::Path;

use super::colours::Colours;
use super::edits::EditRow;
use super::lines::Lines;
use super::placed::Placed;
use super::screen::{Panel, Screen, View};
use crate::carry::{self, Carried, Later};
use crate::deps::storage::{
    ClosedIteration, Dialog, DialogId, DialogState, IterationId, Span, Storage, Versions,
};
use crate::diff;
use crate::path::RelPath;
use crate::record::Status;

/// Is what fills the screen from the history of a project.
pub struct Loader<'a, S> {
    /// Is the storage of the history.
    storage: &'a S,
    /// Is the database of the history.
    database: &'a Path,
    /// Is the colours of the code.
    colours: Colours,
    /// Is the last closed iteration the screen knows of; `None` before the first look.
    last_closed: Option<IterationId>,
    /// Is every dialog carried into a later iteration, with where it is there; found when the
    /// iterations are listed.
    carried: Vec<(DialogId, Carried)>,
}

impl<'a, S: Storage> Loader<'a, S> {
    /// Returns the loader of the history in `database`; the first [`Loader::look`] fills the
    /// screen.
    pub fn new(storage: &'a S, database: &'a Path) -> Loader<'a, S>
    where
        S: Copy + marker::Send + 'static,
    {
        Loader {
            storage,
            database,
            colours: Colours::new(*storage, database),
            last_closed: None,
            carried: Vec::new(),
        }
    }

    /// Brings to `screen` what the agent changed in the history since the last look: whether it
    /// is in its turn, the tours, the dialogs it took or answered, the iterations it closed.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn look(&mut self, screen: &mut Screen) -> io::Result<()> {
        // The agent is in its turn while an iteration is open; the history grows in it too.
        let open = self.storage.open_iteration(self.database)?;
        screen.set_working(open.is_some());
        screen.set_footprint(self.storage.footprint(self.database)?);
        // A tour comes when its iteration closes, or at once when the agent is not in its turn.
        screen.set_tours(self.storage.tours(self.database)?);

        // The agent takes a dialog and answers it inside its turn: the dialogs change before the
        // iteration closes, and what the reviewer can change in them with it.
        let taken = open.and_then(|iteration| iteration.taken);
        // An answer in words only takes no dialog, and its iteration may leave no trace: that the
        // dialog waits no more is what tells of it.
        let waiting = self.storage.pending_dialogs(self.database)?;
        if taken != screen.taken() || waiting != screen.waiting() {
            screen.set_taken(taken);
            screen.set_waiting(waiting);
            self.dialogs(screen)?;
        }

        let newest = self.storage.last_closed_iteration(self.database)?;
        if newest != self.last_closed {
            self.last_closed = newest;
            if self.iterations(screen)? {
                self.load_files(screen)?;
            }
        }

        Ok(())
    }

    /// Loads everything on `screen` anew: another session is the active one.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_session(&mut self, screen: &mut Screen) -> io::Result<()> {
        screen.set_tours(self.storage.tours(self.database)?);
        self.iterations(screen)?;

        self.load_files(screen)
    }

    /// Loads the files of the selected iterations of `screen` with how many lines each has added
    /// and removed, and the dialogs and the lines with them; the colours of all the files are
    /// read ahead. Files are marked reviewed in one iteration only.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_files(&mut self, screen: &mut Screen) -> io::Result<()> {
        let mut files = Vec::new();
        let mut counts = Vec::new();
        let mut reviewed = Vec::new();
        if let Some(span) = screen.iterations().span() {
            files = self.storage.iteration_files(self.database, span)?;
            for file in &files {
                let versions = self
                    .storage
                    .file_versions(self.database, span, &file.path)?;
                counts.push(diff::count(file.status, &versions));
            }
            if span.first == span.last {
                reviewed = self.storage.reviewed_files(self.database, span.last)?;
            }
            self.colours.ahead(span, files.clone());
        }
        screen.set_files(files, counts);
        screen.set_reviewed(reviewed);

        self.load_file(screen)
    }

    /// Loads the lines of the selected file of `screen`, and the dialogs: leaving the edits of a
    /// dialog by the files leaves its iteration, and the dialogs are those of the selected one
    /// again.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_file(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.dialogs(screen)?;

        self.load_lines(screen)
    }

    /// Loads the lines `screen` asks for, in its view: of the selected file, edit or stop of a
    /// tour; none when nothing is selected, or for an edit that changed no file. The colours
    /// come with them as far as they are known. The tour is opened once a stop of it is shown.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_lines(&mut self, screen: &mut Screen) -> io::Result<()> {
        if let Some(tour) = screen.unopened_tour() {
            self.storage.open_tour(self.database, tour)?;
            screen.set_tours(self.storage.tours(self.database)?);
        }
        let Some((path, status, versions)) = self.selected_versions(screen)? else {
            self.colours.show_none();
            screen.set_lines(Lines::default());
            return Ok(());
        };

        let view = match screen.panel() {
            Panel::Tours(_) => View::File,
            Panel::Dialogs | Panel::Edits(_) => screen.view(),
        };
        let lines = match view {
            View::Diff => diff::lines_with_words(status, &versions),
            View::File => diff::file_lines(status, &versions),
        };
        let pieces = self.colours.show(&path, &versions, &lines);
        screen.set_lines(Lines::new(lines, pieces, diff::whole_anchors(&versions)));

        Ok(())
    }

    /// Loads the dialogs of `screen` after a change of one. The iterations are listed anew too:
    /// their rows count the open dialogs, and a new dialog may be carried into later ones.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_dialogs(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.iterations(screen)?;

        self.dialogs(screen)
    }

    /// Loads which files of `iteration`, the selected one of `screen`, are reviewed, after a
    /// change of it. The iterations are listed anew too: their rows count the reviewed files.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_reviewed(&mut self, screen: &mut Screen, iteration: IterationId) -> io::Result<()> {
        screen.set_reviewed(self.storage.reviewed_files(self.database, iteration)?);
        self.iterations(screen)?;

        Ok(())
    }

    /// Loads the tours of `screen` after one was deleted, and the lines of the stop selected now.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_tours(&mut self, screen: &mut Screen) -> io::Result<()> {
        screen.set_tours(self.storage.tours(self.database)?);

        self.load_lines(screen)
    }

    /// Brings to `screen` the colours of its lines that came since they were loaded.
    pub fn colour(&mut self, screen: &mut Screen) {
        if self.colours.came() {
            screen.set_pieces(self.colours.pieces(screen.lines().list()));
        }
    }

    /// Returns whether [`Loader::colour`] has or will soon have more to bring.
    pub fn colours_come(&self) -> bool {
        self.colours.waits() || self.colours.came()
    }

    /// Returns the file whose lines `screen` asks for, with its versions: what the selected edit
    /// alone did to it, the selected iterations, or for the origin of the edits those the dialog
    /// was started on.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn selected_versions(
        &self,
        screen: &Screen,
    ) -> io::Result<Option<(RelPath, Status, Versions)>> {
        let (span, file) = match screen.panel() {
            Panel::Tours(_) => {
                let Some((tour, stop)) = screen.selected_stop() else {
                    return Ok(None);
                };
                // A tour tells where things are, not what changed: the end is set against itself.
                let span = Span::one(tour.iteration);
                let versions = self
                    .storage
                    .file_versions(self.database, span, &stop.file)?;
                let versions = Versions {
                    before: versions.after.clone(),
                    after: versions.after,
                };
                return Ok(Some((stop.file.clone(), Status::Modified, versions)));
            }
            Panel::Edits(_) => match screen.selected_edit() {
                Some(EditRow {
                    edit: Some(edit),
                    file: Some(file),
                    ..
                }) => {
                    let versions =
                        self.storage
                            .edit_versions(self.database, edit.id, &file.path)?;
                    return Ok(Some((file.path.clone(), file.status, versions)));
                }
                Some(EditRow { span, file, .. }) => (Some(span), file),
                None => (None, None),
            },
            Panel::Dialogs => (screen.iterations().span(), screen.selected_file()),
        };
        let (Some(span), Some(file)) = (span, file) else {
            return Ok(None);
        };
        let versions = self
            .storage
            .file_versions(self.database, span, &file.path)?;

        Ok(Some((file.path.clone(), file.status, versions)))
    }

    /// Loads the dialogs `screen` asks for: of the diff of the selected iterations, or of the
    /// diff the dialog whose edits are shown was started on.
    ///
    /// The dialogs carried into one iteration from earlier ones come first, on their lines
    /// there; nothing is carried into the diff of a range.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn dialogs(&self, screen: &mut Screen) -> io::Result<()> {
        let Some(span) = screen.dialogs_of() else {
            screen.set_dialogs(Vec::new());
            return Ok(());
        };

        let mut dialogs = Vec::new();
        for (dialog, carried) in &self.carried {
            if span != Span::one(carried.iteration) {
                continue;
            }
            if let Some(dialog) = self.storage.read_dialog(self.database, *dialog)? {
                dialogs.push(Placed::carried(dialog, carried.clone()));
            }
        }
        for dialog in self.storage.read_span_dialogs(self.database, span)? {
            if dialog.data.span() == span {
                dialogs.push(Placed::own(dialog));
                continue;
            }
            let versions = self.storage.file_versions(
                self.database,
                dialog.data.span(),
                &dialog.data.target.file,
            )?;
            dialogs.push(Placed::after_range(dialog, &versions));
        }
        screen.set_dialogs(dialogs);

        Ok(())
    }

    /// Lists the iterations of the active session on `screen`, with the session's name, and
    /// finds where every dialog is carried; returns whether another iteration is selected now.
    ///
    /// The row of an iteration counts the open dialogs carried into it too.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn iterations(&mut self, screen: &mut Screen) -> io::Result<bool> {
        let iterations = self.storage.closed_iterations(self.database)?;
        let name = self
            .storage
            .active_session(self.database)?
            .and_then(|session| session.name);
        screen.set_session_name(name);
        let dialogs = self.storage.read_dialogs(self.database)?;
        let carried = self.carry(&iterations, &dialogs)?;

        let open = |iteration: IterationId| {
            carried
                .iter()
                .filter(|(dialog, carried)| {
                    carried.iteration == iteration
                        && dialogs.iter().any(|shown| {
                            shown.data.id == *dialog && shown.data.state == DialogState::Open
                        })
                })
                .count()
        };
        let iterations = iterations
            .into_iter()
            .map(|iteration| ClosedIteration {
                open_dialogs: iteration.open_dialogs + open(iteration.id),
                ..iteration
            })
            .collect();
        self.carried = carried;

        Ok(screen.set_iterations(iterations))
    }

    /// Returns where `dialogs` are carried in the later of `iterations`, oldest first, by dialog.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn carry(
        &self,
        iterations: &[ClosedIteration],
        dialogs: &[Dialog],
    ) -> io::Result<Vec<(DialogId, Carried)>> {
        let mut changed = Vec::new();
        for iteration in iterations {
            let span = Span::one(iteration.id);
            changed.push((span, self.storage.iteration_files(self.database, span)?));
        }

        let mut carried = Vec::new();
        for dialog in dialogs {
            let file = &dialog.data.target.file;
            let Some(start) = changed
                .iter()
                .position(|(span, _)| span.last == dialog.data.iteration)
            else {
                continue;
            };
            let mut later = Vec::new();
            for (span, files) in &changed[start + 1..] {
                if let Some(changed) = files.iter().find(|changed| changed.path == *file) {
                    later.push(Later {
                        iteration: span.last,
                        status: changed.status,
                        versions: self.storage.file_versions(self.database, *span, file)?,
                    });
                }
            }
            if later.is_empty() {
                continue;
            }

            let origin = self
                .storage
                .file_versions(self.database, dialog.data.span(), file)?;
            carried.extend(
                carry::carry(&dialog.data.target, &origin, &later)
                    .into_iter()
                    .map(|place| (dialog.data.id, place)),
            );
        }

        Ok(carried)
    }
}

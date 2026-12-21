//! Fills the screen from the history.
//!
//! Hides which queries make each part of the screen, what else is out of date when a part
//! changes, and that the colours of the code come later than its lines.

use std::io;
use std::marker;
use std::path::PathBuf;

use super::colours::Colours;
use super::edits::EditRow;
use super::lines::Lines;
use super::placed::Placed;
use super::screen::{Panel, Screen, View};
use crate::carry::{self, Carried, Later};
use crate::deps::storage::{
    ChangedFile, ClosedIteration, Dialog, DialogId, DialogState, IterationId, SessionId, Span,
    Storage, TourId, Versions, Written,
};
use crate::diff::{self, Count};
use crate::path::RelPath;
use crate::record::Status;
use crate::target::Target;
use crate::text;

/// Is what the screen goes without when a load breaks off; a later one has the earlier in it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unfinished {
    /// Is nothing: every load got to its end.
    Nothing,
    /// Is the dialogs or the lines of the selected file.
    File,
    /// Is the files of the selected iterations.
    Files,
    /// Is everything of the active session.
    Session,
}

/// Is where a dialog is carried, with what of the dialog that depends on: closing or answering it
/// changes nothing here.
struct CarriedDialog {
    /// Is the dialog.
    id: DialogId,
    /// Is the diff it was started on.
    span: Span,
    /// Is its lines there.
    target: Target,
    /// Is the later iterations that show it, oldest first, with its lines in each.
    places: Vec<Carried>,
}

impl CarriedDialog {
    /// Returns whether this is where `dialog` is carried.
    fn is_of(&self, dialog: &Dialog) -> bool {
        let data = &dialog.data;

        self.id == data.id && self.span == data.span() && self.target == data.target
    }
}

/// Is what is shown of a tour: the tour with its iteration, the index of the stop, its file and
/// lines. The index alone is not enough: a stop that was deleted leaves it to the next one.
type ShownStop = (
    TourId,
    IterationId,
    Option<usize>,
    RelPath,
    Option<(usize, usize)>,
);

/// Is what fills the screen from the history of a project.
pub struct Loader<S: Storage> {
    /// Is the storage of the history.
    storage: S,
    /// Is the database of the history.
    database: PathBuf,
    /// Is the colours of the code.
    colours: Colours,
    /// Is what tells that the database was written to; `None` before the first look.
    watch: Option<S::Watch>,
    /// Is whether the database has what the screen does not show yet.
    stale: bool,
    /// Is the load that began and did not get to its end.
    unfinished: Unfinished,
    /// Is the session on the screen; `None` before the first look and while one is loaded.
    session: Option<SessionId>,
    /// Is the iterations `carried` was found in, each with how many files it changed: a closed one
    /// changes only when the history of a file is deleted.
    carried_in: Vec<(IterationId, usize)>,
    /// Is where the dialogs are carried, in the order the database has them. After a load that
    /// broke off it lacks some: the next one finds them.
    carried: Vec<CarriedDialog>,
}

impl<S: Storage> Loader<S> {
    /// Returns the loader of the history in `database`; the first [`Loader::look`] fills the
    /// screen.
    pub fn new(storage: S, database: PathBuf) -> Loader<S>
    where
        S: Copy + marker::Send + 'static,
    {
        Loader {
            storage,
            colours: Colours::new(storage, &database),
            database,
            watch: None,
            stale: true,
            unfinished: Unfinished::Nothing,
            session: None,
            carried_in: Vec::new(),
            carried: Vec::new(),
        }
    }

    /// Brings to `screen` what changed in the history since the last look, whoever changed it;
    /// returns whether another session was made the active one elsewhere. Without changes it
    /// costs one quick query.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; the next look brings what this one did not.
    pub fn look(&mut self, screen: &mut Screen) -> io::Result<bool> {
        match &mut self.watch {
            None => self.watch = Some(self.storage.watch(&self.database)?),
            Some(watch) => match self.storage.changed(watch)? {
                Written::No => {}
                Written::Yes => self.stale = true,
                // The ids of the new history name other things: nothing is kept, and it is not
                // a session switched elsewhere.
                Written::Anew => {
                    self.stale = true;
                    self.session = None;
                    self.carried_in.clear();
                    self.carried.clear();
                    self.begin(Unfinished::Session);
                }
            },
        }
        // A load may have broken off without a write to the database: its version is the same
        // then. Marked stale, it is not forgotten when the reading fails again.
        if self.unfinished != Unfinished::Nothing {
            self.stale = true;
        }
        if self.stale {
            let switched = self.reread(screen)?;
            self.stale = false;
            return Ok(switched);
        }
        screen.count_look();

        Ok(false)
    }

    /// Checks everything on `screen` against the database and changes only what is different
    /// there: what is selected, the cursor and the open windows stay. Returns whether another
    /// session was made the active one elsewhere.
    ///
    /// The lines of the shown file are not read again: its iteration is closed and does not
    /// change.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn reread(&mut self, screen: &mut Screen) -> io::Result<bool> {
        let active = self.storage.active_session(&self.database)?;
        let id = active.as_ref().map(|session| session.id);
        let switched = self.session.is_some() && self.session != id;
        if switched {
            let name = active.and_then(|session| session.name);
            screen.session_changed();
            screen.set_notice(text::session_switched(name.as_deref()));
            self.begin(Unfinished::Session);
        }
        self.session = id;

        // The agent is in its turn while an iteration is open; the history grows in it too.
        let open = self.storage.open_iteration(&self.database)?;
        screen.set_working(open.is_some());
        screen.set_taken(open.and_then(|iteration| iteration.taken));
        screen.set_waiting(self.storage.pending_dialogs(&self.database)?);
        screen.set_footprint(self.storage.footprint(&self.database)?);
        if self.unfinished == Unfinished::Session {
            self.load_session(screen)?;
            return Ok(switched);
        }

        let stop = shown_stop(screen);
        screen.set_tours(self.storage.tours(&self.database)?);
        // At once: when what follows fails, the lines of the stop that is gone are shown, and the
        // stop does not change any more.
        if stop.is_some() && stop != shown_stop(screen) {
            self.begin(Unfinished::File);
        }
        // The lines of a stop that stays are shown already: loaded anew, they would take the
        // cursor back to its start because of a change in another file.
        let lines = stop.is_none() || self.unfinished != Unfinished::Nothing;
        let reselected = self.iterations(screen)?;
        if reselected || self.unfinished == Unfinished::Files {
            self.read_files(screen, lines)?;
            return Ok(false);
        }
        if self.unfinished == Unfinished::File {
            self.load_lines(screen)?;
        }
        let Some(span) = screen.iterations().span() else {
            return Ok(false);
        };
        if self.dialogs(screen)? {
            self.read_files(screen, lines)?;
            return Ok(false);
        }

        let files = self.storage.iteration_files(&self.database, span)?;
        let reviewed = self.reviewed(span)?;
        let seen = |file: &ChangedFile| (file.path.clone(), file.status);
        let mut reselected = false;
        if !files.iter().map(seen).eq(screen.files().iter().map(seen)) {
            let counts = self.counts(span, &files)?;
            reselected = screen.refresh_files(files, counts);
        }
        screen.set_reviewed(reviewed);
        if reselected {
            self.read_file(screen, lines)?;
        }

        Ok(false)
    }

    /// Notes that the load `what` begins, unless one it is a part of has.
    fn begin(&mut self, what: Unfinished) {
        self.unfinished = self.unfinished.max(what);
    }

    /// Notes that the load `what` got to its end, with all that is a part of it.
    fn finish(&mut self, what: Unfinished) {
        if self.unfinished <= what {
            self.unfinished = Unfinished::Nothing;
        }
    }

    /// Loads everything on `screen` anew: another session is the active one. The dialogs that
    /// wait for the agent come with the next [`Loader::look`].
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_session(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.session = None;
        self.begin(Unfinished::Session);
        let active = self.storage.active_session(&self.database)?;
        self.session = active.map(|session| session.id);
        screen.set_tours(self.storage.tours(&self.database)?);
        self.iterations(screen)?;
        self.load_files(screen)?;
        self.finish(Unfinished::Session);

        Ok(())
    }

    /// Loads the files of the selected iterations of `screen` with how many lines each has added
    /// and removed, and the dialogs and the lines with them; the colours of all the files are
    /// read ahead. Files are marked reviewed in one iteration only.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_files(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.read_files(screen, true)
    }

    /// Does what [`Loader::load_files`] does; without the lines when not `lines`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn read_files(&mut self, screen: &mut Screen, lines: bool) -> io::Result<()> {
        self.begin(Unfinished::Files);
        let mut files = Vec::new();
        let mut counts = Vec::new();
        let mut reviewed = Vec::new();
        if let Some(span) = screen.iterations().span() {
            files = self.storage.iteration_files(&self.database, span)?;
            counts = self.counts(span, &files)?;
            reviewed = self.reviewed(span)?;
            self.colours.ahead(span, files.clone());
        }
        screen.set_files(files, counts);
        screen.set_reviewed(reviewed);
        self.read_file(screen, lines)?;
        self.finish(Unfinished::Files);

        Ok(())
    }

    /// Returns how many lines each of `files`, those of `span`, has added and removed; `None`
    /// for a file that is not compared by lines.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn counts(&self, span: Span, files: &[ChangedFile]) -> io::Result<Vec<Option<Count>>> {
        files
            .iter()
            .map(|file| {
                let versions = self
                    .storage
                    .file_versions(&self.database, span, &file.path)?;
                Ok(diff::count(file.status, &versions))
            })
            .collect()
    }

    /// Returns the files of `span` the reviewer marked reviewed: they do it in one iteration
    /// only.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn reviewed(&self, span: Span) -> io::Result<Vec<RelPath>> {
        if span.first == span.last {
            self.storage.reviewed_files(&self.database, span.last)
        } else {
            Ok(Vec::new())
        }
    }

    /// Loads the lines of the selected file of `screen`, and the dialogs: leaving the edits of a
    /// dialog by the files leaves its iteration, and the dialogs are those of the selected one
    /// again.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_file(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.read_file(screen, true)
    }

    /// Does what [`Loader::load_file`] does; without the lines when not `lines`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn read_file(&mut self, screen: &mut Screen, lines: bool) -> io::Result<()> {
        self.begin(Unfinished::File);
        if self.dialogs(screen)? {
            return self.read_files(screen, lines);
        }
        if lines {
            return self.load_lines(screen);
        }
        self.finish(Unfinished::File);

        Ok(())
    }

    /// Loads the lines `screen` asks for, in its view: of the selected file, edit or stop of a
    /// tour; none when nothing is selected, or for an edit that changed no file. The colours
    /// come with them as far as they are known. The tour is opened once a stop of it is shown.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_lines(&mut self, screen: &mut Screen) -> io::Result<()> {
        self.begin(Unfinished::File);
        if let Some(tour) = screen.unopened_tour() {
            self.storage.open_tour(&self.database, tour)?;
            screen.set_tours(self.storage.tours(&self.database)?);
        }
        let Some((path, status, versions)) = self.selected_versions(screen)? else {
            self.colours.show_none();
            screen.set_lines(Lines::default());
            self.finish(Unfinished::File);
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
        self.finish(Unfinished::File);

        Ok(())
    }

    /// Loads the dialogs of `screen` after a change of one. The iterations are listed anew too:
    /// their rows count the open dialogs, and a new dialog may be carried into later ones.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_dialogs(&mut self, screen: &mut Screen) -> io::Result<()> {
        // The selected iteration may have been deleted elsewhere.
        if self.iterations(screen)? || self.dialogs(screen)? {
            self.load_files(screen)?;
        }

        Ok(())
    }

    /// Loads which files of `iteration`, the selected one of `screen`, are reviewed, after a
    /// change of it. The iterations are listed anew too: their rows count the reviewed files.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_reviewed(&mut self, screen: &mut Screen, iteration: IterationId) -> io::Result<()> {
        // The selected iteration may have been deleted elsewhere.
        if self.iterations(screen)? {
            return self.load_files(screen);
        }
        screen.set_reviewed(self.storage.reviewed_files(&self.database, iteration)?);

        Ok(())
    }

    /// Loads the tours of `screen` after one was deleted, and the lines of the stop selected now.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    pub fn load_tours(&mut self, screen: &mut Screen) -> io::Result<()> {
        screen.set_tours(self.storage.tours(&self.database)?);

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
                    .file_versions(&self.database, span, &stop.file)?;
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
                            .edit_versions(&self.database, edit.id, &file.path)?;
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
            .file_versions(&self.database, span, &file.path)?;

        Ok(Some((file.path.clone(), file.status, versions)))
    }

    /// Loads the dialogs `screen` asks for: of the diff of the selected iterations, or of the
    /// diff the dialog whose edits are shown was started on.
    ///
    /// The dialogs carried into one iteration from earlier ones come first, on their lines
    /// there; nothing is carried into the diff of a range.
    ///
    /// Returns whether the files are to be loaded, as [`Screen::set_dialogs`] says.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn dialogs(&self, screen: &mut Screen) -> io::Result<bool> {
        let Some(span) = screen.dialogs_of() else {
            return Ok(screen.set_dialogs(Vec::new()));
        };

        let mut dialogs = Vec::new();
        for CarriedDialog { id, places, .. } in &self.carried {
            let Some(place) = places
                .iter()
                .find(|place| span == Span::one(place.iteration))
            else {
                continue;
            };
            if let Some(dialog) = self.storage.read_dialog(&self.database, *id)? {
                dialogs.push(Placed::carried(dialog, place.clone()));
            }
        }
        for dialog in self.storage.read_span_dialogs(&self.database, span)? {
            if dialog.data.span() == span {
                dialogs.push(Placed::own(dialog));
                continue;
            }
            let versions = self.storage.file_versions(
                &self.database,
                dialog.data.span(),
                &dialog.data.target.file,
            )?;
            dialogs.push(Placed::after_range(dialog, &versions));
        }

        Ok(screen.set_dialogs(dialogs))
    }

    /// Lists the iterations of the active session on `screen`, with the session's name, and
    /// finds where the dialogs are carried, as far as that may have changed; returns whether
    /// another iteration is selected now.
    ///
    /// The row of an iteration counts the open dialogs carried into it too.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn iterations(&mut self, screen: &mut Screen) -> io::Result<bool> {
        let iterations = self.storage.closed_iterations(&self.database)?;
        let name = self
            .storage
            .active_session(&self.database)?
            .and_then(|session| session.name);
        screen.set_session_name(name);
        let dialogs = self.storage.read_dialogs(&self.database)?;
        self.carry(&iterations, &dialogs)?;

        let open = |iteration: IterationId| {
            dialogs
                .iter()
                .zip(&self.carried)
                .filter(|(dialog, _)| dialog.data.state == DialogState::Open)
                .flat_map(|(_, carried)| &carried.places)
                .filter(|place| place.iteration == iteration)
                .count()
        };
        let iterations = iterations
            .into_iter()
            .map(|iteration| ClosedIteration {
                open_dialogs: iteration.open_dialogs + open(iteration.id),
                ..iteration
            })
            .collect();

        Ok(screen.set_iterations(iterations))
    }

    /// Brings `carried` up to date: where each of `dialogs` is carried in the later of
    /// `iterations`, oldest first. It takes long: every later version of the file of a dialog is
    /// compared, so only what is not known is found.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; what was found by then is kept.
    fn carry(&mut self, iterations: &[ClosedIteration], dialogs: &[Dialog]) -> io::Result<()> {
        let carried_in: Vec<_> = iterations
            .iter()
            .map(|iteration| (iteration.id, iteration.files))
            .collect();
        if self.carried_in != carried_in {
            self.carried.clear();
            self.carried_in = carried_in;
        }
        self.carried
            .retain(|carried| dialogs.iter().any(|dialog| carried.is_of(dialog)));
        if self.carried.len() == dialogs.len() {
            return Ok(());
        }

        let mut changed = Vec::new();
        for iteration in iterations {
            let span = Span::one(iteration.id);
            changed.push((span, self.storage.iteration_files(&self.database, span)?));
        }
        // What is kept is in the order of `dialogs`, so that a missing one goes to its own index.
        for (index, dialog) in dialogs.iter().enumerate() {
            let known = self.carried.get(index);
            if known.is_some_and(|carried| carried.is_of(dialog)) {
                continue;
            }
            let carried = CarriedDialog {
                id: dialog.data.id,
                span: dialog.data.span(),
                target: dialog.data.target.clone(),
                places: self.places(dialog, &changed)?,
            };
            self.carried.insert(index, carried);
        }

        Ok(())
    }

    /// Returns where `dialog` is carried; `changed` is the iterations, oldest first, with the
    /// files each changed.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn places(
        &self,
        dialog: &Dialog,
        changed: &[(Span, Vec<ChangedFile>)],
    ) -> io::Result<Vec<Carried>> {
        let file = &dialog.data.target.file;
        let Some(start) = changed
            .iter()
            .position(|(span, _)| span.last == dialog.data.iteration)
        else {
            return Ok(Vec::new());
        };
        let mut later = Vec::new();
        for (span, files) in &changed[start + 1..] {
            if let Some(changed) = files.iter().find(|changed| changed.path == *file) {
                later.push(Later {
                    iteration: span.last,
                    status: changed.status,
                    versions: self.storage.file_versions(&self.database, *span, file)?,
                });
            }
        }
        if later.is_empty() {
            return Ok(Vec::new());
        }
        let origin = self
            .storage
            .file_versions(&self.database, dialog.data.span(), file)?;

        Ok(carry::carry(&dialog.data.target, &origin, &later))
    }
}

/// Returns the stop `screen` shows.
fn shown_stop(screen: &Screen) -> Option<ShownStop> {
    let (tour, stop) = screen.selected_stop()?;
    let index = screen.stop_place().map(|(_, index)| index);
    let lines = stop
        .lines
        .as_ref()
        .map(|lines| (*lines.start(), *lines.end()));

    Some((tour.id, tour.iteration, index, stop.file.clone(), lines))
}

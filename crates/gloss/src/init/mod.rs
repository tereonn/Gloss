//! `gloss init`: connects gloss to the project in the current directory.

mod dialog;

use std::io;
use std::path::PathBuf;

use crate::agent::{self, Agent, Undo};
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::scope::Scope;
use crate::deps::storage::Storage;
use crate::deps::terminal::Terminal;
use crate::project::{self, Project, Staging};
use crate::record::{self, Content};
use crate::text;

/// Is how many times at most the progress is shown anew: often enough to be seen moving, and
/// not at every file, which would take longer than the file.
const PROGRESS_STEPS: usize = 1_000;

/// Is why init did not connect the project.
pub enum InitError {
    /// Is another init running in the same directory; nothing was done.
    AnotherInit,
    /// Is gloss already connected, with the root of the project; nothing was done.
    AlreadyConnected(PathBuf),
    /// Is no terminal to ask in, with the answers that are missing; nothing was done.
    Missing(Vec<Missing>),
    /// Is the person not agreeing to register the hooks; nothing was done.
    Declined,
    /// Is a failure of the file system, the database or the terminal.
    Io(io::Error),
}

impl From<io::Error> for InitError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Is what init could not ask without a terminal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// Is the agent.
    Agent,
    /// Is the consent to register the hooks.
    Consent,
}

/// Is what init did.
pub struct Summary {
    /// Is the agent gloss was connected for.
    pub agent: Agent,
    /// Is how many files were recorded.
    pub files: usize,
    /// Is how many of them are binary, recorded without content.
    pub binary: usize,
    /// Is how many of them are over the size limit, recorded without content.
    pub large: usize,
    /// Is how many of them could not be read, recorded without content.
    pub unreadable: usize,
    /// Is the configuration file of the agent the hooks are in.
    pub hooks_file: PathBuf,
    /// Is whether the hooks were added; `false` when they were already there.
    pub hooks_added: bool,
}

/// Connects gloss to the project in the current directory.
///
/// Checks that the project is not connected, takes the lock, asks what `agent` and `consent`
/// leave open, creates the temporary directory, records every file in a new database, registers
/// the hooks with the agent and renames the temporary directory into the service one. When a
/// step after the lock fails, the temporary directory and the lock are removed; when the rename
/// fails, the configuration of the agent is brought back too.
///
/// # Errors
///
/// Returns [`InitError`] when the project was not connected.
pub fn run(
    fs: &impl Fs,
    terminal: &impl Terminal,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    agent: Option<Agent>,
    consent: bool,
) -> Result<Summary, InitError> {
    let root = fs.current_dir()?;
    if let Some(project) = Project::find(fs, &root)? {
        return Err(InitError::AlreadyConnected(project.root().to_path_buf()));
    }
    let Some(staging) = project::stage(fs, &root)? else {
        return Err(InitError::AnotherInit);
    };

    let agent = match dialog::choose(fs, terminal, &root, agent, consent) {
        Ok(agent) => agent,
        Err(error) => {
            staging.abandon(fs);
            return Err(error);
        }
    };

    let written = write(fs, terminal, storage, scope, clock, &staging, agent);
    terminal.show_passing("");
    let written = match written {
        Ok(written) => written,
        Err(error) => {
            staging.abandon(fs);
            return Err(error.into());
        }
    };

    if let Err(error) = staging.commit(fs) {
        if let Some(undo) = &written.undo {
            agent::undo(fs, undo)?;
        }
        return Err(error.into());
    }

    Ok(written.summary)
}

/// Is what the writing steps did: the summary and how to undo the hooks.
struct Written {
    /// Is the summary for the person.
    summary: Summary,
    /// Is how to undo the hooks; `None` when they were already there.
    undo: Option<Undo>,
}

/// Runs the steps of init that write, short of the rename: the temporary directory, the
/// database with every file of the project, the hooks of `agent`. How far it is stands in the
/// passing line of `terminal`.
///
/// The first iteration is dated before the walk, so that a file changed during it is not
/// earlier than the iteration. A file that cannot be read is recorded with the error; a
/// directory that cannot be read fails init.
///
/// # Errors
///
/// Returns the error of the first step that failed.
fn write<L>(
    fs: &impl Fs,
    terminal: &impl Terminal,
    storage: &impl Storage,
    scope: &impl Scope,
    clock: &impl Clock,
    staging: &Staging<L>,
    agent: Agent,
) -> io::Result<Written> {
    let root = staging.root();
    staging.create(fs)?;

    terminal.show_passing(text::looking_for_files());
    let now_ns = clock.now_ns();
    // gloss's own ignore rules live in the service directory, which does not exist yet.
    let walk = scope.walk(root, None)?;
    if let Some(unreadable) = walk.unreadable.first() {
        return Err(io::Error::other(format!(
            "{}: {}",
            unreadable.path, unreadable.error
        )));
    }

    let total = walk.files.len();
    let shown_every = total.div_ceil(PROGRESS_STEPS).max(1);
    let (mut files, mut binary, mut large, mut unreadable) = (0_usize, 0, 0, 0);
    let states = walk.files.into_iter().map(|file| {
        if files.is_multiple_of(shown_every) {
            terminal.show_passing(&text::indexing(files, total));
        }
        let state = record::capture(fs, root, &file.path, file.metadata)?;
        files += 1;
        match state.content {
            Content::Binary => binary += 1,
            Content::Large => large += 1,
            Content::Unreadable(_) => unreadable += 1,
            Content::Text(_) => {}
        }
        Ok(state)
    });
    storage.create(&staging.database(), now_ns, agent, states)?;

    let registration = agent::registration(fs, root, agent)?;
    let undo = agent::register(fs, &registration)?;

    Ok(Written {
        summary: Summary {
            agent,
            files,
            binary,
            large,
            unreadable,
            hooks_file: registration.config,
            hooks_added: undo.is_some(),
        },
        undo,
    })
}

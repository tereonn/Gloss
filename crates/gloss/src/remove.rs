//! `gloss remove`: disconnects gloss from the project in the current directory.

use std::io;
use std::path::PathBuf;

use crate::agent::{self, Registration};
use crate::deps::fs::Fs;
use crate::deps::storage::Storage;
use crate::deps::terminal::Terminal;
use crate::project::{self, Project};
use crate::text;

/// Is why remove did not disconnect the project.
pub enum RemoveError {
    /// Is no service directory in the current directory, with the one looked for; nothing was
    /// done.
    NotProjectRoot(PathBuf),
    /// Is no terminal to ask in and neither `--yes` nor `--forced`; nothing was done.
    MissingConsent,
    /// Is the person not agreeing; nothing was done.
    Declined,
    /// Is a failure of the file system, the database or the terminal.
    Io(io::Error),
}

impl From<io::Error> for RemoveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Is what remove did.
pub struct Removed {
    /// Is the root of the disconnected project.
    pub root: PathBuf,
    /// Is the configuration files the hooks were removed from; one without the hooks is not
    /// here.
    pub hooks_removed_from: Vec<PathBuf>,
    /// Is the shared configuration files where the hooks were kept.
    pub hooks_kept_in: Vec<PathBuf>,
}

/// Disconnects the project whose service directory lies in the current directory.
///
/// Parents are not looked at: removing cannot be undone, and a run in a subdirectory must not
/// disconnect the project above it. `consent` is the consent to disconnect; `forced` is also the
/// consent to remove the hooks from configurations shared by every project. What is not given is
/// asked; with no terminal, the hooks in a shared configuration are kept.
///
/// The hooks are removed before the service directory: the agents are recorded in it, so after
/// a failure a new run finds them again.
///
/// # Errors
///
/// Returns [`RemoveError`] when the project was not disconnected or only its hooks were removed.
pub fn run(
    fs: &impl Fs,
    terminal: &impl Terminal,
    storage: &impl Storage,
    consent: bool,
    forced: bool,
) -> Result<Removed, RemoveError> {
    let root = fs.current_dir()?;
    let Some(project) = Project::at(fs, &root)? else {
        return Err(RemoveError::NotProjectRoot(project::service_dir(&root)));
    };

    let agents = storage.agents(&project.database())?;
    let registrations = agents
        .iter()
        .map(|&agent| agent::registration(fs, &root, agent))
        .collect::<io::Result<Vec<Registration>>>()?;

    if !consent {
        if !terminal.is_interactive() {
            return Err(RemoveError::MissingConsent);
        }
        let question = text::remove_question(&project.service_dir(), &registrations);
        if !terminal.confirm(&question)? {
            return Err(RemoveError::Declined);
        }
    }

    let mut removed = Removed {
        root,
        hooks_removed_from: Vec::new(),
        hooks_kept_in: Vec::new(),
    };
    for (agent, registration) in agents.into_iter().zip(registrations) {
        let remove_hooks = !registration.shared
            || forced
            || (terminal.is_interactive()
                && terminal.confirm(&text::shared_hooks_question(agent, &registration))?);

        if !remove_hooks {
            removed.hooks_kept_in.push(registration.config);
        } else if agent::unregister(fs, &registration)? {
            removed.hooks_removed_from.push(registration.config);
        }
    }

    project.remove(fs)?;

    Ok(removed)
}

//! `gloss update`: puts the latest release in place of the running gloss, and of its window when
//! it is installed; and the window of a given version next to gloss, for `gloss gui`. Where the
//! programs lie is known only here: the window lies next to the file of gloss.

use std::io;
use std::path::{Path, PathBuf};

use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::stdio::Stdio;
use crate::release::{self, Program, ReleaseError, Version};
use crate::text;

/// Is the name of the directory the release is downloaded to; it lies next to the program, so
/// that the new file is in the same file system, and is removed at the end.
const DOWNLOAD_DIR: &str = ".gloss-update";

/// Is what update did.
pub struct Updated {
    /// Is the version of gloss now.
    pub version: Version,
    /// Is what became of the window.
    pub window: Window,
}

/// Is what update did to the window next to gloss.
pub enum Window {
    /// Is there being no window: none is installed.
    Absent,
    /// Is the window being of the new version too.
    Updated,
    /// Is the new window not starting here, with the error; the old one is left at the path.
    DoesNotStart(PathBuf, io::Error),
    /// Is the file of the window at the path not being replaced, with the error.
    Failed(PathBuf, io::Error),
}

/// Is why update left the programs as they were.
pub enum UpdateError {
    /// Is the release not being had.
    Release(ReleaseError),
    /// Is the file of the program at the path not being replaced, with the error.
    Replace(PathBuf, io::Error),
}

impl From<ReleaseError> for UpdateError {
    fn from(error: ReleaseError) -> Self {
        Self::Release(error)
    }
}

impl From<io::Error> for UpdateError {
    fn from(error: io::Error) -> Self {
        Self::Release(error.into())
    }
}

/// Replaces the running gloss with the latest release, and its window too when one is installed,
/// and returns what it did; `None` when the running one is the latest. The project is not
/// touched, and need not be connected.
///
/// # Errors
///
/// Returns [`UpdateError`]; both programs are as they were then.
pub fn run(
    fs: &impl Fs,
    programs: &impl Programs,
    stdio: &impl Stdio,
) -> Result<Option<Updated>, UpdateError> {
    let Some(version) = release::newer(programs)? else {
        return Ok(None);
    };
    let program = fs.current_program()?;
    let window = window(fs)?;
    let installed = fs.is_file_or_link(&window)?;
    let dir = prepare(fs, &program)?;
    let _ = stdio.out(&text::downloading(Program::Gloss, version));
    let replaced = replace(
        fs,
        programs,
        stdio,
        version,
        &dir,
        &program,
        installed.then_some(window.as_path()),
    );
    let _ = fs.remove_dir_all(&dir);

    replaced.map(|window| Some(Updated { version, window }))
}

/// Returns where the window lies, or is to lie: next to the file of the running gloss.
///
/// # Errors
///
/// Returns the error of the file system.
pub fn window(fs: &impl Fs) -> io::Result<PathBuf> {
    // On Unix it is the file itself, not a link: the window is next to the real gloss.
    Ok(fs.current_program()?.with_file_name(Program::Gui.file()))
}

/// Downloads the window of release `version`, checks it and puts it next to gloss: where there
/// is none, or in place of the one there.
///
/// # Errors
///
/// Returns [`UpdateError`]; what lies next to gloss is as it was then.
pub fn install_window(
    fs: &impl Fs,
    programs: &impl Programs,
    stdio: &impl Stdio,
    version: Version,
) -> Result<(), UpdateError> {
    let program = fs.current_program()?;
    let window = window(fs)?;
    let dir = prepare(fs, &program)?;
    let _ = stdio.out(&text::downloading(Program::Gui, version));
    let installed = release::download(programs, Program::Gui, version, &dir)
        .map_err(UpdateError::from)
        .and_then(|new| {
            fs.replace_program(&new, &window)
                .map_err(|error| UpdateError::Replace(window.clone(), error))
        });
    let _ = fs.remove_dir_all(&dir);

    installed
}

/// Makes the empty directory to download to next to `program` and returns it.
///
/// # Errors
///
/// Returns the error of the file system, with the directory in its words when it cannot be made.
fn prepare(fs: &impl Fs, program: &Path) -> io::Result<PathBuf> {
    let dir = program.with_file_name(DOWNLOAD_DIR);

    // An interrupted update may have left the directory.
    if fs.is_dir(&dir)? {
        fs.remove_dir_all(&dir)?;
    }
    fs.create_dir(&dir)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", dir.display())))?;

    Ok(dir)
}

/// Downloads gloss of release `version` to `dir`, and its window when `window` is where the
/// installed one lies; when both are checked, puts gloss in place of `program`, then the window
/// in place of the old one. Returns what became of the window.
///
/// # Errors
///
/// Returns [`UpdateError`]; both programs are as they were then.
fn replace(
    fs: &impl Fs,
    programs: &impl Programs,
    stdio: &impl Stdio,
    version: Version,
    dir: &Path,
    program: &Path,
    window: Option<&Path>,
) -> Result<Window, UpdateError> {
    let new = release::download(programs, Program::Gloss, version, dir)?;
    let mut done = Window::Absent;
    let mut new_window = None;
    if let Some(window) = window {
        let _ = stdio.out(&text::downloading(Program::Gui, version));
        match release::download(programs, Program::Gui, version, dir) {
            Ok(new) => new_window = Some((new, window)),
            // The old window most likely lacks the same library of the system: it is no reason
            // to keep gloss old.
            Err(ReleaseError::DoesNotStart(_, error)) => {
                done = Window::DoesNotStart(window.to_owned(), error);
            }
            Err(error) => return Err(error.into()),
        }
    }

    fs.replace_program(&new, program)
        .map_err(|error| UpdateError::Replace(program.to_owned(), error))?;
    // A window older than gloss is offered anew by `gloss gui`; newer, it would stay so.
    if let Some((new, window)) = new_window {
        done = match fs.replace_program(&new, window) {
            Ok(()) => Window::Updated,
            Err(error) => Window::Failed(window.to_owned(), error),
        };
    }

    Ok(done)
}

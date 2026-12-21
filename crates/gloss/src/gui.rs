//! `gloss gui`: starts the window, `gloss-gui`, of the same version as gloss apart from the
//! terminal and ends at once; downloads it with the consent of the person when it is missing or
//! of another version. How gloss tells the version of the window, how it knows the window will
//! not open here, what it gives the window and where the words of the window go once it is
//! started are known only here.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;

use crate::cache_dir;
use crate::deps::clock::Clock;
use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::stdio::Stdio;
use crate::deps::terminal::Terminal;
use crate::release::{self, ReleaseError, Version};
use crate::text;
use crate::update::{self, UpdateError};

/// Is the library of the system the window needs on Linux, as `ldconfig` lists it.
const WEBKIT: &str = "libwebkit2gtk-4.1.so.0";
/// Is what the words of a failed start of the window have when WebKitGTK is to blame: the loader
/// names the library it lacks; any of WebKitGTK counts.
const WEBKIT_WORD: &str = "libwebkit2gtk";

/// Is the flag by which the window says whether it can open here, and opens nothing.
const CHECK: &str = "--check";
/// Is the log of the window in the directory of the cache: what it says once it is started.
const LOG: &str = "gui.log";

/// Is why gui opened no window.
pub enum GuiError {
    /// Is there being nobody to ask whether to download the window of this version.
    NoTerminal(Version),
    /// Is the person not agreeing to download the window.
    Declined,
    /// Is the installed window at the path not starting with `--version`, with the error.
    Broken(PathBuf, io::Error),
    /// Is Linux lacking WebKitGTK, by `ldconfig`.
    NoWebKit,
    /// Is the window not opening here, by `--check`; the error has its words.
    CannotOpen(io::Error),
    /// Is the file of the window at the path not being replaced, with the error.
    Replace(PathBuf, io::Error),
    /// Is the window not being had from the release, or a failure of the system.
    Release(ReleaseError),
}

impl From<ReleaseError> for GuiError {
    fn from(error: ReleaseError) -> Self {
        Self::Release(error)
    }
}

impl From<io::Error> for GuiError {
    fn from(error: io::Error) -> Self {
        Self::Release(error.into())
    }
}

/// Starts the window next to gloss over `folder`, as given on the command line, or over the
/// current directory, apart from the terminal, and does not wait for it; first installs the
/// window of the version of gloss, when the person agrees, and checks that it can open here.
///
/// # Errors
///
/// Returns [`GuiError`] when no window was started.
pub fn run(
    fs: &impl Fs,
    clock: &impl Clock,
    terminal: &impl Terminal,
    programs: &impl Programs,
    stdio: &impl Stdio,
    folder: Option<&OsStr>,
) -> Result<(), GuiError> {
    let version = Version::current();
    let window = update::window(fs)?;
    let installed = fs.is_file_or_link(&window)?;
    let mut same = false;
    if installed {
        // On Linux without WebKitGTK it fails here, with the words of the loader of the system.
        let answer = programs
            .run(window.as_os_str(), &["--version".as_ref()])
            .map_err(|error| GuiError::Broken(window.clone(), error))?;
        same = answer.trim() == version_line();
    }

    if !same {
        // Both are known without the network: there is no use asking.
        if !release::has_builds() {
            return Err(ReleaseError::NoBuilds.into());
        }
        if cfg!(target_os = "linux") && lacks_webkit(programs) {
            return Err(GuiError::NoWebKit);
        }
        if !terminal.is_interactive() {
            return Err(GuiError::NoTerminal(version));
        }
        if !terminal.confirm(&text::gui_question(installed, version))? {
            return Err(GuiError::Declined);
        }
        update::install_window(fs, programs, stdio, version).map_err(|error| match error {
            UpdateError::Release(error) => GuiError::Release(error),
            UpdateError::Replace(path, error) => GuiError::Replace(path, error),
        })?;
        let _ = stdio.out(&format!("{}\n", text::gui_installed(&window)));
    }

    // Started apart, the window could no longer say it in the terminal.
    programs
        .run(window.as_os_str(), &[CHECK.as_ref()])
        .map_err(GuiError::CannotOpen)?;

    // The window adds the folder to its current directory, which is the one of gloss.
    let args: Vec<&OsStr> = folder.into_iter().collect();
    let log = log(fs, clock, version, folder);
    programs.release(&window, &args, log.as_deref())?;

    Ok(())
}

/// Returns the log of the window, with the line of this start at its end; `None` when there can
/// be none: the words of the window are lost then.
fn log(
    fs: &impl Fs,
    clock: &impl Clock,
    version: Version,
    folder: Option<&OsStr>,
) -> Option<PathBuf> {
    let dir = cache_dir(fs)?;
    let header = text::gui_log_header(clock.now_ns(), version, &fs.current_dir().ok()?, folder);
    fs.create_dir_all(&dir).ok()?;
    let log = dir.join(LOG);
    fs.append(&log, format!("{header}\n").as_bytes()).ok()?;

    Some(log)
}

/// Returns the line by which `gloss-gui --version` names its version: the version of gloss built
/// into it.
pub fn version_line() -> String {
    format!("gloss-gui {}", Version::current())
}

/// Returns whether the window failed to start with `error` for the lack of WebKitGTK.
pub fn lacked_webkit(error: &io::Error) -> bool {
    error.to_string().contains(WEBKIT_WORD)
}

/// Returns whether the libraries the system knows of, by `ldconfig`, lack WebKitGTK; when they
/// are not known, `false`: the download will tell.
fn lacks_webkit(programs: &impl Programs) -> bool {
    // Ubuntu, Debian, Fedora and Arch have it there; NixOS has none.
    programs
        .run(OsStr::new("/sbin/ldconfig"), &["-p".as_ref()])
        .is_ok_and(|libraries| !libraries.contains(WEBKIT))
}

//! Running other programs of the system.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Is the programs of the system as the rest of gloss sees them.
pub trait Programs {
    /// Runs `program` with `args` until it ends and returns what it wrote to stdout; it gets no
    /// input and writes nothing to the terminal. `program` is a path, or the bare name of a
    /// program that comes with the system.
    ///
    /// A missing program is an error of kind `NotFound`; a program that failed is an error with
    /// what it wrote to stderr.
    fn run(&self, program: &OsStr, args: &[&OsStr]) -> io::Result<String>;
}

/// Is the programs of the operating system.
#[derive(Clone, Copy)]
pub struct OsPrograms;

impl Programs for OsPrograms {
    fn run(&self, program: &OsStr, args: &[&OsStr]) -> io::Result<String> {
        let output = Command::new(located(program))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", program.display()))
            })?;

        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim();
            return Err(io::Error::other(if said.is_empty() {
                format!("{}: {}", program.display(), output.status)
            } else {
                said.to_owned()
            }));
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// Returns where `program` is: the system looks a bare name up in `PATH`.
#[cfg(unix)]
fn located(program: &OsStr) -> PathBuf {
    PathBuf::from(program)
}

/// Returns where `program` is: a bare name is looked up in the directory of Windows first. `PATH`
/// may have another program of that name before it: the `tar` of Git does not read zip.
#[cfg(windows)]
fn located(program: &OsStr) -> PathBuf {
    let path = PathBuf::from(program);
    if path.components().count() > 1 {
        return path;
    }

    std::env::var_os("SystemRoot")
        .map(|root| {
            PathBuf::from(root)
                .join("System32")
                .join(&path)
                .with_extension("exe")
        })
        .filter(|system| system.is_file())
        .unwrap_or(path)
}

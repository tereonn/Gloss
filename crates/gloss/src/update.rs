//! `gloss update`: puts the latest release in place of the running gloss.

use std::io;
use std::path::Path;

use crate::deps::fs::Fs;
use crate::deps::programs::Programs;
use crate::deps::stdio::Stdio;
use crate::release::{self, ReleaseError, Version};
use crate::text;

/// Is the name of the directory the release is downloaded to; it lies next to the program, so
/// that the new file is in the same file system, and is removed at the end.
const DOWNLOAD_DIR: &str = ".gloss-update";

/// Replaces the running gloss with the latest release and returns its version; `None` when the
/// running one is the latest. The project is not touched, and need not be connected.
///
/// # Errors
///
/// Returns [`ReleaseError`]; gloss is as it was then.
pub fn run(
    fs: &impl Fs,
    programs: &impl Programs,
    stdio: &impl Stdio,
) -> Result<Option<Version>, ReleaseError> {
    let Some(version) = release::newer(programs)? else {
        return Ok(None);
    };
    let program = fs.current_program()?;
    let dir = program.with_file_name(DOWNLOAD_DIR);

    // An interrupted update may have left the directory.
    if fs.is_dir(&dir)? {
        fs.remove_dir_all(&dir)?;
    }
    fs.create_dir(&dir)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", dir.display())))?;
    let _ = stdio.out(&text::update_started(version));
    let replaced = replace(fs, programs, version, &dir, &program);
    let _ = fs.remove_dir_all(&dir);

    replaced.map(|()| Some(version))
}

/// Downloads the release `version` to `dir` and puts it in place of `program`.
///
/// # Errors
///
/// Returns [`ReleaseError`]; `program` is as it was then.
fn replace(
    fs: &impl Fs,
    programs: &impl Programs,
    version: Version,
    dir: &Path,
    program: &Path,
) -> Result<(), ReleaseError> {
    let new = release::download(programs, version, dir)?;

    Ok(fs.replace_program(&new, program)?)
}

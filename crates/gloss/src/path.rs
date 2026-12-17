//! The path of a file from the project root, as gloss records it.
//!
//! Hides how a path is kept: bytes with `/` as the separator on every system. On Unix they are
//! the bytes of the operating system's path; on Windows the path in UTF-8, its `\` turned into
//! `/`, and a path that is not valid Unicode is refused.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Is the path of a file from the project root.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(Vec<u8>);

impl RelPath {
    /// Returns the path of `abs` from `root`.
    ///
    /// # Errors
    ///
    /// Returns an error when `abs` is not under `root`.
    pub fn from_abs(root: &Path, abs: &Path) -> io::Result<RelPath> {
        let relative = abs.strip_prefix(root).map_err(io::Error::other)?;

        Ok(RelPath(os_bytes(relative)?))
    }

    /// Returns the full path under `root`.
    pub fn to_abs(&self, root: &Path) -> PathBuf {
        root.join(os_path(&self.0))
    }

    /// Returns the extension of the file name: what follows its last dot; none for a name
    /// without a dot, or with the dot first only, as `.gitignore`.
    pub fn extension(&self) -> Option<&str> {
        let name = self.0.rsplit(|byte| *byte == b'/').next()?;
        let dot = name.iter().rposition(|byte| *byte == b'.')?;
        if dot == 0 {
            return None;
        }

        std::str::from_utf8(&name[dot + 1..]).ok()
    }

    /// Returns the directory of the file and its name, as they are shown to a person; the
    /// directory of a file in the root is empty.
    pub fn dir_and_name(&self) -> (String, String) {
        let path = self.to_string();

        match path.rsplit_once('/') {
            Some((dir, name)) => (dir.to_owned(), name.to_owned()),
            None => (String::new(), path),
        }
    }

    /// Returns the directory the path lies in; `None` for a path in the root.
    pub fn parent(&self) -> Option<RelPath> {
        let end = self.0.iter().rposition(|byte| *byte == b'/')?;

        Some(RelPath(self.0[..end].to_vec()))
    }

    /// Returns the directories the path lies in, the one in the root first.
    pub fn dirs(&self) -> Vec<RelPath> {
        let ends = self.0.iter().enumerate().filter(|(_, byte)| **byte == b'/');

        ends.map(|(end, _)| RelPath(self.0[..end].to_vec()))
            .collect()
    }

    /// Returns whether the path is `dir` itself or lies under it.
    pub fn is_under(&self, dir: &RelPath) -> bool {
        self.0
            .strip_prefix(dir.0.as_slice())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
    }

    /// Returns the bytes to store; the storage does not look into them.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Returns the path from the bytes read from the storage.
    pub fn from_bytes(bytes: Vec<u8>) -> RelPath {
        RelPath(bytes)
    }
}

/// Returns `path` as gloss keeps paths: its bytes, `/` between the parts.
///
/// # Errors
///
/// Returns an error on Windows when the path is not valid Unicode; never on Unix.
#[cfg(unix)]
pub fn os_bytes(path: &Path) -> io::Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;

    Ok(path.as_os_str().as_bytes().to_vec())
}

/// Returns `path` as gloss keeps paths: its bytes, `/` between the parts.
///
/// # Errors
///
/// Returns an error on Windows when the path is not valid Unicode; never on Unix.
#[cfg(windows)]
pub fn os_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let text = path.to_str().ok_or_else(|| {
        io::Error::other(format!("the path {} is not valid Unicode", path.display()))
    })?;

    Ok(text.replace('\\', "/").into_bytes())
}

/// Returns the path of the system from `bytes` as gloss keeps them.
#[cfg(unix)]
fn os_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;

    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// Returns the path of the system from `bytes` as gloss keeps them.
#[cfg(windows)]
fn os_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).replace('/', "\\"))
}

/// Shows the path to a person: UTF-8, with what cannot be shown replaced.
impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", String::from_utf8_lossy(&self.0))
    }
}

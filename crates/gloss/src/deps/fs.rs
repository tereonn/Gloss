//! The file system of the operating system: primitives only.

use std::env;
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Is the file system as the rest of gloss sees it.
pub trait Fs {
    /// Is a held lock; the lock is released when it is dropped.
    type Lock;

    /// Returns the absolute path of the current directory.
    fn current_dir(&self) -> io::Result<PathBuf>;

    /// Returns the home directory of the user.
    fn home_dir(&self) -> io::Result<PathBuf>;

    /// Returns the file of the running program itself, not of a link to it.
    fn current_program(&self) -> io::Result<PathBuf>;

    /// Puts the file `new` in place of `program`, which may be running or missing; both are in
    /// one file system. After an error `program` is as it was.
    fn replace_program(&self, new: &Path, program: &Path) -> io::Result<()>;

    /// Returns whether `path` is a directory; a missing path is not an error.
    fn is_dir(&self, path: &Path) -> io::Result<bool>;

    /// Returns whether `path` is a file or a link, not followed; a missing path is not an
    /// error.
    fn is_file_or_link(&self, path: &Path) -> io::Result<bool>;

    /// Creates the directory `path`; its parent must exist.
    fn create_dir(&self, path: &Path) -> io::Result<()>;

    /// Creates the directory `path` with every missing parent.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;

    /// Removes the directory `path` with everything in it.
    fn remove_dir_all(&self, path: &Path) -> io::Result<()>;

    /// Removes the file `path`.
    fn remove_file(&self, path: &Path) -> io::Result<()>;

    /// Renames `from` to `to`.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// Returns the bytes of the file `path`; `None` when there is no such file.
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;

    /// Writes `bytes` to the file `path`, creating or replacing it.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    /// Adds `bytes` to the end of the file `path`, creating it if needed.
    fn append(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    /// Returns the target of the symbolic link `path`, not followed.
    fn read_link(&self, path: &Path) -> io::Result<PathBuf>;

    /// Locks the file `path`, creating it if needed; `None` when another process holds the lock.
    fn try_lock(&self, path: &Path) -> io::Result<Option<Self::Lock>>;
}

/// Is the file system of the operating system.
pub struct OsFs;

impl Fs for OsFs {
    type Lock = File;

    fn current_dir(&self) -> io::Result<PathBuf> {
        env::current_dir()
    }

    fn home_dir(&self) -> io::Result<PathBuf> {
        env::home_dir().ok_or_else(|| io::Error::other("the home directory is not known"))
    }

    #[cfg(unix)]
    fn current_program(&self) -> io::Result<PathBuf> {
        fs::canonicalize(env::current_exe()?)
    }

    // The full path would come in the `\\?\` form, which is not for the eyes of a person; the
    // system names the file itself here anyway.
    #[cfg(windows)]
    fn current_program(&self) -> io::Result<PathBuf> {
        env::current_exe()
    }

    // A running program keeps the file it was started from.
    #[cfg(unix)]
    fn replace_program(&self, new: &Path, program: &Path) -> io::Result<()> {
        fs::rename(new, program)
    }

    // The file of a running program can be neither replaced nor removed, but it can be renamed:
    // the old one stays as `.old.exe` until the next replacement.
    #[cfg(windows)]
    fn replace_program(&self, new: &Path, program: &Path) -> io::Result<()> {
        if !self.is_file_or_link(program)? {
            return fs::rename(new, program);
        }
        let old = program.with_extension("old.exe");
        fs::rename(program, &old)?;

        fs::rename(new, program).inspect_err(|_| {
            let _ = fs::rename(&old, program);
        })
    }

    fn is_dir(&self, path: &Path) -> io::Result<bool> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_dir()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn is_file_or_link(&self, path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(metadata) => Ok(metadata.is_file() || metadata.is_symlink()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir_all(path)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        fs::write(path, bytes)
    }

    fn append(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        File::options()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(bytes)
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        fs::read_link(path)
    }

    fn try_lock(&self, path: &Path) -> io::Result<Option<File>> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;

        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

//! The layout of gloss in a project: the service directory, its files, the temporary directory
//! of init and its lock; "write to the temporary one, then rename".

use std::io;
use std::path::{Path, PathBuf};

use crate::deps::fs::Fs;

/// Is the name of the service directory: it exists when the project is connected.
const GLOSS_DIR: &str = ".gloss";
/// Is the name of the temporary directory init writes to before renaming it.
const GLOSS_INIT_DIR: &str = ".gloss_init";
/// Is the name of the file locked while init runs; it lies next to the temporary directory, not
/// in it, because that directory is renamed at the end.
const LOCK_FILE: &str = ".gloss_init.lock";
/// Is the name of the database file in the service directory.
const DATABASE: &str = "gloss.db";
/// Is the name of the file of gloss's own ignore rules in the service directory.
const GLOSSIGNORE: &str = "glossignore";
/// Is the name of the log file of the hook in the service directory.
const LOG_FILE: &str = "hook.log";
/// Is the `.gitignore` of the service directory: it keeps the directory out of git without
/// touching the files of the project.
const GITIGNORE: &str = "*\n";

/// Is a project gloss is connected to.
pub struct Project {
    /// Is the root of the project: the directory that holds the service directory.
    root: PathBuf,
}

impl Project {
    /// Returns the project whose service directory lies in `start` or its nearest parent;
    /// `None` when gloss is not connected.
    ///
    /// # Errors
    ///
    /// Returns the error of a directory that could not be checked.
    pub fn find(fs: &impl Fs, start: &Path) -> io::Result<Option<Project>> {
        for dir in start.ancestors() {
            if let Some(project) = Project::at(fs, dir)? {
                return Ok(Some(project));
            }
        }

        Ok(None)
    }

    /// Returns the project whose service directory lies in `dir` itself; parents are not
    /// looked at.
    ///
    /// # Errors
    ///
    /// Returns the error of a directory that could not be checked.
    pub fn at(fs: &impl Fs, dir: &Path) -> io::Result<Option<Project>> {
        let connected = fs.is_dir(&service_dir(dir))?;

        Ok(connected.then(|| Project {
            root: dir.to_path_buf(),
        }))
    }

    /// Returns the root of the project.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the service directory, where gloss keeps the history.
    pub fn service_dir(&self) -> PathBuf {
        service_dir(&self.root)
    }

    /// Returns the database file of the history.
    pub fn database(&self) -> PathBuf {
        self.service_dir().join(DATABASE)
    }

    /// Returns the file of gloss's own ignore rules.
    pub fn ignore_file(&self) -> PathBuf {
        self.service_dir().join(GLOSSIGNORE)
    }

    /// Returns the log file of the hook.
    pub fn log_file(&self) -> PathBuf {
        self.service_dir().join(LOG_FILE)
    }

    /// Disconnects the project: removes the service directory with everything in it.
    ///
    /// # Errors
    ///
    /// Returns the error of the file system; part of the directory may be left then.
    pub fn remove(self, fs: &impl Fs) -> io::Result<()> {
        fs.remove_dir_all(&self.service_dir())
    }
}

/// Returns the service directory of a project whose root is `root`, whether gloss is connected
/// there or not.
pub fn service_dir(root: &Path) -> PathBuf {
    root.join(GLOSS_DIR)
}

/// Returns the names in the project root that belong to gloss and are not recorded in the
/// history: the service directory, the temporary one and the lock file.
pub fn service_names() -> &'static [&'static str] {
    &[GLOSS_DIR, GLOSS_INIT_DIR, LOCK_FILE]
}

/// Is a connection in progress: the temporary directory and the lock.
pub struct Staging<L> {
    /// Is the root of the project being connected.
    root: PathBuf,
    /// Is the held lock; it is released when dropped.
    lock: L,
}

/// Starts connecting the project `root`: takes the lock and removes the temporary directory an
/// interrupted init left. `None` when another init holds the lock.
///
/// Only `root` is looked at: a temporary directory in a parent may belong to an init running
/// there.
///
/// # Errors
///
/// Returns the error of the lock, or of a directory that could not be checked or removed; the
/// lock is released then.
pub fn stage<F: Fs>(fs: &F, root: &Path) -> io::Result<Option<Staging<F::Lock>>> {
    let Some(lock) = fs.try_lock(&root.join(LOCK_FILE))? else {
        return Ok(None);
    };
    let staging = Staging {
        root: root.to_path_buf(),
        lock,
    };

    let init_dir = staging.init_dir();
    let removed = match fs.is_dir(&init_dir) {
        Ok(true) => fs.remove_dir_all(&init_dir),
        Ok(false) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = removed {
        staging.abandon(fs);
        return Err(error);
    }

    Ok(Some(staging))
}

impl<L> Staging<L> {
    /// Returns the root of the project being connected.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Creates the temporary directory, which keeps itself out of git.
    ///
    /// # Errors
    ///
    /// Returns the error of the directory or its `.gitignore` that could not be created.
    pub fn create(&self, fs: &impl Fs) -> io::Result<()> {
        let init_dir = self.init_dir();
        fs.create_dir(&init_dir)?;
        fs.write(&init_dir.join(".gitignore"), GITIGNORE.as_bytes())
    }

    /// Returns the database file in the temporary directory.
    pub fn database(&self) -> PathBuf {
        self.init_dir().join(DATABASE)
    }

    /// Renames the temporary directory to the service directory: the project is connected.
    /// Releases the lock and removes the lock file.
    ///
    /// A lock file that could not be removed is not reported: it holds nothing and is not
    /// recorded.
    ///
    /// # Errors
    ///
    /// Returns the error of the rename; then everything is abandoned as by
    /// [`Staging::abandon`].
    pub fn commit(self, fs: &impl Fs) -> io::Result<Project> {
        if let Err(error) = fs.rename(&self.init_dir(), &service_dir(&self.root)) {
            self.abandon(fs);
            return Err(error);
        }

        let _ = fs.remove_file(&self.root.join(LOCK_FILE));
        drop(self.lock);

        Ok(Project { root: self.root })
    }

    /// Removes the temporary directory, releases the lock and removes the lock file.
    ///
    /// Failures are not reported: the next init removes what is left.
    pub fn abandon(self, fs: &impl Fs) {
        let _ = fs.remove_dir_all(&self.init_dir());
        let _ = fs.remove_file(&self.root.join(LOCK_FILE));
        drop(self.lock);
    }

    /// Returns the temporary directory.
    fn init_dir(&self) -> PathBuf {
        self.root.join(GLOSS_INIT_DIR)
    }
}

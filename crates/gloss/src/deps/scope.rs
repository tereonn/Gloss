//! Which files of the project gloss records: the rules of git, gloss's own rules on top of
//! them, what is always left out, and the errors of the walk.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

use crate::agent;
use crate::path::RelPath;
use crate::project;
use crate::record::{FileKind, Metadata, Snapshot};
use crate::rules::Rules;

/// Is the directory of git: the repository, not a file of the project.
const GIT_DIR: &str = ".git";

/// Is a file found by the walk.
pub struct WalkedFile {
    /// Is the path from the project root.
    pub path: RelPath,
    /// Is what is known of the file without reading it.
    pub metadata: Metadata,
}

/// Is a path the walk could not read: a directory it could not list, or an entry whose type
/// and times it could not get.
pub struct Unreadable {
    /// Is the path from the project root.
    pub path: RelPath,
    /// Is the text of the error.
    pub error: String,
}

/// Is what the walk found.
pub struct Walk {
    /// Is the files and links.
    pub files: Vec<WalkedFile>,
    /// Is the paths it could not read; nothing under them is in `files`.
    pub unreadable: Vec<Unreadable>,
}

/// Is the files gloss records, as the rest of gloss sees them.
pub trait Scope {
    /// Returns the files and links of the project `root` that gloss records.
    ///
    /// Those are the files git does not ignore: `.gitignore` in the tree and above it up to the
    /// repository root, `.git/info/exclude`, the global gitignore of the user. On top of them
    /// come the [`Rules`] of `ignore_file`; a missing file has no rules. They only add: a rule of
    /// git cannot bring back what they leave out. `.git`, the names of
    /// [`project::service_names`] and the files of
    /// [`agent::private_files`] are always left out. Links are not followed; directories and
    /// special files (pipes, sockets, devices) are not listed. A path that cannot be read is
    /// not a failure: it is listed apart.
    ///
    /// # Errors
    ///
    /// Returns the error of the walk that has no path to it, or of `ignore_file` that could not
    /// be read or has a rule that is not valid.
    fn walk(&self, root: &Path, ignore_file: Option<&Path>) -> io::Result<Walk>;
}

/// Is the walk by the rules of git, with the crate `ignore`.
pub struct GitScope;

impl Scope for GitScope {
    fn walk(&self, root: &Path, ignore_file: Option<&Path>) -> io::Result<Walk> {
        let skipped: Vec<PathBuf> = [GIT_DIR]
            .iter()
            .chain(project::service_names())
            .chain(agent::private_files())
            .map(|path| root.join(path))
            .collect();
        let extra_rules = extra_rules(ignore_file)?;
        let walked_root = root.to_path_buf();
        let walker = WalkBuilder::new(root)
            .hidden(false)
            .require_git(false)
            .filter_entry(move |entry| {
                let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
                let left_out = entry
                    .path()
                    .strip_prefix(&walked_root)
                    .is_ok_and(|path| extra_rules.ignores(path, is_dir));
                !skipped.iter().any(|path| entry.path() == path) && !left_out
            })
            .build();

        let mut walk = Walk {
            files: Vec::new(),
            unreadable: Vec::new(),
        };
        for entry in walker {
            let found = entry.and_then(|entry| Ok((entry.metadata()?, entry)));
            let (metadata, entry) = match found {
                Ok(found) => found,
                Err(error) => {
                    walk.unreadable.push(unreadable(root, &error)?);
                    continue;
                }
            };
            let file_type = metadata.file_type();

            let kind = if file_type.is_symlink() {
                FileKind::Symlink
            } else if !file_type.is_file() {
                continue;
            } else if is_executable(&metadata) {
                FileKind::Executable
            } else {
                FileKind::Regular
            };

            walk.files.push(WalkedFile {
                path: RelPath::from_abs(root, entry.path())?,
                metadata: Metadata {
                    kind,
                    size: metadata.len(),
                    snapshot: snapshot(&metadata),
                },
            });
        }

        Ok(walk)
    }
}

/// Returns the path of the project `root` the walk could not read, from its `error`.
///
/// The crate reports a directory it could not list, and an entry whose metadata it could not
/// get, as an error with the path inside.
///
/// # Errors
///
/// Returns `error` itself when it has no path: then it is not about one place. Returns an
/// error when the path is not under `root`.
fn unreadable(root: &Path, error: &ignore::Error) -> io::Result<Unreadable> {
    let Some(path) = error_path(error) else {
        return Err(io::Error::other(error.to_string()));
    };

    Ok(Unreadable {
        path: RelPath::from_abs(root, path)?,
        error: os_error_text(error).unwrap_or_else(|| error.to_string()),
    })
}

/// Returns the text of the error of the operating system inside `error`, such as
/// "Permission denied (os error 13)"; the layers above it repeat the path.
fn os_error_text(error: &ignore::Error) -> Option<String> {
    let mut current: Option<&(dyn std::error::Error + 'static)> =
        error.io_error().map(|io| io as _);

    while let Some(layer) = current {
        current = if let Some(io) = layer.downcast_ref::<io::Error>() {
            if let Some(code) = io.raw_os_error() {
                return Some(io::Error::from_raw_os_error(code).to_string());
            }
            io.get_ref().map(|inner| inner as _)
        } else {
            layer.source()
        };
    }

    None
}

/// Returns the path inside `error`, looking through the layers the crate wraps it in.
fn error_path(error: &ignore::Error) -> Option<&Path> {
    match error {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            error_path(err)
        }
        _ => None,
    }
}

/// Returns the rules of `file`; no rules when there is no file.
///
/// # Errors
///
/// Returns the error of a file that could not be read or has a rule that is not valid, with the
/// path of the file.
fn extra_rules(file: Option<&Path>) -> io::Result<Rules> {
    let Some(file) = file.filter(|file| file.is_file()) else {
        return Rules::parse("");
    };

    fs::read_to_string(file)
        .and_then(|text| Rules::parse(&text))
        .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))
}

/// Returns whether the file of `metadata` may be run: on Unix, when anyone may run it.
#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o111 != 0
}

/// Returns whether the file of `metadata` may be run: never on Windows, which keeps no such
/// mark; a program is told there by its name.
#[cfg(windows)]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    false
}

/// Returns the times of the file of `metadata`: on Unix, of the last change of its content and
/// of its metadata.
#[cfg(unix)]
fn snapshot(metadata: &fs::Metadata) -> Snapshot {
    use std::os::unix::fs::MetadataExt;

    Snapshot {
        modified_ns: nanoseconds(metadata.mtime(), metadata.mtime_nsec()),
        changed_ns: nanoseconds(metadata.ctime(), metadata.ctime_nsec()),
    }
}

/// Returns the times of the file of `metadata`: on Windows, which keeps no time of a change of
/// the metadata, the time of the last change of the content for both.
#[cfg(windows)]
fn snapshot(metadata: &fs::Metadata) -> Snapshot {
    let modified_ns = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| {
            i128::try_from(since.as_nanos()).unwrap_or(i128::MAX)
        });

    Snapshot {
        modified_ns,
        changed_ns: modified_ns,
    }
}

/// Returns the time of `seconds` and `nanos` since the Unix epoch, in nanoseconds.
#[cfg(unix)]
fn nanoseconds(seconds: i64, nanos: i64) -> i128 {
    i128::from(seconds) * 1_000_000_000 + i128::from(nanos)
}

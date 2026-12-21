//! What gloss keeps of a file and how it takes the file's state; the kinds of change.

use std::io;
use std::path::Path;

use crate::deps::fs::Fs;
use crate::path::{RelPath, os_bytes};

/// Is the size above which a file is not read; such a file is recorded without content.
pub const LARGE_FILE: u64 = 512 * 1024;

/// Is how many first bytes are looked at for a zero byte to tell a binary file, as git does.
const BINARY_PROBE: usize = 8000;

/// Is the type of a file as gloss records it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Is a file with no execute permission.
    Regular,
    /// Is a file with an execute permission.
    Executable,
    /// Is a symbolic link.
    Symlink,
}

/// Is the times of a file that tell, together with its size, whether it changed without reading
/// it, as git does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// Is the time of the last change of the content, in nanoseconds since the Unix epoch.
    pub modified_ns: i128,
    /// Is the time of the last change of the metadata, in nanoseconds since the Unix epoch.
    pub changed_ns: i128,
}

/// Is what is known of a file without reading it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    /// Is the type of the file.
    pub kind: FileKind,
    /// Is the size in bytes; for a link, the size of the link itself.
    pub size: u64,
    /// Is the times of the file; for a link, of the link itself.
    pub snapshot: Snapshot,
}

/// Is what is kept of a file's content; the variant tells why there are no bytes.
#[derive(Clone)]
pub enum Content {
    /// Is text, with its bytes; the content of a link is its target.
    Text(Vec<u8>),
    /// Is a binary file, kept without its bytes.
    Binary,
    /// Is a file over the size limit, not read.
    Large,
    /// Is a file that could not be read, with the text of the error.
    Unreadable(String),
}

/// Is a state of a file to be recorded.
pub struct FileState {
    /// Is the path from the project root.
    pub path: RelPath,
    /// Is what is known without reading the file.
    pub metadata: Metadata,
    /// Is what is kept of the content.
    pub content: Content,
    /// Is the hash of the content; `None` for a large file, which is not read, and for an
    /// unreadable one.
    pub hash: Option<String>,
}

/// Returns the state of the file `path` of the project `root`, whose metadata is `metadata`,
/// reading its content.
///
/// A large file is not read. A binary file is told by a zero byte. A file or a link that cannot
/// be read is not a failure: its state has the text of the error instead of content and hash.
///
/// # Errors
///
/// Returns an error, with the path, when the file disappeared after the walk.
pub fn capture(
    fs: &impl Fs,
    root: &Path,
    path: &RelPath,
    metadata: Metadata,
) -> io::Result<FileState> {
    let abs = path.to_abs(root);

    let (content, hash) = match metadata.kind {
        FileKind::Regular | FileKind::Executable if metadata.size > LARGE_FILE => {
            (Content::Large, None)
        }
        // The target is kept as a path is: the same on every system.
        FileKind::Symlink => match fs.read_link(&abs).and_then(|target| os_bytes(&target)) {
            Ok(bytes) => {
                let hash = hash(&bytes);
                (Content::Text(bytes), Some(hash))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(disappeared(path));
            }
            Err(error) => (Content::Unreadable(error.to_string()), None),
        },
        FileKind::Regular | FileKind::Executable => match fs.read(&abs) {
            Ok(Some(bytes)) => {
                let hash = hash(&bytes);
                let probe = &bytes[..bytes.len().min(BINARY_PROBE)];

                if probe.contains(&0) {
                    (Content::Binary, Some(hash))
                } else {
                    (Content::Text(bytes), Some(hash))
                }
            }
            Ok(None) => return Err(disappeared(path)),
            Err(error) => (Content::Unreadable(error.to_string()), None),
        },
    };

    Ok(FileState {
        path: path.clone(),
        metadata,
        content,
        hash,
    })
}

/// Is what happened to a file in an iteration.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Is a file that appeared.
    Added,
    /// Is a file whose content or type changed.
    Modified,
    /// Is a file that is gone.
    Deleted,
    /// Is a file an ignore rule now leaves out.
    Ignored,
    /// Is a file no ignore rule leaves out any more.
    Unignored,
}

/// Is a change of a file found on a stop.
pub enum Change {
    /// Is a file that was not recorded, or was recorded as deleted.
    Added(FileState),
    /// Is a recorded file whose content or type changed.
    Modified(FileState),
    /// Is an ignored file that no rule leaves out any more; its state is the new start.
    Unignored(FileState),
    /// Is a recorded file that is gone, with its path.
    Deleted(RelPath),
    /// Is a recorded file that is still there but an ignore rule now leaves out, with its path.
    Ignored(RelPath),
}

impl Change {
    /// Returns the kind of the change.
    pub fn status(&self) -> Status {
        match self {
            Change::Added(_) => Status::Added,
            Change::Modified(_) => Status::Modified,
            Change::Unignored(_) => Status::Unignored,
            Change::Deleted(_) => Status::Deleted,
            Change::Ignored(_) => Status::Ignored,
        }
    }

    /// Returns the path of the changed file.
    pub fn path(&self) -> &RelPath {
        match self {
            Change::Added(file) | Change::Modified(file) | Change::Unignored(file) => &file.path,
            Change::Deleted(path) | Change::Ignored(path) => path,
        }
    }
}

/// Returns the error of the file at `path` that disappeared between the walk and the read.
fn disappeared(path: &RelPath) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{path}: disappeared while being recorded"),
    )
}

/// Returns the hash of `bytes`, in hex.
///
/// It tells whether a file changed without comparing its bytes; for a binary file, whose bytes
/// are not kept, it is the only way.
fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

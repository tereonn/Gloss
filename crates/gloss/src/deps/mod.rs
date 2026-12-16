//! Wrappers around the outside world. Each declares a trait and its real implementation; the
//! rest of gloss knows only the traits, so that tests can replace them.

pub mod clock;
pub mod fs;
pub mod programs;
pub mod scope;
pub mod stdio;
pub mod storage;
pub mod terminal;
mod tints;
pub mod tui;

use self::clock::SystemClock;
use self::fs::OsFs;
use self::programs::OsPrograms;
use self::scope::GitScope;
use self::stdio::OsStdio;
use self::storage::SqliteStorage;
use self::terminal::StdTerminal;

/// Is the real implementations of the side effects. `main` puts it together.
///
/// The terminal interface of the review is not here: the review opens it when it takes the
/// terminal.
pub struct Deps {
    /// Is the file system.
    pub fs: OsFs,
    /// Is the storage of the history.
    pub storage: SqliteStorage,
    /// Is the walk over the files gloss records.
    pub scope: GitScope,
    /// Is the clock.
    pub clock: SystemClock,
    /// Is the terminal for questions to the person.
    pub terminal: StdTerminal,
    /// Is the standard streams.
    pub stdio: OsStdio,
    /// Is the other programs of the system.
    pub programs: OsPrograms,
}

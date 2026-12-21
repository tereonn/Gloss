//! The releases of gloss: where they are published, how their files are named, packed and
//! checked, and the programs of the system that fetch them. A release has two programs: gloss and
//! its window, `gloss-gui`.
//!
//! The workflow `release.yml` publishes them, and the install scripts read them too.

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::deps::programs::Programs;

/// Is the page of the repository of gloss.
pub const REPOSITORY: &str = "https://github.com/tereonn/Gloss";

/// Is the system this gloss is built for, as the files of a release name it; `None` when
/// releases have no build for it.
const TARGET: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("x86_64-unknown-linux-gnu")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("x86_64-pc-windows-msvc")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("aarch64-apple-darwin")
} else {
    None
};

/// Is the extension of the archive in a release.
const ARCHIVE: &str = if cfg!(windows) { "zip" } else { "tar.gz" };

/// Is a program of a release.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Program {
    /// Is gloss.
    Gloss,
    /// Is the window of gloss.
    Gui,
}

impl Program {
    /// Returns the name of the file of the program on this system: in the archive and next to
    /// gloss.
    pub fn file(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Program::Gloss, false) => "gloss",
            (Program::Gloss, true) => "gloss.exe",
            (Program::Gui, false) => "gloss-gui",
            (Program::Gui, true) => "gloss-gui.exe",
        }
    }
}

/// Shows the program as the names of the archives and the person name it.
impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Program::Gloss => "gloss",
            Program::Gui => "gloss-gui",
        })
    }
}

/// Is a version of gloss; a later one is greater.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u64, u64, u64);

impl Version {
    /// Returns the version of the running gloss.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION"))
            .expect("the version of the crate is three numbers")
    }

    /// Returns the version written as `text`, as [`Version`] is shown: three numbers with dots;
    /// `None` when it is not one.
    pub fn parse(text: &str) -> Option<Version> {
        let mut numbers = text.split('.').map(|number| number.parse().ok());
        let version = Version(numbers.next()??, numbers.next()??, numbers.next()??);

        numbers.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Is why a release cannot be had.
pub enum ReleaseError {
    /// Is releases having no build for this system.
    NoBuilds,
    /// Is this release having no build for this system: not yet, or it failed.
    NotBuilt(Version),
    /// Is the archive not being the one published: its SHA-256 differs.
    Damaged,
    /// Is the program of the release not starting here, with the error.
    DoesNotStart(Program, io::Error),
    /// Is a failure of the network, or of a program of the system.
    Io(io::Error),
}

impl From<io::Error> for ReleaseError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Returns the version of the latest release when it is later than the running gloss; its build
/// for this system is there then.
///
/// # Errors
///
/// Returns [`ReleaseError`] when the latest release is not known, or has no build for this
/// system.
pub fn newer(programs: &impl Programs) -> Result<Option<Version>, ReleaseError> {
    let target = TARGET.ok_or(ReleaseError::NoBuilds)?;

    // The page of the latest release leads to the one of its tag.
    let page = look(
        programs,
        &format!("{REPOSITORY}/releases/latest"),
        "%{url_effective}",
    )?;
    let version = page
        .rsplit_once("/v")
        .and_then(|(_, version)| Version::parse(version))
        .ok_or_else(|| io::Error::other(format!("no release of gloss at {page}")))?;
    if version <= Version::current() {
        return Ok(None);
    }

    // The window of a system is put into the release before its gloss.
    ready(
        programs,
        &archive_url(Program::Gloss, version, target),
        version,
    )?;

    Ok(Some(version))
}

/// Returns whether releases have builds for the system this gloss is built for.
pub fn has_builds() -> bool {
    TARGET.is_some()
}

/// Downloads `program` of release `version` into `dir` and returns its file. Its sum is checked,
/// and it starts on this system. `dir` is empty, or has the other program of the release.
///
/// # Errors
///
/// Returns [`ReleaseError`] when there is no such program or it cannot be used.
pub fn download(
    programs: &impl Programs,
    program: Program,
    version: Version,
    dir: &Path,
) -> Result<PathBuf, ReleaseError> {
    let target = TARGET.ok_or(ReleaseError::NoBuilds)?;
    let url = archive_url(program, version, target);
    ready(programs, &url, version)?;
    let archive = dir.join(archive_name(program, version, target));
    fetch(
        programs,
        &[OsStr::new("-o"), archive.as_ref(), url.as_ref()],
    )?;

    // The sum comes first, then the name of the file.
    let published = fetch(programs, &[format!("{url}.sha256").as_ref()])?;
    let published = published.split_whitespace().next().unwrap_or_default();
    if !sha256(programs, &archive)?.eq_ignore_ascii_case(published) {
        return Err(ReleaseError::Damaged);
    }

    programs.run(
        OsStr::new("tar"),
        &[
            "-xf".as_ref(),
            archive.as_ref(),
            "-C".as_ref(),
            dir.as_ref(),
        ],
    )?;
    let file = dir.join(program.file());
    // The window too only says its version: it opens nothing.
    programs
        .run(file.as_ref(), &["--version".as_ref()])
        .map_err(|error| ReleaseError::DoesNotStart(program, error))?;

    Ok(file)
}

/// Returns the name of the archive of `program` of `version` for `target`.
fn archive_name(program: Program, version: Version, target: &str) -> String {
    format!("{program}-v{version}-{target}.{ARCHIVE}")
}

/// Returns the address of the archive of `program` of `version` for `target`.
fn archive_url(program: Program, version: Version, target: &str) -> String {
    format!(
        "{REPOSITORY}/releases/download/v{version}/{}",
        archive_name(program, version, target)
    )
}

/// Checks that the archive at `url` of release `version` is there: a release is published
/// before its builds are ready.
///
/// # Errors
///
/// Returns [`ReleaseError::NotBuilt`] when it is not there yet, or an error of the network.
fn ready(programs: &impl Programs, url: &str, version: Version) -> Result<(), ReleaseError> {
    match look(programs, url, "%{http_code}")?.as_str() {
        "200" => Ok(()),
        "404" => Err(ReleaseError::NotBuilt(version)),
        code => Err(io::Error::other(format!("{url} answered {code}")).into()),
    }
}

/// Asks for `url` without its content, follows where it leads and returns what `curl` knows as
/// `wanted` at the end; an answer such as 404 is not an error.
fn look(programs: &impl Programs, url: &str, wanted: &str) -> io::Result<String> {
    let after_headers = format!("\\n{wanted}");
    let output = programs.run(
        OsStr::new("curl"),
        &[
            "--proto".as_ref(),
            "=https".as_ref(),
            "--max-time".as_ref(),
            "15".as_ref(),
            "-sSLI".as_ref(),
            "-w".as_ref(),
            after_headers.as_ref(),
            url.as_ref(),
        ],
    )?;

    Ok(output.lines().last().unwrap_or_default().to_owned())
}

/// Runs `curl` with `args`, an address among them, and returns the content unless `args` put it
/// in a file. An answer such as 404 is an error.
fn fetch(programs: &impl Programs, args: &[&OsStr]) -> io::Result<String> {
    let mut all: Vec<&OsStr> = vec![
        "--proto".as_ref(),
        "=https".as_ref(),
        "--connect-timeout".as_ref(),
        "15".as_ref(),
        "-sSfL".as_ref(),
    ];
    all.extend(args);

    programs.run(OsStr::new("curl"), &all)
}

/// Returns the SHA-256 of `file` in hexadecimal.
#[cfg(unix)]
fn sha256(programs: &impl Programs, file: &Path) -> io::Result<String> {
    // Linux has the first, macOS the second.
    let output = match programs.run(OsStr::new("sha256sum"), &[file.as_ref()]) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => programs.run(
            OsStr::new("shasum"),
            &["-a".as_ref(), "256".as_ref(), file.as_ref()],
        )?,
        output => output?,
    };

    Ok(output
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned())
}

/// Returns the SHA-256 of `file` in hexadecimal.
#[cfg(windows)]
fn sha256(programs: &impl Programs, file: &Path) -> io::Result<String> {
    let output = programs.run(
        OsStr::new("certutil"),
        &["-hashfile".as_ref(), file.as_ref(), "SHA256".as_ref()],
    )?;

    // The sum is on a line between two lines of words; old systems put spaces in it.
    Ok(output.lines().nth(1).unwrap_or_default().replace(' ', ""))
}

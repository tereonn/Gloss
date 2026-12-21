//! Running other programs: once, until they end, started to be talked to by lines, or let go
//! apart from the terminal. How a program knows that gloss started it is known only here.

use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// Is the environment variable a program started by [`Programs::start`] has, and so does every
/// program it runs: the hook of gloss is one of them.
const STARTED_BY_GLOSS: &str = "GLOSS_SERVICE";

/// Is how long a started program gets to end by itself once its input is closed.
const LEAVE: Duration = Duration::from_secs(2);

/// Is how many of the last lines of stderr are kept of a started program.
const COMPLAINT_LINES: usize = 5;

/// Is a started program: gloss says lines to its stdin and hears lines from its stdout. When it
/// is dropped, the program ends.
pub trait Talk {
    /// Writes `line` to the program.
    fn say(&mut self, line: &str) -> io::Result<()>;

    /// Waits up to `wait` for a line of the program.
    fn hear(&mut self, wait: Duration) -> Heard;
}

/// Is what came from a started program.
pub enum Heard {
    /// Is a line, without its end.
    Line(String),
    /// Is nothing yet.
    Nothing,
    /// Is the program being over, with the last lines it wrote to stderr; empty when it wrote
    /// none.
    Ended(String),
}

/// Is the programs of the system as the rest of gloss sees them.
pub trait Programs {
    /// Is a started program.
    type Talk: Talk;

    /// Starts `program`, the name of a program the person installed, in the directory `dir`.
    ///
    /// A program that is not installed is an error of kind `NotFound`.
    fn start(&self, program: &str, dir: &Path) -> io::Result<Self::Talk>;

    /// Returns whether this gloss runs inside a program that gloss started.
    fn started_by_gloss(&self) -> bool;

    /// Runs `program` with `args` until it ends and returns what it wrote to stdout; it gets no
    /// input and writes nothing to the terminal. `program` is a path, or the bare name of a
    /// program that comes with the system.
    ///
    /// A missing program is an error of kind `NotFound`; a program that failed is an error with
    /// what it wrote to stderr.
    fn run(&self, program: &OsStr, args: &[&OsStr]) -> io::Result<String>;

    /// Starts the program at `program` with `args` apart from the terminal of gloss, and does not
    /// wait for it: it lives on when gloss has ended and the terminal is closed, and gets no
    /// signal of the terminal. It gets no input; what it writes goes to the end of the file `log`,
    /// or nowhere without one.
    ///
    /// A missing program is an error of kind `NotFound`, with the path in its words.
    fn release(&self, program: &Path, args: &[&OsStr], log: Option<&Path>) -> io::Result<()>;
}

/// Is the programs of the operating system.
#[derive(Clone, Copy)]
pub struct OsPrograms;

impl Programs for OsPrograms {
    type Talk = OsTalk;

    fn start(&self, program: &str, dir: &Path) -> io::Result<OsTalk> {
        let mut child = Command::new(installed(program))
            .current_dir(dir)
            .env(STARTED_BY_GLOSS, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| io::Error::new(error.kind(), format!("{program}: {error}")))?;

        let (line, lines) = mpsc::channel();
        if let Some(output) = child.stdout.take() {
            thread::spawn(move || {
                each_line(output, |text| line.send(text).is_ok());
            });
        }
        // It is read even when nobody asks for it: a full pipe would stop the program.
        let (last, complaint) = mpsc::channel();
        if let Some(errors) = child.stderr.take() {
            thread::spawn(move || {
                let mut kept = VecDeque::new();
                each_line(errors, |text| {
                    if !text.trim().is_empty() {
                        kept.push_back(text);
                    }
                    if kept.len() > COMPLAINT_LINES {
                        kept.pop_front();
                    }
                    true
                });
                let _ = last.send(Vec::from(kept).join("\n"));
            });
        }

        Ok(OsTalk {
            input: child.stdin.take(),
            child,
            lines,
            complaint,
        })
    }

    fn started_by_gloss(&self) -> bool {
        env::var_os(STARTED_BY_GLOSS).is_some()
    }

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

    // It is not an agent: no variable is added.
    fn release(&self, program: &Path, args: &[&OsStr], log: Option<&Path>) -> io::Result<()> {
        // Without the log what the program says is lost.
        let log = log
            .and_then(|log| File::options().create(true).append(true).open(log).ok())
            .and_then(|log| Some((log.try_clone().ok()?, log)));
        let (out, errors) = match log {
            Some((out, errors)) => (Stdio::from(out), Stdio::from(errors)),
            None => (Stdio::null(), Stdio::null()),
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(errors);
        apart_from_terminal(&mut command);

        // The child is let go: nobody waits for it.
        command.spawn().map(drop).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", program.display()))
        })
    }
}

/// Is a program of the operating system started by gloss.
pub struct OsTalk {
    /// Is the program.
    child: Child,
    /// Is its stdin; closed, it tells the program to end.
    input: Option<ChildStdin>,
    /// Is where the lines of its stdout come; closed when the stdout is.
    lines: Receiver<String>,
    /// Is where the last lines of its stderr come, once the stderr is closed.
    complaint: Receiver<String>,
}

impl Talk for OsTalk {
    fn say(&mut self, line: &str) -> io::Result<()> {
        let Some(input) = self.input.as_mut() else {
            return Ok(());
        };
        input.write_all(format!("{line}\n").as_bytes())?;

        input.flush()
    }

    fn hear(&mut self, wait: Duration) -> Heard {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Heard::Line(line),
            Err(RecvTimeoutError::Timeout) => Heard::Nothing,
            // The two streams close one after another, so the last words may be on their way.
            Err(RecvTimeoutError::Disconnected) => Heard::Ended(
                self.complaint
                    .recv_timeout(Duration::from_millis(500))
                    .unwrap_or_default(),
            ),
        }
    }
}

impl Drop for OsTalk {
    fn drop(&mut self) {
        // A program that is asked to end ends its own programs too; a killed one leaves them.
        drop(self.input.take());
        let until = Instant::now() + LEAVE;
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }

        // There is nobody to tell about an error here.
        #[cfg(windows)]
        kill_started_by(&self.child);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Kills `child` with every program it started: the `cmd` npm makes starts Node.js, which would
/// outlive it.
#[cfg(windows)]
fn kill_started_by(child: &Child) {
    let _ = Command::new(located(OsStr::new("taskkill")))
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .stdin(Stdio::null())
        .output();
}

/// Makes `command` start its program in a session of its own: without a terminal to control it,
/// neither Ctrl-C nor the hangup of a closed terminal reaches it. A group of its own would keep
/// it from Ctrl-C only.
#[cfg(unix)]
fn apart_from_terminal(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    // SAFETY: between fork and exec the closure only calls `setsid`, which is async-signal-safe
    // and takes no lock.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Makes `command` start its program with a console of its own that has no window: neither
/// Ctrl-C nor the closing of the console of gloss reaches it, and the console programs it starts
/// (the agent by `.cmd`, git) take that same hidden console. Without a console, each of them
/// would open a window of its own.
#[cfg(windows)]
fn apart_from_terminal(command: &mut Command) {
    use std::os::windows::process::CommandExt;

    /// Is `CREATE_NO_WINDOW` of the Windows API.
    const NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(NO_WINDOW);
}

/// Calls `take` with each line of `stream`, without its end, until the stream closes or `take`
/// returns `false`.
fn each_line(stream: impl Read, mut take: impl FnMut(String) -> bool) {
    let mut stream = BufReader::new(stream);
    let mut line = Vec::new();
    while stream
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        let text = String::from_utf8_lossy(&line);
        if !take(text.trim_end_matches(['\r', '\n']).to_owned()) {
            return;
        }
        line.clear();
    }
}

/// Returns where the program `name` the person installed is: the system looks it up in `PATH`.
#[cfg(unix)]
fn installed(name: &str) -> PathBuf {
    PathBuf::from(name)
}

/// Returns where the program `name` the person installed is: in `PATH`, as an `exe` or as the
/// `cmd` npm makes, which the system does not look for by itself.
#[cfg(windows)]
fn installed(name: &str) -> PathBuf {
    let path = env::var_os("PATH").unwrap_or_default();

    env::split_paths(&path)
        .flat_map(|dir| ["exe", "cmd"].map(|extension| dir.join(format!("{name}.{extension}"))))
        .find(|program| program.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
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

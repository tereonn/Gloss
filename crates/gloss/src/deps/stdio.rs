//! The standard streams of the process: the hook's input, the output and the errors.

use std::io::{self, IsTerminal, Read, Write};

/// Is the standard streams as the rest of gloss sees them.
pub trait Stdio {
    /// Returns everything on stdin: the hook's input from the agent. Nothing when stdin is a
    /// terminal: then no agent sent anything.
    fn read_input(&self) -> io::Result<Vec<u8>>;

    /// Writes `text` to stdout as it is.
    fn out(&self, text: &str) -> io::Result<()>;

    /// Writes `text` to stderr as it is.
    fn err(&self, text: &str) -> io::Result<()>;
}

/// Is the standard streams of the process.
pub struct OsStdio;

impl Stdio for OsStdio {
    fn read_input(&self) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let stdin = io::stdin();

        if !stdin.is_terminal() {
            stdin.lock().read_to_end(&mut bytes)?;
        }

        Ok(bytes)
    }

    fn out(&self, text: &str) -> io::Result<()> {
        let mut stdout = io::stdout();
        stdout.write_all(text.as_bytes())?;
        stdout.flush()
    }

    fn err(&self, text: &str) -> io::Result<()> {
        io::stderr().write_all(text.as_bytes())
    }
}

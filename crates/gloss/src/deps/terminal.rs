//! The details of talking to the person in the terminal.

use std::io::{self, BufRead, IsTerminal, Write};

/// Is the terminal as the rest of gloss sees it.
pub trait Terminal {
    /// Returns whether a person is there to answer questions.
    fn is_interactive(&self) -> bool;

    /// Prints `question` and returns the line typed in answer, without the line break; `None`
    /// when the input ended.
    fn ask(&self, question: &str) -> io::Result<Option<String>>;

    /// Prints `question` and returns whether the person answered yes: `y` or `yes` in any case.
    /// The end of the input is no.
    fn confirm(&self, question: &str) -> io::Result<bool> {
        let answer = self.ask(question)?.unwrap_or_default();

        Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
    }
}

/// Is the terminal of the process: questions to stdout, answers from stdin.
pub struct StdTerminal;

impl Terminal for StdTerminal {
    fn is_interactive(&self) -> bool {
        io::stdin().is_terminal()
    }

    fn ask(&self, question: &str) -> io::Result<Option<String>> {
        let mut stdout = io::stdout();
        write!(stdout, "{question}")?;
        stdout.flush()?;

        let mut answer = String::new();
        if io::stdin().lock().read_line(&mut answer)? == 0 {
            return Ok(None);
        }

        Ok(Some(answer.trim_end_matches(['\r', '\n']).to_owned()))
    }
}

//! The details of talking to the person in the terminal.

use std::io::{self, BufRead, IsTerminal, Write};

use ratatui::crossterm::terminal;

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

    /// Shows `line` in place of the one this method showed before: what is going on now. An
    /// empty one leaves nothing of it. Where no person sees it, nothing is shown, and a failure
    /// to show it is not reported: the work goes on.
    fn show_passing(&self, line: &str);
}

/// Is how many columns a terminal has when it does not tell.
const COLUMNS: u16 = 80;

/// Is the terminal of the process: questions to stdout, answers from stdin, the passing line
/// to stderr, so that it never gets into the output.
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

    fn show_passing(&self, line: &str) {
        let mut stderr = io::stderr();
        if !stderr.is_terminal() {
            return;
        }

        // Spaces to the end of the row wipe the line before; a control sequence for that would
        // be printed as it is in an old Windows console. The last column stays free: a row
        // filled to it goes on to the next one.
        let columns = terminal::size().map_or(COLUMNS, |(columns, _)| columns);
        let width = usize::from(columns.saturating_sub(1));
        // In one piece: stderr has no buffer, and would be written to at every space.
        let _ = stderr.write_all(format!("\r{line:<width$.width$}\r").as_bytes());
    }
}

//! How the keys of the terminal are waited for, telling a closed terminal.
//!
//! crossterm 0.29 cannot tell it on Unix: a closed terminal is always ready to read and gives
//! nothing, and crossterm reads it again without end, at a whole core. So on Unix the terminal
//! is watched here, with `poll`, and crossterm reads only when it is not closed. A closed
//! terminal usually ends gloss with its `SIGHUP`; this is for a gloss that does not heed it, as
//! under `nohup`.

use std::io;
use std::time::Duration;

use ratatui::crossterm::event;

/// Is the terminal crossterm reads the keys from, watched for being closed.
pub struct Input {
    /// Is that terminal; `None` where it is not watched: off Unix, or when it cannot be opened.
    #[cfg(unix)]
    tty: Option<unix::Tty>,
}

impl Input {
    /// Takes the terminal crossterm reads: stdin when it is a terminal, `/dev/tty` otherwise.
    pub fn open() -> Input {
        Input {
            #[cfg(unix)]
            tty: unix::Tty::open(),
        }
    }

    /// Waits up to `wait` for an event of crossterm; returns whether one came.
    ///
    /// # Errors
    ///
    /// Returns the error of crossterm, or [`crate::text::terminal_closed`] when the terminal
    /// was closed.
    pub fn poll(&self, wait: Duration) -> io::Result<bool> {
        #[cfg(unix)]
        if let Some(tty) = &self.tty {
            return tty.poll(wait);
        }

        event::poll(wait)
    }

    /// Returns whether the terminal is closed now; `false` where it is not watched.
    pub fn closed(&self) -> bool {
        #[cfg(unix)]
        if let Some(tty) = &self.tty {
            return tty.closed();
        }

        false
    }
}

#[cfg(unix)]
mod unix {
    use std::fs::File;
    use std::io::{self, IsTerminal};
    use std::os::fd::{AsFd, BorrowedFd};
    use std::time::Duration;

    use ratatui::crossterm::event;
    use rustix::event::{PollFd, PollFlags, Timespec};

    use crate::text;

    /// Is what `poll` says of the terminal.
    enum State {
        /// Is something to read.
        Ready,
        /// Is nothing to read within the wait.
        Quiet,
        /// Is the terminal closed.
        Closed,
        /// Is a terminal `poll` cannot watch, as `/dev/tty` on macOS.
        Unwatched,
    }

    /// Is the terminal crossterm reads the keys from.
    pub enum Tty {
        /// Is stdin, a terminal.
        Stdin(io::Stdin),
        /// Is `/dev/tty`, when stdin is not a terminal.
        Device(File),
    }

    impl Tty {
        /// Takes stdin when it is a terminal, `/dev/tty` otherwise, as crossterm does; `None`
        /// when `/dev/tty` cannot be opened.
        pub fn open() -> Option<Tty> {
            let stdin = io::stdin();
            if stdin.is_terminal() {
                return Some(Tty::Stdin(stdin));
            }

            File::open("/dev/tty").ok().map(Tty::Device)
        }

        /// Waits up to `wait` for an event of crossterm; returns whether one came. crossterm is
        /// asked only when the terminal is not closed, and with no wait of its own.
        pub fn poll(&self, wait: Duration) -> io::Result<bool> {
            // Events crossterm has read already wait in it, not in the terminal.
            match self.state(Duration::ZERO)? {
                State::Closed => return Err(closed()),
                State::Unwatched => return event::poll(wait),
                State::Ready | State::Quiet => {}
            }
            if event::poll(Duration::ZERO)? {
                return Ok(true);
            }

            match self.state(wait)? {
                State::Closed => Err(closed()),
                State::Unwatched => event::poll(wait),
                State::Ready => event::poll(Duration::ZERO),
                State::Quiet => Ok(false),
            }
        }

        /// Returns whether the terminal is closed now; an error of `poll` is taken for open.
        pub fn closed(&self) -> bool {
            matches!(self.state(Duration::ZERO), Ok(State::Closed))
        }

        /// Waits up to `wait` for the terminal to have something to read or to be closed.
        fn state(&self, wait: Duration) -> io::Result<State> {
            let timeout = Timespec::try_from(wait).map_err(io::Error::other)?;
            let mut fds = [PollFd::new(self, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&timeout)) {
                Ok(_) => {}
                // A signal: the resize of the window is one, and crossterm turns it into an event.
                Err(rustix::io::Errno::INTR) => return Ok(State::Ready),
                Err(error) => return Err(error.into()),
            }

            let revents = fds[0].revents();
            Ok(if revents.contains(PollFlags::NVAL) {
                State::Unwatched
            } else if revents.intersects(PollFlags::HUP | PollFlags::ERR) {
                State::Closed
            } else if revents.contains(PollFlags::IN) {
                State::Ready
            } else {
                State::Quiet
            })
        }
    }

    impl AsFd for Tty {
        fn as_fd(&self) -> BorrowedFd<'_> {
            match self {
                Tty::Stdin(stdin) => stdin.as_fd(),
                Tty::Device(file) => file.as_fd(),
            }
        }
    }

    /// Returns the error of a closed terminal.
    fn closed() -> io::Error {
        io::Error::new(io::ErrorKind::BrokenPipe, text::terminal_closed())
    }
}

//! The agent gloss starts itself to answer the dialogs: one conversation for a session, gone on
//! with from one send to the next and from one run of gloss to the next; what of it the
//! reviewer has to know.

use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::acp::{Conversation, Event, Permission, StartError};
use crate::deps::programs::Programs;
use crate::deps::storage::{DialogId, SessionId, Storage};
use crate::project::Project;
use crate::text::to_agent;

/// Is how long the agent gets to stop its turn when the reviewer leaves.
const LEAVE: Duration = Duration::from_secs(3);

/// Is what the agent gloss started is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// Is nothing.
    Nothing,
    /// Is answering the dialogs, or starting to.
    Working,
    /// Is stopping, as the reviewer asked.
    Stopping,
}

/// Is how a turn of the agent ended.
pub enum Ended {
    /// Is by the agent itself, with the last it said.
    Finished(String),
    /// Is as the reviewer asked.
    Stopped,
    /// Is with the agent failing; the words are its own.
    Lost(String),
}

/// Is the agent gloss starts itself.
pub struct Service<P: Programs> {
    /// Is the programs of the system.
    programs: P,
    /// Is the conversation, with the session it is of; `None` before the first send and after
    /// the conversation broke off.
    conversation: Option<(SessionId, Conversation<P::Talk>)>,
    /// Is what the agent is doing.
    doing: Doing,
    /// Is whether a turn of the agent started and its iteration is not known to be closed.
    began: bool,
    /// Is when the iteration of that turn was opened, once it was seen open. It is told from
    /// others by that: the id of a deleted iteration is given to the next one.
    opened_ns: Option<i128>,
    /// Is the questions of the agent whether it may do something, oldest first.
    asks: VecDeque<Permission>,
    /// Is the id the agent gave its conversation, with the session to keep it in, until it is
    /// written there.
    unwritten: Option<(SessionId, String)>,
    /// Is how the turn of the agent ended, until [`Service::look`] has told it.
    ended: Option<Ended>,
}

impl<P: Programs> Service<P> {
    /// Returns the agent, not started yet.
    pub fn new(programs: P) -> Service<P> {
        Service {
            programs,
            conversation: None,
            doing: Doing::Nothing,
            began: false,
            opened_ns: None,
            asks: VecDeque::new(),
            unwritten: None,
            ended: None,
        }
    }

    /// Returns what the agent is doing.
    pub fn doing(&self) -> Doing {
        self.doing
    }

    /// Returns when the iteration of the last turn, which is over, was opened, if it may still
    /// be open: an interrupted agent does not close it. An agent that never got to its turn has
    /// none, and the open one is then of somebody else.
    pub fn unclosed(&self) -> Option<i128> {
        self.opened_ns.filter(|_| self.doing == Doing::Nothing)
    }

    /// Notes that the iteration of the last turn is closed.
    pub fn closed(&mut self) {
        self.began = false;
        self.opened_ns = None;
    }

    /// Returns the question of the agent that waits for the reviewer.
    pub fn ask(&self) -> Option<&Permission> {
        self.asks.front()
    }

    /// Sends `dialogs` of the active session of `project` to the agent, in the conversation of
    /// that session; the agent is started when it is not running. It is done between the turns
    /// of the agent only.
    ///
    /// # Errors
    ///
    /// Returns [`StartError`] when the agent did not start, or the error of the database.
    pub fn send(
        &mut self,
        storage: &impl Storage,
        project: &Project,
        dialogs: &[DialogId],
    ) -> Result<(), StartError> {
        let database = project.database();
        let session = storage
            .active_session(&database)?
            .ok_or_else(|| io::Error::other("there is no active session"))?;

        let open = self.conversation.take().filter(|(of, _)| *of == session.id);
        let mut conversation = if let Some((_, conversation)) = open {
            conversation
        } else {
            let agent = storage
                .agents(&database)?
                .into_iter()
                .next()
                .ok_or_else(|| io::Error::other("no agent is connected"))?;
            Conversation::start(&self.programs, agent, project.root(), session.conversation)?
        };
        conversation.say(to_agent::answer_dialogs(dialogs));
        self.conversation = Some((session.id, conversation));
        self.doing = Doing::Working;
        self.closed();

        Ok(())
    }

    /// Takes what happened in the conversation since the last call, waiting for the first of it
    /// up to `wait`; returns how the turn of the agent ended, when it did. The id of the
    /// conversation is kept in its session in the database at `database`.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; nothing is lost then: the next call goes on from what
    /// was not written.
    pub fn look(
        &mut self,
        storage: &impl Storage,
        database: &Path,
        wait: Duration,
    ) -> io::Result<Option<Ended>> {
        self.write_conversation(storage, database)?;
        if self.ended.is_none() {
            self.hear(storage, database, wait)?;
        }
        self.note_iteration(storage, database)?;

        Ok(self.ended.take())
    }

    /// Keeps the id of the conversation in its session, if it is not there yet.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn write_conversation(&mut self, storage: &impl Storage, database: &Path) -> io::Result<()> {
        if let Some((session, id)) = &self.unwritten {
            storage.set_conversation(database, *session, id)?;
            self.unwritten = None;
        }

        Ok(())
    }

    /// Takes what happened in the conversation, up to the end of the turn.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn hear(&mut self, storage: &impl Storage, database: &Path, wait: Duration) -> io::Result<()> {
        while let Some((session, conversation)) = self.conversation.as_mut() {
            let ended = match conversation.next(wait) {
                None => {
                    self.asks.retain(|ask| conversation.waits(ask));
                    return Ok(());
                }
                Some(Event::Opened(id)) => {
                    self.unwritten = Some((*session, id));
                    self.write_conversation(storage, database)?;
                    continue;
                }
                Some(Event::Began) => {
                    self.began = true;
                    continue;
                }
                Some(Event::Asks(permission)) => {
                    self.asks.push_back(permission);
                    continue;
                }
                Some(Event::Finished(said)) => Ended::Finished(said),
                Some(Event::Stopped) => Ended::Stopped,
                Some(Event::Lost(why)) => {
                    self.conversation = None;
                    Ended::Lost(why)
                }
            };

            // An agent that broke off between its turns is started anew by the next send: there
            // is nothing to tell.
            let worked = self.doing != Doing::Nothing;
            self.rest();
            if worked {
                self.ended = Some(ended);
                return Ok(());
            }
        }

        Ok(())
    }

    /// Answers the question of the agent that waits with its choice of the index `choice`.
    pub fn answer(&mut self, choice: usize) {
        if let (Some(permission), Some((_, conversation))) =
            (self.asks.pop_front(), self.conversation.as_mut())
        {
            conversation.answer(&permission, choice);
        }
    }

    /// Asks the agent to stop its turn; [`Service::look`] tells when it did. Asked once more,
    /// ends the agent itself, and the turn is over at once.
    pub fn stop(&mut self) {
        match (self.doing, self.conversation.as_mut()) {
            (Doing::Nothing, _) | (_, None) => {}
            (Doing::Working, Some((_, conversation))) => {
                conversation.stop();
                self.asks.clear();
                self.doing = Doing::Stopping;
            }
            (Doing::Stopping, Some(_)) => {
                self.conversation = None;
                self.rest();
            }
        }
    }

    /// Ends the agent; one in its turn is stopped first.
    ///
    /// # Errors
    ///
    /// Returns the error of the database; the agent has ended then too.
    pub fn leave(&mut self, storage: &impl Storage, database: &Path) -> io::Result<()> {
        if self.doing == Doing::Working {
            self.stop();
        }
        let until = Instant::now() + LEAVE;
        let mut looked = Ok(());
        while looked.is_ok() && self.doing != Doing::Nothing && Instant::now() < until {
            looked = self
                .look(storage, database, Duration::from_millis(100))
                .map(drop);
        }
        self.conversation = None;
        self.rest();

        looked.and(self.note_iteration(storage, database))
    }

    /// Notes which iteration the turn of the agent is in, as soon as it is open. Once the agent
    /// has closed it, another one may be opened by somebody else, so it is not looked for again.
    ///
    /// # Errors
    ///
    /// Returns the error of the database.
    fn note_iteration(&mut self, storage: &impl Storage, database: &Path) -> io::Result<()> {
        if self.began && self.opened_ns.is_none() {
            let open = storage.open_iteration(database)?;
            self.opened_ns = open.map(|iteration| iteration.opened_ns);
            // A turn that is over without one leaves nothing to close.
            self.began = self.opened_ns.is_some() || self.doing != Doing::Nothing;
        }

        Ok(())
    }

    /// Notes that the agent is not in its turn any more.
    fn rest(&mut self) {
        self.doing = Doing::Nothing;
        self.asks.clear();
    }
}

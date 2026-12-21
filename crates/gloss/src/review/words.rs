//! What the review screen says in words: what matters most now, what the agent is doing, and how
//! the things on the screen are named.
//!
//! No key is named here, and nothing is cut or wrapped: those are the business of whoever draws
//! the words.

use super::edits::EditKey;
use super::placed::{Origin, Placed};
use super::screen::{AgentButton, Panel, Question, Screen, View};
use super::service::Doing;
use crate::carry::Change;
use crate::deps::storage::{
    About, Author, ClosedIteration, DiffOf, IterationId, Message, Session, Span, Stop, Tour,
};
use crate::path::RelPath;
use crate::record;
use crate::target::Target;
use crate::text;

/// Is what an empty list of iterations says.
pub const NO_ITERATIONS: &str = "no iterations yet";

/// Is what an empty list of dialogs says.
pub const NO_MESSAGES: &str = "no messages yet";

/// Is what an empty list of tours says.
pub const NO_TOURS: &str = "no tours yet";

/// Is what an edit the agent did not answer says in the window of its dialog.
pub const UNANSWERED: &str = "Agent took it and did not answer";

/// Is what a dialog the agent holds says of it.
pub const AGENT_ON_DIALOG: &str = "the agent is on this dialog";

/// Is how an iteration that is not listed is named.
const ANOTHER_ITERATION: &str = "another iteration";

/// Is what to tell the reviewer below the columns.
pub enum Status<'a> {
    /// Is the question that stands, with its words.
    Question(Question, String),
    /// Is the notice they have not put away.
    Notice(&'a str),
    /// Is what there is to know otherwise, in this order.
    Parts(Vec<Part>),
}

/// Is one of the things to know.
pub struct Part {
    /// Is what it is about.
    pub kind: PartKind,
    /// Is its words.
    pub words: String,
}

/// Is what a [`Part`] is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// Is the agent gloss started asking something.
    Asks,
    /// Is the dialogs that wait for the agent.
    Waiting,
    /// Is the tours the reviewer has not opened.
    NewTours,
    /// Is how much the history holds.
    Footprint,
    /// Is a later version of gloss.
    Later,
}

/// Is the words of a row of the shown edits of a dialog.
pub struct EditWords {
    /// Is which row it is.
    pub key: EditKey,
    /// Is what the origin or an edit opens with; `None` for the files of an edit after its
    /// first one.
    pub head: Option<EditHead>,
    /// Is the status and the path of the file, or that there is none.
    pub file: String,
    /// Is whether there is a file.
    pub changed: bool,
    /// Is the messages of the reviewer about the file, oldest first.
    pub replies: Vec<String>,
}

/// Is what the origin or an edit opens with.
pub struct EditHead {
    /// Is the iterations it is in; `None` when they are not shown.
    pub span: Option<String>,
    /// Is who spoke.
    pub said: Said,
    /// Is who spoke and the first line of what was said, or that there is no answer.
    pub words: String,
}

/// Is who spoke.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// Is the reviewer, who started the dialog.
    Reviewer,
    /// Is the agent, who answered.
    Agent,
    /// Is nobody: the edit has no answer.
    Nobody,
}

impl Screen {
    /// Returns what to tell the reviewer now: the question that stands, otherwise the notice
    /// they have not put away, otherwise whatever there is to know.
    pub fn status(&self) -> Status<'_> {
        let question = self
            .question()
            .and_then(|question| Some((question, self.question_words(question)?)));
        if let Some((question, words)) = question {
            return Status::Question(question, words);
        }
        if let Some(notice) = self.notice() {
            return Status::Notice(notice);
        }

        Status::Parts(self.parts())
    }

    /// Returns what there is to know when there is neither a question nor a notice; the window
    /// shows it next to the notice too.
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut add = |kind, words| parts.push(Part { kind, words });
        if self.permission().is_some() {
            let words = "The agent asks whether it may do something".to_owned();
            add(PartKind::Asks, words);
        } else if self.service() == Doing::Nothing && !self.waiting().is_empty() {
            add(PartKind::Waiting, text::dialogs_wait(self.waiting().len()));
        }
        let new = self.tours().unopened();
        if new > 0 {
            let tours = if new == 1 { "tour" } else { "tours" };
            add(PartKind::NewTours, format!("{new} new {tours}"));
        }
        if let Some(footprint) = self.footprint() {
            let words = format!(
                "{} files · {} ignored · db {}",
                text::grouped(footprint.tracked),
                text::grouped(footprint.ignored),
                text::bytes(footprint.bytes)
            );
            add(PartKind::Footprint, words);
        }
        if let Some(later) = self.later() {
            add(PartKind::Later, format!("{later} available"));
        }

        parts
    }

    /// Returns the words of `question`; `None` when what it is about is gone.
    pub fn question_words(&self, question: Question) -> Option<String> {
        Some(match question {
            Question::Leave(_) if self.service() == Doing::Nothing => {
                "Leave the review?".to_owned()
            }
            Question::Leave(_) => "Leave the review? The agent at work is stopped then.".to_owned(),
            Question::DeleteTour(tour) => {
                format!("Delete the tour \"{}\"?", self.tours().get(tour)?.question)
            }
            Question::StopAgent if self.service() == Doing::Stopping => {
                "The agent is stopping. End it without waiting?".to_owned()
            }
            Question::StopAgent => "Stop the agent?".to_owned(),
            Question::Abandon(_) => "An agent has not ended its turn.".to_owned(),
        })
    }

    /// Returns what the agent is doing: working, or on the dialog it took, and of the agent
    /// gloss started, that it starts, asks something or stops; `None` when no agent is in its
    /// turn. The words say no more than is known.
    pub fn agent_words(&self) -> Option<String> {
        Some(match (self.service(), self.taken()) {
            (Doing::Stopping, _) => "agent stopping".to_owned(),
            (Doing::Working, _) if self.permission().is_some() => "agent asks".to_owned(),
            (Doing::Working, _) if !self.working() => "agent starting".to_owned(),
            (Doing::Nothing, _) if !self.working() => return None,
            (_, Some(dialog)) => format!("agent on dialog {dialog}"),
            (_, None) => "agent working".to_owned(),
        })
    }

    /// Returns what the button of the agent does now, and the key `a`.
    pub fn agent_button(&self) -> AgentButton {
        if self.permission().is_some() {
            AgentButton::Answer
        } else if self.service() == Doing::Nothing {
            AgentButton::Send
        } else {
            AgentButton::Stop
        }
    }

    /// Returns how the reviewer sees `iteration`: its number, or a word when it is not shown.
    pub fn number_label(&self, iteration: IterationId) -> String {
        self.iterations().number(iteration).map_or_else(
            || ANOTHER_ITERATION.to_owned(),
            |number| format!("#{number}"),
        )
    }

    /// Returns how the reviewer sees `span`: `#N` for one iteration, `#A..#B` for a range;
    /// `None` when an end is not shown.
    pub fn span_label(&self, span: Span) -> Option<String> {
        let first = self.iterations().number(span.first)?;
        let last = self.iterations().number(span.last)?;

        Some(if first == last {
            format!("#{last}")
        } else {
            format!("#{first}..#{last}")
        })
    }

    /// Returns where a dialog of the diff of `span` is from, also when it is not shown.
    fn started_label(&self, span: Span) -> String {
        let from = self.span_label(span);

        format!("from {}", from.as_deref().unwrap_or(ANOTHER_ITERATION))
    }

    /// Returns how many of the files of `iteration` are reviewed, and how many there are.
    pub fn files_label(iteration: &ClosedIteration) -> String {
        let noun = if iteration.files == 1 {
            "file"
        } else {
            "files"
        };

        format!("{}/{} {noun}", iteration.reviewed, iteration.files)
    }

    /// Returns how the reviewer sees the session named `name`; the one without a name is the
    /// whole history.
    pub fn session_label(name: Option<&str>) -> &str {
        name.unwrap_or("all history")
    }

    /// Returns which iteration `session` is marked on; `None` when it is not shown.
    pub fn mark_label(&self, session: &Session) -> Option<String> {
        let number = self.iterations().number(session.mark)?;

        Some(format!("marked on #{number}"))
    }

    /// Returns what the right column shows: dialogs, the edits of one, tours, or one tour.
    pub fn panel_title(&self) -> String {
        match self.panel() {
            Panel::Dialogs if self.dialogs().show_closed() => "Messages (all)".to_owned(),
            Panel::Dialogs => "Messages (open)".to_owned(),
            Panel::Edits(edits) => format!("Edits of dialog {}", edits.dialog()),
            Panel::Tours(walk) if self.tours().entered(walk).is_some() => "Tour".to_owned(),
            Panel::Tours(_) => format!("Tours ({})", self.tours().list().len()),
        }
    }

    /// Returns the name of `author`.
    pub fn author_label(author: Author) -> &'static str {
        match author {
            Author::Reviewer => "Reviewer",
            Author::Agent => "Agent",
        }
    }

    /// Returns the first line of `message`, for a list.
    pub fn first_line(message: &Message) -> &str {
        message.text.lines().next().unwrap_or_default()
    }

    /// Returns `message` of `author` as a row of the edits names it: who wrote it and its first
    /// line.
    fn message_line(author: Author, message: &Message) -> String {
        let name = Screen::author_label(author);

        format!("{name}: {}", Screen::first_line(message))
    }

    /// Returns the words of every row of the shown edits of a dialog; none when they are not
    /// shown.
    pub fn edits_words(&self) -> Vec<EditWords> {
        let rows = self.edit_rows();

        rows.iter()
            .enumerate()
            .map(|(index, row)| {
                let edit = row.edit.map(|edit| edit.id);
                let opens = index == 0 || edit != rows[index - 1].edit.map(|edit| edit.id);
                let head = opens.then(|| {
                    let (said, words) = match (row.edit, row.message) {
                        (None, Some(message)) => (
                            Said::Reviewer,
                            Screen::message_line(Author::Reviewer, message),
                        ),
                        (Some(_), Some(message)) => {
                            (Said::Agent, Screen::message_line(Author::Agent, message))
                        }
                        (_, None) => (Said::Nobody, "no answer".to_owned()),
                    };
                    EditHead {
                        span: self.span_label(row.span),
                        said,
                        words,
                    }
                });
                let file = row.file.map_or_else(
                    || "no file changed".to_owned(),
                    |file| format!("{} {}", Screen::status_letter(file.status), file.path),
                );

                EditWords {
                    key: row.key.clone(),
                    head,
                    file,
                    changed: row.file.is_some(),
                    replies: row
                        .replies
                        .iter()
                        .map(|reply| Screen::message_line(Author::Reviewer, reply))
                        .collect(),
                }
            })
            .collect()
    }

    /// Returns what names the file `path` of an edit of the agent in `iteration`, or `lines` of
    /// its diff when there are any.
    pub fn edit_label(
        &self,
        iteration: IterationId,
        path: &RelPath,
        lines: Option<&Target>,
    ) -> String {
        let place = lines.map_or_else(|| path.to_string(), ToString::to_string);
        match self.iterations().number(iteration) {
            Some(number) => format!("on the edit in #{number}: {place}"),
            None => format!("on the edit of {place}"),
        }
    }

    /// Returns where the dialog `placed` is from and what happened to its lines since; `None`
    /// for one started on the diff it is shown on.
    pub fn origin_label(&self, placed: &Placed) -> Option<String> {
        let from = self.started_label(placed.dialog.data.span());

        match &placed.origin {
            Origin::Own => None,
            Origin::Range => Some(from),
            Origin::Carried(carried) => Some(match carried.change {
                Change::Rewritten => format!("{from}, rewritten"),
                Change::Removed => format!("{from}, removed"),
            }),
        }
    }

    /// Returns what `message` is about besides the lines of its dialog; `None` when it is about
    /// nothing else.
    pub fn about_label(&self, message: &Message) -> Option<String> {
        Some(match message.about.as_ref()? {
            About::Edit(edited) => {
                self.edit_label(edited.iteration, &edited.file.path, message.lines.as_ref())
            }
            About::Iteration(iteration) => {
                let number = self.number_label(*iteration);
                match &message.lines {
                    Some(lines) => format!("in {number}: {lines}"),
                    None => format!("in {number}"),
                }
            }
        })
    }

    /// Returns the letter of `status`, as git shows it where it can.
    pub fn status_letter(status: record::Status) -> char {
        match status {
            record::Status::Added => 'A',
            record::Status::Modified => 'M',
            record::Status::Deleted => 'D',
            record::Status::Ignored => 'I',
            record::Status::Unignored => 'U',
        }
    }

    /// Returns how many stops `tour` has: places, when their order says nothing.
    pub fn count_label(tour: &Tour) -> String {
        let count = tour.stops.len();
        let what = match (tour.list, count) {
            (true, 1) => "place",
            (true, _) => "places",
            (false, 1) => "stop",
            (false, _) => "stops",
        };

        format!("{count} {what}")
    }

    /// Returns where `stop` is: its file and lines.
    pub fn stop_label(stop: &Stop) -> String {
        match &stop.lines {
            Some(lines) if lines.start() == lines.end() => {
                format!("{}:{}", stop.file, lines.start())
            }
            Some(lines) => format!("{}:{}-{}", stop.file, lines.start(), lines.end()),
            None => stop.file.to_string(),
        }
    }

    /// Returns the file whose lines are shown and what is shown of it, in parentheses; without
    /// a file, the name of what there is none of.
    pub fn lines_title(&self) -> (Option<&RelPath>, String) {
        let view = match self.view() {
            View::Diff => "diff",
            View::File => "file",
        };

        let (title, empty) = match self.panel() {
            // The whole file at the end of the iteration of the tour.
            Panel::Tours(_) => {
                let title = self.selected_stop().map(|(tour, stop)| {
                    let at = self
                        .iterations()
                        .number(tour.iteration)
                        .map_or_else(String::new, |number| format!(" at #{number}"));
                    (&stop.file, format!("(file{at})"))
                });
                (title, "Tour")
            }
            // The selected edit alone, or the iteration the dialog was started in.
            Panel::Edits(_) => {
                let title = self.selected_edit().and_then(|row| {
                    let of = if row.edit.is_some() {
                        " of the edit"
                    } else {
                        ""
                    };
                    Some((&row.file?.path, format!("({view}{of})")))
                });
                (title, "Edit")
            }
            Panel::Dialogs => {
                let title = self.selected_file();
                (title.map(|file| (&file.path, format!("({view})"))), "Diff")
            }
        };

        match title {
            Some((path, what)) => (Some(path), what),
            None => (None, empty.to_owned()),
        }
    }

    /// Returns what the open window of a dialog is on; `None` when none is open.
    pub fn modal_title(&self) -> Option<String> {
        let modal = self.modal()?;
        let target = modal.target();

        Some(match (modal.dialog(), modal.about(), self.modal_about()) {
            (Some(_), Some(DiffOf::Edit(_)), Some(about)) => {
                let edit = self.edit_label(about.iteration, &about.file.path, modal.about_lines());
                format!("{target} · {edit}")
            }
            (Some(_), Some(DiffOf::Iteration(iteration)), _) => format!(
                "{target} in {} · dialog {}",
                self.number_label(iteration),
                self.started_label(modal.span())
            ),
            (Some(_), _, _) => target.to_string(),
            (None, _, _) => format!("new dialog on {target}"),
        })
    }

    /// Returns the question whether to delete a message that stands in the open window of a
    /// dialog; `None` without one.
    pub fn modal_question(&self) -> Option<&'static str> {
        // The first message goes with its dialog.
        Some(if self.modal()?.confirming()? {
            "Delete the message and its whole dialog?"
        } else {
            "Delete the message?"
        })
    }

    /// Returns what the field of the open window of a dialog is for; `None` when none is open.
    pub fn modal_field(&self) -> Option<&'static str> {
        Some(if self.modal()?.editing().is_some() {
            "Editing your message"
        } else {
            "Message"
        })
    }

    /// Returns that the agent holds the dialog of the open window; `None` when it does not.
    pub fn modal_agent(&self) -> Option<&'static str> {
        self.modal_taken().then_some(AGENT_ON_DIALOG)
    }

    /// Returns the question whether to delete a session that stands in the window of sessions;
    /// `None` without one.
    pub fn sessions_question(&self) -> Option<&'static str> {
        self.sessions()?
            .confirming()
            .then_some("Delete the session? Its mark only goes.")
    }
}

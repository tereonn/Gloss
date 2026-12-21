//! What the page is told: a picture of the review and the manager as data, and what the page tells
//! back, the actions of the person.
//!
//! Hides the format the page and Rust speak: JSON, numbers in place of the ids of the history,
//! places counted as JS counts them, and what was sent already. It decides nothing: the words and
//! what matters most come from the screens.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;

use std::time::SystemTime;

use gloss::deps::storage::{
    About, Author, DialogId, DialogState, IterationId, MessageId, SessionId, Span, Tour, TourId,
};
use gloss::diff::ShownLine;
use gloss::manager;
use gloss::manager::screen::{Button, Mark};
use gloss::path::RelPath;
use gloss::review;
use gloss::review::compose::Modal;
use gloss::review::edits::EditKey;
use gloss::review::placed::Placed;
use gloss::review::screen::{
    Action, AgentButton, Entry, Focus, HELP, HELP_NOTE, Here, Key, Panel, Place, Question, Thread,
    View as FileView, Why, Works,
};
use gloss::review::service::Doing;
use gloss::review::sessions;
use gloss::review::tours::Walk;
use gloss::review::words::{AGENT_ON_DIALOG, NO_ITERATIONS, NO_TOURS, PartKind, UNANSWERED};
use gloss::syntax::Kind as Code;
use gloss::target::Target;
use serde_json::{Map, Value, json};

/// Is what the list of dialogs says when there is none.
const NO_DIALOGS: &str =
    "No open dialogs here. Click a line number, Shift-click another, then Comment.";

/// Is what the help says of the mouse.
const MOUSE_HELP: &[(&str, &str)] = &[
    ("click a line number", "select the line"),
    ("Shift-click", "select lines up to here, in the code too"),
    (
        "drag over the line numbers",
        "select lines, past the edge they scroll",
    ),
    (
        "drag over the code",
        "select text to copy, only the code is copied",
    ),
    ("right click", "what can be done here"),
    ("Shift-click an iteration", "a range"),
    ("drag a column edge", "its width, double click — as it was"),
];

/// Is what the help says of the keys only the window has.
const WINDOW_HELP: &[(&str, &str)] = &[
    (
        "q",
        "leave the review; asked, y or q leaves, n, Esc or Enter stays",
    ),
    ("m", "files gloss follows"),
    ("⌘↩", "comment, reply, save"),
    (
        "Esc in a text",
        "fold it: a new message stays as a draft, an edit is dropped",
    ),
    ("↑ in an empty reply", "edit your last message"),
];

/// Is the sections of a picture, each with its name.
type Parts = Vec<(&'static str, Value)>;

/// Is something the page names by a number.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Thing {
    Iteration(IterationId),
    Dialog(DialogId),
    Message(MessageId),
    Session(SessionId),
    Tour(TourId),
    File(RelPath),
    Edit(EditKey),
    Question(Question),
    /// Is a draft: of a dialog or of a new one, on the iterations and lines of its window.
    Draft(Option<DialogId>, Span, Target),
}

/// Is the numbers given to things: one count from 1 for all of them. A number does not change and
/// is not given again.
#[derive(Default)]
struct Numbers {
    /// Is the last given one.
    last: u64,
    /// Is the number of each thing.
    given: HashMap<Thing, u64>,
    /// Is what each number is of.
    things: HashMap<u64, Thing>,
}

impl Numbers {
    /// Returns the number of `thing`, a new one when it has none.
    fn of(&mut self, thing: Thing) -> u64 {
        if let Some(number) = self.given.get(&thing) {
            return *number;
        }
        self.last += 1;
        self.given.insert(thing.clone(), self.last);
        self.things.insert(self.last, thing);

        self.last
    }
}

/// Is what the window shows now.
pub struct Shown<'a> {
    /// Is which of it is on top.
    pub view: Kind,
    /// Is where the project was looked for.
    pub folder: &'a Path,
    /// Is why no project is open.
    pub why: Option<&'a str>,
    /// Is the error that stands over everything.
    pub error: Option<&'a str>,
    /// Is the review, when a project is open.
    pub review: Option<&'a review::screen::Screen>,
    /// Is the manager while it is open.
    pub manager: Option<&'a manager::screen::Screen>,
    /// Is how many files are deleted from the history and how many there are, while it goes on.
    pub deleting: Option<(usize, usize)>,
}

/// Is what is on top in the window.
#[derive(Clone, Copy)]
pub enum Kind {
    /// Is the review.
    Review,
    /// Is the manager.
    Manager,
    /// Is that no project is open.
    Closed,
    /// Is looking for files.
    Looking,
    /// Is deleting from the history.
    Deleting,
    /// Is giving back the space of what was deleted.
    Shrinking,
    /// Is ending the work.
    Leaving,
}

impl Kind {
    /// Returns the word of the page for it.
    fn word(self) -> &'static str {
        match self {
            Kind::Review => "review",
            Kind::Manager => "manager",
            Kind::Closed => "closed",
            Kind::Looking => "looking",
            Kind::Deleting => "deleting",
            Kind::Shrinking => "shrinking",
            Kind::Leaving => "leaving",
        }
    }
}

/// Is what the page asks for.
pub enum Asked {
    /// Is what a pressed key means; `true` when it was pressed out of the input of a dialog.
    Key(Key, bool),
    /// Is an action in the review.
    Review(Action),
    /// Is an action in the manager.
    Manager(manager::screen::Action),
    /// Is opening the project in a folder.
    Open(String),
    /// Is trying again after an error.
    Retry,
    /// Is closing the window.
    Leave,
    /// Is opening the manager.
    OpenManager,
}

/// Is what the page was told and how it names things.
pub struct View {
    /// Is the numbers of the things the page was shown.
    numbers: Numbers,
    /// Is the sections as the page got them last.
    sent: HashMap<&'static str, Value>,
    /// Is the version of the lines the page has.
    sent_lines: Option<u64>,
    /// Is whether the page has the colours of each of those lines.
    sent_colours: Vec<bool>,
    /// Is the number of the action in the last picture.
    sent_done: Option<u64>,
}

impl View {
    /// Returns the view of a page that was told nothing: its first picture is a whole one.
    pub fn new() -> View {
        View {
            numbers: Numbers::default(),
            sent: HashMap::new(),
            sent_lines: None,
            sent_colours: Vec::new(),
            sent_done: None,
        }
    }

    /// Makes the next picture a whole one: the page is loaded anew and remembers nothing. The
    /// numbers stay.
    pub fn forget(&mut self) {
        self.sent.clear();
        self.sent_lines = None;
        self.sent_colours.clear();
        self.sent_done = None;
    }

    /// Returns the picture of what changed in `shown` since the last one, with `done`, the number
    /// of the last done action; `None` when nothing did, not even that number.
    pub fn describe(&mut self, shown: &Shown, done: u64) -> Option<Value> {
        let mut parts = vec![(
            "app",
            json!({
                "view": shown.view.word(),
                "folder": shown.folder.to_string_lossy(),
                "why": shown.why,
                "error": shown.error,
            }),
        )];
        if shown.deleting.is_some() && !self.sent.is_empty() {
            // Nothing else changes meanwhile, and the hooks of the agent wait for the database
            // this goes on in.
            parts.push(deleting_part(shown.deleting));
        } else {
            if let Some(screen) = shown.review {
                parts.extend(self.review(screen));
                parts.extend(self.lines(screen));
            }
            if let Some(screen) = shown.manager {
                parts.extend(manager_parts(screen, shown.deleting));
            }
        }

        let mut changed = Map::new();
        for (name, part) in parts {
            // These are sent as they come and are not kept: they are large, and the page adds them
            // up itself.
            if !matches!(name, "lines" | "colours") {
                if self.sent.get(name) == Some(&part) {
                    continue;
                }
                self.sent.insert(name, part.clone());
            }
            changed.insert(name.to_owned(), part);
        }
        if changed.is_empty() && self.sent_done == Some(done) {
            return None;
        }
        self.sent_done = Some(done);

        Some(with(json!({ "done": done }), "parts", changed))
    }

    /// Returns the sections of the review `screen`, but those of the lines of the file.
    fn review(&mut self, screen: &review::screen::Screen) -> Parts {
        vec![
            ("focus", json!(focus_word(screen.focus()))),
            ("iterations", self.iterations(screen)),
            ("files", self.files(screen)),
            ("tabs", tabs(screen)),
            ("right", self.right(screen)),
            ("edit", self.edit(screen)),
            ("threads", self.threads(screen)),
            ("drafts", self.drafts(screen)),
            ("window", self.window(screen)),
            ("field", field(screen)),
            ("status", self.status(screen)),
        ]
    }

    /// Returns the section of the iterations.
    fn iterations(&mut self, screen: &review::screen::Screen) -> Value {
        let iterations = screen.iterations();
        let rows: Vec<Value> = iterations
            .list()
            .iter()
            .map(|iteration| {
                json!({
                    "id": self.numbers.of(Thing::Iteration(iteration.id)),
                    "number": iteration.number,
                    "files": review::screen::Screen::files_label(iteration),
                    "reviewed": iteration.reviewed == iteration.files,
                    "open": iteration.open_dialogs,
                })
            })
            .collect();

        let section = json!({
            "session": review::screen::Screen::session_label(screen.session_name()),
            "agent": screen.agent_words(),
            "empty": NO_ITERATIONS,
            "selected": iterations.rows().as_ref().map(ends),
            "range": iterations.over_range(),
        });
        with(section, "rows", rows)
    }

    /// Returns the section of the files.
    fn files(&mut self, screen: &review::screen::Screen) -> Value {
        let selected = screen.selected_file().map(|file| &file.path);
        let rows: Vec<Value> = screen
            .files()
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let (dir, name) = file.path.dir_and_name();
                let count = screen.count(index);
                json!({
                    "id": self.numbers.of(Thing::File(file.path.clone())),
                    "letter": review::screen::Screen::status_letter(file.status),
                    "name": name,
                    "dir": dir,
                    "added": count.map(|count| count.added),
                    "removed": count.map(|count| count.removed),
                    "reviewed": screen.is_reviewed(&file.path),
                })
            })
            .collect();
        let position = screen
            .files()
            .iter()
            .position(|file| Some(&file.path) == selected);
        let iterations = screen.iterations();
        let iteration = iterations.selected().filter(|_| !iterations.over_range());

        let section = json!({
            "selected": position,
            "iteration": iteration.map(|one| self.numbers.of(Thing::Iteration(one.id))),
        });
        with(section, "rows", rows)
    }

    /// Returns the section of the right column: the dialogs, over the edits of a dialog too,
    /// where those stand as a bar above the lines; or the tours.
    fn right(&mut self, screen: &review::screen::Screen) -> Value {
        match screen.panel() {
            Panel::Dialogs | Panel::Edits(_) => self.dialogs(screen),
            Panel::Tours(walk) => self.tours(screen, walk),
        }
    }

    /// Returns the list of dialogs, with the drafts of new dialogs below it.
    fn dialogs(&mut self, screen: &review::screen::Screen) -> Value {
        let dialogs = screen.dialogs();
        let shown = screen.drafts();
        let rows: Vec<Value> = dialogs
            .list()
            .into_iter()
            .map(|placed: &Placed| {
                let Placed { dialog, target, .. } = placed;
                let id = dialog.data.id;
                json!({
                    "id": self.numbers.of(Thing::Dialog(id)),
                    "open": dialog.data.state == DialogState::Open,
                    "place": target.to_string(),
                    "messages": dialog.messages.len(),
                    "from": screen.origin_label(placed),
                    "first": dialog.messages.first().map(review::screen::Screen::first_line),
                    "draft": shown.iter().any(|(draft, _)| draft.dialog() == Some(id)),
                    "waits": screen.waiting().contains(&id),
                    "edits": dialog.edits().next().is_some(),
                })
            })
            .collect();
        let drafts: Vec<Value> = shown
            .iter()
            .filter(|(draft, _)| draft.dialog().is_none())
            .map(|(draft, _)| {
                json!({
                    "id": self.numbers.of(draft_thing(draft)),
                    "place": draft.target().to_string(),
                    "first": draft.text().lines().next().unwrap_or(""),
                })
            })
            .collect();

        let section = json!({
            "kind": "dialogs",
            "closed": dialogs.show_closed(),
            "drafts": drafts,
            "empty": NO_DIALOGS,
            "selected": dialogs.selected_row(),
        });
        with(section, "rows", rows)
    }

    /// Returns the bar of the edits of a dialog above the lines, while they are shown; null
    /// otherwise.
    fn edit(&mut self, screen: &review::screen::Screen) -> Value {
        let Panel::Edits(edits) = screen.panel() else {
            return Value::Null;
        };
        let place = screen
            .dialogs()
            .get(edits.dialog())
            .map_or_else(String::new, |placed| placed.target.to_string());
        let selected = screen.selected_edit();
        let title = match selected.as_ref().and_then(|row| row.edit) {
            Some(edit) => format!(
                "The agent’s edit in {} for dialog {place} · only this edit",
                screen.number_label(edit.iteration)
            ),
            None => format!("The agent’s edits for dialog {place}"),
        };
        let selected = selected.map(|row| row.key);
        let shown = screen.edits_words();
        let several = shown
            .iter()
            .skip(1)
            .filter(|row| row.head.is_some())
            .count()
            > 1;
        let position = shown
            .iter()
            .position(|row| Some(&row.key) == selected.as_ref());
        let mut span = None;
        let rows: Vec<Value> = shown
            .into_iter()
            .map(|row| {
                if let Some(head) = &row.head {
                    span.clone_from(&head.span);
                }
                let file = match &row.key {
                    EditKey::Origin => "Dialog’s place".to_owned(),
                    EditKey::Edit(_, Some(path)) => path.dir_and_name().1.to_owned(),
                    EditKey::Edit(_, None) => row.file.clone(),
                };
                let file = match (&span, several, &row.key) {
                    (Some(span), true, EditKey::Edit(..)) => format!("{span} {file}"),
                    _ => file,
                };
                json!({ "id": self.numbers.of(Thing::Edit(row.key)), "file": file })
            })
            .collect();

        let section = json!({
            "title": title,
            "back": screen.span_label(edits.span()).map(|span| format!("Back to {span}")),
            "selected": position,
        });
        with(section, "rows", rows)
    }

    /// Returns the threads of the dialogs of the shown file, to be drawn under their lines.
    fn threads(&mut self, screen: &review::screen::Screen) -> Value {
        let over_edits = matches!(screen.panel(), Panel::Edits(_));
        let threads: Vec<Value> = screen
            .threads()
            .into_iter()
            .filter_map(|thread| {
                let outdated = thread.lines.is_none() && thread.placed.is_removed();
                // Without lines it has no place but the start of the file.
                (thread.lines.is_some() || outdated || over_edits)
                    .then(|| self.thread(screen, &thread, outdated))
            })
            .collect();

        Value::Array(threads)
    }

    /// Returns `thread`, `outdated` when its dialog was carried here with its lines removed.
    fn thread(
        &mut self,
        screen: &review::screen::Screen,
        thread: &Thread<'_>,
        outdated: bool,
    ) -> Value {
        let dialog = &thread.placed.dialog;
        let open = dialog.data.state == DialogState::Open;
        let state = if thread.taken {
            Some(AGENT_ON_DIALOG)
        } else if thread.waiting {
            Some("waits for the agent")
        } else if !open {
            Some("closed")
        } else {
            None
        };
        let editing = screen.modal().and_then(Modal::editing);
        let feed: Vec<Value> = thread
            .feed
            .iter()
            .map(|entry| match entry {
                Entry::Message(message) if message.author == Author::Agent => {
                    let edit = thread
                        .edits
                        .iter()
                        .find(|edit| edit.answer == Some(message.id));
                    json!({
                        "id": self.numbers.of(Thing::Message(message.id)),
                        "who": review::screen::Screen::author_label(message.author),
                        "text": message.text,
                        "edited": edit.map(|edit| {
                            format!("Edited in {}:", screen.number_label(edit.iteration))
                        }),
                        "files": edit.map_or_else(Vec::new, |edit| self.edit_files(&edit.files)),
                    })
                }
                Entry::Message(message) => json!({
                    "id": self.numbers.of(Thing::Message(message.id)),
                    "who": review::screen::Screen::author_label(message.author),
                    "text": message.text,
                    // The lines are those of the thread: the window says only the iteration.
                    "about": match &message.about {
                        Some(About::Iteration(iteration)) => {
                            Some(format!("on {}", screen.number_label(*iteration)))
                        }
                        _ => screen.about_label(message),
                    },
                    "editable": thread.editable.contains(&message.id),
                    "editing": editing == Some(message.id),
                }),
                Entry::Unanswered(unanswered) => {
                    let edit = thread.edits.iter().find(|edit| {
                        edit.answer.is_none() && edit.iteration == unanswered.iteration
                    });
                    let files = edit.map_or_else(Vec::new, |edit| self.edit_files(&edit.files));
                    json!({ "unanswered": UNANSWERED, "files": files })
                }
            })
            .collect();

        let section = json!({
            "dialog": self.numbers.of(Thing::Dialog(dialog.data.id)),
            "lines": thread.lines.as_ref().map(ends),
            "place": thread.placed.target.to_string(),
            "from": screen.origin_label(thread.placed),
            "state": state,
            "open": open,
            "outdated": outdated,
        });
        with(section, "feed", feed)
    }

    /// Returns the files of an edit as rows of the edits of a dialog, by their numbers.
    fn edit_files(&mut self, files: &[EditKey]) -> Vec<Value> {
        files
            .iter()
            .map(|key| {
                let name = match key {
                    EditKey::Edit(_, Some(path)) => path.dir_and_name().1.to_owned(),
                    EditKey::Edit(_, None) | EditKey::Origin => String::new(),
                };
                json!({ "id": self.numbers.of(Thing::Edit(key.clone())), "name": name })
            })
            .collect()
    }

    /// Returns the drafts of the selected iterations: whose they are and, for a new dialog on
    /// the shown file, its lines.
    fn drafts(&mut self, screen: &review::screen::Screen) -> Value {
        let drafts: Vec<Value> = screen
            .drafts()
            .into_iter()
            .map(|(draft, lines)| {
                json!({
                    "id": self.numbers.of(draft_thing(draft)),
                    "dialog": draft.dialog().map(|dialog| self.numbers.of(Thing::Dialog(dialog))),
                    "lines": lines.as_ref().map(ends),
                })
            })
            .collect();

        Value::Array(drafts)
    }

    /// Returns the tours as `walk` goes through them: the list of them, or the tour it is in.
    fn tours(&mut self, screen: &review::screen::Screen, walk: &Walk) -> Value {
        let tours = screen.tours();
        let number = |tour: &Tour| {
            let number = screen.iterations().number(tour.iteration);
            number.map(|number| format!("#{number}"))
        };
        if let Some(tour) = tours.entered(walk) {
            let rows: Vec<Value> = tour
                .stops
                .iter()
                .map(|stop| {
                    json!({
                        "place": review::screen::Screen::stop_label(stop),
                        "note": stop.note,
                    })
                })
                .collect();

            let section = json!({
                "kind": "tour",
                "tour": self.numbers.of(Thing::Tour(tour.id)),
                "new": !tour.opened,
                "number": number(tour),
                "question": tour.question,
                "ordered": !tour.list,
                "selected": tours.stop_index(walk),
            });
            return with(section, "rows", rows);
        }

        let rows: Vec<Value> = tours
            .list()
            .iter()
            .map(|tour| {
                json!({
                    "id": self.numbers.of(Thing::Tour(tour.id)),
                    "new": !tour.opened,
                    "number": number(tour),
                    "question": tour.question,
                    "count": review::screen::Screen::count_label(tour),
                })
            })
            .collect();

        let section = json!({
            "kind": "tours",
            "empty": NO_TOURS,
            "selected": tours.tour_row(walk),
        });
        with(section, "rows", rows)
    }

    /// Returns the window over the columns; null when there is none.
    fn window(&mut self, screen: &review::screen::Screen) -> Value {
        // The question of the agent and the help stand by their buttons over the input of a
        // dialog, which stays: it comes with them, as `under`.
        let under = match screen.modal() {
            Some(modal) => self.dialog_window(screen, modal),
            None => Value::Null,
        };
        let over = self.window_over(screen);
        match (over, under) {
            (Value::Null, under) => under,
            (over, under) => with(over, "under", under),
        }
    }

    /// Returns the `window` that is not the input of a dialog: the sessions, the question of
    /// the agent or the help; null when there is none.
    fn window_over(&mut self, screen: &review::screen::Screen) -> Value {
        if let Some(window) = screen.sessions() {
            return self.sessions_window(screen, window);
        }
        if let Some((permission, selected)) = screen.choosing() {
            let choices: Vec<&str> = permission
                .choices
                .iter()
                .map(|choice| choice.name.as_str())
                .collect();
            return json!({
                "kind": "permission",
                "title": permission.title,
                "asked": screen.asked(),
                "details": permission.details,
                "choices": choices,
                "selected": selected,
            });
        }
        if screen.help() {
            return with(json!({ "kind": "help" }), "sections", help());
        }

        Value::Null
    }

    /// Returns the input `modal` of a dialog: under the lines of a new one, at the end of the
    /// thread of its dialog, or in place of the message being edited.
    fn dialog_window(&mut self, screen: &review::screen::Screen, modal: &Modal) -> Value {
        let state = modal
            .dialog()
            .and_then(|dialog| screen.dialogs().get(dialog))
            .map(|placed| placed.dialog.data.state == DialogState::Open);
        let at = match (modal.editing(), modal.dialog()) {
            (Some(_), _) => "message",
            (None, Some(_)) => "thread",
            (None, None) => "lines",
        };
        let title = match modal.dialog() {
            None => {
                let span = screen.span_label(modal.span());
                let span = span.map_or_else(String::new, |span| format!(" · in {span}"));
                Some(format!("New dialog {}{span}", modal.target()))
            }
            // What of an edit a reply is about, as the thread does not say it.
            Some(_) if screen.modal_about().is_some() => screen.modal_title(),
            Some(_) => None,
        };

        json!({
            "kind": "dialog",
            "dialog": modal.dialog().map(|dialog| self.numbers.of(Thing::Dialog(dialog))),
            "open": state,
            "at": at,
            "lines": screen.modal_lines().as_ref().map(ends),
            "title": title,
            "taken": screen.modal_agent(),
            "label": screen.modal_field(),
            "editing": modal.editing().is_some(),
            "confirm": screen.modal_question(),
        })
    }

    /// Returns the `window` of sessions.
    fn sessions_window(
        &mut self,
        screen: &review::screen::Screen,
        window: &sessions::Window,
    ) -> Value {
        let rows: Vec<Value> = window
            .list()
            .iter()
            .map(|session| {
                let name = session.name.as_deref();
                json!({
                    "id": self.numbers.of(Thing::Session(session.id)),
                    "name": review::screen::Screen::session_label(name),
                    "mark": screen.mark_label(session),
                    "active": session.active,
                    "deletable": name.is_some() && !session.active,
                })
            })
            .collect();
        let selected = window.selected_session().map(|session| session.id);

        let section = json!({
            "kind": "sessions",
            "selected": window.list().iter().position(|session| Some(session.id) == selected),
            "naming": window.naming().is_some(),
            "confirm": screen.sessions_question(),
        });
        with(section, "rows", rows)
    }

    /// Returns the section of what is below the columns and of the buttons that depend on the
    /// same: what to tell, what the agent is asked for, and what can be written now.
    fn status(&mut self, screen: &review::screen::Screen) -> Value {
        // All three at once: in the window the question stands by its button, the notice on the
        // left below, the parts on the right.
        let question = screen
            .question()
            .and_then(|asked| Some((asked, screen.question_words(asked)?)));
        let question = question.map_or(Value::Null, |(asked, words)| {
            let (kind, more, yes, no) = answers(screen, asked);
            json!({
                "id": self.numbers.of(Thing::Question(asked)),
                "kind": kind,
                "text": format!("{words}{more}"),
                "yes": yes,
                "no": no,
                "closing": matches!(asked, Question::Leave(_)),
            })
        });
        let parts: Vec<Value> = screen
            .parts()
            .into_iter()
            .filter_map(|part| {
                let kind = match part.kind {
                    PartKind::Asks => "asks",
                    PartKind::NewTours => "new_tours",
                    PartKind::Footprint => "footprint",
                    PartKind::Later => "later",
                    // Their number is on the button of the agent.
                    PartKind::Waiting => return None,
                };
                Some(json!({ "kind": kind, "text": part.words }))
            })
            .collect();
        let (here, why, taken) = match screen.here() {
            Here::New(_) => (Some("new"), None, None),
            Here::Dialog(_) => (Some("dialog"), None, None),
            Here::Edit => (Some("edit"), None, None),
            Here::Nothing(Why::Tour) => (None, Some("a tour is read only"), None),
            Here::Nothing(Why::Taken(dialog)) => (
                None,
                Some("a dialog is on these lines already"),
                Some(self.numbers.of(Thing::Dialog(dialog))),
            ),
            Here::Nothing(Why::NoLine) => (None, Some("select a line first"), None),
        };

        let section = json!({
            "question": question,
            "notice": screen.notice(),
            "agent": agent(screen),
            "here": here,
            "why": why,
            "taken": taken,
        });
        with(section, "parts", parts)
    }

    /// Returns the sections of the lines of the file: the lines once for each version of them, the
    /// colours the page does not have, and where the reviewer is.
    fn lines(&mut self, screen: &review::screen::Screen) -> Parts {
        let mut parts = Vec::new();
        let version = screen.lines_version();
        let list = screen.lines().list();
        let (file, title) = screen.lines_title();
        if self.sent_lines != Some(version) {
            let section = json!({
                "version": version,
                "file": file.map(|file| self.numbers.of(Thing::File(file.clone()))),
                "view": match screen.view() {
                    FileView::Diff => "diff",
                    FileView::File => "file",
                },
            });
            let rows: Vec<Value> = list.iter().map(line).collect();
            parts.push(("lines", with(section, "rows", rows)));
            self.sent_lines = Some(version);
            self.sent_colours = vec![false; list.len()];
        }

        let colours = self.colours(screen);
        if !colours.is_empty() {
            let section = json!({ "version": version });
            parts.push(("colours", with(section, "rows", colours)));
        }

        let lines = screen.lines();
        let title = match file {
            Some(file) => format!("{file} {title}"),
            None => title,
        };
        let note = screen
            .stop_note()
            .map(|(line, text)| json!({ "line": line, "text": text }));
        let section = json!({
            "version": version,
            "title": title,
            "views": !matches!(screen.panel(), Panel::Tours(_)),
            "cursor": lines.cursor(),
            "selection": lines.selection().as_ref().map(ends),
            "chosen": screen.selected_lines().as_ref().map(ends),
            "note": note,
        });
        parts.push(("place", with(section, "marks", marks(&screen.marks()))));

        parts
    }

    /// Returns the colours of the lines that have them now and that the page does not have, and
    /// notes that it does.
    fn colours(&mut self, screen: &review::screen::Screen) -> Map<String, Value> {
        let mut rows = Map::new();
        for (index, (line, sent)) in screen
            .lines()
            .list()
            .iter()
            .zip(&mut self.sent_colours)
            .enumerate()
        {
            let pieces = screen.lines().pieces(index);
            if *sent || pieces.is_empty() {
                continue;
            }
            *sent = true;

            let text = line_text(line);
            let mut end = 0;
            let ends: Vec<usize> = pieces
                .iter()
                .map(|piece| {
                    end += piece.len;
                    end
                })
                .collect();
            let mut start = 0;
            let coloured: Vec<Value> = pieces
                .iter()
                .zip(utf16(text, &ends))
                .map(|(piece, end)| {
                    let length = end - start;
                    start = end;
                    json!([code_word(piece.kind), length])
                })
                .collect();
            rows.insert(index.to_string(), Value::Array(coloured));
        }

        rows
    }

    /// Returns the number of `action` of the page, and what it asks for; or, in words, what is
    /// wrong in it: that is a mistake of the program, not of the person.
    pub fn read(&self, action: &Value) -> (u64, Result<Asked, String>) {
        let number = action["id"].as_u64().unwrap_or(0);

        (number, self.asked(action))
    }

    /// Returns what `action` of the page asks for.
    ///
    /// # Errors
    ///
    /// Returns what is wrong when there is no such action, or something it names is not there.
    fn asked(&self, action: &Value) -> Result<Asked, String> {
        let name = words(action, "do")?;
        if let Some(asked) = in_manager(action, name)? {
            return Ok(Asked::Manager(asked));
        }

        let asked = match name {
            "key" => {
                let beside = action["beside"].as_bool().unwrap_or(false);
                return Ok(Asked::Key(key(words(action, "key")?)?, beside));
            }
            "open" => return Ok(Asked::Open(words(action, "path")?.to_owned())),
            "retry" => return Ok(Asked::Retry),
            "leave" => return Ok(Asked::Leave),
            "manager" => return Ok(Asked::OpenManager),

            "answer" => Action::Answer(self.of(action)?, yes(action, "yes")?),
            "drop_notice" => Action::DropNotice(words(action, "text")?.to_owned()),
            "agent" => Action::AskAgent(Some(match words(action, "does")? {
                "answer" => AgentButton::Answer,
                "stop" => AgentButton::Stop,
                "send" => AgentButton::Send,
                _ => return Err(wrong("does")),
            })),
            "sessions" => Action::OpenSessions,
            "help" => Action::OpenHelp,
            "close_help" => Action::CloseHelp,
            "focus" => Action::Focus(match words(action, "column")? {
                "iterations" => Focus::Iterations,
                "files" => Focus::Files,
                "lines" => Focus::Diff,
                "right" => Focus::Messages,
                _ => return Err(wrong("column")),
            }),
            "put_away" => Action::PutAway,

            "iteration" => Action::SelectIteration(self.of(action)?),
            "range" => Action::StretchRange(self.of(action)?),
            "drop_range" => Action::DropRange,
            "file" => Action::SelectFile(self.of(action)?),
            "reviewed" => Action::SetReviewed {
                iteration: Some(self.of(action)?),
                file: self.of(action)?,
                on: yes(action, "on")?,
            },

            "cursor" => Action::PutCursor(place(action)?),
            "stretch" => Action::StretchSelection(place(action)?),
            "view" => Action::SetView {
                view: match words(action, "view")? {
                    "diff" => FileView::Diff,
                    "file" => FileView::File,
                    _ => return Err(wrong("view")),
                },
                // Without a version the view of the lines shown now, whatever they are: "Open
                // whole file" asks for it with the file it selects, before its lines are shown.
                version: match &action["version"] {
                    Value::Null => None,
                    _ => Some(count(action, "version")?),
                },
            },
            "here" => Action::OpenHere {
                version: Some(count(action, "version")?),
                line: match &action["line"] {
                    Value::Null => None,
                    _ => Some(index(action, "line")?),
                },
            },

            name => return self.in_messages(action, name).map(Asked::Review),
        };

        Ok(Asked::Review(asked))
    }

    /// Returns `action` of the page named `name`, in the column of messages or in a window.
    ///
    /// # Errors
    ///
    /// Returns what is wrong when there is no such action, or something it names is not there.
    fn in_messages(&self, action: &Value, name: &str) -> Result<Action, String> {
        Ok(match name {
            "dialog" => Action::SelectDialog(self.of(action)?),
            "open_dialog" => Action::OpenDialog(self.of(action)?),
            "reply" => Action::Reply(self.of(action)?),
            "state" => Action::SetState(
                self.of(action)?,
                if yes(action, "open")? {
                    DialogState::Open
                } else {
                    DialogState::Closed
                },
            ),
            "closed" => Action::ShowClosed(yes(action, "on")?),
            "edits" => Action::OpenEdits(self.of(action)?),
            "edit" => Action::SelectEdit(self.of(action)?),
            "open_edit" => Action::OpenEdit(self.of(action)?, self.of(action)?),
            "about_edit" => Action::OpenEditsDialog,
            "close_edits" => Action::CloseEdits,

            "tours" => Action::OpenTours,
            "tour" => Action::SelectTour(self.of(action)?),
            "enter_tour" => Action::EnterTour(self.of(action)?),
            "stop" => Action::SelectStop(self.of(action)?, index(action, "stop")?),
            "ask_delete_tour" => Action::AskDeleteTour(self.of(action)?),
            "close_tours" => Action::CloseTours,

            "text" => Action::SetText {
                field: count(action, "field")?,
                text: words(action, "text")?.to_owned(),
            },
            "send" => Action::Send,
            "close_dialog" => Action::CloseDialog,
            "discard" => Action::Discard,
            "draft" => match self.thing(action, "draft")? {
                Thing::Draft(dialog, span, target) => Action::OpenDraft {
                    dialog: *dialog,
                    span: *span,
                    target: target.clone(),
                },
                _ => return Err(wrong("draft")),
            },
            "pick" => Action::Pick {
                earlier: yes(action, "earlier")?,
            },
            "edit_message" => Action::EditMessage(self.of(action)?),
            "ask_delete" => Action::AskDeleteMessage(self.of(action)?),
            "confirm" => Action::Confirm(yes(action, "yes")?),

            "session" => Action::SelectSession(self.of(action)?),
            "activate" => Action::ActivateSession(self.of(action)?),
            "start_name" => Action::StartNaming,
            "name" => Action::SetName(words(action, "text")?.to_owned()),
            "create" => Action::CreateSession,
            "cancel_name" => Action::CancelNaming,
            "ask_delete_session" => Action::AskDeleteSession(self.of(action)?),
            "confirm_session" => Action::ConfirmSession(yes(action, "yes")?),
            "close_sessions" => Action::CloseSessions,

            "choose" => Action::Choose(index(action, "choice")?),
            "give" => Action::Give {
                asked: count(action, "asked")?,
            },
            "put_off" => Action::PutOff,

            _ => return Err(wrong("do")),
        })
    }

    /// Returns what the number in `field` of `action` is of.
    ///
    /// # Errors
    ///
    /// Returns what is wrong when the page was shown nothing of that number.
    fn thing(&self, action: &Value, field: &str) -> Result<&Thing, String> {
        let number = count(action, field)?;

        self.numbers.things.get(&number).ok_or_else(|| wrong(field))
    }

    /// Returns the thing of the kind `T` whose number is in the field of that kind in `action`.
    ///
    /// # Errors
    ///
    /// As [`View::thing`]; also when the number is of a thing of another kind.
    fn of<T: Named>(&self, action: &Value) -> Result<T, String> {
        T::from(self.thing(action, T::FIELD)?).ok_or_else(|| wrong(T::FIELD))
    }
}

/// Is a kind of the things the page names by numbers, with the field of an action it is sent in.
trait Named: Sized {
    /// Is the field.
    const FIELD: &'static str;

    /// Returns what `thing` is when it is of this kind.
    fn from(thing: &Thing) -> Option<Self>;
}

/// Makes each kind `Named`: by its variant of [`Thing`] and its field.
macro_rules! named {
    ($($kind:ty: $variant:ident, $field:literal;)*) => {$(
        impl Named for $kind {
            const FIELD: &'static str = $field;

            fn from(thing: &Thing) -> Option<Self> {
                match thing {
                    Thing::$variant(it) => Some(it).cloned(),
                    _ => None,
                }
            }
        }
    )*};
}

named! {
    Question: Question, "question";
    IterationId: Iteration, "iteration";
    RelPath: File, "file";
    DialogId: Dialog, "dialog";
    MessageId: Message, "message";
    EditKey: Edit, "edit";
    TourId: Tour, "tour";
    SessionId: Session, "session";
}

/// Returns the sections of the manager `screen`; `deleting` is how many files are deleted and how
/// many there are, while it goes on.
fn manager_parts(screen: &manager::screen::Screen, deleting: Option<(usize, usize)>) -> Parts {
    let rows: Vec<Value> = screen
        .tree()
        .rows()
        .iter()
        .map(|row| {
            let node = screen.tree().node(row.node);
            let end = if node.is_dir { "/" } else { "" };
            json!({
                "node": row.node,
                "depth": row.depth,
                "name": format!("{}{end}", node.name),
                "dir": node.is_dir,
                "open": node.open,
                "mark": match screen.mark(row.node) {
                    Mark::Followed => "all",
                    Mark::Part => "part",
                    Mark::Out => "none",
                },
                "files": screen.files_label(row.node),
                "kept": screen.kept_label(row.node),
            })
        })
        .collect();
    let warning = screen
        .warning_words()
        .zip(screen.warning())
        .map(|(text, (_, button))| {
            let button = match button {
                Button::Keep => "keep",
                Button::Delete => "delete",
            };
            json!({ "text": text, "button": button })
        });

    vec![
        (
            "tree",
            with(json!({ "title": screen.title() }), "rows", rows),
        ),
        ("node", json!(screen.selected())),
        ("warning", warning.unwrap_or(Value::Null)),
        deleting_part(deleting),
    ]
}

/// Returns the section of how many files are deleted from the history and how many there are.
fn deleting_part(deleting: Option<(usize, usize)>) -> (&'static str, Value) {
    ("deleting", json!(deleting.map(|(done, all)| [done, all])))
}

/// Returns `section` with `value`, what is made already, as its field `name`: `json!` would go
/// through all of it once more.
fn with(mut section: Value, name: &str, value: impl Into<Value>) -> Value {
    section[name] = value.into();

    section
}

/// Returns the input of `screen` the person writes in; null when there is none.
fn field(screen: &review::screen::Screen) -> Value {
    if let Some(modal) = screen.modal() {
        return json!({ "of": "message", "number": modal.field(), "text": modal.input() });
    }

    screen.sessions().map_or(Value::Null, |window| {
        json!(
            window
                .naming()
                .map(|name| { json!({ "of": "session", "number": window.field(), "text": name }) })
        )
    })
}

/// Returns the kind of `question` for the page, what to add to its words, and the words of the
/// buttons that say yes and no to it.
fn answers(
    screen: &review::screen::Screen,
    question: Question,
) -> (&'static str, String, &'static str, &'static str) {
    match question {
        Question::Leave(_) => {
            let lost = match screen.unsent() {
                0 => String::new(),
                1 => " 1 unsent message is lost then.".to_owned(),
                unsent => format!(" {unsent} unsent messages are lost then."),
            };
            ("leave", lost, "Leave", "Stay")
        }
        Question::DeleteTour(_) => ("delete_tour", String::new(), "Delete", "Keep"),
        Question::StopAgent if screen.service() == Doing::Stopping => {
            ("stop", String::new(), "End it", "Wait")
        }
        Question::StopAgent => ("stop", String::new(), "Stop", "Let it work"),
        Question::Abandon(_) => (
            "abandon",
            " If it was interrupted, close its iteration and send the dialogs; if it is at work, \
             wait."
                .to_owned(),
            "Close and send",
            "Wait",
        ),
    }
}

/// Returns the numbers on the tabs of the right column, and whether there are new tours.
fn tabs(screen: &review::screen::Screen) -> Value {
    json!({
        "dialogs": screen.dialogs().list().len(),
        "tours": screen.tours().list().len(),
        "new": screen.parts().iter().any(|part| part.kind == PartKind::NewTours),
    })
}

/// Returns the button of the agent and its pill: each promises its own, so that "Stop the agent"
/// next to the question of the agent stops it and does not open the question.
fn agent(screen: &review::screen::Screen) -> Value {
    let button = screen.agent_button();
    let (does, text) = match button {
        AgentButton::Answer | AgentButton::Stop if screen.service() == Doing::Stopping => {
            ("stop", "End the agent".to_owned())
        }
        // The agent that asks is the one gloss started, and it is at work.
        AgentButton::Answer | AgentButton::Stop => ("stop", "Stop the agent".to_owned()),
        AgentButton::Send => {
            let words = match screen.waiting().len() {
                0 => "Send".to_owned(),
                1 => "Send 1 dialog".to_owned(),
                waiting => format!("Send {waiting} dialogs"),
            };
            ("send", words)
        }
    };
    let asks = button == AgentButton::Answer;
    let pill = if asks {
        Some("Agent asks — answer".to_owned())
    } else {
        screen.agent_words()
    };

    json!({
        "does": does,
        "text": text,
        "pill": pill,
        "pill_does": asks.then_some("answer"),
        "given": screen.given().map(|(dialogs, when)| given(dialogs, when)),
        // The words the terminal says when there is nothing to send.
        "off": (button == AgentButton::Send && screen.waiting().is_empty())
            .then(gloss::text::no_dialogs_to_send),
    })
}

/// Returns the hint of the pill of the agent: which `dialogs` it was given, and for how long it
/// has worked since `when`.
fn given(dialogs: &[DialogId], when: SystemTime) -> String {
    let numbers: Vec<String> = dialogs.iter().map(ToString::to_string).collect();
    let what = if dialogs.len() == 1 {
        "Dialog"
    } else {
        "Dialogs"
    };
    let minutes = SystemTime::now()
        .duration_since(when)
        .map_or(0, |since| since.as_secs() / 60);
    let working = if minutes == 0 {
        "working for less than a minute".to_owned()
    } else {
        format!("working for {minutes} min")
    };

    format!("{what} {} · {working}", numbers.join(", "))
}

/// Returns what the page names `draft` by.
fn draft_thing(draft: &review::compose::Draft) -> Thing {
    Thing::Draft(draft.dialog(), draft.span(), draft.target().clone())
}

/// Returns the sections of the help: of the mouse first, then what only the window has, then
/// those of the review without what the window does in its own way, then what is said of all the
/// keys.
fn help() -> Vec<Value> {
    let mut sections = vec![
        json!({ "title": "Mouse", "rows": MOUSE_HELP }),
        json!({ "title": "In this window", "rows": WINDOW_HELP }),
    ];
    sections.extend(HELP.iter().map(|(title, rows)| {
        let rows: Vec<Value> = rows
            .iter()
            .filter(|(works, ..)| *works != Works::Terminal)
            .map(|(_, keys, words)| json!([keys, words]))
            .collect();
        json!({ "title": title, "rows": rows })
    }));
    // It is about all of the keys.
    sections.push(json!({ "title": "", "rows": [["", HELP_NOTE]] }));

    sections
}

/// Returns a shown line as the page gets it: its kind, its numbers, its text and the parts of it
/// that differ.
fn line(line: &ShownLine) -> Value {
    let changed = |kind: &str, number: usize, text: &str, words: &[std::ops::Range<usize>]| {
        if words.is_empty() {
            return json!([kind, number, text]);
        }
        let ends: Vec<usize> = words
            .iter()
            .flat_map(|word| [word.start, word.end])
            .collect();
        let places = utf16(text, &ends);
        let words: Vec<&[usize]> = places.chunks(2).collect();
        json!([kind, number, text, words])
    };

    match line {
        ShownLine::Note(text) => json!(["n", text]),
        ShownLine::Hunk(text) => json!(["@", text]),
        ShownLine::Context { old, new, text } => json!([" ", old, new, text]),
        ShownLine::Removed { old, text, words } => changed("-", *old, text, words),
        ShownLine::Added { new, text, words } => changed("+", *new, text, words),
    }
}

/// Returns the text of a shown line.
fn line_text(line: &ShownLine) -> &str {
    match line {
        ShownLine::Note(text)
        | ShownLine::Hunk(text)
        | ShownLine::Context { text, .. }
        | ShownLine::Removed { text, .. }
        | ShownLine::Added { text, .. } => text,
    }
}

/// Returns the lines with dialogs out of `marks`, the state of the dialogs on each line: from,
/// to, and whether one of them is open.
fn marks(marks: &[Option<DialogState>]) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut start = 0;
    for same in marks.chunk_by(|one, next| one == next) {
        let end = start + same.len() - 1;
        match same[0] {
            Some(DialogState::Open) => rows.push(json!([start, end, "open"])),
            Some(DialogState::Closed) => rows.push(json!([start, end, "closed"])),
            None => {}
        }
        start = end + 1;
    }

    rows
}

/// Returns `places` of `text`, in bytes and in order, in the units of UTF-16; a place past the end
/// is the length of `text`.
fn utf16(text: &str, places: &[usize]) -> Vec<usize> {
    let mut chars = text.chars();
    let (mut bytes, mut units) = (0, 0);

    places
        .iter()
        .map(|place| {
            while bytes < *place
                && let Some(c) = chars.next()
            {
                bytes += c.len_utf8();
                units += c.len_utf16();
            }
            units
        })
        .collect()
}

/// Returns the ends of `range`.
fn ends(range: &RangeInclusive<usize>) -> [usize; 2] {
    [*range.start(), *range.end()]
}

/// Returns the word of the page for the column `focus`.
fn focus_word(focus: Focus) -> &'static str {
    match focus {
        Focus::Iterations => "iterations",
        Focus::Files => "files",
        Focus::Diff => "lines",
        Focus::Messages => "right",
    }
}

/// Returns the letter of the page for the kind of a piece of code.
fn code_word(kind: Option<Code>) -> &'static str {
    match kind {
        Some(Code::Keyword) => "k",
        Some(Code::Type) => "t",
        Some(Code::String) => "s",
        Some(Code::Constant) => "c",
        Some(Code::Comment) => "m",
        None => "",
    }
}

/// Returns `action` of the page named `name` when it is one of the manager; `None` when it is not.
///
/// # Errors
///
/// Returns what is wrong when something is missing in it.
fn in_manager(action: &Value, name: &str) -> Result<Option<manager::screen::Action>, String> {
    use manager::screen::Action;

    Ok(Some(match name {
        "node" => Action::Select(index(action, "node")?),
        "open_node" => Action::SetOpen(index(action, "node")?, yes(action, "open")?),
        "follow" => Action::Toggle(index(action, "node")?),
        "forget" => Action::Warn(index(action, "node")?),
        "press" => Action::Press(match words(action, "button")? {
            "keep" => Button::Keep,
            "delete" => Button::Delete,
            _ => return Err(wrong("button")),
        }),
        "close_manager" => Action::Leave,
        _ => return Ok(None),
    }))
}

/// Returns the key the page names `name`.
///
/// # Errors
///
/// Returns what is wrong when there is no such key.
fn key(name: &str) -> Result<Key, String> {
    // Enter with Shift: a new line in a message, nothing elsewhere.
    if name == "\n" {
        return Ok(Key::NewLine);
    }
    let mut chars = name.chars();
    if let (Some(one), None) = (chars.next(), chars.next()) {
        return Ok(Key::Char(one));
    }

    Ok(match name {
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Tab" => Key::NextColumn,
        "ShiftTab" => Key::PreviousColumn,
        _ => {
            let mut held = name
                .strip_prefix("Ctrl+")
                .ok_or_else(|| wrong("key"))?
                .chars();
            match (held.next(), held.next()) {
                (Some(one), None) => Key::Ctrl(one),
                _ => return Err(wrong("key")),
            }
        }
    })
}

/// Returns the shown line `action` is on.
///
/// # Errors
///
/// Returns what is wrong when it names none.
fn place(action: &Value) -> Result<Place, String> {
    Ok(Place {
        version: count(action, "version")?,
        line: index(action, "line")?,
    })
}

/// Returns that `field` of an action is missing, or is nothing the page was shown.
fn wrong(field: &str) -> String {
    format!("the page sent a wrong \"{field}\"")
}

/// Returns the number in `field` of `action`.
///
/// # Errors
///
/// Returns what is wrong when there is none.
fn count(action: &Value, field: &str) -> Result<u64, String> {
    action[field].as_u64().ok_or_else(|| wrong(field))
}

/// Returns the place in a list in `field` of `action`.
///
/// # Errors
///
/// Returns what is wrong when there is none.
fn index(action: &Value, field: &str) -> Result<usize, String> {
    usize::try_from(count(action, field)?).map_err(|_| wrong(field))
}

/// Returns the words in `field` of `action`.
///
/// # Errors
///
/// Returns what is wrong when there are none.
fn words<'a>(action: &'a Value, field: &str) -> Result<&'a str, String> {
    action[field].as_str().ok_or_else(|| wrong(field))
}

/// Returns the yes or no in `field` of `action`.
///
/// # Errors
///
/// Returns what is wrong when there is none.
fn yes(action: &Value, field: &str) -> Result<bool, String> {
    action[field].as_bool().ok_or_else(|| wrong(field))
}

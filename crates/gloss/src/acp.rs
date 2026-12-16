//! Talking to an agent over the Agent Client Protocol: the programs that serve it for each
//! agent, the messages and their order, what of the agent's talk matters.
//!
//! The protocol is JSON-RPC, a message a line. One request of gloss waits for its answer at a
//! time: the greeting, then opening the conversation, then one turn after another.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::agent::Agent;
use crate::deps::programs::{Heard, Programs, Talk};
use crate::{diff, text};

/// Is the version of the protocol gloss speaks.
const VERSION: u64 = 1;
/// Is the error of JSON-RPC for a method the other side does not have.
const NO_METHOD: i64 = -32601;

/// Is the program that serves the protocol for an agent, as the person installs it.
pub struct Adapter {
    /// Is the name of the program.
    pub program: &'static str,
    /// Is its package in npm.
    pub package: &'static str,
}

/// Returns the program that serves the protocol for `agent`.
fn adapter(agent: Agent) -> Adapter {
    match agent {
        Agent::ClaudeCode => Adapter {
            program: "claude-agent-acp",
            package: "@agentclientprotocol/claude-agent-acp",
        },
        Agent::Codex => Adapter {
            program: "codex-acp",
            package: "@agentclientprotocol/codex-acp",
        },
    }
}

/// Is why a conversation did not start.
pub enum StartError {
    /// Is the program that serves the protocol not being installed.
    NotInstalled(Adapter),
    /// Is a failure of starting it.
    Io(io::Error),
}

impl From<io::Error> for StartError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Is what happened in a conversation.
pub enum Event {
    /// Is the conversation being open, with the id it can be gone on with later.
    Opened(String),
    /// Is a turn of the agent starting: from here on it may change files.
    Began,
    /// Is the agent asking whether it may do something; its turn waits for the answer.
    Asks(Permission),
    /// Is the agent having ended its turn, with the last it said.
    Finished(String),
    /// Is the turn being over because it was stopped.
    Stopped,
    /// Is the conversation being over with this failure; another one is to be started.
    Lost(String),
}

/// Is the agent's question whether it may do something.
#[derive(Clone, PartialEq)]
pub struct Permission {
    /// Is the id of the question in the protocol.
    id: Value,
    /// Is what the agent is about to do, in a few words.
    pub title: String,
    /// Is everything else the agent tells of it, by lines: the command, the changed lines, the
    /// rest of what the tool gets.
    pub details: Vec<String>,
    /// Is the answers to choose from; there is at least one.
    pub choices: Vec<Choice>,
    /// Is the index of the answer to offer first: one that allows nothing beyond this once.
    pub offered: usize,
}

/// Is an answer to a question of the agent.
#[derive(Clone, PartialEq)]
pub struct Choice {
    /// Is the id of the answer in the protocol.
    id: String,
    /// Is the answer as the agent words it.
    pub name: String,
}

/// Is what the answer gloss waits for is to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Is the greeting.
    Greeting,
    /// Is going on with an earlier conversation.
    Resuming,
    /// Is opening a new conversation.
    Opening,
    /// Is nothing: the conversation is open and the agent is not in its turn.
    Idle,
    /// Is a turn of the agent.
    Turn,
}

/// Is a conversation with an agent; it ends when it is dropped.
pub struct Conversation<T> {
    /// Is the program that serves the protocol.
    talk: T,
    /// Is the directory the agent works in.
    root: String,
    /// Is what gloss waits for.
    step: Step,
    /// Is the number of the last request; the answer has it.
    request: u64,
    /// Is the id of the conversation: of the earlier one until this one is open.
    id: Option<String>,
    /// Is what to say once the conversation is open.
    waiting: Option<String>,
    /// Is what the agent said since it last did something.
    said: String,
    /// Is what the agent told of each tool call of the turn, by the id of the call: a question
    /// about a call repeats only some of it.
    calls: HashMap<String, Value>,
    /// Is the ids of the agent's questions that have no answer yet.
    asked: Vec<Value>,
    /// Is whether the turn is being stopped.
    stopping: bool,
    /// Is what happened and was not told yet.
    events: VecDeque<Event>,
}

impl<T: Talk> Conversation<T> {
    /// Starts a conversation with `agent` in the project `root`: goes on with the `earlier`
    /// one, or opens a new one when there is none or the agent does not have it any more.
    /// Waits for nothing: the conversation opens as [`Conversation::next`] is called.
    ///
    /// # Errors
    ///
    /// Returns [`StartError`] when the program of the agent did not start.
    pub fn start(
        programs: &impl Programs<Talk = T>,
        agent: Agent,
        root: &Path,
        earlier: Option<String>,
    ) -> Result<Conversation<T>, StartError> {
        let adapter = adapter(agent);
        let talk = match programs.start(adapter.program, root) {
            Ok(talk) => talk,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(StartError::NotInstalled(adapter));
            }
            Err(error) => return Err(StartError::Io(error)),
        };

        let mut conversation = Conversation {
            talk,
            root: root.to_string_lossy().into_owned(),
            step: Step::Greeting,
            request: 0,
            id: earlier,
            waiting: None,
            said: String::new(),
            calls: HashMap::new(),
            asked: Vec::new(),
            stopping: false,
            events: VecDeque::new(),
        };
        // gloss offers neither its files nor a terminal: the agent works with its own tools, so
        // that its hooks fire.
        conversation.ask(
            Step::Greeting,
            "initialize",
            &json!({
                "protocolVersion": VERSION,
                "clientCapabilities": {},
                "clientInfo": {"name": "gloss", "version": env!("CARGO_PKG_VERSION")},
            }),
        );

        Ok(conversation)
    }

    /// Says `text` to the agent, which starts its turn; before the conversation is open, as
    /// soon as it is. It is said between the turns only.
    pub fn say(&mut self, text: String) {
        self.stopping = false;
        if self.step == Step::Idle {
            self.turn(&text);
        } else {
            self.waiting = Some(text);
        }
    }

    /// Asks the agent to stop its turn; [`Event::Stopped`] comes when it did.
    pub fn stop(&mut self) {
        self.stopping = true;
        self.waiting = None;
        // The protocol wants the questions answered before the turn ends.
        for id in std::mem::take(&mut self.asked) {
            self.refuse(&id);
        }
        if self.step == Step::Turn {
            self.write(&json!({
                "method": "session/cancel",
                "params": {"sessionId": self.id},
            }));
        }
    }

    /// Answers the question `permission` of the agent with its choice of the index `choice`.
    pub fn answer(&mut self, permission: &Permission, choice: usize) {
        let Some(choice) = permission.choices.get(choice) else {
            return;
        };
        let Some(index) = self.asked.iter().position(|id| *id == permission.id) else {
            return;
        };
        self.asked.remove(index);
        self.write(&json!({
            "id": permission.id,
            "result": {"outcome": {"outcome": "selected", "optionId": choice.id}},
        }));
    }

    /// Returns whether the question `permission` still waits for the answer: the agent may take
    /// it back.
    pub fn waits(&self, permission: &Permission) -> bool {
        self.asked.contains(&permission.id)
    }

    /// Waits up to `wait` for something to happen and returns it; `None` when nothing did.
    /// After [`Event::Lost`] there is nothing more.
    pub fn next(&mut self, wait: Duration) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            match self.talk.hear(wait) {
                Heard::Line(line) => self.receive(&line),
                Heard::Nothing => return None,
                Heard::Ended(complaint) => return Some(Event::Lost(complaint)),
            }
        }
    }

    /// Takes the message `line` of the agent; a line that is not a message is skipped.
    fn receive(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return;
        };

        let id = message.get("id").filter(|id| !id.is_null());
        match (message.get("method").and_then(Value::as_str), id) {
            (Some("session/request_permission"), Some(id)) => {
                self.asked(id, &message["params"]);
            }
            (Some(method), Some(id)) => self.write(&json!({
                "id": id,
                "error": {"code": NO_METHOD, "message": format!("gloss has no {method}")},
            })),
            (Some("session/update"), None) => self.heard(&message["params"]["update"]),
            (Some("$/cancel_request"), None) => {
                let id = &message["params"]["requestId"];
                if let Some(index) = self.asked.iter().position(|asked| asked == id) {
                    let id = self.asked.remove(index);
                    self.refuse(&id);
                }
            }
            (Some(_), None) | (None, None) => {}
            (None, Some(id)) => {
                if self.step != Step::Idle && id.as_u64() == Some(self.request) {
                    self.answered(&message);
                }
            }
        }
    }

    /// Takes the answer `message` to the request gloss waits for, and goes on to the next step.
    fn answered(&mut self, message: &Value) {
        let result = &message["result"];
        if let Some(error) = message.get("error") {
            match self.step {
                // The agent forgets old conversations, and each names that error its own way:
                // after any error a new one is opened. When that fails too, the id stays.
                Step::Resuming => self.open(),
                _ => self.events.push_back(Event::Lost(failure(error))),
            }
            return;
        }

        match self.step {
            Step::Greeting if result["protocolVersion"] != VERSION => {
                let version = result["protocolVersion"].to_string();
                self.events
                    .push_back(Event::Lost(text::other_protocol(&version, VERSION)));
            }
            Step::Greeting => match self.id.clone() {
                // An agent that cannot go on with a conversation says nothing of it.
                Some(id)
                    if result["agentCapabilities"]["sessionCapabilities"]["resume"].is_object() =>
                {
                    let params = json!({"sessionId": id, "cwd": self.root, "mcpServers": []});
                    self.ask(Step::Resuming, "session/resume", &params);
                }
                _ => self.open(),
            },
            Step::Resuming => self.opened(),
            Step::Opening => match result["sessionId"].as_str() {
                Some(id) => {
                    self.id = Some(id.to_owned());
                    self.opened();
                }
                None => self
                    .events
                    .push_back(Event::Lost(text::conversation_without_id())),
            },
            Step::Turn => {
                self.step = Step::Idle;
                self.asked.clear();
                let said = std::mem::take(&mut self.said);
                self.events
                    .push_back(if result["stopReason"] == "cancelled" {
                        Event::Stopped
                    } else {
                        Event::Finished(said)
                    });
            }
            Step::Idle => {}
        }
    }

    /// Asks for a new conversation.
    fn open(&mut self) {
        let params = json!({"cwd": self.root, "mcpServers": []});
        self.ask(Step::Opening, "session/new", &params);
    }

    /// Notes that the conversation is open, and says what waited for it; when that was stopped
    /// meanwhile, the turn is over before it started.
    fn opened(&mut self) {
        self.step = Step::Idle;
        if let Some(id) = self.id.clone() {
            self.events.push_back(Event::Opened(id));
        }
        match self.waiting.take() {
            Some(text) => self.turn(&text),
            None if self.stopping => self.events.push_back(Event::Stopped),
            None => {}
        }
    }

    /// Starts a turn of the agent with `text`.
    fn turn(&mut self, text: &str) {
        self.said.clear();
        self.calls.clear();
        self.events.push_back(Event::Began);
        let params = json!({
            "sessionId": self.id,
            "prompt": [{"type": "text", "text": text}],
        });
        self.ask(Step::Turn, "session/prompt", &params);
    }

    /// Takes the question `params` of the agent with the id `id`. One that offers no answer, or
    /// comes while the turn is being stopped, is refused at once.
    fn asked(&mut self, id: &Value, params: &Value) {
        let mut choices = Vec::new();
        let mut kinds = Vec::new();
        for option in list(&params["options"]) {
            if let (Some(id), Some(name)) = (option["optionId"].as_str(), option["name"].as_str()) {
                choices.push(Choice {
                    id: id.to_owned(),
                    name: visible(name),
                });
                kinds.push(option["kind"].as_str().unwrap_or_default());
            }
        }
        if choices.is_empty() || self.stopping {
            self.refuse(id);
            return;
        }
        // Without an answer for this once, a refusal: what is allowed for good is to be chosen.
        let offered = ["allow_once", "reject_once", "reject_always"]
            .iter()
            .find_map(|kind| kinds.iter().position(|shown| shown == kind))
            .unwrap_or(0);

        let call = self.called(&params["toolCall"]);
        let mut details = details(&call);
        let title = match call["title"].as_str() {
            Some(title) => visible(title),
            None => text::unnamed_call(call["kind"].as_str()),
        };
        // A command that is the title itself is all there is to say.
        if details.is_empty() && call["rawInput"]["command"].is_null() {
            details.push(text::undescribed_call());
        }
        self.asked.push(id.clone());
        self.events.push_back(Event::Asks(Permission {
            id: id.clone(),
            title,
            details,
            choices,
            offered,
        }));
    }

    /// Adds `news`, what the agent tells of a tool call, to what it told of that call before, and
    /// returns all of it: the agent sends only what changed.
    fn called(&mut self, news: &Value) -> Value {
        let Some(id) = news["toolCallId"].as_str() else {
            return news.clone();
        };
        let call = self.calls.entry(id.to_owned()).or_insert_with(|| json!({}));
        for field in ["title", "kind", "content", "locations", "rawInput"] {
            let told = &news[field];
            // An empty list tells nothing: what was told before must not be hidden by it.
            if !told.is_null() && told.as_array().is_none_or(|list| !list.is_empty()) {
                call[field] = told.clone();
            }
        }

        call.clone()
    }

    /// Takes the `update` of what the agent does: its tool calls, and of its talk only the last
    /// words, those after everything it did.
    fn heard(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                self.said
                    .push_str(update["content"]["text"].as_str().unwrap_or_default());
            }
            Some("tool_call") => {
                self.said.clear();
                self.called(update);
            }
            Some("tool_call_update") => {
                self.called(update);
            }
            _ => {}
        }
    }

    /// Answers the question of the agent with the id `id` that the turn is being stopped.
    fn refuse(&mut self, id: &Value) {
        self.write(&json!({"id": id, "result": {"outcome": {"outcome": "cancelled"}}}));
    }

    /// Sends the request `method` with `params`; its answer is waited for as `step`.
    fn ask(&mut self, step: Step, method: &str, params: &Value) {
        self.step = step;
        self.request += 1;
        self.write(&json!({"id": self.request, "method": method, "params": params}));
    }

    /// Writes `message` to the agent.
    fn write(&mut self, message: &Value) {
        let mut message = message.clone();
        message["jsonrpc"] = json!("2.0");
        // A program that does not take the message is over: the next hearing tells so, with its
        // last words.
        let _ = self.talk.say(&message.to_string());
    }
}

/// Returns the items of the array `value`; none when it is not one.
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// Returns everything the tool call `call` is about to do beyond its title, by lines: its
/// command, its text and the changed lines of each file, the files it touches, then every other
/// field of its input. The reviewer allows what they read here, so nothing is left out but
/// what is shown already.
fn details(call: &Value) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut add = |text: &str| lines.extend(text.split('\n').map(visible));
    let text_of = |value: &Value| value.as_str().unwrap_or_default().to_owned();

    // Often the title is the command itself, and the input repeats the content.
    let mut shown = vec![text_of(&call["title"])];
    let input = &call["rawInput"];
    if let Some(command) = input["command"].as_str()
        && !shown.iter().any(|text| text == command)
    {
        add(command);
        shown.push(command.to_owned());
    }
    for content in list(&call["content"]) {
        if let Some(text) = content["content"]["text"].as_str() {
            add(text);
            shown.push(text.to_owned());
        } else if content["type"] == "diff" {
            let path = text_of(&content["path"]);
            let before = text_of(&content["oldText"]);
            let after = text_of(&content["newText"]);
            add(&path);
            add(diff::changed(&before, &after).trim_end_matches('\n'));
            shown.extend([path, before, after]);
        } else {
            add(&content.to_string());
        }
    }
    for location in list(&call["locations"]) {
        let path = text_of(&location["path"]);
        if !shown.contains(&path) {
            add(&path);
            shown.push(path);
        }
    }
    match input {
        Value::Null => {}
        Value::Object(fields) => {
            for (name, value) in fields {
                match value.as_str() {
                    Some(text) if shown.iter().any(|shown| shown == text) => {}
                    Some(text) => add(&format!("{name}: {text}")),
                    None => add(&format!("{name}: {value}")),
                }
            }
        }
        other => add(&other.to_string()),
    }

    lines
}

/// Returns `text` with every character a terminal would not show written out, but the tab and
/// the line break: the control ones, and those that only format, such as the one that turns
/// the direction of the text around.
fn visible(text: &str) -> String {
    let mut visible = String::new();
    for c in text.chars() {
        let formats = matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        );
        if formats || (c.is_control() && !matches!(c, '\t' | '\n')) {
            visible.extend(c.escape_default());
        } else {
            visible.push(c);
        }
    }

    visible
}

/// Returns the words of the `error` of JSON-RPC, with what it adds to them.
fn failure(error: &Value) -> String {
    let message = error["message"].as_str().unwrap_or("unknown error");
    let data = &error["data"];
    let more = data
        .as_str()
        .or_else(|| data["details"].as_str())
        .or_else(|| data["message"].as_str());

    match more {
        Some(more) if more != message => format!("{message}: {more}"),
        _ => message.to_owned(),
    }
}

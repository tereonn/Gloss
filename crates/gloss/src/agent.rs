//! The protocol of the agents: which agents there are, the events their hooks send and the formats
//! of the answer; their configuration with the hooks is in `config`.
//!
//! Claude Code and Codex send the same fields for the events gloss registers, but for the edit
//! of a file: Claude Code names the file in `tool_input`, Codex sends the patch of `apply_patch`,
//! whose heads name the files.

mod config;

use std::io;
use std::path::PathBuf;

use serde_json::{Value, json};

pub use self::config::{
    Registration, Undo, private_files, register, registration, undo, unregister,
};

/// Is the subcommand of gloss every hook calls; the parser gives the command this name.
pub const HOOK_SUBCOMMAND: &str = "hook";
/// Is the name of the event of the person's message.
const PROMPT_EVENT: &str = "UserPromptSubmit";
/// Is the name of the event of the agent stopping.
const STOP_EVENT: &str = "Stop";
/// Is the name of the event of a session starting: at startup, on resume, after its context
/// was cleared or compacted.
const START_EVENT: &str = "SessionStart";
/// Is the name of the event before a tool runs.
const EDIT_EVENT: &str = "PreToolUse";
/// Is the tools that edit files, as a matcher of both agents: Codex takes `Edit` and `Write`
/// for its `apply_patch` too.
const EDIT_TOOLS: &str = "Edit|Write|MultiEdit|NotebookEdit|apply_patch";
/// Is the tool of Codex that edits files with a patch.
const PATCH_TOOL: &str = "apply_patch";
/// Is the heads of a patch of `apply_patch` that name a file it writes.
const PATCH_HEADS: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];
/// Is the agent events gloss registers hooks on, with the tools they are limited to.
const HOOK_EVENTS: [(&str, Option<&str>); 4] = [
    (START_EVENT, None),
    (PROMPT_EVENT, None),
    (STOP_EVENT, None),
    (EDIT_EVENT, Some(EDIT_TOOLS)),
];

/// Is an agent gloss can be connected for.
#[derive(Clone, Copy)]
pub enum Agent {
    /// Claude Code.
    ClaudeCode,
    /// Codex.
    Codex,
}

impl Agent {
    /// Is every agent, in the order they are offered.
    pub const ALL: [Agent; 2] = [Agent::ClaudeCode, Agent::Codex];

    /// Returns the name of the agent for the person.
    pub fn name(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
        }
    }

    /// Returns the name of the agent on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "claude-code",
            Agent::Codex => "codex",
        }
    }
}

/// Is what happened in the agent.
pub enum Event {
    /// Is a session of the agent starting, or its context starting anew.
    Start,
    /// Is a message of the person to the agent, with its text.
    Prompt(String),
    /// Is the agent stopping.
    Stop,
    /// Is the agent about to edit files, with the paths it writes, as the agent gave them:
    /// absolute or from the `cwd` of the event.
    Edit(Vec<PathBuf>),
    /// Is an event gloss does not register, with its name.
    Other(String),
}

impl Event {
    /// Returns the name of the event in the protocol of the agent.
    pub fn name(&self) -> &str {
        match self {
            Event::Start => START_EVENT,
            Event::Prompt(_) => PROMPT_EVENT,
            Event::Stop => STOP_EVENT,
            Event::Edit(_) => EDIT_EVENT,
            Event::Other(name) => name,
        }
    }
}

/// Is an event of a hook.
pub struct Input {
    /// Is the directory the agent works in.
    pub cwd: PathBuf,
    /// Is what happened.
    pub event: Event,
}

/// Returns the event read from the JSON `bytes` on the hook's stdin.
///
/// # Errors
///
/// Returns an error when `bytes` is not JSON or a field the event needs is missing.
pub fn parse(bytes: &[u8]) -> io::Result<Input> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| invalid(format!("the event is not JSON: {error}")))?;

    let name = text(&value, "hook_event_name")?;
    let cwd = PathBuf::from(text(&value, "cwd")?);
    let event = match name.as_str() {
        START_EVENT => Event::Start,
        PROMPT_EVENT => Event::Prompt(text(&value, "prompt")?),
        STOP_EVENT => Event::Stop,
        EDIT_EVENT => Event::Edit(edited_paths(&value)),
        _ => Event::Other(name),
    };

    Ok(Input { cwd, event })
}

/// Returns the paths the tool of the event `value` writes: the file of an edit of Claude Code,
/// or the files the heads of a patch of Codex name. None for another tool.
fn edited_paths(value: &Value) -> Vec<PathBuf> {
    let input = value.get("tool_input");
    let field = |name: &str| {
        input
            .and_then(|input| input.get(name))
            .and_then(Value::as_str)
    };

    if value.get("tool_name").and_then(Value::as_str) == Some(PATCH_TOOL) {
        return field("command")
            .unwrap_or_default()
            .lines()
            .filter_map(|line| PATCH_HEADS.iter().find_map(|head| line.strip_prefix(head)))
            .map(|path| PathBuf::from(path.trim()))
            .collect();
    }

    field("file_path")
        .or_else(|| field("notebook_path"))
        .map(PathBuf::from)
        .into_iter()
        .collect()
}

/// Is the answer of a hook.
pub enum Answer {
    /// Is a line for the person; the model does not see it.
    Notice(String),
    /// Is keeping the agent from stopping; the agent gets the text as a message.
    Block(String),
    /// Is text added to what the agent reads with the person's prompt.
    Context(String),
    /// Is text the agent reads at the start of its session, and again whenever its context
    /// starts anew.
    Instructions(String),
    /// Is refusing the edit the agent is about to make; the agent gets the text as the reason.
    Deny(String),
}

impl Answer {
    /// Returns the text for the hook's stdout, in the format of the protocol.
    pub fn to_output(&self) -> String {
        match self {
            Answer::Notice(message) => json!({ "systemMessage": message }).to_string(),
            Answer::Block(reason) => json!({ "decision": "block", "reason": reason }).to_string(),
            Answer::Context(text) => json!({
                "hookSpecificOutput": {
                    "hookEventName": PROMPT_EVENT,
                    "additionalContext": text,
                }
            })
            .to_string(),
            Answer::Instructions(text) => json!({
                "hookSpecificOutput": {
                    "hookEventName": START_EVENT,
                    "additionalContext": text,
                }
            })
            .to_string(),
            Answer::Deny(reason) => json!({
                "hookSpecificOutput": {
                    "hookEventName": EDIT_EVENT,
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            })
            .to_string(),
        }
    }
}

/// Returns the text field `field` of `value`.
///
/// # Errors
///
/// Returns an error when there is no such field or it is not text.
fn text(value: &Value, field: &str) -> io::Result<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| invalid(format!("the event has no text field {field}")))
}

/// Returns an error of an event that cannot be read, with `message`.
fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

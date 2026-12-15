//! The protocol of the agents: which agents there are, where and in which format their
//! configuration is, the hooks gloss registers, the input of a hook and the formats of its answer.
//!
//! Claude Code and Codex send the same fields for the events gloss registers, but for the edit
//! of a file: Claude Code names the file in `tool_input`, Codex sends the patch of `apply_patch`,
//! whose heads name the files.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::deps::fs::Fs;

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
/// Is the key of the hooks in the configuration, both of the whole section and of an entry.
const HOOKS_KEY: &str = "hooks";
/// Is the settings file of Claude Code in the project; it is kept out of the repository.
const CLAUDE_CODE_CONFIG: &str = ".claude/settings.local.json";
/// Is the hooks file of Codex in the home directory: Codex has no file of the project.
const CODEX_CONFIG: &str = ".codex/hooks.json";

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

/// Is a hook: an event of the agent and the command it runs.
pub struct Hook {
    /// Is the name of the event.
    pub event: &'static str,
    /// Is the tools the hook is limited to; `None` for every one.
    pub matcher: Option<&'static str>,
    /// Is the command.
    pub command: String,
}

/// Returns the command every hook of gloss calls: the binary and the subcommand of hooks.
fn hook_command() -> String {
    format!("{} {HOOK_SUBCOMMAND}", env!("CARGO_BIN_NAME"))
}

/// Is what gloss registers with an agent: the configuration file and the hooks.
pub struct Registration {
    /// Is the configuration file.
    pub config: PathBuf,
    /// Is the hooks.
    pub hooks: Vec<Hook>,
    /// Is whether the configuration is shared by every project, as that of Codex in the home
    /// directory: its hooks serve each project connected for the agent.
    pub shared: bool,
}

/// Returns the registration of gloss with `agent` for the project `root`.
///
/// # Errors
///
/// Returns an error when the home directory, where the configuration of Codex lies, is not
/// known.
pub fn registration(fs: &impl Fs, root: &Path, agent: Agent) -> io::Result<Registration> {
    let (config, shared) = match agent {
        Agent::ClaudeCode => (root.join(CLAUDE_CODE_CONFIG), false),
        Agent::Codex => (fs.home_dir()?.join(CODEX_CONFIG), true),
    };
    let hooks = HOOK_EVENTS
        .into_iter()
        .map(|(event, matcher)| Hook {
            event,
            matcher,
            command: hook_command(),
        })
        .collect();

    Ok(Registration {
        config,
        hooks,
        shared,
    })
}

/// Returns the settings files of the agents, from the project root; they may hold tokens of the
/// person.
pub fn private_files() -> &'static [&'static str] {
    &[CLAUDE_CODE_CONFIG]
}

/// Is how to bring the configuration of the agent back to what it was.
pub struct Undo {
    /// Is the configuration file.
    path: PathBuf,
    /// Is its bytes before; `None` when there was no file.
    previous: Option<Vec<u8>>,
}

/// Adds the hooks of `registration` to its configuration file.
///
/// An event that already calls the command is left as it is; everything else in the file is
/// kept with its key order. Returns how to undo the change; `None` when the hooks were there and
/// nothing was written.
///
/// # Errors
///
/// Returns the error, with the path, of a configuration that is not valid JSON; the file is not
/// touched then. Returns the error of a file that could not be read or written.
pub fn register(fs: &impl Fs, registration: &Registration) -> io::Result<Option<Undo>> {
    let path = &registration.config;
    let previous = fs.read(path)?;

    let merged = merged_config(previous.as_deref(), &registration.hooks).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })?;
    let Some(merged) = merged else {
        return Ok(None);
    };

    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent)?;
    }
    fs.write(path, merged.as_bytes())?;

    Ok(Some(Undo {
        path: path.clone(),
        previous,
    }))
}

/// Brings the configuration back to what it was before [`register`].
///
/// A directory created for the configuration stays.
///
/// # Errors
///
/// Returns the error of the file that could not be written or removed.
pub fn undo(fs: &impl Fs, undo: &Undo) -> io::Result<()> {
    match &undo.previous {
        Some(bytes) => fs.write(&undo.path, bytes),
        None => fs.remove_file(&undo.path),
    }
}

/// Removes the hooks of `registration` from its configuration file.
///
/// A hook that runs the command goes; an event entry left without hooks and an event left
/// without entries go too. Everything else in the file is kept with its key order. The file
/// stays even when it is left empty. Returns `false` when there were no such hooks or no file,
/// and nothing was written.
///
/// # Errors
///
/// Returns the error, with the path, of a configuration that is not valid JSON; the file is not
/// touched then. Returns the error of a file that could not be read or written.
pub fn unregister(fs: &impl Fs, registration: &Registration) -> io::Result<bool> {
    let path = &registration.config;
    let Some(existing) = fs.read(path)? else {
        return Ok(false);
    };

    let pruned = pruned_config(&existing, &registration.hooks).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })?;
    let Some(pruned) = pruned else {
        return Ok(false);
    };
    fs.write(path, pruned.as_bytes())?;

    Ok(true)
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

/// Returns the configuration `existing` with `hooks` added, or `None` when every hook is
/// already there.
///
/// Values are changed in place, so every key keeps its position.
///
/// # Errors
///
/// Returns what is wrong when `existing` is not JSON, its root or `hooks` is not an object, or an
/// event is not a list.
fn merged_config(existing: Option<&[u8]>, hooks: &[Hook]) -> Result<Option<String>, String> {
    let mut root: Map<String, Value> = match existing {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|error| error.to_string())?,
        None => Map::new(),
    };
    let section = root
        .entry(HOOKS_KEY)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("`hooks` is not an object")?;

    let mut changed = false;
    for hook in hooks {
        let entries = section
            .entry(hook.event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| format!("`hooks.{}` is not a list", hook.event))?;

        if !entries.iter().any(|entry| calls(entry, &hook.command)) {
            let mut entry = Map::new();
            if let Some(matcher) = hook.matcher {
                entry.insert("matcher".to_owned(), json!(matcher));
            }
            entry.insert(
                HOOKS_KEY.to_owned(),
                json!([{ "type": "command", "command": hook.command }]),
            );
            entries.push(Value::Object(entry));
            changed = true;
        }
    }

    if !changed {
        return Ok(None);
    }

    let mut text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    text.push('\n');

    Ok(Some(text))
}

/// Returns the configuration `existing` with `hooks` removed, or `None` when none of them is
/// there.
///
/// An entry left without hooks and an event left without entries are removed; the rest keeps
/// its position.
///
/// # Errors
///
/// Returns what is wrong when `existing` is not JSON, its root or `hooks` is not an object, or an
/// event is not a list.
fn pruned_config(existing: &[u8], hooks: &[Hook]) -> Result<Option<String>, String> {
    let mut root: Map<String, Value> =
        serde_json::from_slice(existing).map_err(|error| error.to_string())?;
    let Some(section) = root.get_mut(HOOKS_KEY) else {
        return Ok(None);
    };
    let section = section.as_object_mut().ok_or("`hooks` is not an object")?;

    let mut changed = false;
    for hook in hooks {
        let Some(entries) = section.get_mut(hook.event) else {
            continue;
        };
        let entries = entries
            .as_array_mut()
            .ok_or_else(|| format!("`hooks.{}` is not a list", hook.event))?;

        // Only what this removal emptied goes: an empty entry or event of the person stays.
        let mut removed = false;
        entries.retain_mut(|entry| match prune(entry, &hook.command) {
            Pruned::Untouched => true,
            Pruned::Kept => {
                removed = true;
                true
            }
            Pruned::Emptied => {
                removed = true;
                false
            }
        });

        if removed {
            changed = true;
            if entries.is_empty() {
                section.shift_remove(hook.event);
            }
        }
    }

    if !changed {
        return Ok(None);
    }

    let mut text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    text.push('\n');

    Ok(Some(text))
}

/// Is what removing a command did to an event entry.
enum Pruned {
    /// Is an entry that did not run the command.
    Untouched,
    /// Is an entry that ran it and still has other hooks.
    Kept,
    /// Is an entry that ran it and has no hooks left.
    Emptied,
}

/// Removes from the event entry `entry` the hooks that run `command`.
fn prune(entry: &mut Value, command: &str) -> Pruned {
    let Some(hooks) = entry.get_mut(HOOKS_KEY).and_then(Value::as_array_mut) else {
        return Pruned::Untouched;
    };

    let before = hooks.len();
    hooks.retain(|hook| hook.get("command").and_then(Value::as_str) != Some(command));

    if hooks.len() == before {
        Pruned::Untouched
    } else if hooks.is_empty() {
        Pruned::Emptied
    } else {
        Pruned::Kept
    }
}

/// Returns whether the event entry `entry` holds a hook that runs `command`.
fn calls(entry: &Value, command: &str) -> bool {
    let hooks = entry.get(HOOKS_KEY).and_then(Value::as_array);

    hooks.is_some_and(|hooks| {
        hooks
            .iter()
            .any(|hook| hook.get("command").and_then(Value::as_str) == Some(command))
    })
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

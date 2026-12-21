//! The configuration of an agent with the hooks in it: where the file is, its format, and how the
//! hooks of gloss are added and removed without touching what else is there.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{Agent, HOOK_EVENTS, HOOK_SUBCOMMAND};
use crate::PROGRAM;
use crate::deps::fs::Fs;

/// Is the key of the hooks in the configuration, both of the whole section and of an entry.
const HOOKS_KEY: &str = "hooks";
/// Is the settings file of Claude Code in the project; it is kept out of the repository.
const CLAUDE_CODE_CONFIG: &str = ".claude/settings.local.json";
/// Is the hooks file of Codex in the home directory: Codex has no file of the project.
const CODEX_CONFIG: &str = ".codex/hooks.json";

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
    format!("{PROGRAM} {HOOK_SUBCOMMAND}")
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

    let merged = merged_config(previous.as_deref(), &registration.hooks)
        .map_err(|error| invalid(path, &error))?;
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

    let pruned =
        pruned_config(&existing, &registration.hooks).map_err(|error| invalid(path, &error))?;
    let Some(pruned) = pruned else {
        return Ok(false);
    };
    fs.write(path, pruned.as_bytes())?;

    Ok(true)
}

/// Returns the error of the configuration at `path` that `error` says is wrong.
fn invalid(path: &Path, error: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {error}", path.display()),
    )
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

    if changed {
        written(&root).map(Some)
    } else {
        Ok(None)
    }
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

    if changed {
        written(&root).map(Some)
    } else {
        Ok(None)
    }
}

/// Returns the configuration `root` as it is written to the file.
///
/// # Errors
///
/// Returns what is wrong when it cannot be written as JSON.
fn written(root: &Map<String, Value>) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(root).map_err(|error| error.to_string())?;
    text.push('\n');

    Ok(text)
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

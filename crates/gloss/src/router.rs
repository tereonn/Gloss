//! Which feature serves which command, and what to give it.

use crate::deps::Deps;
use crate::deps::programs::Programs;
use crate::deps::stdio::Stdio;
use crate::dialog::{self, DialogError};
use crate::gui::{self, GuiError};
use crate::init::{self, InitError, Missing};
use crate::parser::Command;
use crate::release::{ReleaseError, Version};
use crate::remove::{self, RemoveError};
use crate::text::to_agent::{self, AgentCommand};
use crate::tour::{self, TourError};
use crate::update::{self, UpdateError, Updated, Window};
use crate::{hook, manager, review, text};

/// Calls the handler of `command` with the implementations of `deps`, prints its result and
/// returns the exit code.
pub fn route(command: Command, deps: &Deps) -> i32 {
    // What could not be printed changes nothing: the command is done by then.
    match run(command, deps) {
        Ok(Some(message)) => {
            let _ = deps.stdio.out(&format!("{message}\n"));
            0
        }
        Ok(None) => 0,
        Err(refusal) => {
            let _ = deps.stdio.err(&format!("{refusal}\n"));
            1
        }
    }
}

/// Calls the handler of `command` with the implementations of `deps` and returns the message
/// of what it did, if there is anything to say.
///
/// # Errors
///
/// Returns the message of why the command did not do its work.
fn run(command: Command, deps: &Deps) -> Result<Option<String>, String> {
    let message = match command {
        Command::Init { agent, yes } => {
            let summary = init::run(
                &deps.fs,
                &deps.terminal,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                agent,
                yes,
            )
            .map_err(|error| init_refusal(&error))?;
            text::init_summary(
                summary.agent,
                summary.files,
                summary.binary,
                summary.large,
                summary.unreadable,
                &summary.hooks_file,
                summary.hooks_added,
            )
        }
        Command::Review => {
            review::run(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                deps.programs,
            )
            .map_err(|error| text::review_failed(&error))?;
            return Ok(None);
        }
        Command::Gui { folder } => {
            gui::run(
                &deps.fs,
                &deps.clock,
                &deps.terminal,
                &deps.programs,
                &deps.stdio,
                folder.as_deref(),
            )
            .map_err(|error| gui_refusal(&error))?;
            return Ok(None);
        }
        Command::Manager => {
            let deleted = manager::run(&deps.fs, &deps.terminal, &deps.storage, &deps.scope)
                .map_err(|error| text::manager_failed(&error))?;
            let Some(deleted) = deleted else {
                return Ok(None);
            };
            text::forgotten(deleted.files, &deleted.shrunk)
        }
        Command::Update => {
            let updated = update::run(&deps.fs, &deps.programs, &deps.stdio)
                .map_err(|error| update_refusal(&error))?;
            update_summary(updated)?
        }
        Command::Remove { yes, forced } => {
            let removed = remove::run(&deps.fs, &deps.terminal, &deps.storage, yes, forced)
                .map_err(|error| remove_refusal(&error))?;
            text::remove_summary(
                &removed.root,
                &removed.hooks_removed_from,
                &removed.hooks_kept_in,
            )
        }
        Command::Hook => {
            // An empty input is not JSON, so a failed read reaches the log as an event that
            // cannot be read.
            let input = deps.stdio.read_input().unwrap_or_default();
            // The hook always succeeds: there is an answer or there is none.
            return Ok(hook::run(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                deps.programs.started_by_gloss(),
                &input,
            ));
        }
        Command::Show { dialog } => dialog::show(&deps.fs, &deps.storage, &dialog)
            .map_err(|error| dialog_refusal(AgentCommand::Show, &error))?,
        Command::Take { dialog } => {
            dialog::take(&deps.fs, &deps.storage, &deps.scope, &deps.clock, &dialog)
                .map_err(|error| dialog_refusal(AgentCommand::Take, &error))?
        }
        Command::Reply { dialog, text } => {
            let replied = dialog::reply(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                &dialog,
                &text,
            )
            .map_err(|error| dialog_refusal(AgentCommand::Reply, &error))?;
            to_agent::replied(replied.dialog, replied.changed.as_deref())
        }
        Command::Tour {
            question,
            list,
            stops,
        } => {
            let made = tour::new(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                &question,
                list,
                &stops,
            )
            .map_err(|error| tour_refusal(&error))?;
            to_agent::tour_made(made.tour, made.stops, made.in_turn)
        }
    };

    Ok(Some(message))
}

/// Returns the message of why the tour was not written.
fn tour_refusal(error: &TourError) -> String {
    match error {
        TourError::NotConnected => to_agent::agent_not_connected(AgentCommand::Tour),
        TourError::NoQuestion => to_agent::tour_no_question(),
        TourError::NoIteration => to_agent::tour_no_iteration(),
        TourError::Stops(refused) => to_agent::tour_refused(refused),
        TourError::Io(error) => to_agent::agent_failed(AgentCommand::Tour, error),
    }
}

/// Returns the message of why `command`, a command of a dialog, did nothing.
fn dialog_refusal(command: AgentCommand, error: &DialogError) -> String {
    match error {
        DialogError::NotConnected => to_agent::agent_not_connected(command),
        DialogError::NoDialog(number) => to_agent::no_dialog(command, number),
        DialogError::Closed(id) => to_agent::dialog_closed(command, *id),
        DialogError::NoTurn => to_agent::take_no_turn(),
        DialogError::Taken(id) => to_agent::take_taken(*id),
        DialogError::Empty => to_agent::reply_empty(),
        DialogError::Io(error) => to_agent::agent_failed(command, error),
    }
}

/// Returns the message for the person of why init did not connect the project.
fn init_refusal(error: &InitError) -> String {
    match error {
        InitError::AnotherInit => text::another_init(),
        InitError::AlreadyConnected(root) => text::already_connected(root),
        InitError::Missing(missing) => text::missing_flags(
            missing.contains(&Missing::Agent),
            missing.contains(&Missing::Consent),
        ),
        InitError::Declined => text::declined(),
        InitError::Io(error) => text::init_failed(error),
    }
}

/// Returns the message for the person of what update did, `updated`.
///
/// # Errors
///
/// Returns the message of why the window is not updated, when gloss is.
fn update_summary(updated: Option<Updated>) -> Result<String, String> {
    let from = Version::current();
    let Some(Updated { version, window }) = updated else {
        return Ok(text::updated(from, None, false));
    };

    match window {
        Window::Absent => Ok(text::updated(from, Some(version), false)),
        Window::Updated => Ok(text::updated(from, Some(version), true)),
        Window::DoesNotStart(path, error) => Err(text::update_window_does_not_start(
            version,
            &path,
            &error,
            gui::lacked_webkit(&error),
        )),
        Window::Failed(path, error) => Err(text::update_window_failed(version, &path, &error)),
    }
}

/// Returns the message for the person of why update left gloss as it was.
fn update_refusal(error: &UpdateError) -> String {
    match error {
        UpdateError::Replace(program, error) => text::update_in_use(program, error),
        UpdateError::Release(ReleaseError::NoBuilds) => text::update_no_builds(),
        UpdateError::Release(ReleaseError::NotBuilt(version)) => text::update_not_built(*version),
        UpdateError::Release(ReleaseError::Damaged) => text::update_damaged(),
        // Only gloss itself makes update fail so.
        UpdateError::Release(ReleaseError::DoesNotStart(_, error)) => {
            text::update_does_not_start(error)
        }
        UpdateError::Release(ReleaseError::Io(error)) => text::update_failed(error),
    }
}

/// Returns the message for the person of why gui opened no window.
fn gui_refusal(error: &GuiError) -> String {
    match error {
        GuiError::NoTerminal(version) => text::gui_no_terminal(*version),
        GuiError::Declined => text::gui_declined(),
        GuiError::Broken(window, error) => {
            text::gui_broken(window, error, gui::lacked_webkit(error))
        }
        GuiError::NoWebKit => text::gui_no_webkit(),
        GuiError::CannotOpen(error) => text::gui_cannot_open(error),
        GuiError::Replace(window, error) => text::gui_in_use(window, error),
        GuiError::Release(ReleaseError::NoBuilds) => text::gui_no_builds(),
        GuiError::Release(ReleaseError::NotBuilt(version)) => text::gui_not_built(*version),
        GuiError::Release(ReleaseError::Damaged) => text::gui_damaged(),
        GuiError::Release(ReleaseError::DoesNotStart(_, error)) => {
            text::gui_does_not_start(error, gui::lacked_webkit(error))
        }
        GuiError::Release(ReleaseError::Io(error)) => text::gui_failed(error),
    }
}

/// Returns the message for the person of why remove did not disconnect the project.
fn remove_refusal(error: &RemoveError) -> String {
    match error {
        RemoveError::NotProjectRoot(service_dir) => text::remove_not_root(service_dir),
        RemoveError::MissingConsent => text::remove_missing_yes(),
        RemoveError::Declined => text::remove_declined(),
        RemoveError::Io(error) => text::remove_failed(error),
    }
}

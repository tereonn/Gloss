//! Which feature serves which command, and what to give it.

use crate::deps::Deps;
use crate::deps::programs::Programs;
use crate::deps::stdio::Stdio;
use crate::dialog::{self, DialogError};
use crate::init::{self, InitError, Missing};
use crate::parser::Command;
use crate::release::{ReleaseError, Version};
use crate::remove::{self, RemoveError};
use crate::text::AgentCommand;
use crate::tour::{self, TourError};
use crate::{hook, review, text, update};

/// Calls the handler of `command` with the implementations of `deps`, prints its result and
/// returns the exit code.
pub fn route(command: Command, deps: &Deps) -> i32 {
    match command {
        Command::Init { agent, yes } => {
            let init = init::run(
                &deps.fs,
                &deps.terminal,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                agent,
                yes,
            );
            match init {
                Ok(summary) => {
                    let message = text::init_summary(
                        summary.agent,
                        summary.files,
                        summary.binary,
                        summary.large,
                        summary.unreadable,
                        &summary.hooks_file,
                        summary.hooks_added,
                    );
                    let _ = deps.stdio.out(&message);
                    0
                }
                Err(error) => {
                    let _ = deps.stdio.err(&format!("{}\n", init_refusal(&error)));
                    1
                }
            }
        }
        Command::Review => {
            let left = review::run(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                deps.programs,
            );
            match left {
                Ok(()) => 0,
                Err(error) => {
                    let _ = deps
                        .stdio
                        .err(&format!("{}\n", text::review_failed(&error)));
                    1
                }
            }
        }
        Command::Update => match update::run(&deps.fs, &deps.programs, &deps.stdio) {
            Ok(updated) => {
                let message = text::updated(Version::current(), updated);
                let _ = deps.stdio.out(&format!("{message}\n"));
                0
            }
            Err(error) => {
                let _ = deps.stdio.err(&format!("{}\n", update_refusal(&error)));
                1
            }
        },
        Command::Remove { yes, forced } => {
            match remove::run(&deps.fs, &deps.terminal, &deps.storage, yes, forced) {
                Ok(removed) => {
                    let message = text::remove_summary(
                        &removed.root,
                        &removed.hooks_removed_from,
                        &removed.hooks_kept_in,
                    );
                    let _ = deps.stdio.out(&message);
                    0
                }
                Err(error) => {
                    let _ = deps.stdio.err(&format!("{}\n", remove_refusal(&error)));
                    1
                }
            }
        }
        Command::Hook => {
            // An empty input is not JSON, so a failed read reaches the log as an event that
            // cannot be read.
            let input = deps.stdio.read_input().unwrap_or_default();
            let answer = hook::run(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                deps.programs.started_by_gloss(),
                &input,
            );
            if let Some(answer) = answer {
                // The hook always succeeds: an answer the agent did not take changes nothing.
                let _ = deps.stdio.out(&format!("{answer}\n"));
            }
            0
        }
        Command::Show { dialog } => match dialog::show(&deps.fs, &deps.storage, &dialog) {
            Ok(shown) => {
                let message = text::dialog_shown(
                    &shown.dialog,
                    shown.code.as_deref(),
                    shown.now.as_ref(),
                    &shown.numbers,
                    &shown.diffs,
                    &shown.requests,
                );
                let _ = deps.stdio.out(&message);
                0
            }
            Err(error) => {
                let refusal = dialog_refusal(AgentCommand::Show, &error);
                let _ = deps.stdio.err(&format!("{refusal}\n"));
                1
            }
        },
        Command::Take { dialog } => {
            match dialog::take(&deps.fs, &deps.storage, &deps.scope, &deps.clock, &dialog) {
                Ok(shown) => {
                    let message = text::dialog_taken(
                        &shown.dialog,
                        shown.code.as_deref(),
                        shown.now.as_ref(),
                        &shown.numbers,
                        &shown.diffs,
                        &shown.requests,
                    );
                    let _ = deps.stdio.out(&message);
                    0
                }
                Err(error) => {
                    let refusal = dialog_refusal(AgentCommand::Take, &error);
                    let _ = deps.stdio.err(&format!("{refusal}\n"));
                    1
                }
            }
        }
        Command::Reply { dialog, text } => {
            let replied = dialog::reply(
                &deps.fs,
                &deps.storage,
                &deps.scope,
                &deps.clock,
                &dialog,
                &text,
            );
            match replied {
                Ok(replied) => {
                    let message = text::replied(replied.dialog, replied.changed.as_deref());
                    let _ = deps.stdio.out(&format!("{message}\n"));
                    0
                }
                Err(error) => {
                    let refusal = dialog_refusal(AgentCommand::Reply, &error);
                    let _ = deps.stdio.err(&format!("{refusal}\n"));
                    1
                }
            }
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
            );
            match made {
                Ok(made) => {
                    let message = text::tour_made(made.tour, made.stops, made.in_turn);
                    let _ = deps.stdio.out(&format!("{message}\n"));
                    0
                }
                Err(error) => {
                    let _ = deps.stdio.err(&format!("{}\n", tour_refusal(&error)));
                    1
                }
            }
        }
    }
}

/// Returns the message of why the tour was not written.
fn tour_refusal(error: &TourError) -> String {
    match error {
        TourError::NotConnected => text::agent_not_connected(AgentCommand::Tour),
        TourError::NoQuestion => text::tour_no_question(),
        TourError::NoIteration => text::tour_no_iteration(),
        TourError::Stops(refused) => text::tour_refused(refused),
        TourError::Io(error) => text::agent_failed(AgentCommand::Tour, error),
    }
}

/// Returns the message of why `command`, a command of a dialog, did nothing.
fn dialog_refusal(command: AgentCommand, error: &DialogError) -> String {
    match error {
        DialogError::NotConnected => text::agent_not_connected(command),
        DialogError::NoDialog(number) => text::no_dialog(command, number),
        DialogError::Closed(id) => text::dialog_closed(command, *id),
        DialogError::NoTurn => text::take_no_turn(),
        DialogError::Taken(id) => text::take_taken(*id),
        DialogError::Empty => text::reply_empty(),
        DialogError::Io(error) => text::agent_failed(command, error),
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

/// Returns the message for the person of why update left gloss as it was.
fn update_refusal(error: &ReleaseError) -> String {
    match error {
        ReleaseError::NoBuilds => text::update_no_builds(),
        ReleaseError::NotBuilt(version) => text::update_not_built(*version),
        ReleaseError::Damaged => text::update_damaged(),
        ReleaseError::DoesNotStart(error) => text::update_does_not_start(error),
        ReleaseError::Io(error) => text::update_failed(error),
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

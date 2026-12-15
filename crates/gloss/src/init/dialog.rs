//! The dialog of init: the agent to connect gloss for and the person's consent to register its
//! hooks.

use std::path::Path;

use super::{InitError, Missing};
use crate::agent::{self, Agent};
use crate::deps::fs::Fs;
use crate::deps::terminal::Terminal;
use crate::text;

/// Returns the agent and makes sure the person agrees to register its hooks in the project
/// `root`.
///
/// `agent` and `consent` are the answers known in advance. What they leave open is asked in the
/// terminal; before the consent the person sees the file and the hooks of the registration.
///
/// # Errors
///
/// Returns [`InitError::Missing`] with no one to ask, [`InitError::Declined`] when the person
/// does not agree or the input ends, and [`InitError::Io`] when the terminal fails or the
/// registration is not known.
pub fn choose(
    fs: &impl Fs,
    terminal: &impl Terminal,
    root: &Path,
    agent: Option<Agent>,
    consent: bool,
) -> Result<Agent, InitError> {
    if !terminal.is_interactive() {
        let mut missing = Vec::new();
        if agent.is_none() {
            missing.push(Missing::Agent);
        }
        if !consent {
            missing.push(Missing::Consent);
        }
        if !missing.is_empty() {
            return Err(InitError::Missing(missing));
        }
    }

    let agent = match agent {
        Some(agent) => agent,
        None => ask_agent(terminal)?,
    };

    if !consent {
        let registration = agent::registration(fs, root, agent)?;

        if !terminal.confirm(&text::consent_question(&registration))? {
            return Err(InitError::Declined);
        }
    }

    Ok(agent)
}

/// Asks the person to pick an agent, until the answer is one of the offered numbers.
///
/// # Errors
///
/// Returns [`InitError::Declined`] when the input ends, [`InitError::Io`] when the terminal
/// fails.
fn ask_agent(terminal: &impl Terminal) -> Result<Agent, InitError> {
    let question = text::agent_question(&Agent::ALL);

    loop {
        let Some(answer) = terminal.ask(&question)? else {
            return Err(InitError::Declined);
        };

        let picked = answer
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
            .and_then(|index| Agent::ALL.get(index));

        if let Some(&agent) = picked {
            return Ok(agent);
        }
    }
}

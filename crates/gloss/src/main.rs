//! Keeps a reviewer's comments on an agent's work outside the sources.

mod acp;
mod agent;
mod carry;
mod deps;
mod dialog;
mod diff;
mod follow;
mod hook;
mod init;
mod log;
mod manager;
mod news;
mod parser;
mod path;
mod project;
mod reconcile;
mod record;
mod release;
mod remove;
mod report_once;
mod review;
mod router;
mod rules;
mod syntax;
mod target;
mod text;
mod tour;
mod turn;
mod update;

use std::process::ExitCode;

use crate::deps::Deps;
use crate::deps::clock::SystemClock;
use crate::deps::fs::OsFs;
use crate::deps::programs::OsPrograms;
use crate::deps::scope::GitScope;
use crate::deps::stdio::{OsStdio, Stdio};
use crate::deps::storage::SqliteStorage;
use crate::deps::terminal::StdTerminal;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let deps = Deps {
        fs: OsFs,
        storage: SqliteStorage,
        scope: GitScope,
        clock: SystemClock,
        terminal: StdTerminal,
        stdio: OsStdio,
        programs: OsPrograms,
    };

    let code = match parser::parse(&args) {
        Ok(command) => router::route(command, &deps),
        Err(usage) => {
            let _ = if usage.exit_code == 0 {
                deps.stdio.out(&usage.text)
            } else {
                deps.stdio.err(&usage.text)
            };
            usage.exit_code
        }
    };

    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

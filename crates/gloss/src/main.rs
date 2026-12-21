//! Keeps a reviewer's comments on an agent's work outside the sources.

use std::process::ExitCode;

use gloss::deps::Deps;
use gloss::deps::clock::SystemClock;
use gloss::deps::fs::OsFs;
use gloss::deps::programs::OsPrograms;
use gloss::deps::scope::GitScope;
use gloss::deps::stdio::{OsStdio, Stdio};
use gloss::deps::storage::SqliteStorage;
use gloss::deps::terminal::StdTerminal;
use gloss::{parser, router};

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

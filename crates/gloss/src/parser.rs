//! The syntax of the command line: the names of the subcommands and flags, `clap`, the help.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::Parser;
use clap::builder::PossibleValuesParser;

use crate::PROGRAM;
use crate::agent::{self, Agent};

/// Is what the person asked gloss to do.
pub enum Command {
    /// Is connecting gloss to the project: the agent and `--yes` as given.
    Init { agent: Option<Agent>, yes: bool },
    /// Is the review in the terminal.
    Review,
    /// Is the review in the window, over `folder` as given; the current directory when `None`.
    Gui { folder: Option<OsString> },
    /// Is choosing in the terminal which files gloss follows.
    Manager,
    /// Is disconnecting gloss from the project: `--yes` and `--forced` as given; `forced`
    /// includes `yes`.
    Remove { yes: bool, forced: bool },
    /// Is replacing gloss itself with the latest release.
    Update,
    /// Is an event of the agent, sent by its hook.
    Hook,
    /// Is showing the dialog numbered `dialog`, as given.
    Show { dialog: String },
    /// Is the agent taking the dialog numbered `dialog`, as given.
    Take { dialog: String },
    /// Is the agent's answer `text` to the dialog numbered `dialog`, as given.
    Reply { dialog: String, text: String },
    /// Is the agent's tour answering `question` with `stops`, as given; a set of places
    /// without order when `list`.
    Tour {
        question: String,
        list: bool,
        stops: Vec<String>,
    },
}

/// Is help, or arguments that are not valid: the text for the person and the exit code.
pub struct Usage {
    /// Is the text.
    pub text: String,
    /// Is the exit code: 0 for help and the version, otherwise an error.
    pub exit_code: i32,
}

/// Returns the command of the command line `args`; `args[0]` is the name of the program.
///
/// # Errors
///
/// Returns [`Usage`] for help, the version, or arguments that are not valid.
pub fn parse(args: &[String]) -> Result<Command, Usage> {
    let cli = Cli::try_parse_from(args).map_err(|error| Usage {
        text: error.render().to_string(),
        exit_code: error.exit_code(),
    })?;

    Ok(match cli.command {
        Some(Subcommand::Init(args)) => Command::Init {
            agent: args
                .agent
                .and_then(|id| Agent::ALL.into_iter().find(|agent| agent.id() == id)),
            yes: args.yes,
        },
        // `gloss` alone is the review.
        Some(Subcommand::Review) | None => Command::Review,
        Some(Subcommand::Gui(args)) => Command::Gui {
            folder: args.folder.map(PathBuf::into_os_string),
        },
        Some(Subcommand::Manager) => Command::Manager,
        Some(Subcommand::Remove(args)) => Command::Remove {
            yes: args.yes || args.forced,
            forced: args.forced,
        },
        Some(Subcommand::Update) => Command::Update,
        Some(Subcommand::Hook) => Command::Hook,
        Some(Subcommand::Dialog(DialogCommand::Show(args))) => Command::Show { dialog: args.id },
        Some(Subcommand::Dialog(DialogCommand::Take(args))) => Command::Take { dialog: args.id },
        Some(Subcommand::Dialog(DialogCommand::Reply(args))) => Command::Reply {
            dialog: args.id,
            text: args.message,
        },
        Some(Subcommand::Tour(TourCommand::New(args))) => Command::Tour {
            question: args.question,
            list: args.list,
            stops: args.stops,
        },
    })
}

/// Records an agent's work by iterations and keeps a reviewer's comments outside the sources.
///
/// Without a command, opens the review.
#[derive(clap::Parser)]
#[command(name = PROGRAM, version)]
struct Cli {
    /// Is the command; `None` is the review.
    #[command(subcommand)]
    command: Option<Subcommand>,
}

/// Is the commands of gloss.
#[derive(clap::Subcommand)]
enum Subcommand {
    /// Connect gloss to the project in the current directory.
    Init(InitArgs),
    /// Review the agent's work in the terminal; the same as `gloss` alone.
    Review,
    /// Review in a window; asks to download the window, gloss-gui, when it is not installed.
    Gui(GuiArgs),
    /// Choose which files gloss follows, and delete files from its history.
    Manager,
    /// Disconnect gloss: remove its hooks and its directory with the whole history.
    /// Run in the project root.
    Remove(RemoveArgs),
    /// Update gloss itself to the latest release.
    Update,
    /// Receive an event of the agent; called by the agent's hooks.
    #[command(name = agent::HOOK_SUBCOMMAND, hide = true)]
    Hook,
    /// Read and answer the reviewer's dialogs; used by the agent.
    #[command(subcommand)]
    Dialog(DialogCommand),
    /// Point the reviewer to places in the code; used by the agent.
    #[command(subcommand)]
    Tour(TourCommand),
}

/// Is the commands of `gloss tour`.
#[derive(clap::Subcommand)]
enum TourCommand {
    /// Answer a question of the reviewer with places in the code, which they walk in order.
    New(TourArgs),
}

/// Is the arguments of `gloss tour new`.
#[derive(clap::Args)]
struct TourArgs {
    /// The places are a set without order, not a route: they are not numbered.
    #[arg(long)]
    list: bool,
    /// The question the tour answers.
    question: String,
    /// A place: `path`, `path:line` or `path:first-last` from the project root, with
    /// `=note` after it; quote it when the note has spaces.
    #[arg(required = true)]
    stops: Vec<String>,
}

/// Is the commands of `gloss dialog`.
#[derive(clap::Subcommand)]
enum DialogCommand {
    /// Show a dialog of the reviewer: the lines it is about and its messages.
    Show(ShowArgs),
    /// Take a dialog before changing code for it; what you change until you answer is its.
    Take(ShowArgs),
    /// Answer a dialog of the reviewer.
    Reply(ReplyArgs),
}

/// Is the arguments of `gloss dialog show` and `gloss dialog take`.
#[derive(clap::Args)]
struct ShowArgs {
    /// Number of the dialog.
    id: String,
}

/// Is the arguments of `gloss dialog reply`.
#[derive(clap::Args)]
struct ReplyArgs {
    /// Number of the dialog.
    id: String,
    /// Text of the answer.
    #[arg(short, long)]
    message: String,
}

/// Is the arguments of `gloss init`.
#[derive(clap::Args)]
struct InitArgs {
    /// Agent to connect gloss for; asked when not given.
    #[arg(long, value_parser = agent_ids())]
    agent: Option<String>,
    /// Register the agent's hooks without asking.
    #[arg(long)]
    yes: bool,
}

/// Is the arguments of `gloss gui`.
#[derive(clap::Args)]
struct GuiArgs {
    /// Folder of the project; the current one when not given.
    folder: Option<PathBuf>,
}

/// Is the arguments of `gloss remove`.
#[derive(clap::Args)]
struct RemoveArgs {
    /// Disconnect without asking; hooks in a configuration shared by all projects are asked
    /// about, or kept when there is no terminal.
    #[arg(long)]
    yes: bool,
    /// Disconnect without asking and remove the hooks from shared configurations too.
    #[arg(long)]
    forced: bool,
}

/// Returns the values `--agent` takes: the names of the agents on the command line.
fn agent_ids() -> PossibleValuesParser {
    PossibleValuesParser::new(Agent::ALL.map(Agent::id))
}

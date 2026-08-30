//! Command-line grammar.
//!
//! Parsing lives here alone so the argument surface can be tested without
//! touching a repository.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

/// Review and cryptographically approve a repository's declared symbol surface.
#[derive(Debug, Parser)]
#[command(
    name = "symbol-gate",
    version,
    about = "Review and cryptographically approve a repository's declared symbol surface.",
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Write exactly one JSON value on stdout and nothing else.
    #[arg(long, global = true)]
    pub json: bool,

    /// Run as if started from this directory.
    #[arg(short = 'C', long = "directory", value_name = "PATH", global = true)]
    pub directory: Option<PathBuf>,

    /// The command to run.
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// The name reported in the JSON envelope's `command` field.
    pub fn command_name(&self) -> String {
        self.command.name()
    }
}

/// A top-level command.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create repository identity and an extraction policy scaffold.
    Init(InitArgs),

    /// Build the current canonical surface from source.
    Scan,

    /// Report whether the current surface is approved, and what differs.
    Status,

    /// Questions the reviewer asked, and where to answer them.
    Feedback,

    /// Check current source against signed approval evidence.
    ///
    /// Takes no arguments. The keys approval is checked against are the ones
    /// committed at `.symbol-gate/trusted_keys`, and there is no way to name
    /// another set.
    Verify,

    /// Serve the review application for this repository.
    Serve(ServeArgs),

    /// Sign reviewed declarations with an agent's key from `AGENT_NSEC`.
    ///
    /// For a headless reviewing agent. It signs the exact current text of each
    /// named symbol into `.symbol-gate/approved/` and commits nothing.
    Sign(SignArgs),
}

impl Command {
    /// The stable command name, as it is typed.
    pub fn name(&self) -> String {
        match self {
            Command::Init(_) => "init".into(),
            Command::Scan => "scan".into(),
            Command::Status => "status".into(),
            Command::Feedback => "feedback".into(),
            Command::Verify => "verify".into(),
            Command::Serve(_) => "serve".into(),
            Command::Sign(_) => "sign".into(),
        }
    }
}

/// Arguments to `symbol-gate init`.
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Repository root to initialize; defaults to the current directory.
    #[arg(long, value_name = "PATH")]
    pub root: Option<PathBuf>,

    /// Extractor preset to configure; repeatable. Detected when omitted.
    #[arg(long = "preset", value_name = "ID")]
    pub preset: Vec<String>,

    /// Repository-relative source root to put in scope; repeatable. Detected when omitted.
    #[arg(long = "source-root", value_name = "PATH")]
    pub source_root: Vec<String>,

    /// Replace an existing configuration instead of refusing.
    #[arg(long)]
    pub force: bool,
}

/// Arguments to `symbol-gate serve`.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Port to listen on; defaults to a fixed port (Symbol Gate's own Nostr
    /// approval kind, 29999) so the review URL survives a restart. Pass `0`
    /// to ask for an ephemeral port instead, for example to run a second
    /// `serve` for another repository alongside this one.
    #[arg(long, value_name = "PORT")]
    pub port: Option<u16>,

    /// Do not open a browser window.
    #[arg(long = "no-open")]
    pub no_open: bool,
}

/// Arguments to `symbol-gate sign`.
#[derive(Debug, Args)]
pub struct SignArgs {
    /// Readable symbol paths to sign, e.g. `fava::Fava::builder`. Repeatable.
    #[arg(value_name = "SYMBOL")]
    pub symbols: Vec<String>,

    /// Sign every reviewable declaration that has no signature yet.
    #[arg(long, conflicts_with = "symbols")]
    pub all: bool,
}

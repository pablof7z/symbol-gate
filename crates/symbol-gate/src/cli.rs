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

    /// Review the difference between the signed surface and the current one.
    ///
    /// With no subcommand, opens the review application in a browser.
    Review(ReviewArgs),

    /// Questions the reviewer asked, and where to answer them.
    Feedback,

    /// Check current source against signed approval evidence.
    Verify(VerifyArgs),

    /// The user-local trust store of approval keys.
    Trust(TrustArgs),

    /// The user-local signer configuration.
    Signer(SignerArgs),

    /// Serve the review application for this repository.
    Serve(ServeArgs),
}

impl Command {
    /// The stable command name, as it is typed.
    pub fn name(&self) -> String {
        match self {
            Command::Init(_) => "init".into(),
            Command::Scan => "scan".into(),
            Command::Status => "status".into(),
            Command::Review(args) => match &args.command {
                Some(command) => format!("review {}", command.name()),
                None => "review".into(),
            },
            Command::Feedback => "feedback".into(),
            Command::Verify(_) => "verify".into(),
            Command::Trust(args) => format!("trust {}", args.command.name()),
            Command::Signer(args) => format!("signer {}", args.command.name()),
            Command::Serve(_) => "serve".into(),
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

/// The `review` command group.
#[derive(Debug, Args)]
pub struct ReviewArgs {
    /// The review subcommand; omitted, `review` opens the review application.
    #[command(subcommand)]
    pub command: Option<ReviewCommand>,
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

/// A `review` subcommand.
///
/// Two, because there are only two things to do without a browser: see what has
/// no signature yet, and sign it. Signing *is* approval, so there is nothing to
/// start, nothing to approve separately, and no session to be stale.
#[derive(Debug, Subcommand)]
pub enum ReviewCommand {
    /// Show every declaration that has no signature yet, with its text.
    List,

    /// Sign every declaration that has no signature yet.
    ///
    /// Signing needs a Nostr key. The primary path is NIP-07 in the review web
    /// application — run `symbol-gate serve`. From the command line there is no
    /// signing path at all unless a signer command is configured, because the
    /// key never reaches Symbol Gate.
    ///
    /// Signs only what is not already covered, so running it twice is not
    /// running it twice.
    Sign(SignArgs),
}

impl ReviewCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            ReviewCommand::List => "list",
            ReviewCommand::Sign(_) => "sign",
        }
    }
}

/// Arguments to `symbol-gate review sign`.
#[derive(Debug, Args)]
pub struct SignArgs {
    /// Sign by running this command; put it last, since it consumes the rest of the line.
    ///
    /// The command receives the unsigned Nostr event on stdin with
    /// `SYMBOL_GATE_SIGNER_CONTRACT=1` and writes the signed event on stdout.
    /// There is no "sign with this private key" flag: Symbol Gate never reads,
    /// stores, or transmits a private key.
    #[arg(
        long = "signer-command",
        value_name = "ARGV",
        num_args = 1..,
        allow_hyphen_values = true
    )]
    pub signer_command: Vec<String>,

}

/// Arguments to `symbol-gate verify`.
#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// File of Nostr public keys to accept approvals from.
    ///
    /// Never read from repository contents: a key a repository names has no
    /// authority over that repository.
    #[arg(long = "trusted-key", value_name = "PATH")]
    pub trusted_key: Option<PathBuf>,

    /// Accept approvals from the user-local trust store.
    ///
    /// Opt-in on every invocation, never a fallback. That store is shared by
    /// every repository on this machine, and an extractor is a
    /// repository-configured command that runs unsandboxed as you — so
    /// reviewing one hostile repository can leave a key behind that a later,
    /// unrelated `verify` would otherwise honor.
    #[arg(long = "trusted-store")]
    pub trusted_store: bool,


}

/// The `trust` command group.
#[derive(Debug, Args)]
pub struct TrustArgs {
    /// The trust subcommand.
    #[command(subcommand)]
    pub command: TrustCommand,
}

/// A `trust` subcommand.
#[derive(Debug, Subcommand)]
pub enum TrustCommand {
    /// Add a Nostr public key to the user-local trust store.
    Add {
        /// A file of Nostr public keys: `npub1...` or 64 lowercase hex, one per
        /// line, `#` comments allowed.
        pubkey_path: PathBuf,
    },

    /// List the keys in the user-local trust store.
    List,
}

impl TrustCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            TrustCommand::Add { .. } => "add",
            TrustCommand::List => "list",
        }
    }
}

/// The `signer` command group.
#[derive(Debug, Args)]
pub struct SignerArgs {
    /// The signer subcommand.
    #[command(subcommand)]
    pub command: SignerCommand,
}

/// A `signer` subcommand.
#[derive(Debug, Subcommand)]
pub enum SignerCommand {
    /// Record the external command that signs approvals headlessly.
    ///
    /// There is no key-path form: Symbol Gate never touches a private key.
    Set(SignerSetArgs),
}

impl SignerCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            SignerCommand::Set(_) => "set",
        }
    }
}

/// Arguments to `symbol-gate signer set`.
#[derive(Debug, Args)]
pub struct SignerSetArgs {
    /// Sign by running this command; put it last, since it consumes the rest of the line.
    ///
    /// The command receives the unsigned Nostr event JSON on stdin with
    /// `SYMBOL_GATE_SIGNER_CONTRACT=1`, and writes the signed event JSON to
    /// stdout. This is the headless path — a NIP-46 bunker, or a CI signer that
    /// holds an nsec. The primary path is NIP-07 in the review web application,
    /// which needs no configuration here at all.
    #[arg(
        long = "command",
        value_name = "ARGV",
        num_args = 1..,
        allow_hyphen_values = true
    )]
    pub command: Vec<String>,
}

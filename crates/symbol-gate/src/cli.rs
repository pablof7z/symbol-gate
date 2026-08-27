//! Command-line grammar.
//!
//! Parsing lives here alone so the argument surface can be tested without
//! touching a repository.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use symbol_gate_core::symbol::SymbolKey;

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

    /// Reviewer feedback that blocks signing.
    Feedback(FeedbackArgs),

    /// Symbol-owned Markdown notes.
    Notes(NotesArgs),

    /// Check current source against signed approval evidence.
    Verify(VerifyArgs),

    /// The user-local trust store of approval keys.
    Trust(TrustArgs),

    /// The user-local signer configuration.
    Signer(SignerArgs),

    /// Signed labels attached to exact symbols.
    Label(LabelArgs),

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
            Command::Feedback(args) => format!("feedback {}", args.command.name()),
            Command::Notes(args) => format!("notes {}", args.command.name()),
            Command::Verify(_) => "verify".into(),
            Command::Trust(args) => format!("trust {}", args.command.name()),
            Command::Signer(args) => format!("signer {}", args.command.name()),
            Command::Label(args) => format!("label {}", args.command.name()),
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

/// The `label` command group.
#[derive(Debug, Args)]
pub struct LabelArgs {
    /// The label subcommand.
    #[command(subcommand)]
    pub command: LabelCommand,
}

/// A `label` subcommand.
#[derive(Debug, Subcommand)]
pub enum LabelCommand {
    /// Attach labels to one exact symbol, replacing any it already carries.
    ///
    /// A label is part of the signed policy and part of that symbol's canonical
    /// content, so setting one moves the policy digest — `verify` answers
    /// `policy_changed` until the change is signed — and reopens that one symbol
    /// for review. It never creates a parent, a grouping, or a node of any kind.
    ///
    /// With no values this clears the symbol's labels, exactly like `clear`.
    Set {
        /// Canonical symbol key, for example `rust::pkg:a/struct:B`.
        #[arg(value_parser = parse_symbol_key)]
        symbol_key: SymbolKey,
        /// Label values; sorted and deduplicated before they are written.
        value: Vec<String>,
    },

    /// Remove every label from one exact symbol.
    Clear {
        /// Canonical symbol key, for example `rust::pkg:a/struct:B`.
        #[arg(value_parser = parse_symbol_key)]
        symbol_key: SymbolKey,
    },

    /// List the labels recorded in the signed policy.
    List {
        /// Show only the labels attached to this exact symbol.
        #[arg(long = "symbol", value_name = "SYMBOL_KEY", value_parser = parse_symbol_key)]
        symbol: Option<SymbolKey>,
    },
}

impl LabelCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            LabelCommand::Set { .. } => "set",
            LabelCommand::Clear { .. } => "clear",
            LabelCommand::List { .. } => "list",
        }
    }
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
#[derive(Debug, Subcommand)]
pub enum ReviewCommand {
    /// Rescan and derive the review session from the signed and current surfaces.
    Start,

    /// List every item in the current review session.
    List,

    /// Approve exactly one review item.
    ///
    /// Approval binds one item digest. It is never inherited by a parent, a
    /// child, a sibling, or a later version of the same symbol.
    Approve {
        /// The review item id, as reported by `review list`.
        item_id: String,
    },

    /// Withdraw an approval, returning one item to pending.
    ///
    /// Never the reverse of a mistake elsewhere: this touches exactly the item
    /// named, and the surface stays unapproved until it is decided again.
    Unapprove {
        /// The review item id, as reported by `review list`.
        item_id: String,
    },

    /// Attach reviewer feedback to one item, blocking signing until it is cleared.
    Feedback {
        /// The review item id, as reported by `review list`.
        item_id: String,
        /// What needs to change. Remaining words are joined with single spaces.
        #[arg(required = true, num_args = 1..)]
        message: Vec<String>,
    },

    /// Withdraw feedback from one item, returning it to pending.
    ClearFeedback {
        /// The review item id, as reported by `review list`.
        item_id: String,
    },

    /// Rescan, recheck readiness, and sign the exact current surface.
    ///
    /// Signing needs a Nostr key. The primary path is NIP-07 in the review web
    /// application — run `symbol-gate serve`. From the command line there is no
    /// signing path at all unless a signer command is configured, because the
    /// key never reaches Symbol Gate.
    Sign(SignArgs),
}

impl ReviewCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            ReviewCommand::Start => "start",
            ReviewCommand::List => "list",
            ReviewCommand::Approve { .. } => "approve",
            ReviewCommand::Unapprove { .. } => "unapprove",
            ReviewCommand::Feedback { .. } => "feedback",
            ReviewCommand::ClearFeedback { .. } => "clear-feedback",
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

    /// Sign an extraction-policy change along with the surface.
    ///
    /// A policy edit that changes no symbol produces no review items, so
    /// signing would bind a new policy digest with nothing shown to a reviewer.
    /// Two such edits are sharp: `unindexed_files = "allow_unreported"` turns a
    /// coverage failure into silence, and `env` injects environment into a
    /// process that runs on every `verify`.
    #[arg(long = "policy-change")]
    pub policy_change: bool,

    /// Adopt the current surface as this repository's first signed baseline.
    ///
    /// Required to sign a repository that has no approval evidence, and refused
    /// once it has: adopting an existing surface is never implicit.
    #[arg(long)]
    pub baseline: bool,
}

/// The `feedback` command group.
#[derive(Debug, Args)]
pub struct FeedbackArgs {
    /// The feedback subcommand.
    #[command(subcommand)]
    pub command: FeedbackCommand,
}

/// A `feedback` subcommand.
#[derive(Debug, Subcommand)]
pub enum FeedbackCommand {
    /// List every unresolved reviewer concern in the current session.
    List,

    /// Write the collaborative feedback export into the repository.
    ///
    /// The export at `.symbol-gate/feedback/current.json` is a convenience for
    /// coding agents. It is not reviewer state: editing or deleting it never
    /// clears feedback, and never approves anything.
    Export,
}

impl FeedbackCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            FeedbackCommand::List => "list",
            FeedbackCommand::Export => "export",
        }
    }
}

/// The `notes` command group.
#[derive(Debug, Args)]
pub struct NotesArgs {
    /// The notes subcommand.
    #[command(subcommand)]
    pub command: NotesCommand,
}

/// A `notes` subcommand.
#[derive(Debug, Subcommand)]
pub enum NotesCommand {
    /// Print the repository-relative path of a symbol's note.
    Path {
        /// Canonical symbol key, for example `rust::pkg:a/struct:B`.
        #[arg(value_parser = parse_symbol_key)]
        symbol_key: SymbolKey,
    },

    /// Print a symbol's note.
    Show {
        /// Canonical symbol key, for example `rust::pkg:a/struct:B`.
        #[arg(value_parser = parse_symbol_key)]
        symbol_key: SymbolKey,
    },

    /// Copy one symbol's note to another symbol key.
    ///
    /// The original is preserved as history rather than moved, and an existing
    /// destination note is refused rather than overwritten.
    ///
    /// This records the reviewer's assertion that two symbols are connected. It
    /// is not a claim by Symbol Gate that they are the same declaration: a
    /// rename is a removal plus an addition, and nothing here detects renames.
    Migrate {
        /// The symbol whose note is copied.
        #[arg(value_parser = parse_symbol_key)]
        from_symbol_key: SymbolKey,
        /// The symbol that receives the copy.
        #[arg(value_parser = parse_symbol_key)]
        to_symbol_key: SymbolKey,
    },

    /// Replace a symbol note's body with the contents of a file.
    Edit {
        /// Canonical symbol key, for example `rust::pkg:a/struct:B`.
        #[arg(value_parser = parse_symbol_key)]
        symbol_key: SymbolKey,
        /// File whose contents become the note body; `-` reads standard input.
        #[arg(long = "body-file", value_name = "PATH")]
        body_file: PathBuf,
        /// Refuse the write unless the note's current bytes hash to this digest.
        ///
        /// The digest is the `content_digest` reported by `notes path` and
        /// `notes show`. Without it the write is unconditional.
        #[arg(long = "if-unchanged", value_name = "SHA256")]
        if_unchanged: Option<String>,
    },
}

impl NotesCommand {
    /// The stable subcommand name.
    pub fn name(&self) -> &'static str {
        match self {
            NotesCommand::Path { .. } => "path",
            NotesCommand::Show { .. } => "show",
            NotesCommand::Edit { .. } => "edit",
            NotesCommand::Migrate { .. } => "migrate",
        }
    }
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

    /// Refuse an approval whose sequence is below this value.
    #[arg(long = "min-sequence", value_name = "N")]
    pub min_sequence: Option<u64>,

    /// Require the approved surface digest to equal this exact value.
    #[arg(long = "expect-surface", value_name = "DIGEST")]
    pub expect_surface: Option<String>,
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

/// Parse a canonical symbol key given on the command line.
///
/// Rejects anything that is not `<language>::<path>` so a mistyped key becomes a
/// usage error rather than a note filed under a hash of nonsense.
pub fn parse_symbol_key(raw: &str) -> Result<SymbolKey, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("symbol key is empty".to_string());
    }
    let Some((language, _)) = trimmed.split_once("::") else {
        return Err(format!(
            "`{trimmed}` is not a canonical symbol key: expected `<language>::<segment>/...`"
        ));
    };
    if language.is_empty() {
        return Err(format!("`{trimmed}` has no language prefix before `::`"));
    }
    if language.contains('/') || language.contains(':') {
        return Err(format!("`{trimmed}` has a malformed language prefix `{language}`"));
    }
    Ok(SymbolKey::new(trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_language_root_is_a_valid_key() {
        assert_eq!(parse_symbol_key("rust::").unwrap().as_str(), "rust::");
    }

    #[test]
    fn keys_without_a_language_prefix_are_refused() {
        for bad in ["", "   ", "struct:B", "::struct:B", "rust:struct:B", "a/b::c"] {
            assert!(parse_symbol_key(bad).is_err(), "accepted `{bad}`");
        }
    }

    #[test]
    fn surrounding_whitespace_is_trimmed() {
        assert_eq!(
            parse_symbol_key("  rust::pkg:a/struct:B \n").unwrap().as_str(),
            "rust::pkg:a/struct:B"
        );
    }
}

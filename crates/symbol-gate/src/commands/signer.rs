//! `symbol-gate signer`.
//!
//! Writes the user-local signer configuration. It names a *command*, never a
//! key: Symbol Gate never reads, stores, or transmits a Nostr private key, so a
//! coding agent that controls the repository has nothing here to steal.

use serde::Serialize;
use symbol_gate_core::signing::{self, SignerConfig, DEFAULT_SIGNER_TIMEOUT_SECS};
use symbol_gate_core::store::UserPaths;
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::{SignerCommand, SignerSetArgs};
use crate::commands::Ctx;
use crate::json::Outcome;

/// Dispatch one `signer` subcommand.
pub fn run(ctx: &Ctx, command: &SignerCommand) -> Result<Outcome> {
    match command {
        SignerCommand::Set(args) => set(ctx, args),
    }
}

/// What `signer set` recorded.
#[derive(Debug, Serialize)]
struct SignerSetResult {
    /// Absolute path of the user-local signer configuration.
    config_path: String,
    /// The configuration that was written.
    signer: SignerConfig,
}

/// Record the external command that signs approvals headlessly.
fn set(ctx: &Ctx, args: &SignerSetArgs) -> Result<Outcome> {
    let user = UserPaths::resolve()?;
    if args.command.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            "pass --command <argv>... . There is no key-path form: approval is signed with a \
             Nostr key that Symbol Gate never reads, stores, or transmits. The primary signing \
             path is a NIP-07 browser extension in the review web application (`symbol-gate \
             serve`) and needs nothing configured here; this command exists for the headless \
             path, such as a NIP-46 bunker or a CI signer.",
        ));
    }
    let signer = SignerConfig::Command {
        argv: args.command.clone(),
        timeout_secs: DEFAULT_SIGNER_TIMEOUT_SECS,
    };

    signing::save_signer_config(&user, &signer)?;
    let config_path = user.signer_config();
    ctx.progress(format!("wrote {}", config_path.display()));

    Outcome::lines(
        &SignerSetResult { config_path: config_path.display().to_string(), signer },
        vec![
            format!("signer set to command `{}`", args.command.join(" ")),
            "it receives the unsigned Nostr event on stdin and returns the signed event on stdout"
                .to_string(),
        ],
    )
}

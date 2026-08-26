//! `symbol-gate signer`.
//!
//! Writes the user-local signer configuration. A coding agent that controls the
//! repository still cannot reach the private key this names.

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

/// Record how this user signs approvals.
fn set(ctx: &Ctx, args: &SignerSetArgs) -> Result<Outcome> {
    let user = UserPaths::resolve()?;
    let signer = match (&args.key, args.command.as_slice()) {
        (Some(key), []) => {
            let key_path = key
                .canonicalize()
                .map_err(|e| Error::io(key, e))?;
            SignerConfig::Ssh { key_path, use_agent: false }
        }
        (None, []) => {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "pass exactly one of --key <path> or --command <argv>...",
            ))
        }
        (None, argv) => SignerConfig::Command {
            argv: argv.to_vec(),
            timeout_secs: DEFAULT_SIGNER_TIMEOUT_SECS,
        },
        // `clap` already refuses both together; this keeps the match total.
        (Some(_), _) => {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "--key and --command are mutually exclusive",
            ))
        }
    };

    signing::save_signer_config(&user, &signer)?;
    let config_path = user.signer_config();
    ctx.progress(format!("wrote {}", config_path.display()));

    let description = match &signer {
        SignerConfig::Ssh { key_path, .. } => format!("ssh key {}", key_path.display()),
        SignerConfig::Command { argv, .. } => format!("command `{}`", argv.join(" ")),
    };
    Outcome::lines(
        &SignerSetResult { config_path: config_path.display().to_string(), signer },
        vec![format!("signer set to {description}")],
    )
}

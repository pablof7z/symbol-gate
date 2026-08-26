//! `symbol-gate verify`.

use symbol_gate_core::signing::TrustedKeys;
use symbol_gate_core::store::UserPaths;
use symbol_gate_core::verify::{VerificationOutcome, VerifyOptions};
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::VerifyArgs;
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// Check current source against signed approval evidence.
pub fn run(ctx: &Ctx, args: &VerifyArgs) -> Result<Outcome> {
    let workspace = workspace()?;

    // Trust comes from the command line or user-local state only. A key path
    // named by repository contents would let the repository authorize itself.
    let trusted = match &args.trusted_key {
        Some(path) => TrustedKeys::from_path(path)?,
        None => TrustedKeys::from_user_store(&UserPaths::resolve()?)?,
    };
    if trusted.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "no trusted key: pass --trusted-key <path>, or add one with `symbol-gate trust add`",
        ));
    }

    ctx.progress("rerunning extractors");
    let outcome: VerificationOutcome = workspace.verify(
        &trusted,
        &VerifyOptions {
            min_sequence: args.min_sequence,
            expect_surface: args.expect_surface.clone(),
        },
    )?;

    let lines = vec![
        format!(
            "verified {} #{}",
            &outcome.surface_digest[..12.min(outcome.surface_digest.len())],
            outcome.sequence
        ),
        format!(
            "key {} from {}",
            outcome.signature.fingerprint, outcome.signature.trusted_key_source
        ),
        format!("coverage: {}", plural(outcome.covered_files, "file", "files")),
        outcome.proof_note.clone(),
    ];
    Outcome::lines(&outcome, lines)
}

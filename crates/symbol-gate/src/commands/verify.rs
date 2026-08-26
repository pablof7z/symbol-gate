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

    // The CLI only chooses *which* source to load. Whether that source may
    // authorize anything is the core's decision, made from the provenance each
    // loader records — so the CLI and the review web application refuse for the
    // same reasons, in the same words, and neither can soften it.
    let trusted = match (&args.trusted_key, args.trusted_store) {
        (Some(path), false) => TrustedKeys::from_path(path)?,
        // Naming the store on this invocation is what makes it authority; the
        // same bytes loaded without the flag are not.
        (None, true) => TrustedKeys::from_named_user_store(&UserPaths::resolve()?)?,
        (Some(_), true) => {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "pass either --trusted-key <path> or --trusted-store, not both",
            ))
        }
        // Loaded, but marked unnamed, so `verify` refuses it and says why. The
        // CLI deliberately does not shortcut this: the reason a user needs is
        // about provenance, and the core states it better than a flag check can.
        (None, false) => TrustedKeys::from_user_store(&UserPaths::resolve()?)?,
    };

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

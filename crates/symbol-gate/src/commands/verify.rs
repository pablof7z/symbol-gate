//! `symbol-gate verify`.

use symbol_gate_core::verify::VerificationOutcome;
use symbol_gate_core::Result;

use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// Ask, for every symbol, whether a trusted key signed its current declaration.
///
/// Everything this needs is in the repository: the source, the stored approval
/// events, and the public keys at `.symbol-gate/trusted_keys`. There is no
/// trust argument to pass and no server, session, or sequence number in the
/// answer, which is what makes it something CI can run against a fresh clone.
pub fn run(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;

    ctx.progress("rerunning extractors");
    let outcome: VerificationOutcome = workspace.verify()?;

    let mut lines = vec![format!(
        "approved: {}",
        plural(outcome.approved, "symbol", "symbols")
    )];
    for signer in &outcome.signers {
        lines.push(format!("key {} from {}", signer.fingerprint, signer.trusted_key_source));
    }
    lines.push(format!("policy  {}", outcome.policy_digest));
    lines.push(format!("coverage: {}", plural(outcome.covered_files, "file", "files")));
    lines.push(outcome.proof_note.clone());
    Outcome::lines(&outcome, lines)
}

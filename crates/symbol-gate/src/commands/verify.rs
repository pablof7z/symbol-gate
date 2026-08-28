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
    lines.extend(allowance_lines(&outcome));
    for signer in &outcome.signers {
        lines.push(format!("key {} from {}", signer.fingerprint, signer.trusted_key_source));
    }
    lines.push(format!("policy  {}", outcome.policy_digest));
    lines.push(format!("coverage: {}", plural(outcome.covered_files, "file", "files")));
    lines.push(outcome.proof_note.clone());
    Outcome::lines(&outcome, lines)
}

/// What this run spent of the policy's unsigned allowance, if it has one.
///
/// Printed on every successful run, not only the ones near the ceiling. An
/// allowance is meant to be uncomfortable before it is fatal, and it can only be
/// that if the number is in front of whoever reads the output while there is
/// still room left. Each tolerated symbol is named, because "3 of 5" tells
/// nobody which three to go and sign.
///
/// A policy that grants nothing — the default — prints nothing here, so the
/// strict gate's output is exactly what it always was.
fn allowance_lines(outcome: &VerificationOutcome) -> Vec<String> {
    if outcome.allowance == 0 {
        // An expiry with no allowance left is a grant the calendar has already
        // taken back. Say so: a policy carrying a dead allowance still reads,
        // to anyone who opens it, like a policy with a live one.
        return match &outcome.allowance_expires {
            Some(expires) => {
                vec![format!("unsigned allowance expired {expires}; nothing is tolerated")]
            }
            None => Vec::new(),
        };
    }

    let mut headline =
        format!("unsigned: {} of {} tolerated", outcome.tolerated.len(), outcome.allowance);
    if let Some(expires) = &outcome.allowance_expires {
        headline.push_str(&format!(", allowance expires {expires}"));
        if let Some(days) = outcome.allowance_expires_in_days {
            headline.push_str(&format!(" ({})", plural(days.max(0) as usize, "day", "days")));
        }
    }

    let mut lines = vec![headline];
    lines.extend(
        outcome
            .tolerated
            .iter()
            .map(|symbol| format!("  {} ({})", symbol.symbol, symbol.reason.describe())),
    );
    lines
}

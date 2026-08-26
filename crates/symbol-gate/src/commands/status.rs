//! `symbol-gate status`.

use serde::Serialize;
use symbol_gate_core::approval::ApprovalKind;
use symbol_gate_core::workspace::Status;
use symbol_gate_core::Result;

use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// The honest limit of what `status` establishes.
const EVIDENCE_NOTE: &str = "status compares source against stored approval evidence; it does not \
check a signature. Run `symbol-gate verify --trusted-key <path>` for that.";

/// What `status` reports: the workspace status plus what it does not prove.
#[derive(Debug, Serialize)]
struct StatusResult {
    /// The repository's standing against its stored approval.
    #[serde(flatten)]
    status: Status,
    /// What a `status` verdict does and does not establish.
    note: &'static str,
}

/// Report whether the current surface is approved, and what differs.
pub fn run(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    ctx.progress("running extractors");
    let status = workspace.status()?;

    // The verdict first; the arithmetic behind it after.
    let mut lines = vec![match (status.approved, status.approval_kind) {
        (true, _) => format!("approved: {}", &status.surface_digest[..12.min(status.surface_digest.len())]),
        (false, ApprovalKind::Baseline) => {
            format!(
                "not approved: no signed baseline, {} in scope",
                plural(status.added, "symbol", "symbols")
            )
        }
        (false, ApprovalKind::Change) => format!(
            "not approved: +{} -{} ~{} against the signed surface",
            status.added, status.removed, status.changed
        ),
    }];

    if let Some(approval) = &status.approval {
        lines.push(format!("signed: {}", approval.describe()));
    }
    lines.push(format!("surface {}", status.surface_digest));
    lines.push(format!("policy  {}", status.policy_digest));
    lines.push(format!(
        "coverage: {}",
        plural(status.covered_files, "file", "files")
    ));
    if let Some(readiness) = &status.readiness {
        lines.push(if readiness.ready {
            "session: ready to sign".to_string()
        } else {
            format!(
                "session: {} pending, {} with feedback, {} incomplete",
                readiness.pending.len(),
                readiness.feedback_requested.len(),
                readiness.incomplete.len()
            )
        });
    }
    lines.push(EVIDENCE_NOTE.to_string());

    Outcome::lines(&StatusResult { status, note: EVIDENCE_NOTE }, lines)
}

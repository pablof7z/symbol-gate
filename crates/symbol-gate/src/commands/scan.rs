//! `symbol-gate scan`.

use serde::Serialize;
use symbol_gate_core::Result;

use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// What `scan` reports.
#[derive(Debug, Serialize)]
struct ScanCommandResult {
    /// The repository identity from the policy.
    repository_id: String,
    /// Digest of the freshly built canonical surface.
    surface_digest: String,
    /// Digest of the canonical policy projection used for this scan.
    policy_digest: String,
    /// Number of reviewable symbols in the surface.
    symbols: usize,
    /// Number of in-scope source files that were classified.
    files: usize,
    /// Observed executable identity of each extractor, by extractor id.
    resolved_versions: std::collections::BTreeMap<String, String>,
    /// Non-fatal diagnostics reported by extractors.
    diagnostics: Vec<String>,
}

/// Build the current canonical surface from source.
pub fn run(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    ctx.progress("running extractors");
    let result = workspace.scan()?;
    // Inspection only: locations never enter a digest, and `verify` ignores this.
    symbol_gate_core::scan::write_sidecar(workspace.paths(), &result)?;

    let lines = vec![
        format!(
            "{} across {}",
            plural(result.surface.len(), "symbol", "symbols"),
            plural(result.coverage.files.len(), "file", "files")
        ),
        format!("surface {}", result.surface_digest),
        format!("policy  {}", result.policy_digest),
    ];

    Outcome::lines(
        &ScanCommandResult {
            repository_id: workspace.policy().repository_id.clone(),
            surface_digest: result.surface_digest.clone(),
            policy_digest: result.policy_digest.clone(),
            symbols: result.surface.len(),
            files: result.coverage.files.len(),
            resolved_versions: result.resolved_versions.clone(),
            diagnostics: result.diagnostics.clone(),
        },
        lines,
    )
}

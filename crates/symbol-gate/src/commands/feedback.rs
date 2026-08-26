//! `symbol-gate feedback`.

use serde::Serialize;
use symbol_gate_core::feedback::FeedbackRecord;
use symbol_gate_core::Result;

use crate::cli::FeedbackCommand;
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// Dispatch one `feedback` subcommand.
pub fn run(ctx: &Ctx, command: &FeedbackCommand) -> Result<Outcome> {
    match command {
        FeedbackCommand::List => list(),
        FeedbackCommand::Export => export(ctx),
    }
}

/// Every unresolved reviewer concern.
#[derive(Debug, Serialize)]
struct FeedbackListResult {
    /// One record per unresolved item, sorted by symbol key.
    records: Vec<FeedbackRecord>,
}

/// Where the collaborative export was written.
#[derive(Debug, Serialize)]
struct FeedbackExportResult {
    /// Repository-relative path of the export.
    path: String,
    /// Number of records written.
    record_count: usize,
    /// The current surface digest the export was produced from.
    surface_digest: String,
    /// What the export is, and what it cannot do.
    note: &'static str,
}

/// The honest limit of the repository-side export.
const EXPORT_NOTE: &str = "the export is a collaborative convenience for coding agents; editing or \
deleting it never clears reviewer feedback and never approves anything.";

/// List every unresolved reviewer concern in the current session.
fn list() -> Result<Outcome> {
    let workspace = workspace()?;
    let records = workspace.feedback_records()?;

    let mut lines = vec![plural(records.len(), "unresolved concern", "unresolved concerns")];
    for record in &records {
        lines.push(format!("{}  {}", record.item_id, record.symbol_key));
        for line in record.message.lines() {
            lines.push(format!("    {line}"));
        }
        lines.push(format!("    note: {}", record.note_path));
        if !record.current {
            lines.push("    (raised against an earlier version of this item)".to_string());
        }
    }

    Outcome::lines(&FeedbackListResult { records }, lines)
}

/// Write the collaborative feedback export into the repository.
fn export(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    let exported = workspace.export_feedback()?;
    let path = workspace
        .paths()
        .relativize(&workspace.feedback_export_path())?;
    ctx.progress(format!("wrote {path}"));

    let lines = vec![
        format!(
            "exported {} to {path}",
            plural(exported.records.len(), "record", "records")
        ),
        EXPORT_NOTE.to_string(),
    ];
    Outcome::lines(
        &FeedbackExportResult {
            path,
            record_count: exported.records.len(),
            surface_digest: exported.surface_digest,
            note: EXPORT_NOTE,
        },
        lines,
    )
}

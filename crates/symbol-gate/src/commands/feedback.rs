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
    /// Items carrying a concern raised against a superseded version of the item.
    ///
    /// These no longer block signing — a decision follows an exact item digest,
    /// never a symbol — but they are why an empty `records` does not mean nobody
    /// objected.
    carried_items: Vec<String>,
    /// What an empty list does and does not mean.
    note: &'static str,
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

/// What an empty feedback list does not mean.
const EMPTY_NOTE: &str = "an empty list means no feedback is currently blocking signing. It does not mean nobody objected: a concern raised against an earlier version of an item is carried onto its replacement as context, where it no longer counts as a decision. `review list` shows those.";

/// The honest limit of the repository-side export.
const EXPORT_NOTE: &str = "the export is a collaborative convenience for coding agents; editing or \
deleting it never clears reviewer feedback and never approves anything.";

/// List every unresolved reviewer concern in the current session.
fn list() -> Result<Outcome> {
    let workspace = workspace()?;
    let records = workspace.feedback_records()?;
    let carried_items: Vec<String> = workspace
        .session()?
        .map(|session| {
            session
                .items
                .iter()
                .filter(|item| !item.carried_feedback.is_empty())
                .map(|item| item.id.clone())
                .collect()
        })
        .unwrap_or_default();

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

    if !carried_items.is_empty() {
        lines.push(format!(
            "{} also carry a concern raised against a superseded version; see `review list`",
            plural(carried_items.len(), "item", "items")
        ));
    }
    Outcome::lines(
        &FeedbackListResult { records, carried_items, note: EMPTY_NOTE },
        lines,
    )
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

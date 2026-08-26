//! `symbol-gate label`.
//!
//! Labels are signed annotations on exact symbol keys. They live in the policy,
//! which means editing one is a policy change with review consequences — the
//! output says so every time rather than leaving a user to discover it from a
//! failing `verify`.

use serde::Serialize;
use symbol_gate_core::policy::LabelBinding;
use symbol_gate_core::review::{ReviewSession, SigningReadiness};
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::Result;

use crate::cli::LabelCommand;
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// What editing a label costs, stated wherever a label is edited.
const LABEL_NOTE: &str = "a label is part of the signed policy: the policy digest moved, so \
`verify` answers policy_changed until this is signed, and the labelled symbol reopens for review. \
One signature covers both digests. A label annotates one exact symbol and never creates a parent \
or a grouping.";

/// Dispatch one `label` subcommand.
pub fn run(ctx: &Ctx, command: &LabelCommand) -> Result<Outcome> {
    match command {
        LabelCommand::Set { symbol_key, value } => set(ctx, symbol_key, value),
        LabelCommand::Clear { symbol_key } => set(ctx, symbol_key, &[]),
        LabelCommand::List { symbol } => list(symbol.as_ref()),
    }
}

/// What a label edit changed.
#[derive(Debug, Serialize)]
struct LabelSetResult {
    /// The symbol the labels are attached to.
    symbol_key: SymbolKey,
    /// The labels the symbol now carries, sorted and deduplicated.
    values: Vec<String>,
    /// The policy digest after the edit.
    policy_digest: String,
    /// Revision of the review session the edit produced.
    session_revision: u64,
    /// Review items now covering this symbol, which the edit reopened.
    reopened_items: Vec<String>,
    /// Whether the session may be signed, and what blocks it.
    readiness: SigningReadiness,
    /// What editing a label costs.
    note: &'static str,
}

/// Every label in the signed policy.
#[derive(Debug, Serialize)]
struct LabelListResult {
    /// The policy digest these labels are part of.
    policy_digest: String,
    /// One entry per labelled symbol, in canonical key order.
    labels: Vec<LabelBinding>,
}

/// Attach labels to one exact symbol, replacing whatever it carried.
fn set(ctx: &Ctx, key: &SymbolKey, values: &[String]) -> Result<Outcome> {
    let mut workspace = workspace()?;
    ctx.progress("running extractors");
    // `set_labels` refuses a key that is not in the current surface; its message
    // already says why, so it travels to the caller unwrapped.
    let session = workspace.set_labels(key, values)?;

    // The handle's cached policy predates the write, so the digest has to come
    // from a reload rather than from what was loaded at open time.
    workspace.reload_policy()?;
    let policy = workspace.policy();
    let policy_digest = policy.digest()?;
    let applied = policy.labels_for(key);
    let reopened = reopened_items(&session, key);

    let mut lines = vec![if applied.is_empty() {
        format!("cleared every label on {key}")
    } else {
        format!("{key} is labelled {}", applied.join(", "))
    }];
    lines.push(format!(
        "policy digest is now {}; `verify` answers policy_changed until this is signed",
        &policy_digest[..12.min(policy_digest.len())]
    ));
    lines.push(format!(
        "{key} reopened for review ({})",
        plural(reopened.len(), "item", "items")
    ));
    lines.push("a label annotates this one symbol; it never creates a parent or a grouping".into());

    Outcome::lines(
        &LabelSetResult {
            symbol_key: key.clone(),
            values: applied,
            policy_digest,
            session_revision: session.revision,
            reopened_items: reopened,
            readiness: session.readiness(),
            note: LABEL_NOTE,
        },
        lines,
    )
}

/// List the labels recorded in the signed policy.
fn list(symbol: Option<&SymbolKey>) -> Result<Outcome> {
    let workspace = workspace()?;
    let policy = workspace.policy();
    let labels: Vec<LabelBinding> = policy
        .labels
        .iter()
        .filter(|binding| match symbol {
            Some(key) => &binding.symbol_key == key,
            None => true,
        })
        .cloned()
        .collect();

    let mut lines = vec![plural(labels.len(), "labelled symbol", "labelled symbols")];
    for binding in &labels {
        lines.push(format!("{}  {}", binding.symbol_key, binding.values.join(", ")));
    }
    Outcome::lines(
        &LabelListResult { policy_digest: policy.digest()?, labels },
        lines,
    )
}

/// Review item ids covering one symbol, which a label edit reopened.
fn reopened_items(session: &ReviewSession, key: &SymbolKey) -> Vec<String> {
    session
        .items
        .iter()
        .filter(|item| &item.symbol_key == key)
        .map(|item| item.id.clone())
        .collect()
}

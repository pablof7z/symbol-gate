//! `symbol-gate review`.

use serde::Serialize;
use symbol_gate_core::diff::DiffOp;
use symbol_gate_core::review::{Decision, ReviewSession, SigningReadiness};
use symbol_gate_core::signing::{self, Signer, SignerConfig, DEFAULT_SIGNER_TIMEOUT_SECS};
use symbol_gate_core::store::UserPaths;
use symbol_gate_core::workspace::{SignOptions, SignOutcome, Workspace};
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::cli::{ReviewCommand, SignArgs};
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// Dispatch one `review` subcommand.
pub fn run(ctx: &Ctx, command: &ReviewCommand) -> Result<Outcome> {
    match command {
        ReviewCommand::Start => start(ctx),
        ReviewCommand::List => list(),
        ReviewCommand::Approve { item_id } => approve(item_id),
        ReviewCommand::Unapprove { item_id } => unapprove(item_id),
        ReviewCommand::Feedback { item_id, message } => feedback(item_id, &message.join(" ")),
        ReviewCommand::ClearFeedback { item_id } => clear_feedback(item_id),
        ReviewCommand::Sign(args) => sign(ctx, args),
    }
}

/// What `review list` reads, and what it does not.
const SNAPSHOT_NOTE: &str = "this is the session `review start` derived; `list` does not rescan, so it shows the surface as of that scan. Run `review start` again after editing source.";

/// A review session and whether it may be signed.
#[derive(Debug, Serialize)]
struct SessionResult {
    /// The full session: header plus one item per diff item.
    #[serde(flatten)]
    session: ReviewSession,
    /// Whether the session may be signed, and what blocks it.
    readiness: SigningReadiness,
    /// How current the session is, absent for a session just derived.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

/// The new state of exactly one decided item.
#[derive(Debug, Serialize)]
struct DecisionResult {
    /// The item that was decided.
    item_id: String,
    /// The symbol under review.
    symbol_key: String,
    /// What happened to the symbol.
    operation: DiffOp,
    /// The decision now recorded.
    decision: Decision,
    /// The exact item digest the decision binds to.
    item_digest: String,
    /// Repository-relative path of the symbol's Markdown note.
    note_path: String,
    /// Whether the session may now be signed, and what blocks it.
    readiness: SigningReadiness,
}

/// Rescan and derive the review session.
fn start(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    ctx.progress("running extractors");
    let session = workspace.refresh_session()?;
    let readiness = session.readiness();

    let (added, removed, changed) = operation_counts(&session);
    let lines = vec![
        format!(
            "{} to review: +{added} -{removed} ~{changed}",
            plural(session.items.len(), "item", "items")
        ),
        format!("surface {}", session.current_surface_digest),
        "run `symbol-gate review list` to see them".to_string(),
    ];
    Outcome::lines(&SessionResult { session, readiness, note: None }, lines)
}

/// List every item in the current session.
fn list() -> Result<Outcome> {
    let workspace = workspace()?;
    let session = require_session(&workspace)?;
    let readiness = session.readiness();

    let mut lines = vec![format!(
        "{}, surface {}",
        plural(session.items.len(), "item", "items"),
        &session.current_surface_digest[..12.min(session.current_surface_digest.len())]
    )];
    for item in &session.items {
        lines.push(format!(
            "{}  {:<7}  {:<9}  {}{}",
            item.id,
            operation_label(item.operation),
            decision_label(item.decision),
            item.symbol_key,
            if item.completeness.is_approvable() { "" } else { "  [needs summary]" }
        ));
    }
    // Said every time rather than inferred: there is no cheap way to detect that
    // source moved under the session — that would take the rescan `list`
    // deliberately avoids — so a freshness check here would be silent in exactly
    // the case that misleads, and silence would read as "still current".
    lines.push(SNAPSHOT_NOTE.to_string());
    Outcome::lines(&SessionResult { session, readiness, note: Some(SNAPSHOT_NOTE) }, lines)
}

/// Approve exactly one item.
fn approve(item_id: &str) -> Result<Outcome> {
    let workspace = workspace()?;
    let session = workspace.approve(item_id, None)?;
    decided(&session, item_id, "approved")
}

/// Withdraw the approval of exactly one item.
fn unapprove(item_id: &str) -> Result<Outcome> {
    let workspace = workspace()?;
    let session = workspace.unapprove(item_id, None)?;
    decided(&session, item_id, "unapproved")
}

/// Attach feedback to exactly one item.
fn feedback(item_id: &str, message: &str) -> Result<Outcome> {
    let workspace = workspace()?;
    let session = workspace.request_feedback(item_id, message, None)?;
    decided(&session, item_id, "feedback recorded for")
}

/// Withdraw feedback from exactly one item.
fn clear_feedback(item_id: &str) -> Result<Outcome> {
    let workspace = workspace()?;
    let session = workspace.clear_feedback(item_id, None)?;
    decided(&session, item_id, "feedback cleared from")
}

/// Report the new state of one decided item.
fn decided(session: &ReviewSession, item_id: &str, verb: &str) -> Result<Outcome> {
    let item = session.item(item_id).ok_or_else(|| missing_item(item_id))?;
    let readiness = session.readiness();

    let mut lines = vec![format!("{verb} {item_id}: {}", item.symbol_key)];
    lines.push(if readiness.ready {
        "session is ready to sign".to_string()
    } else {
        format!(
            "{} still blocking: {} pending, {} with feedback, {} incomplete",
            plural(
                readiness.pending.len()
                    + readiness.feedback_requested.len()
                    + readiness.incomplete.len(),
                "item",
                "items"
            ),
            readiness.pending.len(),
            readiness.feedback_requested.len(),
            readiness.incomplete.len()
        )
    });

    Outcome::lines(
        &DecisionResult {
            item_id: item.id.clone(),
            symbol_key: item.symbol_key.to_string(),
            operation: item.operation,
            decision: item.decision,
            item_digest: item.digest.clone(),
            note_path: item.note_path.clone(),
            readiness,
        },
        lines,
    )
}

/// Rescan, recheck readiness, and sign the exact current surface.
fn sign(ctx: &Ctx, args: &SignArgs) -> Result<Outcome> {
    let workspace = workspace()?;

    // Adopting an existing repository is explicit in both directions: the core
    // refuses a first signature without `--baseline`, and this refuses a
    // `--baseline` that would quietly re-adopt an already approved repository.
    if args.baseline && workspace.approved()?.is_some() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            "this repository already has a signed baseline; --baseline only creates the first one",
        ));
    }

    let signer = resolve_signer(args, workspace.user())?;
    ctx.progress("rescanning before signing");
    let outcome: SignOutcome = workspace.sign(
        signer.as_ref(),
        &SignOptions {
            allow_baseline: args.baseline,
            allow_policy_change: args.policy_change,
            signer_hint: signer.hint(),
        },
    )?;

    let mut lines = vec![format!(
        "signed {} #{}",
        &outcome.surface_digest[..12.min(outcome.surface_digest.len())],
        outcome.sequence
    )];
    if let Some(fingerprint) = &outcome.signer_fingerprint {
        lines.push(format!("key {fingerprint}"));
    }
    lines.push(format!("statement: {}", outcome.statement.describe()));

    Outcome::lines(&outcome, lines)
}

/// Build the signer this invocation should use.
fn resolve_signer(args: &SignArgs, user: &UserPaths) -> Result<Box<dyn Signer>> {
    signing::signer_for(&signer_config(args, user)?)
}

/// Choose the signer configuration for one `review sign`.
///
/// Command line first, then user-local configuration. Nothing in the repository
/// may choose how an approval is signed, and no form of this reads a private
/// key: the key stays with the signer, which is a browser extension on the
/// primary path and an external command on the headless one.
fn signer_config(args: &SignArgs, user: &UserPaths) -> Result<SignerConfig> {
    if !args.signer_command.is_empty() {
        return Ok(SignerConfig::Command {
            argv: args.signer_command.clone(),
            timeout_secs: DEFAULT_SIGNER_TIMEOUT_SECS,
        });
    }
    signing::load_signer_config(user)?.ok_or_else(|| {
        Error::new(
            ErrorCode::InvalidArgument,
            "no signer is configured, and there is no command-line signing path without one: \
             approval is signed with a Nostr key that Symbol Gate never holds. Run `symbol-gate \
             serve` and sign with a NIP-07 browser extension, or configure a headless signer \
             with `symbol-gate signer set --command <argv>...` and re-run.",
        )
    })
}

/// Load the session, refusing when none has been derived.
fn require_session(workspace: &Workspace) -> Result<ReviewSession> {
    workspace.session()?.ok_or_else(|| {
        Error::new(
            ErrorCode::SessionMissing,
            "no review session; run `symbol-gate review start`",
        )
    })
}

/// The error for an item id that is not in the session.
fn missing_item(item_id: &str) -> Error {
    Error::new(
        ErrorCode::ItemNotFound,
        format!("no review item `{item_id}` in the current session"),
    )
    .with_detail(ErrorDetail::Item(item_id.to_string()))
}

/// Count items per operation, in the diff's own vocabulary.
fn operation_counts(session: &ReviewSession) -> (usize, usize, usize) {
    let count = |op: DiffOp| session.items.iter().filter(|i| i.operation == op).count();
    (count(DiffOp::Added), count(DiffOp::Removed), count(DiffOp::Changed))
}

/// Human label for a diff operation.
fn operation_label(operation: DiffOp) -> &'static str {
    match operation {
        DiffOp::Added => "added",
        DiffOp::Removed => "removed",
        DiffOp::Changed => "changed",
    }
}

/// Human label for a decision.
fn decision_label(decision: Decision) -> &'static str {
    match decision {
        Decision::Pending => "pending",
        Decision::Approved => "approved",
        Decision::FeedbackRequested => "feedback",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cover_every_variant() {
        for operation in [DiffOp::Added, DiffOp::Removed, DiffOp::Changed] {
            assert!(!operation_label(operation).is_empty());
        }
        for decision in [Decision::Pending, Decision::Approved, Decision::FeedbackRequested] {
            assert!(!decision_label(decision).is_empty());
        }
    }

    #[test]
    fn a_signer_command_becomes_an_argv_with_the_default_timeout() {
        let args = SignArgs {
            signer_command: vec!["sg-sign".into(), "--profile".into(), "ci".into()],
            baseline: true,
            policy_change: false,
        };
        let user = UserPaths { root: "/nonexistent-symbol-gate-home".into() };
        match signer_config(&args, &user).unwrap() {
            SignerConfig::Command { argv, timeout_secs } => {
                assert_eq!(argv, vec!["sg-sign", "--profile", "ci"]);
                assert_eq!(timeout_secs, DEFAULT_SIGNER_TIMEOUT_SECS);
            }
            other => panic!("expected a command signer, got {other:?}"),
        }
    }

    #[test]
    fn no_signer_anywhere_points_at_the_two_real_signing_paths() {
        let args = SignArgs { signer_command: Vec::new(), baseline: false, policy_change: false };
        // A user root that does not exist stands in for "nothing configured".
        let user = UserPaths { root: "/nonexistent-symbol-gate-home".into() };
        let err = signer_config(&args, &user).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("serve"), "{}", err.message);
        assert!(err.message.contains("signer set"), "{}", err.message);
        // The refusal must not imply a key path would work; there is none.
        assert!(!err.message.contains("--signer-key"), "{}", err.message);
    }
}

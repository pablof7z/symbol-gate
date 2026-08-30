//! `symbol-gate sign` — a headless agent signs the declarations it reviewed.
//!
//! The counterpart to the browser's NIP-07 signing, for an agent with no
//! extension. A reviewing agent is handed a branch, reads the declarations it
//! was asked to review, and signs the ones it approves with its own key, passed
//! in `AGENT_NSEC`. The events land in `.symbol-gate/approved/` in the working
//! tree — a worktree, usually — and nothing is committed: staging and pushing
//! belong to whatever drove the review.
//!
//! It signs the exact current declaration text for each named symbol, so a
//! signature can only ever cover what the surface holds now. A symbol that is
//! not reviewable, or already carries a signature over its current text, is
//! reported and skipped rather than signed twice.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use symbol_gate_core::nostr::UnsignedEvent;
use symbol_gate_core::signing::{sign_event, signing_key_from_nsec};
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::SignArgs;
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// The environment variable an agent hands its secret key in.
const NSEC_ENV: &str = "AGENT_NSEC";

/// What `sign` wrote.
#[derive(Debug, Serialize)]
struct SignResult {
    /// How many declarations were newly signed.
    signed: usize,
    /// How many named symbols already carried a signature over their current text.
    already_signed: usize,
    /// Named symbols the current surface has no reviewable declaration for.
    unknown: Vec<String>,
}

/// Sign the named declarations, or every unsigned one with `--all`.
pub fn run(ctx: &Ctx, args: &SignArgs) -> Result<Outcome> {
    let nsec = std::env::var(NSEC_ENV).map_err(|_| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("{NSEC_ENV} is not set; export the agent's nsec to sign"),
        )
    })?;
    let key = signing_key_from_nsec(&nsec)?;

    let workspace = workspace()?;
    ctx.progress("running extractors");
    let scan = workspace.scan()?;
    let store = workspace.approvals()?;

    // Readable symbol path -> its exact declaration, the same text a signature
    // covers and `verify` re-derives.
    let declarations: BTreeMap<String, String> = workspace
        .declarations(&scan)
        .into_iter()
        .map(|entry| (entry.symbol, entry.declaration))
        .collect();

    let targets: Vec<String> = if args.all {
        declarations.keys().cloned().collect()
    } else {
        args.symbols.clone()
    };
    if targets.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            "name at least one symbol to sign, or pass --all",
        ));
    }

    let now = now_secs();
    let mut signed = 0usize;
    let mut already_signed = 0usize;
    let mut unknown = Vec::new();
    for symbol in &targets {
        let Some(declaration) = declarations.get(symbol) else {
            unknown.push(symbol.clone());
            continue;
        };
        let covered = store
            .for_symbol(symbol)
            .iter()
            .any(|stored| stored.event.content == *declaration);
        if covered {
            already_signed += 1;
            continue;
        }
        let event = sign_event(&key, &UnsignedEvent::approval(symbol, declaration, now));
        workspace.store_approval(&event)?;
        signed += 1;
    }

    let mut lines = vec![format!("signed {}", plural(signed, "declaration", "declarations"))];
    if already_signed > 0 {
        lines.push(format!(
            "{already_signed} already carried a signature over their current text"
        ));
    }
    for symbol in &unknown {
        lines.push(format!("  no reviewable declaration for {symbol}"));
    }
    lines.push("wrote to .symbol-gate/approved/; nothing was committed".to_string());
    Outcome::lines(&SignResult { signed, already_signed, unknown }, lines)
}

/// Seconds since the Unix epoch, for an event's `created_at`.
///
/// Envelope metadata only: it never enters a comparison, so a wrong clock makes
/// no signature more or less valid.
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

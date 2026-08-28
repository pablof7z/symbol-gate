//! `symbol-gate status`.
//!
//! The JSON form is a signing client's whole input. It carries the exact
//! declaration text of everything unsigned, so a PR comment or a hosted signing
//! page can show a reviewer what they are about to sign without cloning the
//! repository or running an extractor. It can be that convenient because it is
//! not trusted: `verify` re-derives every declaration from source, so a
//! signature over text this command got wrong matches nothing and the gate stays
//! red.

use serde::Serialize;
use symbol_gate_core::workspace::Status;
use symbol_gate_core::Result;

use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// The honest limit of what `status` establishes.
const EVIDENCE_NOTE: &str = "status counts declarations some stored event covers; it checks no \
signature and consults no key. A coding agent that controls this repository can write any event \
it likes. Run `symbol-gate verify` for an answer that means something.";

/// How many unsigned symbols to name before counting the rest.
const NAMED: usize = 10;

/// What `status` reports: the workspace standing plus what it does not prove.
#[derive(Debug, Serialize)]
struct StatusResult {
    /// What is signed and what is not.
    #[serde(flatten)]
    status: Status,
    /// What a `status` verdict does and does not establish.
    note: &'static str,
}

/// Report which declarations carry a stored signature and which do not.
pub fn run(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    ctx.progress("running extractors");
    let status = workspace.status()?;

    // The verdict first; the arithmetic behind it after.
    let mut lines = vec![if status.unsigned.is_empty() && status.policy_signed {
        format!("signed: every one of {}", plural(status.symbols, "symbol", "symbols"))
    } else {
        format!(
            "unsigned: {} of {}",
            status.unsigned.len(),
            plural(status.symbols, "symbol", "symbols")
        )
    }];

    if !status.policy_signed {
        lines.push("the extraction policy is not signed".to_string());
    }
    // The human rendering stays a count with names: `review list` is the form
    // that prints declaration text, and this one has to stay skimmable.
    for entry in status.unsigned.iter().take(NAMED) {
        lines.push(format!("  {}", entry.symbol));
    }
    if status.unsigned.len() > NAMED {
        lines.push(format!("  and {} more", status.unsigned.len() - NAMED));
    }

    lines.push(format!("policy  {}", status.policy_digest));
    lines.push(format!("coverage: {}", plural(status.covered_files, "file", "files")));
    lines.push(EVIDENCE_NOTE.to_string());

    Outcome::lines(&StatusResult { status, note: EVIDENCE_NOTE }, lines)
}

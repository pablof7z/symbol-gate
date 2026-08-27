//! `symbol-gate feedback` — what the reviewer asked, and where to answer.
//!
//! The whole agent-facing interface. An agent runs this, is told what was asked
//! and which file to write the answer into, and writes it with an ordinary file
//! write. There is no API, no protocol, and nothing in this codebase mediates
//! the write.
//!
//! ```text
//! $ symbol-gate feedback
//! fava::builder::BuildError — "show me an example of how this works"
//!   write to .symbol-gate/notes/quiet-brass-lantern.md
//! ```
//!
//! Exit 0 with nothing printed when there is nothing to answer, so an agent can
//! run it in a loop without parsing prose.
//!
//! # A question stops being listed when it has been answered
//!
//! There is no status field, no resolution state, and no command to clear one.
//! A question is answered when the note file exists and is newer than the
//! question, which is a fact about the filesystem rather than a fact somebody
//! has to remember to record.
//!
//! # Answering never invalidates a signature
//!
//! What is signed is a declaration — the name, kind, shape, and members a
//! reader sees written. Documentation is not part of it. So an agent writing a
//! note can never undo the approval the note was meant to help earn, which is
//! what lets this loop terminate.

use serde::Serialize;
use symbol_gate_core::approval::Index;
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::Result;

use crate::commands::{workspace, Ctx};
use crate::json::Outcome;

/// One question waiting for an answer.
#[derive(Debug, Serialize)]
pub struct OpenQuestion {
    /// The symbol the reviewer asked about.
    pub symbol: String,
    /// What they asked, in their own words.
    pub question: String,
    /// The repository-relative file to write the answer into.
    pub note_path: String,
}

/// Every open question, and where to answer each one.
#[derive(Debug, Serialize)]
struct FeedbackResult {
    /// Questions with no answer newer than themselves.
    open: Vec<OpenQuestion>,
}

/// List what the reviewer asked and where to answer it.
pub fn run(_ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    let open = open_questions(workspace.paths())?;

    let mut lines = Vec::new();
    for question in &open {
        lines.push(format!("{} — \"{}\"", question.symbol, question.question));
        lines.push(format!("  write to {}", question.note_path));
        lines.push(String::new());
    }
    // Nothing printed when there is nothing to do: an agent can run this in a
    // loop and act only on non-empty output.
    lines.pop();

    Outcome::lines(&FeedbackResult { open }, lines)
}

/// The questions with no answer newer than themselves.
///
/// Reads the index and the note files, and nothing else. An agent could compute
/// this itself from a clone; the command exists so it does not have to know the
/// layout.
pub fn open_questions(paths: &RepoPaths) -> Result<Vec<OpenQuestion>> {
    let index = Index::load(paths)?;
    let mut open: Vec<OpenQuestion> = Vec::new();

    for (symbol, question) in &index.questions {
        let Some(file) = index.notes.get(symbol) else {
            // No note file has been assigned yet, so nothing can have answered.
            continue;
        };
        let note = paths.note_file(file);
        if answered_after(&note, question.asked_at) {
            continue;
        }
        open.push(OpenQuestion {
            symbol: symbol.clone(),
            question: question.text.clone(),
            note_path: paths.relativize(&note).unwrap_or_else(|_| note.display().to_string()),
        });
    }
    open.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(open)
}

/// Whether `note` exists and was written after the question was asked.
///
/// A filesystem timestamp is a weak signal, and it is the right strength here:
/// the cost of getting it wrong is that an agent re-answers a question, which
/// is harmless, and the alternative is a resolution state somebody has to
/// remember to clear.
fn answered_after(note: &std::path::Path, asked_at: u64) -> bool {
    let Ok(metadata) = std::fs::metadata(note) else {
        return false;
    };
    let Ok(modified) = metadata.modified() else {
        // A filesystem that does not report modification times cannot answer
        // the question; treat the note's existence as the answer.
        return true;
    };
    modified
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() >= asked_at)
        .unwrap_or(false)
}

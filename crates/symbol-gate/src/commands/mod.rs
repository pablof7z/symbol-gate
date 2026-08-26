//! One module per command group.
//!
//! Every command returns a [`crate::json::Outcome`]; `main` decides whether to
//! print the JSON envelope or the human rendering.

pub mod feedback;
pub mod init;
pub mod label;
pub mod notes;
pub mod review;
pub mod scan;
pub mod serve;
pub mod signer;
pub mod status;
pub mod trust;
pub mod verify;

use std::path::Path;

use symbol_gate_core::workspace::Workspace;
use symbol_gate_core::Result;

/// Process-wide command context.
#[derive(Debug, Clone, Copy)]
pub struct Ctx {
    /// Whether stdout is reserved for one JSON value.
    json: bool,
}

impl Ctx {
    /// Build a context for one invocation.
    pub fn new(json: bool) -> Self {
        Self { json }
    }

    /// Report progress.
    ///
    /// Goes to stderr, and is suppressed entirely under `--json` so that a
    /// caller redirecting both streams still sees exactly one JSON value.
    pub fn progress(&self, message: impl AsRef<str>) {
        if !self.json {
            eprintln!("{}", message.as_ref());
        }
    }
}

/// Open the nearest initialized repository at or above the current directory.
pub fn workspace() -> Result<Workspace> {
    Workspace::open(Path::new("."))
}

/// Render a count with a correctly pluralized noun.
pub fn plural(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("{count} {singular}")
    } else {
        format!("{count} {plural}")
    }
}

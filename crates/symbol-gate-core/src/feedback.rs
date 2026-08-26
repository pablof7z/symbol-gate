//! Reviewer feedback: authoritative user-local state plus a collaborative
//! repository export for coding agents.
//!
//! Editing or deleting the export never changes the reviewer's authoritative
//! feedback, and never produces approval.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::store::RepoPaths;
use crate::symbol::SymbolKey;

/// Schema version of the feedback export document.
pub const FEEDBACK_SCHEMA_VERSION: u32 = 1;

/// One piece of reviewer feedback attached to an exact review item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feedback {
    /// Reviewer-supplied text.
    pub message: String,
    /// The review-item digest this feedback was attached to.
    pub item_digest: String,
}

/// One exported feedback record, sufficient for an agent to act without parsing
/// human-oriented terminal text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackRecord {
    /// The review item id.
    pub item_id: String,
    /// The canonical symbol key.
    pub symbol_key: SymbolKey,
    /// Actual ancestor keys, nearest parent first.
    pub ancestors: Vec<SymbolKey>,
    /// Reviewer feedback text.
    pub message: String,
    /// The current review-item digest.
    pub item_digest: String,
    /// Repository-relative path of the symbol's Markdown note.
    pub note_path: String,
    /// Whether the feedback still applies to the current item digest.
    pub current: bool,
}

/// The repository-local collaborative feedback export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackExport {
    /// Export schema version.
    pub schema_version: u32,
    /// The repository this export belongs to.
    pub repository_id: String,
    /// The current surface digest the export was produced from.
    pub surface_digest: String,
    /// Every unresolved feedback record, sorted by symbol key.
    pub records: Vec<FeedbackRecord>,
}

impl FeedbackExport {
    /// Write the export atomically to `.symbol-gate/feedback/current.json`.
    pub fn write(&self, paths: &RepoPaths) -> Result<()> {
        let bytes = crate::canonical::to_canonical_bytes(self)?;
        crate::store::write_atomic(&paths.feedback_export(), &bytes)
    }

    /// Read an existing export, returning `None` when absent.
    ///
    /// The result is informational: it is never treated as reviewer state.
    ///
    /// A malformed export, or one written under a schema version this build does
    /// not understand, also reads as `None` rather than as an error. The export
    /// lives inside the repository, which coding agents fully control, so a
    /// mangled file is an expected condition and not a failure of the review
    /// system — the authoritative feedback is the user-local session, and it is
    /// unaffected. Reading it as an error would let repository contents block
    /// commands that do not depend on it; reading it as an *empty* export would
    /// be worse still, because "no feedback" is a claim about reviewer state that
    /// this file has no authority to make. Only I/O failures other than absence
    /// propagate.
    pub fn read(paths: &RepoPaths) -> Result<Option<FeedbackExport>> {
        let path = paths.feedback_export();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(Error::io(&path, err)),
        };
        let export: FeedbackExport = match serde_json::from_slice(&bytes) {
            Ok(export) => export,
            Err(_) => return Ok(None),
        };
        if export.schema_version != FEEDBACK_SCHEMA_VERSION {
            return Ok(None);
        }
        Ok(Some(export))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> (tempfile::TempDir, RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let paths = RepoPaths::new(&root);
        (dir, paths)
    }

    fn export() -> FeedbackExport {
        FeedbackExport {
            schema_version: FEEDBACK_SCHEMA_VERSION,
            repository_id: "sg-0123456789abcdef".into(),
            surface_digest: "a".repeat(64),
            records: vec![FeedbackRecord {
                item_id: "item-0123456789abcdef".into(),
                symbol_key: SymbolKey::new("rust::pkg:a/struct:B"),
                ancestors: vec![SymbolKey::new("rust::pkg:a"), SymbolKey::root("rust")],
                message: "Name this after what it holds.\n\nSee the module note.".into(),
                item_digest: "b".repeat(64),
                note_path: ".symbol-gate/notes/deadbeef.md".into(),
                current: true,
            }],
        }
    }

    #[test]
    fn write_read_round_trip() {
        let (_dir, paths) = repo();
        let original = export();
        original.write(&paths).unwrap();
        assert_eq!(FeedbackExport::read(&paths).unwrap().unwrap(), original);
    }

    #[test]
    fn written_bytes_are_canonical() {
        let (_dir, paths) = repo();
        export().write(&paths).unwrap();
        let bytes = std::fs::read(paths.feedback_export()).unwrap();
        assert_eq!(bytes, crate::canonical::to_canonical_bytes(&export()).unwrap());
        // Canonical JSON has no insignificant whitespace and sorted members.
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with(r#"{"records":["#), "{text}");
        assert!(!text.contains(", "));
    }

    #[test]
    fn a_missing_export_is_none() {
        let (_dir, paths) = repo();
        assert!(FeedbackExport::read(&paths).unwrap().is_none());
    }

    #[test]
    fn a_mangled_export_is_none_not_an_error() {
        let (_dir, paths) = repo();
        for garbage in [b"".as_slice(), b"{", b"not json at all", b"{\"records\":[]}"] {
            crate::store::write_atomic(&paths.feedback_export(), garbage).unwrap();
            assert!(
                FeedbackExport::read(&paths).unwrap().is_none(),
                "accepted garbage export: {:?}",
                String::from_utf8_lossy(garbage)
            );
        }
    }

    #[test]
    fn a_future_schema_version_is_none() {
        let (_dir, paths) = repo();
        let mut future = export();
        future.schema_version = FEEDBACK_SCHEMA_VERSION + 1;
        future.write(&paths).unwrap();
        assert!(FeedbackExport::read(&paths).unwrap().is_none());
    }

    #[test]
    fn write_creates_the_feedback_directory() {
        let (_dir, paths) = repo();
        assert!(!paths.feedback_dir().exists());
        export().write(&paths).unwrap();
        assert!(paths.feedback_export().is_file());
    }
}

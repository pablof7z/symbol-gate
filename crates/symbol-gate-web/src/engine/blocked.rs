//! An engine for a repository that could not be opened.
//!
//! `symbol-gate serve` is launched by someone who is about to look at a
//! browser. When the repository will not open at all — an unreadable or invalid
//! policy, a missing scaffold — exiting to a terminal they may have already
//! stopped watching tells them nothing. So the server starts anyway and every
//! operation reports the same concrete reason, which the frontend renders as
//! its one blocking screen with whatever recovery command applies.
//!
//! This is the "show one blocking browser state for invalid baseline,
//! extraction, coverage, policy, or trusted-key failures" requirement, for the
//! subset of those failures that happen before an engine exists.
//!
//! Nothing here is approvable, signable, or writable. Every method fails with
//! the original error, so no route can mistake a blocked repository for an
//! empty one.

use std::path::Path;

use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::{Error, Result};

use super::{
    Engine, EngineNote, EngineSignOutcome, EngineSnapshot, FeedbackPreset, RepositoryIdentity,
    SignedEvent,
};

/// An [`Engine`] that reports one opening failure and refuses everything else.
pub struct BlockedEngine {
    /// How the repository identifies itself, as far as is knowable.
    identity: RepositoryIdentity,
    /// Why the repository could not be opened.
    reason: Error,
}

impl BlockedEngine {
    /// Wrap the error that stopped a repository from opening.
    pub fn new(root: &Path, reason: Error) -> BlockedEngine {
        // Only the directory name: the repository identity lives in the policy,
        // and the policy is exactly what could not be read. A path would be the
        // one thing that must not reach the browser, so it falls back to a
        // placeholder rather than to the root.
        let display_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "this repository".to_string());
        BlockedEngine {
            identity: RepositoryIdentity { id: display_name.clone(), display_name },
            reason,
        }
    }

    /// The opening failure, cloned for one more caller.
    fn blocked<T>(&self) -> Result<T> {
        Err(Error::new(self.reason.code, self.reason.message.clone()))
    }
}

impl Engine for BlockedEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        // The one thing that still answers: the header needs a name to show
        // beside the blocking screen.
        Ok(self.identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn approve(&self, _item_id: &str, _expect_revision: u64) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn unapprove(&self, _item_id: &str, _expect_revision: u64) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn request_feedback(
        &self,
        _item_id: &str,
        _message: &str,
        _expect_revision: u64,
    ) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn clear_feedback(&self, _item_id: &str, _expect_revision: u64) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn set_labels(&self, _symbol_key: &SymbolKey, _values: &[String]) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn note(&self, _symbol_key: &SymbolKey) -> Result<EngineNote> {
        self.blocked()
    }

    fn write_note(
        &self,
        _symbol_key: &SymbolKey,
        _body: &str,
        _expect_digest: Option<&str>,
    ) -> Result<EngineNote> {
        self.blocked()
    }

    fn presets(&self) -> Result<Vec<FeedbackPreset>> {
        self.blocked()
    }

    fn save_presets(&self, _presets: &[FeedbackPreset]) -> Result<Vec<FeedbackPreset>> {
        self.blocked()
    }

    fn sign(
        &self,
        _event: &SignedEvent,
        _allow_baseline: bool,
        _allow_policy_change: bool,
    ) -> Result<EngineSignOutcome> {
        self.blocked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbol_gate_core::ErrorCode;

    /// Any well-formed signed event: a blocked repository never looks at one.
    fn signed_event() -> SignedEvent {
        SignedEvent {
            id: "0".repeat(64),
            pubkey: "1".repeat(64),
            kind: 29999,
            created_at: 1_735_689_600,
            tags: vec![vec!["d".into(), "sg-fake".into()]],
            content: "{}".into(),
            sig: "2".repeat(128),
        }
    }

    fn blocked() -> BlockedEngine {
        BlockedEngine::new(
            Path::new("/tmp/some/where/my-repo"),
            Error::new(ErrorCode::PolicyInvalid, "policy declares no extractors"),
        )
    }

    #[test]
    fn it_names_the_repository_without_naming_its_path() {
        let identity = blocked().identity().unwrap();
        assert_eq!(identity.display_name, "my-repo");
        assert!(!identity.display_name.contains('/'));
    }

    #[test]
    fn every_operation_reports_the_original_reason() {
        let engine = blocked();
        let key = SymbolKey::new("rust::pkg:a");

        // A blocked repository must never look like an empty one: an empty
        // session would render as "nothing to review", and signing nothing is
        // exactly the outcome this screen exists to prevent.
        for err in [
            engine.snapshot().unwrap_err(),
            engine.rescan().unwrap_err(),
            engine.approve("item", 1).unwrap_err(),
            engine.unapprove("item", 1).unwrap_err(),
            engine.request_feedback("item", "change it", 1).unwrap_err(),
            engine.clear_feedback("item", 1).unwrap_err(),
            engine.set_labels(&key, &[]).unwrap_err(),
            engine.note(&key).unwrap_err(),
            engine.write_note(&key, "body", None).unwrap_err(),
            engine.presets().unwrap_err(),
            engine.save_presets(&[]).unwrap_err(),
            engine.sign(&signed_event(), true, true).unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::PolicyInvalid);
            assert_eq!(err.message, "policy declares no extractors");
        }
    }
}

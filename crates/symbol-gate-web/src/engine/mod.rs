//! The boundary between the review server and the Symbol Gate engine.
//!
//! Everything above this module — routing, projection, wire types, the event
//! stream — depends only on [`Engine`]. That keeps the HTTP layer testable
//! against [`FakeEngine`] with no repository, no extractor process, and no
//! filesystem, and it confines every assumption about the core to one file.
//!
//! Only [`workspace`] may name `symbol_gate_core::workspace::Workspace`.

pub mod workspace;

#[cfg(test)]
pub mod fake;

use symbol_gate_core::review::ReviewSession;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::Result;

/// How a repository identifies itself to the browser.
///
/// Deliberately not a path: an absolute repository path is never sent to the
/// browser, so the display name is the root directory's file name alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryIdentity {
    /// The repository's stable identity from its policy.
    pub id: String,
    /// The repository root directory's file name.
    pub display_name: String,
}

/// One consistent view of everything the review surface is rendered from.
///
/// Taken as a unit so the tree, the items, and the revision can never come from
/// three different scans: a projection built from a session and a surface that
/// disagree would show review work that does not exist.
#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    /// The current review session, including its revision and decisions.
    pub session: ReviewSession,
    /// The freshly built current surface the session was derived from.
    pub current: Surface,
    /// The signed surface, absent before a baseline exists.
    pub approved: Option<Surface>,
}

/// A symbol note as the browser sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineNote {
    /// The exact canonical symbol key this note belongs to.
    pub symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Whether the file currently exists.
    pub exists: bool,
    /// SHA-256 of the file's exact bytes, absent when the note does not exist.
    ///
    /// This is the conditional-write token: a save carrying a stale digest is
    /// refused rather than overwriting an agent's concurrent edit.
    pub content_digest: Option<String>,
    /// Raw Markdown body with front matter stripped.
    pub body: String,
}

/// What a successful signing produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSignOutcome {
    /// Digest of the canonical surface that was signed.
    pub surface_digest: String,
    /// The approval sequence this signature advanced to.
    pub sequence: u64,
    /// Informational signer identity. Carries no authority.
    pub signer_hint: Option<String>,
}

/// Everything the review server needs from the Symbol Gate engine.
///
/// Every mutator takes the revision the caller believes is current and returns
/// the authoritative replacement snapshot, so a stale write is refused by the
/// core rather than detected after the fact by the web layer.
pub trait Engine: Send + Sync {
    /// How this repository identifies itself to the browser.
    fn identity(&self) -> Result<RepositoryIdentity>;

    /// The current snapshot, scanning only when no session is persisted.
    fn snapshot(&self) -> Result<EngineSnapshot>;

    /// Force a fresh scan, re-derive the session, and persist it.
    fn rescan(&self) -> Result<EngineSnapshot>;

    /// Approve exactly one item digest.
    ///
    /// Approves that item and nothing else: no parent, child, sibling, label
    /// peer, or referenced type is touched.
    fn approve(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot>;

    /// Return one approved item to pending, before signing.
    fn unapprove(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot>;

    /// Attach reviewer feedback to exactly one item.
    fn request_feedback(
        &self,
        item_id: &str,
        message: &str,
        expect_revision: u64,
    ) -> Result<EngineSnapshot>;

    /// Clear one item's feedback, returning it to pending — never to approved.
    fn clear_feedback(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot>;

    /// Whether this build can edit signed labels through the core.
    ///
    /// Label editing is optional in V1. When this is false the browser hides the
    /// label editor rather than offering a control that cannot succeed.
    fn label_editing_supported(&self) -> bool {
        false
    }

    /// Replace one symbol's signed labels, regenerating the affected surface.
    fn set_labels(&self, symbol_key: &SymbolKey, values: &[String]) -> Result<EngineSnapshot>;

    /// Read one symbol's note.
    fn note(&self, symbol_key: &SymbolKey) -> Result<EngineNote>;

    /// Write one symbol's note, refusing a write based on a stale digest.
    fn write_note(
        &self,
        symbol_key: &SymbolKey,
        body: &str,
        expect_digest: Option<&str>,
    ) -> Result<EngineNote>;

    /// Read the reviewer's user-local feedback presets.
    fn presets(&self) -> Result<Vec<FeedbackPreset>>;

    /// Replace the reviewer's user-local feedback presets.
    ///
    /// User-local by construction: presets never enter the repository, the
    /// policy, the review session, or the signed surface.
    fn save_presets(&self, presets: &[FeedbackPreset]) -> Result<Vec<FeedbackPreset>>;

    /// Rescan, revalidate readiness, and invoke the configured external signer.
    ///
    /// `allow_baseline` must be true to adopt a repository's first surface.
    /// The signer runs in this process, never in the browser, and no key
    /// material crosses this boundary in either direction.
    fn sign(&self, allow_baseline: bool) -> Result<EngineSignOutcome>;
}

/// One reusable feedback message the reviewer saved.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeedbackPreset {
    /// Stable identity of this preset within the reviewer's set.
    pub id: String,
    /// The message text inserted into the composer.
    pub text: String,
}

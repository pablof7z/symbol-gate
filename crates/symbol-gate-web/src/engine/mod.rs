//! The boundary between the review server and the Symbol Gate engine.
//!
//! Everything above this module — routing, projection, wire types, the event
//! stream — depends only on [`Engine`]. That keeps the HTTP layer testable
//! against [`FakeEngine`] with no repository, no extractor process, and no
//! filesystem, and it confines every assumption about the core to one file.
//!
//! Only [`workspace`] may name `symbol_gate_core::workspace::Workspace`.

pub mod blocked;
pub mod workspace;

// Deliberately not `#[cfg(test)]`: that is true only while compiling this
// crate's own unit tests, so an integration test in `tests/` — which links the
// crate as an ordinary dependency — could not reach it. The contract suite is
// the one place the complete HTTP surface is exercised end to end, and it needs
// a real engine seam. Compiled into the binary and never referenced by it; the
// linker discards it.
#[doc(hidden)]
pub mod fake;

use symbol_gate_core::policy::ReviewablePolicy;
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
    /// How the extraction policy stands against the last signature.
    pub policy: PolicyStatus,
    /// The approval sequence the next signature will claim.
    ///
    /// 1 before a baseline exists, and one past the stored statement's after
    /// that. The browser needs it because the browser composes the statement it
    /// signs, and a sequence is one of the few things in that statement that
    /// cannot be read off the session: it comes from stored evidence.
    pub next_sequence: u64,
}

/// How the current extraction policy compares to the one last signed.
///
/// A signature binds the policy digest as well as the surface digest, and a
/// policy edit can be consequential while producing **no symbol change at all**
/// — turning a coverage failure into silence, or injecting environment into the
/// process that runs on every verification. A reviewer shown an empty diff must
/// still be told the policy moved, so this travels beside the surfaces rather
/// than being inferred from them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolicyStatus {
    /// Digest of the canonical policy projection now in force.
    pub digest: String,
    /// Whether a baseline exists and the current policy differs from the signed one.
    ///
    /// False before a baseline exists: there is nothing to differ from.
    pub changed_since_signed: bool,
    /// Canonical dotted field names that differ, sorted.
    ///
    /// Empty when nothing changed. Names follow the core's convention — serde
    /// field names, dotted for nesting, `[n]` for array position, as in
    /// `extractors[0].env` or `symbol_kinds.included`. A name this build does
    /// not recognize is rendered as itself rather than dropped: a change that
    /// cannot be labelled is still a change the reviewer must see.
    pub changed_fields: Vec<String>,
    /// Which symbols the policy makes separately approvable.
    ///
    /// Carried whole rather than as a digest, because the browser has to apply
    /// it: a symbol the policy excludes can never become a review item, and a
    /// review tree that gives it a row is showing the reviewer something nobody
    /// can ever act on. Nothing else in a snapshot answers that question — a
    /// row with no item is either unchanged context or policy-excluded, and
    /// those look identical from the outside.
    pub reviewable: ReviewablePolicy,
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

/// A signed Nostr event as a NIP-07 extension returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedEvent {
    /// Lowercase hex event id.
    pub id: String,
    /// Lowercase hex public key of the signer.
    pub pubkey: String,
    /// The Nostr event kind.
    pub kind: u32,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    /// Indexable tags.
    pub tags: Vec<Vec<String>>,
    /// The approval statement, in indented canonical JSON, exactly as signed.
    ///
    /// This is the reviewed material: one entry per approved symbol, with its
    /// key, name, kind, declaration shape, and description. It is what the
    /// reviewer read in their extension's prompt, and it is checked against a
    /// fresh scan of the repository before any of it is stored.
    pub content: String,
    /// Lowercase hex Schnorr signature.
    pub sig: String,
}

/// What a successful signing produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSignOutcome {
    /// Digest of the canonical surface that was signed.
    pub surface_digest: String,
    /// The approval sequence this signature advanced to.
    pub sequence: u64,
    /// Lowercase hex public key that signed.
    ///
    /// Public information, and the only key identity that ever reaches the
    /// browser.
    pub signer_pubkey: String,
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

    /// Check a signed event against a fresh scan, and store the approval it
    /// evidences.
    ///
    /// Signs nothing. The signature was made by the reviewer's NIP-07 extension
    /// over material this process never handed them, so the question here is not
    /// "did the signer return what I sent" — nothing was sent — but **is what
    /// this person signed the material this repository actually contains**.
    ///
    /// Fails closed on every way that can be false: an event that is not a
    /// Symbol Gate approval, a signature that does not verify, an id that does
    /// not match the event's own fields, a `d` tag naming another repository, a
    /// session that is not ready, and — the one this design exists for — signed
    /// material that differs from a scan taken after the signature arrived. That
    /// last case names the symbols that differ, because it is the substitution
    /// this tool is for catching, not a protocol accident.
    ///
    /// `allow_baseline` must be true to adopt a repository's first surface.
    /// `allow_policy_change` must be true to bind a policy digest that moved
    /// since the last signature. The two are deliberately asymmetric: a baseline
    /// can happen only once, so allowing it when one already exists is an error,
    /// whereas a policy change recurs and the flag is a confirmation.
    ///
    /// Trusted keys come from user-local configuration or an explicit path,
    /// never from the repository and never from the browser.
    fn sign(
        &self,
        event: &SignedEvent,
        allow_baseline: bool,
        allow_policy_change: bool,
    ) -> Result<EngineSignOutcome>;
}

/// One reusable feedback message the reviewer saved.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeedbackPreset {
    /// Stable identity of this preset within the reviewer's set.
    pub id: String,
    /// The message text inserted into the composer.
    pub text: String,
}

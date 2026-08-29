//! The boundary between the review server and the Symbol Gate engine.
//!
//! Everything above this module — routing, projection, wire types, the event
//! stream — depends only on [`Engine`]. That keeps the HTTP layer testable
//! against [`fake::FakeEngine`] with no repository, no extractor process, and no
//! filesystem, and it confines every assumption about the core to one file.
//!
//! Only [`workspace`] may name `symbol_gate_core::workspace::Workspace`.
//!
//! # How small this is, and why
//!
//! The server does four things: list the symbols, store a signed event, record
//! a question, and rescan. It holds no review state between requests, decides
//! nothing about a signature, and is not in the trust path at all — a signature
//! over text that matches no declaration is inert, so there is nothing to
//! validate on the way in and nothing a check here could establish that
//! `verify` cannot establish better from the files alone.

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

/// One symbol as the review application needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSymbol {
    /// The readable path, which is also the `symbol` tag on an approval event.
    pub symbol: String,
    /// The exact declaration text a signature must cover.
    pub declaration: String,
    /// Whether some stored event already covers this exact declaration.
    ///
    /// Stored evidence only. Nothing here consults a trusted key, and the
    /// browser is told as much: `verify` is the only thing that decides.
    pub signed: bool,
    /// The reviewer's open question about this symbol, if any.
    pub question: Option<String>,
    /// The agent's answer, read from the note file, if there is one.
    pub note: Option<String>,
}

/// One consistent view of everything the review surface is rendered from.
///
/// Taken as a unit so the tree and the declarations can never come from two
/// different scans.
#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    /// The freshly built current surface.
    pub surface: Surface,
    /// Per-symbol review state, keyed by canonical key.
    ///
    /// Only symbols the policy makes separately approvable appear here. A
    /// parameter, a variant and a field are part of the declaration that owns
    /// them, so they are rendered inside it and never signed on their own.
    pub symbols: std::collections::BTreeMap<SymbolKey, EngineSymbol>,
    /// Digest of the canonical policy projection now in force.
    pub policy_digest: String,
    /// Whether some stored event covers the current policy projection.
    pub policy_signed: bool,
    /// Which symbols the policy makes separately approvable.
    pub reviewable: symbol_gate_core::policy::ReviewablePolicy,
}

/// A signed Nostr event as a NIP-07 extension returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedEvent {
    /// Lowercase hex event id.
    pub id: String,
    /// Lowercase hex x-only public key of the signer.
    pub pubkey: String,
    /// The Nostr event kind.
    pub kind: u32,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    /// Indexable tags, carrying the `symbol` tag.
    pub tags: Vec<Vec<String>>,
    /// The declaration, verbatim, exactly as it was displayed and signed.
    pub content: String,
    /// Lowercase hex BIP-340 Schnorr signature.
    pub sig: String,
}

/// Everything the review server needs from the Symbol Gate engine.
pub trait Engine: Send + Sync {
    /// How this repository identifies itself to the browser.
    fn identity(&self) -> Result<RepositoryIdentity>;

    /// The current snapshot.
    fn snapshot(&self) -> Result<EngineSnapshot>;

    /// Force a fresh scan.
    fn rescan(&self) -> Result<EngineSnapshot>;

    /// Rebuild the snapshot from an already-scanned `surface`.
    ///
    /// Signing changes which declarations carry a signature, not the
    /// declarations themselves, so after a sign there is nothing new to
    /// extract — only the stored approvals to re-read and the `signed` overlay
    /// to recompute. This does exactly that against `surface`, skipping the one
    /// expensive step, the extractor. A caller with no surface to reuse (a
    /// blocked or never-loaded repository) uses [`rescan`](Self::rescan) instead.
    fn restamp(&self, surface: &Surface) -> Result<EngineSnapshot>;

    /// Write signed approvals into the repository.
    ///
    /// **Validates nothing.** Not a lapse — the shape of the system. An event
    /// whose content matches no declaration approves nothing, so refusing it
    /// here would buy nothing, and a check at this point would be one whose
    /// result a reader has to trust. `verify` decides, from the files alone,
    /// with no server involved and no reason to believe this process behaved.
    ///
    /// Returns how many events were stored.
    fn store_approvals(&self, events: &[SignedEvent]) -> Result<usize>;

    /// Record the reviewer's question about one symbol.
    ///
    /// The one write endpoint besides signing. An agent answers it by writing
    /// an ordinary Markdown file at the path `symbol-gate feedback` prints; the
    /// server never writes a note and never mediates the answer.
    fn ask(&self, symbol: &str, question: &str) -> Result<()>;
}

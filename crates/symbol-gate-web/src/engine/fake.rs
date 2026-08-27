//! An in-memory [`Engine`] for testing everything above it.
//!
//! Every module above [`super`] is written against the [`Engine`] trait, so this
//! is what they are actually tested against. That makes its fidelity the ceiling
//! on how much those tests are worth, and it is built accordingly: it derives its
//! session with the real [`ReviewSession::derive`], carries real item digests and
//! real revision arithmetic, and refuses a stale write through the real
//! [`ReviewSession::ensure_revision`]. A test that passes here is testing the
//! semantics the core actually has, not an approximation of them.
//!
//! Two deliberate departures from a pure in-memory model:
//!
//! - `ReviewSession::derive` resolves each item's `note_path` through
//!   [`symbol_gate_core::notes::locate`], which stats one path under
//!   [`FAKE_ROOT`]. That directory does not exist, so the result is a constant.
//! - Nothing else touches the filesystem, a clock, a process, or a random
//!   number generator. Two identical builder invocations produce byte-identical
//!   snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};

use symbol_gate_core::approval::{
    approved_material, ApprovalKind, ApprovalStatement, STATEMENT_FORMAT_VERSION,
};
use symbol_gate_core::canonical::{sha256_hex, NORMALIZATION_VERSION};
use symbol_gate_core::diff::SurfaceDiff;
use symbol_gate_core::error::{Error, ErrorCode, ErrorDetail};
use symbol_gate_core::notes;
use symbol_gate_core::review::{Decision, ReviewSession};
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, TypeRefRole, TypeRefTarget,
    TypeReference, Visibility,
};
use symbol_gate_core::Result;

use super::workspace::{decode_presets, default_presets, encode_presets, validate_presets};
use super::{
    Engine, EngineNote, EngineSignOutcome, EngineSnapshot, FeedbackPreset, PolicyStatus,
    RepositoryIdentity, SignedEvent,
};

/// The repository root every fake note path is relative to.
///
/// Never created. It exists only so [`RepoPaths::relativize`] has a prefix to
/// strip, which makes the note paths look exactly like production's.
pub const FAKE_ROOT: &str = "/symbol-gate-fake-repo";

/// The policy digest every fake session reports.
pub const FAKE_POLICY_DIGEST: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// The Nostr event kind Symbol Gate approvals are published under.
pub const FAKE_EVENT_KIND: u32 = 29999;

/// The timestamp every fake unsigned event carries.
///
/// Fixed, not a clock: two identical builder invocations must produce identical
/// snapshots, and a real timestamp would make every fixture differ by run.
pub const FAKE_CREATED_AT: u64 = 1_735_689_600;

/// The language every fixture symbol belongs to.
const LANGUAGE: &str = "rust";

/// The fake repository layout.
fn fake_paths() -> RepoPaths {
    RepoPaths::new(FAKE_ROOT)
}

/// Build a canonical key by extending the language root with `(kind, name)` segments.
///
/// Uses [`SymbolKey::child`] rather than literal text so a fixture key is
/// rendered by the same code that renders a real one.
pub fn key(segments: &[(SymbolKind, &str)]) -> SymbolKey {
    let mut current = SymbolKey::root(LANGUAGE);
    for (kind, name) in segments {
        current = current.child(*kind, name, None);
    }
    current
}

/// A canonical node with a summary, so it is approvable on its own merits.
pub fn node(key: &SymbolKey, kind: SymbolKind) -> CanonicalNode {
    let name = display_name(key);
    CanonicalNode {
        language: LANGUAGE.to_string(),
        // `SymbolKey::parent` is key-shape arithmetic and makes no claim that
        // the parent exists. A package's parent would be the bare language
        // root, which no surface contains — and `Surface::validate` now refuses
        // a `parent_key` that resolves to nothing, because an item reviewed
        // under an ancestor chain that stops short of where it claims to sit is
        // an item shown in the wrong place. A package has no parent; say so.
        parent_key: key.parent().filter(|parent| !parent.as_str().ends_with("::")),
        key: key.clone(),
        name: name.clone(),
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        summary: Some(format!("What {name} is for.")),
        shape: Shape { form: shape_form(kind), ..Shape::default() },
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        extended_documentation: None,
        doc_links: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

/// A canonical node with no summary.
///
/// A context-bearing kind built this way derives to
/// [`Completeness::MissingSummary`](symbol_gate_core::review::Completeness), which
/// blocks approval — the state the frontend must render as plainly missing.
pub fn node_without_summary(key: &SymbolKey, kind: SymbolKind) -> CanonicalNode {
    CanonicalNode { summary: None, ..node(key, kind) }
}

/// One resolved type reference from a declaration to another symbol.
pub fn type_reference(role: TypeRefRole, text: &str, target: &SymbolKey) -> TypeReference {
    TypeReference {
        role,
        text: text.to_string(),
        target: TypeRefTarget::Resolved { symbol_key: target.clone() },
    }
}

/// Assemble nodes into a surface, normalized and sorted as the core would.
///
/// # Panics
///
/// If two nodes share a canonical key. `Surface::new` resolves a duplicate by
/// keeping the last one *silently*, and `Surface::validate` cannot see it
/// afterwards because the duplicate is already gone. A fixture that quietly
/// loses a node produces a test that passes for the wrong reason, so the check
/// has to happen here, on the way in.
pub fn surface(nodes: Vec<CanonicalNode>) -> Surface {
    let mut seen: BTreeSet<&SymbolKey> = BTreeSet::new();
    for node in &nodes {
        assert!(
            seen.insert(&node.key),
            "fixture surface lists `{}` more than once; `Surface::new` would drop one silently",
            node.key
        );
    }
    Surface::new(NORMALIZATION_VERSION, nodes)
}

/// The trailing segment of a key, as a display name.
fn display_name(key: &SymbolKey) -> String {
    key.as_str()
        .rsplit(['/', ':'])
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or("root")
        .to_string()
}

/// The shape form the core's scan would assign to a kind.
fn shape_form(kind: SymbolKind) -> ShapeForm {
    use SymbolKind::*;
    match kind {
        Repository | Package | Module | Namespace => ShapeForm::Container,
        Struct | Class | Enum | Union | TypeAlias => ShapeForm::TypeDecl,
        Interface | Trait => ShapeForm::ContractDecl,
        Function | Method | Constructor => ShapeForm::Callable,
        Field | Property | Constant | Static => ShapeForm::DataMember,
        EnumVariant => ShapeForm::Variant,
        Parameter | TypeParameter | LifetimeParameter => ShapeForm::ParameterDecl,
        Macro => ShapeForm::MacroDecl,
        Local | Other => ShapeForm::Unclassified,
    }
}

/// Derive a session exactly as the core does, from two surfaces.
fn derive(
    repository_id: &str,
    approved: Option<&Surface>,
    current: &Surface,
    previous: Option<&ReviewSession>,
) -> Result<ReviewSession> {
    let empty = Surface::empty(NORMALIZATION_VERSION);
    let diff = SurfaceDiff::compute(approved.unwrap_or(&empty), current)?;
    ReviewSession::derive(
        repository_id,
        FAKE_POLICY_DIGEST,
        approved,
        current,
        &diff,
        previous,
        &fake_paths(),
        // Only a repository with no signed surface grandfathers a missing summary.
        approved.is_none(),
    )
}

/// The mutable half of a [`FakeEngine`].
struct FakeState {
    /// What the repository calls itself.
    identity: RepositoryIdentity,
    /// The signed surface, absent before a baseline exists.
    approved: Option<Surface>,
    /// The freshly built current surface.
    current: Surface,
    /// The session derived from the two surfaces.
    session: ReviewSession,
    /// Note bodies, keyed by symbol.
    notes: BTreeMap<SymbolKey, String>,
    /// Raw stored preset bytes; `None` means the reviewer has saved none.
    presets: Option<Vec<u8>>,
    /// Whether [`Engine::set_labels`] is offered.
    label_editing: bool,
    /// Surfaces the next rescan — including the one inside `sign` — will adopt.
    staged_rescan: Option<(Surface, Option<Surface>)>,
    /// A blocking core condition every snapshot-producing call reports.
    block: Option<Error>,
    /// A signer failure the next `complete_sign` reports instead of storing.
    next_sign_failure: Option<Error>,
    /// Whether the policy has moved since the last signature.
    policy_changed: bool,
    /// Whether the next note write reports `NoteStale` regardless of its digest.
    next_note_write_stale: bool,
    /// The approval sequence the next successful signature will claim.
    sequence: u64,
    /// How many times `sign` has been entered.
    sign_calls: u32,
    /// The last successful signature.
    last_sign_outcome: Option<EngineSignOutcome>,
}

impl FakeState {
    /// The statement this repository would sign for the current session.
    ///
    /// The same construction the real engine uses, over the same core helper,
    /// so the browser has exactly one statement to reproduce whichever engine
    /// is behind the socket.
    fn expected_statement(&self) -> ApprovalStatement {
        let previous = self.session.previous_surface_digest.clone().map(|digest| {
            ApprovalStatement {
                format_version: STATEMENT_FORMAT_VERSION,
                repository_id: self.identity.id.clone(),
                approval_kind: ApprovalKind::Baseline,
                policy_sha256: FAKE_POLICY_DIGEST.to_string(),
                surface_sha256: digest,
                previous_surface_sha256: None,
                sequence: self.sequence,
                signer_hint: None,
                approved: Vec::new(),
            }
        });
        symbol_gate_core::approval::build_statement(
            &self.identity.id,
            FAKE_POLICY_DIGEST,
            &self.session.current_surface_digest,
            previous.as_ref(),
            None,
            approved_material(&self.session),
        )
    }

    /// The current consistent view.
    fn snapshot(&self) -> EngineSnapshot {
        EngineSnapshot {
            next_sequence: self.sequence.saturating_add(1),
            policy: PolicyStatus {
                digest: FAKE_POLICY_DIGEST.to_string(),
                changed_since_signed: self.policy_changed,
                changed_fields: if self.policy_changed {
                    vec!["extractors[0].env".to_string(), "unindexed_files".to_string()]
                } else {
                    Vec::new()
                },
                reviewable: Default::default(),
            },
            session: self.session.clone(),
            current: self.current.clone(),
            approved: self.approved.clone(),
        }
    }

    /// Report the injected blocking condition, if one is set.
    fn check_block(&self) -> Result<()> {
        match &self.block {
            None => Ok(()),
            Some(err) => Err(Error::new(err.code, err.message.clone())
                .with_details(err.details.iter().cloned())),
        }
    }

    /// This symbol's note as the browser would see it.
    fn note_view(&self, symbol_key: &SymbolKey) -> EngineNote {
        let paths = fake_paths();
        let path = paths
            .relativize(&paths.note(symbol_key))
            .expect("a fake note path is always under the fake root");
        match self.notes.get(symbol_key) {
            None => EngineNote {
                symbol_key: symbol_key.clone(),
                path,
                exists: false,
                content_digest: None,
                body: String::new(),
            },
            Some(body) => EngineNote {
                symbol_key: symbol_key.clone(),
                path,
                exists: true,
                // The digest of the rendered file, exactly as `notes::locate`
                // computes it, so a conditional write here is checked against
                // the same value production would produce.
                content_digest: Some(sha256_hex(notes::render(symbol_key, body).as_bytes())),
                body: body.clone(),
            },
        }
    }

    /// Adopt a staged rescan, or re-derive against the surfaces already held.
    fn rescan(&mut self) -> Result<()> {
        let (current, approved) = match self.staged_rescan.take() {
            Some(staged) => staged,
            None => (self.current.clone(), self.approved.clone()),
        };
        let session = derive(&self.identity.id, approved.as_ref(), &current, Some(&self.session))?;
        self.current = current;
        self.approved = approved;
        self.session = session;
        Ok(())
    }
}

/// An in-memory [`Engine`] built from hand-written surfaces.
pub struct FakeEngine {
    /// All mutable state, behind one lock so the engine is `Send + Sync`.
    state: Mutex<FakeState>,
}

impl FakeEngine {
    /// Start building a fake engine.
    pub fn builder() -> FakeEngineBuilder {
        FakeEngineBuilder::new()
    }

    /// A repository with no signed surface and no symbols: zero review items.
    pub fn empty_repository() -> FakeEngine {
        FakeEngineBuilder::new().build()
    }

    /// A repository with symbols but no signed surface: every item is an addition.
    ///
    /// This is the baseline state, where signing requires explicit consent.
    pub fn baseline_repository() -> FakeEngine {
        FakeEngineBuilder::new().current(baseline_surface()).build()
    }

    /// A repository with a signed surface and real change against it.
    ///
    /// Carries additions, one removal, and changes, over package, module,
    /// struct, enum, trait, function, method, field, variant, and parameter
    /// symbols. Deliberately includes a parent and a child that are both review
    /// items, two sibling items, and an item that type-references another item,
    /// so a test can prove approval does not spread along any of those edges.
    pub fn change_repository() -> FakeEngine {
        FakeEngineBuilder::new()
            .approved(approved_surface())
            .current(changed_surface())
            .build()
    }

    /// Take the lock, recovering from a panicked holder rather than poisoning.
    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The exact statement bytes this engine expects the browser to sign.
    ///
    /// Not something a real engine offers: the whole point of the design is
    /// that the browser composes this itself from the session it holds. It
    /// exists so a test can stand in for the browser without reimplementing the
    /// composition, and so the contract suite can check its own composition
    /// against the one the engine will compare with.
    pub fn statement_to_sign(&self) -> String {
        String::from_utf8(
            self.lock().expected_statement().signing_bytes().expect("a statement canonicalizes"),
        )
        .expect("canonical JSON is UTF-8")
    }

    /// Apply one decision the way the core does: on a clone, committed only on success.
    fn mutate<F>(&self, expect_revision: u64, apply: F) -> Result<EngineSnapshot>
    where
        F: FnOnce(&mut ReviewSession) -> Result<()>,
    {
        let mut state = self.lock();
        state.check_block()?;
        let mut session = state.session.clone();
        session.ensure_revision(Some(expect_revision))?;
        apply(&mut session)?;
        state.session = session;
        Ok(state.snapshot())
    }

    // ---- observation -----------------------------------------------------

    /// The session's current revision.
    pub fn revision(&self) -> u64 {
        self.lock().session.revision
    }

    /// Every item's decision, by item id.
    pub fn decisions(&self) -> BTreeMap<String, Decision> {
        self.lock().session.items.iter().map(|i| (i.id.clone(), i.decision)).collect()
    }

    /// Every item id, in canonical session order.
    pub fn item_ids(&self) -> Vec<String> {
        self.lock().session.items.iter().map(|i| i.id.clone()).collect()
    }

    /// The item id for one symbol, when that symbol is under review.
    pub fn item_id_for(&self, symbol_key: &SymbolKey) -> Option<String> {
        self.lock()
            .session
            .items
            .iter()
            .find(|i| &i.symbol_key == symbol_key)
            .map(|i| i.id.clone())
    }

    /// One item's exact digest, which an approval binds to.
    pub fn digest_of(&self, item_id: &str) -> Option<String> {
        self.lock().session.item(item_id).map(|i| i.digest.clone())
    }

    /// One symbol's stored note body.
    pub fn note_body(&self, symbol_key: &SymbolKey) -> Option<String> {
        self.lock().notes.get(symbol_key).cloned()
    }

    /// One symbol's current note digest, absent when it has no note.
    pub fn note_digest(&self, symbol_key: &SymbolKey) -> Option<String> {
        self.lock().note_view(symbol_key).content_digest
    }

    /// How many times [`Engine::sign`] has been entered, successful or not.
    pub fn sign_calls(&self) -> u32 {
        self.lock().sign_calls
    }

    /// The last successful signature, if any.
    pub fn last_sign_outcome(&self) -> Option<EngineSignOutcome> {
        self.lock().last_sign_outcome.clone()
    }

    /// Approve every item, one single-item call at a time.
    ///
    /// A fixture shortcut for reaching signing readiness — not a bulk operation:
    /// it issues exactly the same per-item mutation the browser does, and there
    /// is no engine method that approves more than one item.
    pub fn approve_all(&self) -> Result<()> {
        for item_id in self.item_ids() {
            let revision = self.revision();
            self.approve(&item_id, revision)?;
        }
        Ok(())
    }

    /// Assert that exactly one item's decision moved.
    ///
    /// `before` is a [`FakeEngine::decisions`] snapshot taken before the
    /// mutation. Panics if the item set changed, if any other item's decision
    /// changed — parent, child, sibling, or type-reference peer alike — or if
    /// `item_id`'s own decision did not change.
    pub fn assert_only_changed(&self, before: &BTreeMap<String, Decision>, item_id: &str) {
        let after = self.decisions();
        let before_ids: BTreeSet<&String> = before.keys().collect();
        let after_ids: BTreeSet<&String> = after.keys().collect();
        assert_eq!(before_ids, after_ids, "the item set changed");
        for (id, decision) in &after {
            if id == item_id {
                assert_ne!(
                    before.get(id),
                    Some(decision),
                    "{item_id} was supposed to change and did not"
                );
            } else {
                assert_eq!(
                    before.get(id),
                    Some(decision),
                    "approving {item_id} also changed {id}"
                );
            }
        }
    }

    // ---- injected failures -----------------------------------------------

    /// Make every snapshot-producing call report a blocking core condition.
    ///
    /// This is the `state: "blocked"` screen's input. Use the real code for the
    /// condition being tested: [`ErrorCode::ExtractionFailed`],
    /// [`ErrorCode::CoverageUncovered`], [`ErrorCode::ApprovalEvidenceInvalid`],
    /// [`ErrorCode::TrustedKeyMissing`], and so on.
    pub fn block_with(&self, code: ErrorCode, message: impl Into<String>) {
        self.lock().block = Some(Error::new(code, message));
    }

    /// Clear an injected blocking condition.
    pub fn clear_block(&self) {
        self.lock().block = None;
    }

    /// Make the next [`Engine::sign`] fail after its checks, as a signer would.
    ///
    /// Use [`ErrorCode::SignerFailed`] for a cancelled or unavailable signer.
    /// Every review decision survives, exactly as `docs/REVIEW-API.md` requires.
    pub fn fail_next_sign(&self, code: ErrorCode, message: impl Into<String>) {
        self.lock().next_sign_failure = Some(Error::new(code, message));
    }

    /// Make the next [`Engine::write_note`] report `NoteStale` whatever it carries.
    pub fn fail_next_note_write(&self) {
        self.lock().next_note_write_stale = true;
    }

    /// Give the next rescan a different item set.
    ///
    /// [`Engine::sign`] rescans before it signs, so this is also how the
    /// sign-time stale path is tested: stage a surface, sign, and the item set
    /// no longer matches what was reviewed.
    pub fn stage_rescan(&self, current: Surface, approved: Option<Surface>) {
        self.lock().staged_rescan = Some((current, approved));
    }
}

impl Engine for FakeEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        Ok(self.lock().identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        let state = self.lock();
        state.check_block()?;
        Ok(state.snapshot())
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        let mut state = self.lock();
        state.check_block()?;
        state.rescan()?;
        Ok(state.snapshot())
    }

    fn approve(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        self.mutate(expect_revision, |session| session.approve(item_id))
    }

    fn unapprove(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        self.mutate(expect_revision, |session| session.unapprove(item_id))
    }

    fn request_feedback(
        &self,
        item_id: &str,
        message: &str,
        expect_revision: u64,
    ) -> Result<EngineSnapshot> {
        self.mutate(expect_revision, |session| session.request_feedback(item_id, message))
    }

    fn clear_feedback(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        self.mutate(expect_revision, |session| session.clear_feedback(item_id))
    }

    fn label_editing_supported(&self) -> bool {
        self.lock().label_editing
    }

    fn set_labels(&self, symbol_key: &SymbolKey, values: &[String]) -> Result<EngineSnapshot> {
        let mut state = self.lock();
        state.check_block()?;
        if !state.label_editing {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "this build cannot edit signed labels",
            ));
        }
        // A label on a key the surface does not contain would apply to nothing.
        if state.current.get(symbol_key).is_none() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!("{symbol_key} is not a symbol in the current surface"),
            )
            .with_detail(ErrorDetail::Symbol(symbol_key.to_string())));
        }
        let mut labels: Vec<String> =
            values.iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect();
        labels.sort();
        labels.dedup();

        // Labels are canonical content, so the labelled symbol's item digest
        // moves and that one symbol reopens for review. Every other digest is
        // untouched, so every other decision carries over.
        let nodes = state
            .current
            .nodes
            .iter()
            .map(|node| {
                if &node.key == symbol_key {
                    CanonicalNode { labels: labels.clone(), ..node.clone() }
                } else {
                    node.clone()
                }
            })
            .collect();
        let current = surface(nodes);
        let session = derive(
            &state.identity.id,
            state.approved.as_ref(),
            &current,
            Some(&state.session),
        )?;
        state.current = current;
        state.session = session;
        Ok(state.snapshot())
    }

    fn note(&self, symbol_key: &SymbolKey) -> Result<EngineNote> {
        Ok(self.lock().note_view(symbol_key))
    }

    fn write_note(
        &self,
        symbol_key: &SymbolKey,
        body: &str,
        expect_digest: Option<&str>,
    ) -> Result<EngineNote> {
        let mut state = self.lock();
        let stale = |message: String| {
            Err(Error::new(ErrorCode::NoteStale, message)
                .with_detail(ErrorDetail::Symbol(symbol_key.to_string())))
        };

        if state.next_note_write_stale {
            state.next_note_write_stale = false;
            return stale(format!("note for {symbol_key} changed since it was read"));
        }

        let current = state.note_view(symbol_key).content_digest;
        match (expect_digest, current.as_deref()) {
            (None, None) => {}
            (None, Some(_)) => {
                return stale(format!(
                    "a note for {symbol_key} already exists but the caller expected none"
                ))
            }
            (Some(expected), Some(actual)) if expected == actual => {}
            (Some(expected), Some(actual)) => {
                return stale(format!(
                    "note for {symbol_key} changed since it was read \
                     (expected {expected}, found {actual})"
                ))
            }
            (Some(_), None) => {
                return stale(format!(
                    "note for {symbol_key} does not exist but a prior version was expected"
                ))
            }
        }

        state.notes.insert(symbol_key.clone(), body.to_string());
        Ok(state.note_view(symbol_key))
    }

    fn presets(&self) -> Result<Vec<FeedbackPreset>> {
        // The same decoder the real engine uses, over the same stored shape, so
        // the cap and the malformed-is-an-error rule cannot drift apart.
        match &self.lock().presets {
            None => Ok(default_presets()),
            Some(bytes) => decode_presets(bytes),
        }
    }

    fn save_presets(&self, presets: &[FeedbackPreset]) -> Result<Vec<FeedbackPreset>> {
        validate_presets(presets)?;
        let bytes = encode_presets(presets)?;
        self.lock().presets = Some(bytes);
        Ok(presets.to_vec())
    }

    fn sign(
        &self,
        event: &SignedEvent,
        allow_baseline: bool,
        allow_policy_change: bool,
    ) -> Result<EngineSignOutcome> {
        let mut state = self.lock();
        state.check_block()?;
        state.sign_calls += 1;

        // The event's own soundness first, before any work is done on its
        // behalf: a forgery must never cost a rescan, and must never reach the
        // material comparison at all.
        let parsed = symbol_gate_core::nostr::Event {
            id: event.id.clone(),
            pubkey: event.pubkey.clone(),
            created_at: event.created_at,
            kind: event.kind,
            tags: event.tags.clone(),
            content: event.content.clone(),
            sig: event.sig.clone(),
        };
        parsed.check_self_consistent()?;
        if parsed.tag("d") != Some(state.identity.id.as_str()) {
            return Err(Error::new(
                ErrorCode::RepositoryMismatch,
                "the signed event names another repository; an approval for one repository is \
                 not an approval for another",
            ));
        }

        // Signing always rescans, and refuses a session whose item set the
        // rescan moved: the reviewer signed material derived from the older
        // one, so nothing they signed describes the work that is here now.
        let reviewed: BTreeSet<String> = state.session.item_digests().into_iter().collect();
        state.rescan()?;
        let current: BTreeSet<String> = state.session.item_digests().into_iter().collect();
        if reviewed != current {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                "the source changed since it was reviewed; the session has been refreshed, \
                 review it again before signing",
            ));
        }

        let readiness = state.session.readiness();
        if !readiness.ready {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                format!(
                    "{} item(s) pending, {} awaiting changes, {} incomplete",
                    readiness.pending.len(),
                    readiness.feedback_requested.len(),
                    readiness.incomplete.len()
                ),
            ));
        }

        if state.approved.is_none() && !allow_baseline {
            return Err(Error::new(
                ErrorCode::NoBaseline,
                "this repository has no signed surface yet; adopting it requires an explicit \
                 baseline",
            ));
        }

        if state.policy_changed && !allow_policy_change {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                "the extraction policy changed since the last approval and no review item covers \
                 it; acknowledge the policy change before signing",
            ));
        }

        // What was signed against what this repository holds, right now. A
        // difference names the symbols responsible.
        let signed = ApprovalStatement::parse(event.content.as_bytes())?;
        state.expected_statement().check_signed(&signed)?;

        // Only now would evidence be written, so only now may an injected
        // failure fire. Nothing above has been committed, so every decision
        // survives.
        if let Some(failure) = state.next_sign_failure.take() {
            return Err(failure);
        }

        state.sequence += 1;
        let outcome = EngineSignOutcome {
            surface_digest: state.session.current_surface_digest.clone(),
            sequence: state.sequence,
            signer_pubkey: event.pubkey.clone(),
        };

        // The signed surface is now the current one, so the next snapshot has no
        // review work — exactly what a real signature leaves behind. The session
        // is re-derived from the one that was signed, so the revision keeps
        // climbing: a client still holding the pre-signature revision must be
        // told it is stale, not silently allowed to write against a fresh 1.
        let approved = state.current.clone();
        let session =
            derive(&state.identity.id, Some(&approved), &state.current, Some(&state.session))?;
        state.approved = Some(approved);
        state.session = session;
        state.policy_changed = false;
        state.last_sign_outcome = Some(outcome.clone());
        Ok(outcome)
    }
}

/// Builds a [`FakeEngine`] from hand-written surfaces.
#[derive(Debug, Clone)]
pub struct FakeEngineBuilder {
    /// The repository's stable identity.
    repository_id: String,
    /// The repository root directory's file name.
    display_name: String,
    /// The signed surface, absent for a baseline repository.
    approved: Option<Surface>,
    /// The current surface.
    current: Surface,
    /// Note bodies to start with.
    notes: BTreeMap<SymbolKey, String>,
    /// Raw stored preset bytes; `None` means none have been saved.
    presets: Option<Vec<u8>>,
    /// Whether label editing is offered.
    label_editing: bool,
}

impl Default for FakeEngineBuilder {
    fn default() -> Self {
        FakeEngineBuilder::new()
    }
}

impl FakeEngineBuilder {
    /// An empty repository with no signed surface and no symbols.
    pub fn new() -> FakeEngineBuilder {
        FakeEngineBuilder {
            repository_id: "sg-fake".to_string(),
            display_name: "widgets".to_string(),
            approved: None,
            current: Surface::empty(NORMALIZATION_VERSION),
            notes: BTreeMap::new(),
            presets: None,
            label_editing: true,
        }
    }

    /// Set how the repository identifies itself.
    pub fn repository(mut self, id: &str, display_name: &str) -> FakeEngineBuilder {
        self.repository_id = id.to_string();
        self.display_name = display_name.to_string();
        self
    }

    /// Set the signed surface. Omit it for a baseline repository.
    pub fn approved(mut self, surface: Surface) -> FakeEngineBuilder {
        self.approved = Some(surface);
        self
    }

    /// Set the current surface.
    pub fn current(mut self, surface: Surface) -> FakeEngineBuilder {
        self.current = surface;
        self
    }

    /// Give one symbol a note.
    pub fn note(mut self, symbol_key: &SymbolKey, body: &str) -> FakeEngineBuilder {
        self.notes.insert(symbol_key.clone(), body.to_string());
        self
    }

    /// Store presets, encoded the way the real engine stores them.
    pub fn presets(mut self, presets: &[FeedbackPreset]) -> FakeEngineBuilder {
        self.presets =
            Some(encode_presets(presets).expect("fixture presets are always encodable"));
        self
    }

    /// Store raw preset bytes, so a malformed stored value can be tested.
    pub fn stored_presets(mut self, bytes: impl Into<Vec<u8>>) -> FakeEngineBuilder {
        self.presets = Some(bytes.into());
        self
    }

    /// Set whether the engine offers label editing.
    pub fn label_editing(mut self, supported: bool) -> FakeEngineBuilder {
        self.label_editing = supported;
        self
    }

    /// Build the engine.
    ///
    /// # Panics
    ///
    /// If either surface fails `Surface::validate`, or if the two cannot be
    /// diffed into a session. Those are fixture bugs, not runtime conditions,
    /// so they fail loudly at construction rather than becoming an error a test
    /// might mistake for the one it is checking — or, worse, a confusing
    /// assertion failure three layers up in the projection.
    pub fn build(self) -> FakeEngine {
        self.current.validate().expect("fixture current surface must be a valid surface");
        if let Some(approved) = &self.approved {
            approved.validate().expect("fixture approved surface must be a valid surface");
        }
        let session = derive(&self.repository_id, self.approved.as_ref(), &self.current, None)
            .expect("fake fixture surfaces must derive a session");
        FakeEngine {
            state: Mutex::new(FakeState {
                policy_changed: false,
                identity: RepositoryIdentity {
                    id: self.repository_id,
                    display_name: self.display_name,
                },
                current: self.current,
                session,
                notes: self.notes,
                presets: self.presets,
                label_editing: self.label_editing,
                staged_rescan: None,
                block: None,
                next_sign_failure: None,
                next_note_write_stale: false,
                // A repository with a signed surface has had one approval, so
                // the next is a change at sequence 2. Starting both cases at 0
                // would make a fixture that offers a `change` claim sequence 1,
                // which no real repository can.
                sequence: u64::from(self.approved.is_some()),
                sign_calls: 0,
                last_sign_outcome: None,
                approved: self.approved,
            }),
        }
    }
}

// ---- the shipped fixtures -----------------------------------------------

/// `rust::pkg:core`
pub fn key_package() -> SymbolKey {
    key(&[(SymbolKind::Package, "core")])
}

/// `rust::pkg:core/mod:review`
pub fn key_module() -> SymbolKey {
    key(&[(SymbolKind::Package, "core"), (SymbolKind::Module, "review")])
}

/// `…/struct:Session` — a changed item, and the parent of three others.
pub fn key_struct() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Module, "review"),
        (SymbolKind::Struct, "Session"),
    ])
}

/// `…/struct:Session/field:revision` — unchanged context.
pub fn key_field_revision() -> SymbolKey {
    key_struct().child(SymbolKind::Field, "revision", None)
}

/// `…/struct:Session/field:legacy` — removed.
pub fn key_field_legacy() -> SymbolKey {
    key_struct().child(SymbolKind::Field, "legacy", None)
}

/// `…/struct:Session/field:policy_digest` — added; sibling of `signer_hint`.
pub fn key_field_policy_digest() -> SymbolKey {
    key_struct().child(SymbolKind::Field, "policy_digest", None)
}

/// `…/struct:Session/field:signer_hint` — added; sibling of `policy_digest`.
pub fn key_field_signer_hint() -> SymbolKey {
    key_struct().child(SymbolKind::Field, "signer_hint", None)
}

/// `…/enum:Decision` — unchanged context.
pub fn key_enum() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Module, "review"),
        (SymbolKind::Enum, "Decision"),
    ])
}

/// `…/enum:Decision/variant:Pending` — unchanged context.
pub fn key_variant_pending() -> SymbolKey {
    key_enum().child(SymbolKind::EnumVariant, "Pending", None)
}

/// `…/enum:Decision/variant:Deferred` — added.
pub fn key_variant_deferred() -> SymbolKey {
    key_enum().child(SymbolKind::EnumVariant, "Deferred", None)
}

/// `…/trait:Signer` — unchanged context.
pub fn key_trait() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Module, "review"),
        (SymbolKind::Trait, "Signer"),
    ])
}

/// `…/trait:Signer/method:sign` — a changed item.
pub fn key_method() -> SymbolKey {
    key_trait().child(SymbolKind::Method, "sign", None)
}

/// `…/trait:Signer/method:sign/param:message` — unchanged context.
pub fn key_parameter() -> SymbolKey {
    key_method().child(SymbolKind::Parameter, "message", None)
}

/// `…/fn:refresh` — added, and type-references `struct:Session`.
pub fn key_function() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Module, "review"),
        (SymbolKind::Function, "refresh"),
    ])
}

/// The symbols both surfaces share unchanged.
fn common_nodes() -> Vec<CanonicalNode> {
    vec![
        node(&key_package(), SymbolKind::Package),
        node(&key_module(), SymbolKind::Module),
        node(&key_field_revision(), SymbolKind::Field),
        node(&key_enum(), SymbolKind::Enum),
        node(&key_variant_pending(), SymbolKind::EnumVariant),
        node(&key_trait(), SymbolKind::Trait),
        node(&key_parameter(), SymbolKind::Parameter),
    ]
}

/// The signed surface of [`FakeEngine::change_repository`].
pub fn approved_surface() -> Surface {
    let mut nodes = common_nodes();
    nodes.push(CanonicalNode {
        summary: Some("The reviewer's session, as first approved.".to_string()),
        ..node(&key_struct(), SymbolKind::Struct)
    });
    nodes.push(node(&key_field_legacy(), SymbolKind::Field));
    nodes.push(CanonicalNode {
        shape: Shape {
            form: ShapeForm::Callable,
            return_type: Some("Signature".to_string()),
            ..Shape::default()
        },
        ..node(&key_method(), SymbolKind::Method)
    });
    surface(nodes)
}

/// The current surface of [`FakeEngine::change_repository`].
pub fn changed_surface() -> Surface {
    let mut nodes = common_nodes();
    // Changed: the summary moved.
    nodes.push(CanonicalNode {
        summary: Some("The reviewer's session, rewritten.".to_string()),
        ..node(&key_struct(), SymbolKind::Struct)
    });
    // Changed: the return type moved.
    nodes.push(CanonicalNode {
        shape: Shape {
            form: ShapeForm::Callable,
            return_type: Some("Result<Signature>".to_string()),
            ..Shape::default()
        },
        ..node(&key_method(), SymbolKind::Method)
    });
    // Added: two siblings under the changed struct, plus a variant.
    nodes.push(node(&key_field_policy_digest(), SymbolKind::Field));
    nodes.push(node(&key_field_signer_hint(), SymbolKind::Field));
    nodes.push(node(&key_variant_deferred(), SymbolKind::EnumVariant));
    // Added: a function whose return type references the changed struct, so a
    // test can prove a type reference carries no decision either.
    nodes.push(CanonicalNode {
        shape: Shape {
            form: ShapeForm::Callable,
            return_type: Some("Session".to_string()),
            ..Shape::default()
        },
        resolved_type_references: vec![type_reference(
            TypeRefRole::ReturnType,
            "Session",
            &key_struct(),
        )],
        ..node(&key_function(), SymbolKind::Function)
    });
    // `key_field_legacy` is absent: removed.
    surface(nodes)
}

/// The current surface of [`FakeEngine::baseline_repository`].
pub fn baseline_surface() -> Surface {
    changed_surface()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The item id of the changed struct, which has a parent, children,
    /// siblings, and an incoming type reference among the other items.
    fn struct_item(engine: &FakeEngine) -> String {
        engine.item_id_for(&key_struct()).expect("the struct is a review item")
    }

    #[test]
    fn the_change_fixture_covers_every_operation_and_the_kinds_that_matter() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().unwrap();

        let ops: BTreeSet<_> = snapshot.session.items.iter().map(|i| i.operation).collect();
        assert_eq!(ops.len(), 3, "expected added, removed, and changed: {ops:?}");

        // Every kind the brief names is present in the current or signed surface.
        let kinds: BTreeSet<SymbolKind> = snapshot
            .current
            .nodes
            .iter()
            .chain(snapshot.approved.as_ref().unwrap().nodes.iter())
            .map(|n| n.kind)
            .collect();
        for required in [
            SymbolKind::Package,
            SymbolKind::Module,
            SymbolKind::Struct,
            SymbolKind::Enum,
            SymbolKind::Trait,
            SymbolKind::Function,
            SymbolKind::Method,
            SymbolKind::Field,
            SymbolKind::EnumVariant,
            SymbolKind::Parameter,
        ] {
            assert!(kinds.contains(&required), "fixture is missing {required:?}");
        }

        // Items carry distinct, realistic digests, so the API layer's
        // item_digest check has something real to compare.
        let digests: BTreeSet<&str> =
            snapshot.session.items.iter().map(|i| i.digest.as_str()).collect();
        assert_eq!(digests.len(), snapshot.session.items.len());
        assert!(digests.iter().all(|d| d.len() == 64 && d.chars().all(|c| c.is_ascii_hexdigit())));
    }

    #[test]
    fn revision_starts_at_one_and_increments_on_every_mutation() {
        let engine = FakeEngine::change_repository();
        assert_eq!(engine.revision(), 1);

        let item = struct_item(&engine);
        let snapshot = engine.approve(&item, 1).unwrap();
        assert_eq!(snapshot.session.revision, 2);
        assert_eq!(engine.revision(), 2);

        engine.request_feedback(&item, "Say why.", 2).unwrap();
        assert_eq!(engine.revision(), 3);

        engine.clear_feedback(&item, 3).unwrap();
        assert_eq!(engine.revision(), 4);

        engine.approve(&item, 4).unwrap();
        assert_eq!(engine.revision(), 5);
        engine.unapprove(&item, 5).unwrap();
        assert_eq!(engine.revision(), 6);
    }

    #[test]
    fn a_stale_revision_is_refused_and_mutates_nothing() {
        let engine = FakeEngine::change_repository();
        let item = struct_item(&engine);
        engine.approve(&item, 1).unwrap();

        let before = engine.decisions();
        for attempt in [1, 3, 99] {
            let err = engine.approve(&item, attempt).unwrap_err();
            assert_eq!(err.code, ErrorCode::SessionStale);
            let err = engine.request_feedback(&item, "no", attempt).unwrap_err();
            assert_eq!(err.code, ErrorCode::SessionStale);
            let err = engine.clear_feedback(&item, attempt).unwrap_err();
            assert_eq!(err.code, ErrorCode::SessionStale);
        }
        assert_eq!(engine.revision(), 2, "a refused mutation moved the revision");
        assert_eq!(engine.decisions(), before, "a refused mutation changed a decision");
    }

    #[test]
    fn approving_one_item_leaves_every_other_decision_byte_identical() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().unwrap();

        // The item under test has, among the other items: a child, two
        // siblings of that child, and a symbol that type-references it.
        let target = struct_item(&engine);
        let child = engine.item_id_for(&key_field_policy_digest()).unwrap();
        let sibling = engine.item_id_for(&key_field_signer_hint()).unwrap();
        let referencing = engine.item_id_for(&key_function()).unwrap();
        assert!(snapshot
            .current
            .get(&key_function())
            .unwrap()
            .resolved_type_references
            .iter()
            .any(|r| r.target == TypeRefTarget::Resolved { symbol_key: key_struct() }));
        // The struct's own parent is unchanged context, so it is not an item —
        // approving must not turn it into one.
        assert!(engine.item_id_for(&key_module()).is_none());

        let before = engine.decisions();
        let nodes_before = snapshot.current.len();
        engine.approve(&target, engine.revision()).unwrap();
        engine.assert_only_changed(&before, &target);

        let after = engine.decisions();
        assert_eq!(after[&target], Decision::Approved);
        for peer in [&child, &sibling, &referencing] {
            assert_eq!(after[peer], Decision::Pending, "{peer} inherited a decision");
        }
        // Approving invented no rows and reviewed nothing new.
        let snapshot = engine.snapshot().unwrap();
        assert_eq!(snapshot.current.len(), nodes_before);
        assert!(engine.item_id_for(&key_module()).is_none());
    }

    #[test]
    fn unapprove_moves_exactly_one_approved_item_back_to_pending() {
        let engine = FakeEngine::change_repository();
        let target = struct_item(&engine);
        let peer = engine.item_id_for(&key_field_policy_digest()).unwrap();

        engine.approve(&target, engine.revision()).unwrap();
        engine.approve(&peer, engine.revision()).unwrap();

        let before = engine.decisions();
        let revision = engine.revision();
        engine.unapprove(&target, revision).unwrap();

        assert_eq!(engine.revision(), revision + 1);
        engine.assert_only_changed(&before, &target);
        assert_eq!(engine.decisions()[&target], Decision::Pending);
        assert_eq!(engine.decisions()[&peer], Decision::Approved);
    }

    #[test]
    fn unapproving_an_item_that_is_not_approved_is_refused() {
        let engine = FakeEngine::change_repository();
        let target = struct_item(&engine);

        // Pending.
        let before = engine.decisions();
        let err = engine.unapprove(&target, 1).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(engine.revision(), 1, "a refused unapprove moved the revision");
        assert_eq!(engine.decisions(), before);

        // Awaiting changes.
        engine.request_feedback(&target, "Explain this.", 1).unwrap();
        let before = engine.decisions();
        let revision = engine.revision();
        let err = engine.unapprove(&target, revision).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(engine.revision(), revision);
        assert_eq!(engine.decisions(), before);
    }

    #[test]
    fn unapprove_leaves_carried_feedback_alone() {
        // Carried feedback is context from a superseded item, never a decision.
        // Withdrawing an approval must not erase the concern that preceded it.
        let engine = FakeEngine::change_repository();
        let target = struct_item(&engine);
        engine.request_feedback(&target, "This name is wrong.", 1).unwrap();

        // Move the symbol so its digest changes: the feedback is carried, and
        // the new item is pending.
        let nodes: Vec<CanonicalNode> = changed_surface()
            .nodes
            .into_iter()
            .map(|n| {
                if n.key == key_struct() {
                    CanonicalNode { summary: Some("Renamed again.".into()), ..n }
                } else {
                    n
                }
            })
            .collect();
        engine.stage_rescan(surface(nodes), Some(approved_surface()));
        engine.rescan().unwrap();

        let carried = engine.item_id_for(&key_struct()).unwrap();
        let snapshot = engine.snapshot().unwrap();
        let item = snapshot.session.item(&carried).unwrap();
        assert_eq!(item.decision, Decision::Pending);
        assert_eq!(item.carried_feedback.len(), 1, "the concern was not carried");

        engine.approve(&carried, engine.revision()).unwrap();
        engine.unapprove(&carried, engine.revision()).unwrap();

        let after = engine.snapshot().unwrap();
        let item = after.session.item(&carried).unwrap();
        assert_eq!(item.decision, Decision::Pending);
        assert_eq!(item.carried_feedback.len(), 1, "unapprove erased carried feedback");
    }

    #[test]
    fn setting_labels_on_an_unknown_symbol_is_refused() {
        // A label on a key the surface does not contain would apply to nothing,
        // silently and forever.
        let engine = FakeEngine::change_repository();
        let absent = key(&[(SymbolKind::Package, "core"), (SymbolKind::Struct, "Nope")]);
        assert!(engine.snapshot().unwrap().current.get(&absent).is_none());

        let revision = engine.revision();
        let err = engine.set_labels(&absent, &["x".into()]).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(engine.revision(), revision, "a refused label edit moved the revision");
    }

    #[test]
    fn empty_label_values_clear_the_binding() {
        let engine = FakeEngine::change_repository();
        let target = key_struct();

        engine.set_labels(&target, &["b".into(), "a".into(), "  ".into()]).unwrap();
        let labelled = engine.snapshot().unwrap();
        // Normalized, sorted, and blanks dropped.
        assert_eq!(
            labelled.current.get(&target).unwrap().labels,
            vec!["a".to_string(), "b".to_string()]
        );

        engine.set_labels(&target, &[]).unwrap();
        let cleared = engine.snapshot().unwrap();
        assert!(
            cleared.current.get(&target).unwrap().labels.is_empty(),
            "an empty list stored an empty binding instead of clearing it"
        );
        // Clearing returns the node to its unlabelled canonical content, so the
        // item digest returns to what it was before the label was ever set.
        assert_eq!(
            engine.item_id_for(&target),
            FakeEngine::change_repository().item_id_for(&target)
        );
    }

    #[test]
    fn a_label_edit_kills_the_previous_session_revision() {
        let engine = FakeEngine::change_repository();
        let stale = engine.revision();
        engine.set_labels(&key_struct(), &["public-api".into()]).unwrap();
        assert!(engine.revision() > stale);

        // A client still holding the pre-edit revision is told to re-read.
        let item = engine.item_ids()[0].clone();
        let err = engine.approve(&item, stale).unwrap_err();
        assert_eq!(err.code, ErrorCode::SessionStale);
    }

    #[test]
    fn clearing_feedback_returns_an_item_to_pending_never_to_approved() {
        let engine = FakeEngine::change_repository();
        let item = struct_item(&engine);

        engine.approve(&item, engine.revision()).unwrap();
        engine.request_feedback(&item, "Explain this.", engine.revision()).unwrap();
        assert_eq!(engine.decisions()[&item], Decision::FeedbackRequested);

        let snapshot = engine.clear_feedback(&item, engine.revision()).unwrap();
        assert_eq!(engine.decisions()[&item], Decision::Pending);
        assert!(snapshot.session.item(&item).unwrap().feedback.is_none());
        assert!(!snapshot.session.readiness().ready);
    }

    #[test]
    fn a_note_conditional_write_refuses_a_stale_digest_and_keeps_the_body() {
        let key = key_struct();
        let engine = FakeEngine::change_repository();

        // Absent: no digest, empty body, and a repository-relative path.
        let empty = engine.note(&key).unwrap();
        assert!(!empty.exists);
        assert_eq!(empty.content_digest, None);
        assert_eq!(empty.body, "");
        assert!(empty.path.starts_with(".symbol-gate/notes/"));

        // Creating requires the caller to have seen no note.
        let created = engine.write_note(&key, "first\n", None).unwrap();
        assert!(created.exists);
        let digest = created.content_digest.clone().unwrap();

        // A second create is a stale write, not an overwrite.
        let err = engine.write_note(&key, "clobber\n", None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert_eq!(engine.note_body(&key).as_deref(), Some("first\n"));

        // The right digest succeeds and moves the digest.
        let updated = engine.write_note(&key, "second\n", Some(&digest)).unwrap();
        assert_ne!(updated.content_digest.as_deref(), Some(digest.as_str()));
        assert_eq!(updated.body, "second\n");

        // The old digest is now stale, and the refusal changes nothing.
        let err = engine.write_note(&key, "third\n", Some(&digest)).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert_eq!(engine.note_body(&key).as_deref(), Some("second\n"));

        // Naming a digest for a note that does not exist is stale too.
        let err = engine.write_note(&key_enum(), "x", Some(&digest)).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert!(engine.note_body(&key_enum()).is_none());
    }

    #[test]
    fn an_injected_note_failure_reports_note_stale_once() {
        let key = key_struct();
        let engine = FakeEngine::change_repository();
        engine.fail_next_note_write();

        let err = engine.write_note(&key, "body\n", None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert!(engine.note_body(&key).is_none());

        // The injection is one-shot.
        engine.write_note(&key, "body\n", None).unwrap();
        assert_eq!(engine.note_body(&key).as_deref(), Some("body\n"));
    }

    #[test]
    fn presets_round_trip_and_default_when_none_are_stored() {
        let engine = FakeEngine::empty_repository();
        assert_eq!(engine.presets().unwrap(), default_presets());

        let mine = vec![
            FeedbackPreset { id: "a".into(), text: "Name this better.".into() },
            FeedbackPreset { id: "b".into(), text: "Why does this exist?".into() },
        ];
        assert_eq!(engine.save_presets(&mine).unwrap(), mine);
        assert_eq!(engine.presets().unwrap(), mine);
    }

    #[test]
    fn a_malformed_stored_preset_value_is_an_error() {
        let engine = FakeEngine::builder().stored_presets(&b"{ not json"[..]).build();
        assert_eq!(engine.presets().unwrap_err().code, ErrorCode::Malformed);
        // And it is not quietly replaced by the defaults.
        assert!(engine.presets().is_err());
    }

    #[test]
    fn the_preset_cap_is_enforced_by_the_fake_too() {
        let engine = FakeEngine::empty_repository();
        let too_many: Vec<FeedbackPreset> = (0..1000)
            .map(|i| FeedbackPreset { id: format!("p{i}"), text: "x".into() })
            .collect();
        assert_eq!(engine.save_presets(&too_many).unwrap_err().code, ErrorCode::InvalidArgument);
        // The refusal stored nothing.
        assert_eq!(engine.presets().unwrap(), default_presets());
    }

    #[test]
    fn a_blocking_condition_stops_every_call_that_would_render_a_surface() {
        let engine = FakeEngine::change_repository();
        let item = struct_item(&engine);

        for (code, message) in [
            (ErrorCode::ExtractionFailed, "the extractor exited 1"),
            (ErrorCode::CoverageUncovered, "src/lib.rs is claimed by no extractor"),
            (ErrorCode::ApprovalEvidenceInvalid, "the stored statement does not parse"),
            (ErrorCode::TrustedKeyMissing, "no trusted key was supplied"),
        ] {
            engine.block_with(code, message);
            assert_eq!(engine.snapshot().unwrap_err().code, code);
            assert_eq!(engine.rescan().unwrap_err().code, code);
            assert_eq!(engine.approve(&item, engine.revision()).unwrap_err().code, code);
            assert_eq!(sign_round_trip(&engine, true).unwrap_err().code, code);
        }
        engine.clear_block();
        engine.snapshot().unwrap();
    }

    #[test]
    fn a_staged_rescan_replaces_the_item_set() {
        let engine = FakeEngine::change_repository();
        let before = engine.item_ids();
        assert_eq!(engine.revision(), 1);

        // Drop the added function; the item that covered it must disappear.
        let nodes: Vec<CanonicalNode> = changed_surface()
            .nodes
            .into_iter()
            .filter(|n| n.key != key_function())
            .collect();
        engine.stage_rescan(surface(nodes), Some(approved_surface()));

        let after = engine.rescan().unwrap();
        assert_eq!(after.session.revision, 2, "a rescan starts a new revision line");
        assert_ne!(engine.item_ids(), before);
        assert!(engine.item_id_for(&key_function()).is_none());
    }

    #[test]
    fn signing_a_session_the_rescan_moved_is_refused_and_keeps_every_decision() {
        let engine = FakeEngine::change_repository();
        engine.approve_all().unwrap();
        let decided = engine.decisions();
        assert!(decided.values().all(|d| *d == Decision::Approved));

        // The source moved under the reviewer.
        let mut nodes = changed_surface().nodes;
        nodes.push(node(
            &key_module().child(SymbolKind::Function, "surprise", None),
            SymbolKind::Function,
        ));
        engine.stage_rescan(surface(nodes), Some(approved_surface()));

        let err = sign_round_trip(&engine, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotReadyToSign);
        assert!(engine.last_sign_outcome().is_none());
        // The previously approved items kept their decisions; only the new one
        // is pending.
        let after = engine.decisions();
        for (id, decision) in &decided {
            assert_eq!(after.get(id), Some(decision), "{id} lost its decision");
        }
    }

    /// A deterministic Nostr key, so the suite needs no external tool and no
    /// randomness.
    fn test_key() -> k256::schnorr::SigningKey {
        let mut bytes = [7u8; 32];
        bytes[0] = 0x01;
        k256::schnorr::SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    /// Sign one statement the way a NIP-07 extension would.
    fn sign_statement(engine: &FakeEngine, content: &str) -> SignedEvent {
        let key = test_key();
        let pubkey = hex::encode(key.verifying_key().to_bytes());
        let unsigned = symbol_gate_core::nostr::UnsignedEvent::approval(
            &engine.lock().identity.id,
            content,
            FAKE_CREATED_AT,
        );
        let id = unsigned.id_for(&pubkey);
        let sig = key.sign_raw(&hex::decode(&id).unwrap(), &[0u8; 32]).unwrap();
        SignedEvent {
            id,
            pubkey,
            kind: unsigned.kind,
            created_at: unsigned.created_at,
            tags: unsigned.tags,
            content: content.to_string(),
            sig: hex::encode(sig.to_bytes()),
        }
    }

    /// Do the browser's whole half of signing: compose the statement, sign it,
    /// and post it.
    ///
    /// The signature is real. What is fake is only where the material comes
    /// from — this reads it out of the engine rather than off a rendered page,
    /// which is the one thing a test cannot do for itself.
    fn sign_round_trip(engine: &FakeEngine, allow_baseline: bool) -> Result<EngineSignOutcome> {
        let content = engine.statement_to_sign();
        let event = sign_statement(engine, &content);
        engine.sign(&event, allow_baseline, false)
    }

    #[test]
    fn a_cancelled_signer_leaves_every_decision_untouched() {
        let engine = FakeEngine::change_repository();
        engine.approve_all().unwrap();
        let before = engine.decisions();

        engine.fail_next_sign(ErrorCode::SignerFailed, "the signer was cancelled");
        let err = sign_round_trip(&engine, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert_eq!(engine.decisions(), before);
        assert!(engine.last_sign_outcome().is_none());
        assert_eq!(engine.sign_calls(), 1);

        // The injection is one-shot: the retry signs.
        let outcome = sign_round_trip(&engine, false).unwrap();
        // A change repository has a signed baseline behind it, so this is #2.
        assert_eq!(outcome.sequence, 2);
        assert_eq!(outcome.signer_pubkey.len(), 64, "the signing key identifies itself");
        assert_eq!(engine.sign_calls(), 2);
        // The signed surface is now current, so there is nothing left to review,
        // and the revision moved past everything a client was holding.
        let after = engine.snapshot().unwrap();
        assert!(after.session.items.is_empty());
        assert_eq!(after.approved.as_ref(), Some(&after.current));
        assert!(after.session.revision > before.len() as u64);
    }

    #[test]
    fn signing_a_pending_session_is_refused() {
        let engine = FakeEngine::change_repository();
        let err = sign_round_trip(&engine, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotReadyToSign);
    }

    #[test]
    fn a_baseline_refuses_to_sign_without_explicit_consent() {
        let engine = FakeEngine::baseline_repository();
        assert!(engine.snapshot().unwrap().approved.is_none());
        engine.approve_all().unwrap();

        assert_eq!(sign_round_trip(&engine, false).unwrap_err().code, ErrorCode::NoBaseline);
        assert_eq!(sign_round_trip(&engine, true).unwrap().sequence, 1);
    }

    #[test]
    fn an_empty_repository_has_no_review_work() {
        let engine = FakeEngine::empty_repository();
        let snapshot = engine.snapshot().unwrap();
        assert!(snapshot.session.items.is_empty());
        assert!(snapshot.current.is_empty());
        assert!(snapshot.approved.is_none());
        assert!(snapshot.session.readiness().ready);
    }

    #[test]
    fn setting_labels_reopens_exactly_the_labelled_symbol() {
        let engine = FakeEngine::change_repository();
        assert!(engine.label_editing_supported());
        let method = engine.item_id_for(&key_method()).unwrap();
        engine.approve(&method, engine.revision()).unwrap();

        let target = key_struct();
        let before = struct_item(&engine);
        let snapshot = engine.set_labels(&target, &["public-api".into()]).unwrap();

        // The labelled symbol's digest moved, so its item is a different one.
        let after = engine.item_id_for(&target).unwrap();
        assert_ne!(after, before);
        assert_eq!(snapshot.session.item(&after).unwrap().decision, Decision::Pending);
        // Every other decision carried over on a byte-identical digest.
        assert_eq!(snapshot.session.item(&method).unwrap().decision, Decision::Approved);
        assert_eq!(snapshot.current.get(&target).unwrap().labels, vec!["public-api".to_string()]);
    }

    #[test]
    fn label_editing_can_be_switched_off() {
        let engine = FakeEngine::builder()
            .approved(approved_surface())
            .current(changed_surface())
            .label_editing(false)
            .build();
        assert!(!engine.label_editing_supported());
        let err = engine.set_labels(&key_struct(), &["x".into()]).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn an_unknown_item_is_reported_as_such_without_mutating() {
        let engine = FakeEngine::change_repository();
        let before = engine.decisions();
        let err = engine.approve("item-nope", 1).unwrap_err();
        assert_eq!(err.code, ErrorCode::ItemNotFound);
        assert_eq!(engine.revision(), 1);
        assert_eq!(engine.decisions(), before);
    }

    #[test]
    fn a_missing_summary_blocks_approval_of_exactly_that_item() {
        // Baseline grandfathering only applies with no signed surface, so this
        // fixture keeps one.
        let mut nodes = changed_surface().nodes;
        for candidate in &mut nodes {
            if candidate.key == key_function() {
                candidate.summary = None;
            }
        }
        // A function is not context-bearing, so drop the summary from a struct
        // instead, which is.
        let nodes: Vec<CanonicalNode> = nodes
            .into_iter()
            .map(|n| if n.key == key_struct() { CanonicalNode { summary: None, ..n } } else { n })
            .collect();
        let engine = FakeEngine::builder()
            .approved(approved_surface())
            .current(surface(nodes))
            .build();

        let item = struct_item(&engine);
        let err = engine.approve(&item, 1).unwrap_err();
        assert_eq!(err.code, ErrorCode::SummaryMissing);
        assert_eq!(engine.revision(), 1);

        // Every other item is still approvable.
        let other = engine.item_id_for(&key_field_policy_digest()).unwrap();
        engine.approve(&other, 1).unwrap();
    }

    #[test]
    fn identical_builder_invocations_produce_identical_snapshots() {
        let one = FakeEngine::change_repository().snapshot().unwrap();
        let two = FakeEngine::change_repository().snapshot().unwrap();
        assert_eq!(one.session, two.session);
        assert_eq!(one.current, two.current);
        assert_eq!(one.approved, two.approved);

        // And after the same sequence of mutations.
        let a = FakeEngine::change_repository();
        let b = FakeEngine::change_repository();
        for engine in [&a, &b] {
            let item = struct_item(engine);
            engine.approve(&item, 1).unwrap();
            engine.request_feedback(&engine.item_ids()[0], "Explain.", 2).unwrap();
            engine.write_note(&key_enum(), "why\n", None).unwrap();
        }
        assert_eq!(a.snapshot().unwrap().session, b.snapshot().unwrap().session);
        assert_eq!(a.note_digest(&key_enum()), b.note_digest(&key_enum()));
        assert_eq!(a.decisions(), b.decisions());
    }

    #[test]
    fn identity_is_a_name_never_a_path() {
        let engine = FakeEngine::builder().repository("sg-1234", "widgets").build();
        let identity = engine.identity().unwrap();
        assert_eq!(identity.id, "sg-1234");
        assert_eq!(identity.display_name, "widgets");
        assert!(!identity.display_name.contains('/'));
    }
}

//! The versioned review protocol types.
//!
//! Owned by worker W-WIRE. This file is the Rust half of `docs/REVIEW-API.md`;
//! `frontend/src/api/types.ts` is the TypeScript half. They are written together
//! and must stay byte-compatible.
//!
//! Enumerations that `symbol_gate_core` already serializes to the documented
//! wire strings are re-exported rather than redefined: a second copy of
//! `SymbolKind` would drift silently the first time the core gained a variant.
//! The golden-JSON tests below are the drift alarm for everything defined here.
//!
//! Nothing in this module reads the filesystem, runs a process, or touches a
//! `Workspace`; it converts already-loaded core values into browser-facing
//! shapes.

use serde::{Deserialize, Serialize};

use symbol_gate_core::approval::ApprovalKind;
use symbol_gate_core::error::{Error, ErrorDetail};
use symbol_gate_core::policy::ReviewablePolicy;
use symbol_gate_core::review::{ReviewItem, SigningReadiness};
use symbol_gate_core::symbol::{CanonicalNode, Origin};

use symbol_gate_core::symbol::DocLink;
use crate::engine::{
    EngineNote, EngineSignOutcome, FeedbackPreset, RepositoryIdentity, SignedEvent, UnsignedEvent,
};
use crate::{API_VERSION, SCHEMA_VERSION};

pub use symbol_gate_core::diff::DiffOp;
pub use symbol_gate_core::error::ErrorCode;
pub use symbol_gate_core::review::{Completeness, Decision};
pub use symbol_gate_core::symbol::{
    ShapeForm, SymbolKey, SymbolKind, TypeRefRole, TypeRefTarget, Visibility,
};

/// Longest message, in characters, that may reach the browser.
///
/// A signer transcript or an I/O error can be arbitrarily long; the contract
/// allows exactly one sanitized line, so the bound is part of the redaction.
pub const MAX_MESSAGE_CHARS: usize = 200;

/// What an absolute filesystem path is replaced with before it leaves the process.
pub const REDACTED_PATH: &str = "<path>";

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A language-neutral description of what a declaration declares.
///
/// Distinct from `symbol_gate_core::symbol::Shape` because the wire contract
/// makes `modifiers` and `bounds` always-present arrays, while the canonical
/// form omits them when empty so an empty list cannot alter a digest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// The normalized declaration role.
    pub form: ShapeForm,
    /// Normalized declared type text, absent when the declaration has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_type: Option<String>,
    /// Normalized return type text, absent when the declaration has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_type: Option<String>,
    /// Normalized enum variant payload text, absent when the declaration has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// Normalized default value text, absent when the declaration has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    /// Sorted declaration modifiers.
    #[serde(default)]
    pub modifiers: Vec<String>,
    /// Sorted declared bounds, supertraits, or extends clauses.
    pub bounds: Vec<String>,
}

impl Shape {
    /// Project a canonical shape onto the wire.
    pub fn from_core(shape: &symbol_gate_core::symbol::Shape) -> Shape {
        Shape {
            form: shape.form,
            declared_type: shape.declared_type.clone(),
            return_type: shape.return_type.clone(),
            payload: shape.payload.clone(),
            default_value: shape.default_value.clone(),
            modifiers: shape.modifiers.clone(),
            bounds: shape.bounds.clone(),
        }
    }
}

/// One type occurrence from a declaration's shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeReference {
    /// Where in the declaration the occurrence appeared.
    pub role: TypeRefRole,
    /// Deterministic displayed text of the occurrence.
    pub text: String,
    /// What the occurrence resolves to. Only `resolved` is navigable.
    pub target: TypeRefTarget,
}

impl TypeReference {
    /// Project a canonical type reference onto the wire.
    pub fn from_core(reference: &symbol_gate_core::symbol::TypeReference) -> TypeReference {
        TypeReference {
            role: reference.role,
            text: reference.text.clone(),
            target: reference.target.clone(),
        }
    }
}

/// Whether a projected row is a current symbol or one the change removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    /// The symbol exists in the current surface.
    Current,
    /// The symbol exists only in the approved surface, shown in its former place.
    Removed,
}

/// One declaration shown inline on the row of the declaration that owns it.
///
/// A parameter is not something a reviewer approves: it is part of the
/// signature of the callable that declares it, so a changed parameter reopens
/// the *callable*. An enum's variants are part of the shape of the enum the
/// same way. Both stay in the signed surface byte-for-byte and both are shown
/// to the reviewer — on the declaration whose meaning they are part of, and
/// never as a unit of review work of their own.
///
/// A member therefore carries no `item_id`, no `reviewable`, and no decision.
/// Everything the reviewer decides about it, they decide on the owning row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberView {
    /// The member's own canonical identity, unchanged by being shown inline.
    pub key: SymbolKey,
    /// Declared name as written in source.
    pub name: String,
    /// Declaration role: `parameter` or `enum_variant`.
    pub kind: SymbolKind,
    /// Normalized declaration shape: `declared_type` for a parameter,
    /// `payload` for a variant.
    pub shape: Shape,
    /// Source-owned one-line summary, `null` when source supplies none.
    pub summary: Option<String>,
    /// Sorted type occurrences from this declaration.
    pub type_references: Vec<TypeReference>,
    /// Whether the member comes from the current or the approved surface.
    pub presence: Presence,
    /// Whether this member moved in the current diff.
    pub changed: bool,
}

/// One row of the deterministic projection.
///
/// The frontend never invents rows: every visible line of the tree is one of
/// these, sent by the server in canonical pre-order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    /// Canonical identity of the symbol.
    pub key: SymbolKey,
    /// Actual parent identity, `null` for a root row.
    pub parent_key: Option<SymbolKey>,
    /// Declared name as written in source.
    pub name: String,
    /// Declaration role.
    pub kind: SymbolKind,
    /// Normalized declared visibility.
    pub visibility: Visibility,
    /// Source-owned one-line summary, `null` when source supplies none.
    pub summary: Option<String>,
    /// Normalized declaration shape.
    pub shape: Shape,
    /// Sorted type occurrences from this declaration.
    pub type_references: Vec<TypeReference>,
    /// Signed labels attached to this exact symbol.
    pub labels: Vec<String>,
    /// Whether the declaration was produced by a repository-owned generator.
    pub generated: bool,
    /// Whether the row comes from the current or the approved surface.
    pub presence: Presence,
    /// Whether this row is one independently approvable unit of review work.
    pub reviewable: bool,
    /// The review item this row decides, `null` when the row is unchanged context.
    pub item_id: Option<String>,
    /// Whether another row in the same projection names this key as its parent.
    pub has_children: bool,
    /// The non-reviewable declarations shown inline on this row.
    ///
    /// A callable's parameters and an enum-like's variants, in declaration
    /// order — never alphabetical, because a signature's order is part of its
    /// meaning. Always an array and never absent, so a callable that declares
    /// no parameters stays distinguishable from a declaration that cannot have
    /// any.
    pub members: Vec<MemberView>,
    /// Source-owned prose beyond the one-line summary, `null` when there is none.
    ///
    /// Never rendered in a tree row: the row carries one line, and a paragraph
    /// there would bury the names the reviewer is scanning. The inspector shows
    /// it for the selected symbol.
    pub extended_documentation: Option<String>,
    /// Intra-doc links from the symbol's documentation.
    pub doc_links: Vec<DocLink>,
}

impl TreeNode {
    /// Project a canonical node into one tree row.
    ///
    /// `reviewable` is derived from `item_id` rather than passed separately: the
    /// contract requires `item_id !== null` exactly when the row is reviewable,
    /// and two independent arguments could disagree.
    pub fn from_node(
        node: &CanonicalNode,
        presence: Presence,
        item_id: Option<String>,
        has_children: bool,
        members: Vec<MemberView>,
    ) -> TreeNode {
        TreeNode {
            key: node.key.clone(),
            parent_key: node.parent_key.clone(),
            name: node.name.clone(),
            kind: node.kind,
            visibility: node.visibility,
            summary: node.summary.clone(),
            shape: Shape::from_core(&node.shape),
            type_references: node
                .resolved_type_references
                .iter()
                .map(TypeReference::from_core)
                .collect(),
            labels: node.labels.clone(),
            generated: matches!(node.origin, Origin::Generated { .. }),
            presence,
            reviewable: item_id.is_some(),
            item_id,
            has_children,
            members,
            extended_documentation: node.extended_documentation.clone(),
            doc_links: node.doc_links.clone(),
        }
    }
}

/// One canonical field that differs between the approved and current node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalChange {
    /// Canonical field name from `symbol_gate_core::diff::changed_fields`.
    pub field: String,
    /// Rendered one-line value on the approved side, `null` when absent there.
    pub before: Option<String>,
    /// Rendered one-line value on the current side, `null` when absent there.
    pub after: Option<String>,
}

/// Reviewer feedback as the browser sees it.
///
/// Carries the message alone: the item digest the core binds feedback to is
/// already the item's own `digest`, and repeating it invites the frontend to
/// treat feedback as an independent authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackView {
    /// Reviewer-supplied text, exactly as the core normalized it.
    pub message: String,
}

/// One unit of review work with its decision state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewItemView {
    /// Stable item id.
    pub id: String,
    /// The digest an approval binds to.
    pub digest: String,
    /// What happened to the symbol.
    pub operation: DiffOp,
    /// The canonical key under review.
    pub symbol_key: SymbolKey,
    /// The reviewer's decision.
    pub decision: Decision,
    /// Whether the item may be approved as it stands.
    pub approvable: bool,
    /// Whether the item carries everything approval requires.
    pub completeness: Completeness,
    /// Canonical fields that differ, empty for additions and removals.
    pub changes: Vec<CanonicalChange>,
    /// Unresolved reviewer feedback, `null` when there is none.
    pub feedback: Option<FeedbackView>,
    /// Feedback carried from a superseded item, context only, never a decision.
    pub carried_feedback: Vec<FeedbackView>,
    /// Repository-relative path of this symbol's Markdown note.
    pub note_path: String,
}

impl ReviewItemView {
    /// Project a core review item onto the wire.
    ///
    /// A positive projection: it names every field it copies, so a field the
    /// core adds later is absent from the view until someone decides it may be
    /// shown. A negative projection that deleted the unwanted fields would leak
    /// the next one by default. `ReviewItem::location` is the field this
    /// protects — the review surface shows no paths and no line numbers, and
    /// `review_item_view_never_leaks_the_source_location` pins that.
    pub fn from_item(item: &ReviewItem) -> ReviewItemView {
        ReviewItemView {
            id: item.id.clone(),
            digest: item.digest.clone(),
            operation: item.operation,
            symbol_key: item.symbol_key.clone(),
            decision: item.decision,
            approvable: item.completeness.is_approvable(),
            completeness: item.completeness.clone(),
            changes: render_changes(
                item.operation,
                item.before.as_ref(),
                item.after.as_ref(),
                &item.changed_fields,
            ),
            // Reviewer prose is not sanitized: it is the reviewer's own text
            // returning to the reviewer's own browser, and collapsing it would
            // destroy the paragraph structure the core deliberately preserves.
            feedback: item
                .feedback
                .as_ref()
                .map(|f| FeedbackView { message: f.message.clone() }),
            carried_feedback: item
                .carried_feedback
                .iter()
                .map(|f| FeedbackView { message: f.message.clone() })
                .collect(),
            note_path: item.note_path.clone(),
        }
    }
}

/// Why a session is or is not ready to sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readiness {
    /// Whether every current item is approved with no unresolved feedback.
    pub ready: bool,
    /// Ids of items still awaiting a decision.
    pub pending: Vec<String>,
    /// Ids of items with unresolved feedback.
    pub feedback_requested: Vec<String>,
    /// Ids of items that cannot be approved because a summary is missing.
    pub incomplete: Vec<String>,
    /// One concise sentence naming the blockers, `null` exactly when ready.
    pub blocking_reason: Option<String>,
}

impl Readiness {
    /// Project core readiness onto the wire, deriving the blocking sentence.
    pub fn from_core(readiness: &SigningReadiness) -> Readiness {
        Readiness {
            ready: readiness.ready,
            pending: readiness.pending.clone(),
            feedback_requested: readiness.feedback_requested.clone(),
            incomplete: readiness.incomplete.clone(),
            blocking_reason: blocking_reason(readiness),
        }
    }
}

/// One concise sentence naming what blocks signing, or `None` when ready.
fn blocking_reason(readiness: &SigningReadiness) -> Option<String> {
    if readiness.ready {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let pending = readiness.pending.len();
    if pending > 0 {
        parts.push(format!(
            "{pending} {} still pending",
            if pending == 1 { "item is" } else { "items are" }
        ));
    }
    let feedback = readiness.feedback_requested.len();
    if feedback > 0 {
        parts.push(format!(
            "{feedback} {} unresolved feedback",
            if feedback == 1 { "item has" } else { "items have" }
        ));
    }
    let incomplete = readiness.incomplete.len();
    if incomplete > 0 {
        parts.push(format!(
            "{incomplete} {} missing a required summary",
            if incomplete == 1 { "item is" } else { "items are" }
        ));
    }
    if parts.is_empty() {
        // `ready` is false with nothing named: say so rather than leave the
        // disabled button's tooltip empty and the refusal unexplained.
        return Some("this session is not ready to sign".to_string());
    }
    Some(parts.join("; "))
}

/// How a repository identifies itself to the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryView {
    /// The repository's stable identity from its policy.
    pub id: String,
    /// The repository root directory's file name. Never an absolute path.
    pub display_name: String,
}

impl RepositoryView {
    /// Project the engine's repository identity onto the wire.
    pub fn from_identity(identity: &RepositoryIdentity) -> RepositoryView {
        RepositoryView {
            id: identity.id.clone(),
            display_name: identity.display_name.clone(),
        }
    }
}

/// Whether signing this session would produce a baseline or accept a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// The first accepted surface for a repository.
    Baseline,
    /// An accepted change relative to a previous signed surface.
    Change,
}

impl From<ApprovalKind> for SessionMode {
    fn from(kind: ApprovalKind) -> SessionMode {
        match kind {
            ApprovalKind::Baseline => SessionMode::Baseline,
            ApprovalKind::Change => SessionMode::Change,
        }
    }
}

/// The complete review surface for one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionView {
    /// The repository under review.
    pub repository: RepositoryView,
    /// Whether signing would adopt a baseline or accept a change.
    pub mode: SessionMode,
    /// The session revision every mutation is checked against.
    pub revision: u64,
    /// Digest of the current canonical surface.
    pub surface_digest: String,
    /// The policy in force, and whether it moved since the last signature.
    pub policy: PolicyState,
    /// Why the session is or is not ready to sign.
    pub readiness: Readiness,
    /// The deterministic symbol tree, in pre-order.
    pub nodes: Vec<TreeNode>,
    /// One entry per unit of review work.
    pub items: Vec<ReviewItemView>,
}

/// The extraction policy in force, and whether it moved since the signature.
///
/// A signature binds the policy digest as well as the surface digest, and a
/// policy edit can be consequential while producing no symbol change at all.
/// A reviewer shown an empty diff must still be told the policy moved, so this
/// travels with every session rather than only with a non-empty item set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyState {
    /// Digest of the policy in force when the session was derived.
    pub digest: String,
    /// Whether the policy differs from the one the last signature bound.
    pub changed_since_signed: bool,
    /// Canonical policy field names that differ.
    ///
    /// Deliberately untyped: the vocabulary is the core's, and a name this
    /// build does not recognize is rendered as itself rather than dropped —
    /// the same rule as a review item's dotted `changed_fields`.
    pub changed_fields: Vec<String>,
    /// Which symbols this policy makes separately approvable, `null` when the
    /// document predates the field.
    ///
    /// Absent is not "everything is approvable": it is "this document does not
    /// say", and a client that is not told the rule must apply none of it.
    #[serde(default)]
    pub review: Option<ReviewPolicyState>,
}

/// Which symbols the signed policy makes separately approvable at all.
///
/// A row's `reviewable` says an item exists **now**; this says one ever
/// **could**. Nothing else on the wire separates the two, and they are not the
/// same kind of row: an unchanged public module is context worth showing, while
/// a symbol nobody can ever approve is noise in a review tree. Both arrive with
/// `reviewable: false` and no `item_id`.
///
/// Sent as the policy's own two rules rather than as a flag per row, because
/// the answer is a pure function of a row's `kind` and `visibility` and every
/// row already carries both. A boolean per node would repeat those two facts
/// forty thousand times to say something the client can derive.
///
/// The symbol stays in the surface either way. The surface is signed, so a
/// private symbol changing silently is precisely what the signature exists to
/// catch; this decides what gets a *row*, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPolicyState {
    /// Kinds that are extracted and signed but are never their own review item.
    pub excluded_kinds: Vec<SymbolKind>,
    /// Whether a symbol whose declared visibility is *known* private is excluded.
    ///
    /// Only known. A symbol whose visibility an extractor does not report stays
    /// reviewable — scip-typescript reports none for anything, so treating
    /// absence as private would silently stop reviewing an entire language.
    pub exclude_non_public: bool,
}

impl ReviewPolicyState {
    /// Project the core's review policy onto the wire.
    ///
    /// Destructured exhaustively on purpose: a rule added to
    /// [`ReviewablePolicy`] must break this build rather than reach the browser
    /// as a rule the client silently does not apply.
    pub fn from_core(policy: &ReviewablePolicy) -> ReviewPolicyState {
        let ReviewablePolicy { excluded_kinds, exclude_non_public } = policy;
        ReviewPolicyState {
            excluded_kinds: excluded_kinds.clone(),
            exclude_non_public: *exclude_non_public,
        }
    }
}

/// Why the webapp cannot show a tree at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockingView {
    /// A core `ErrorCode` wire string.
    pub code: String,
    /// One sanitized line explaining the condition.
    pub message: String,
    /// A runnable command that clears the condition, `null` when none applies.
    pub remedy: Option<String>,
}

/// The response to `GET /session`.
///
/// `blocked` is an application state, not a transport error: it is HTTP 200 and
/// is the one screen shown instead of a partial tree.
// `Ready` is far larger than `Blocked`, which clippy flags. Boxing it would buy
// nothing: a `SessionResponse` is built, serialized, and dropped within one
// request, never stored or moved repeatedly, so the indirection would only add
// an allocation to the one path that already carries the whole tree.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionResponse {
    /// A complete, reviewable session.
    Ready {
        /// Payload schema version.
        schema_version: u32,
        /// Protocol version.
        api_version: u32,
        /// The review surface.
        session: SessionView,
    },
    /// No reviewable session could be derived.
    Blocked {
        /// Payload schema version.
        schema_version: u32,
        /// Protocol version.
        api_version: u32,
        /// What blocks review.
        blocking: BlockingView,
    },
}

impl SessionResponse {
    /// A ready response carrying this build's versions.
    pub fn ready(session: SessionView) -> SessionResponse {
        SessionResponse::Ready {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            session,
        }
    }

    /// A blocked response carrying this build's versions.
    ///
    /// The message is sanitized here rather than at the call site so no route
    /// can forget: this is the one screen that renders a core failure verbatim.
    pub fn blocked(code: ErrorCode, message: &str, remedy: Option<String>) -> SessionResponse {
        SessionResponse::Blocked {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            blocking: BlockingView {
                code: code.as_str().to_string(),
                message: sanitize_message(message),
                remedy,
            },
        }
    }
}

/// Which surface a symbol lookup found the symbol in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolSource {
    /// Found in the current surface.
    Current,
    /// Found only in the approved surface.
    Approved,
}

/// One ancestor of a looked-up symbol, for the inspector's context line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AncestorView {
    /// The ancestor's canonical key.
    pub key: SymbolKey,
    /// The ancestor's declared name.
    pub name: String,
    /// The ancestor's declaration role.
    pub kind: SymbolKind,
}

/// The response to `GET /symbol`, which may describe a symbol outside the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolView {
    /// Canonical identity of the symbol.
    pub key: SymbolKey,
    /// Declared name as written in source.
    pub name: String,
    /// Declaration role.
    pub kind: SymbolKind,
    /// Normalized declared visibility.
    pub visibility: Visibility,
    /// Source-owned one-line summary, `null` when source supplies none.
    pub summary: Option<String>,
    /// Normalized declaration shape.
    pub shape: Shape,
    /// Sorted type occurrences from this declaration.
    pub type_references: Vec<TypeReference>,
    /// Signed labels attached to this exact symbol.
    pub labels: Vec<String>,
    /// Actual ancestors, nearest parent first.
    pub ancestors: Vec<AncestorView>,
    /// Which surface the symbol was found in.
    pub source: SymbolSource,
    /// Whether the symbol is a row in the current projection.
    pub in_projection: bool,
    /// The review item deciding this symbol, `null` when it is not reviewable.
    pub item_id: Option<String>,    /// Source-owned prose beyond the one-line summary.
    pub extended_documentation: Option<String>,
    /// Intra-doc links from the symbol's documentation.
    pub doc_links: Vec<DocLink>,

}

impl SymbolView {
    /// Project a canonical node into a symbol lookup result.
    pub fn from_node(
        node: &CanonicalNode,
        ancestors: Vec<AncestorView>,
        source: SymbolSource,
        in_projection: bool,
        item_id: Option<String>,
    ) -> SymbolView {
        SymbolView {
            key: node.key.clone(),
            name: node.name.clone(),
            kind: node.kind,
            visibility: node.visibility,
            summary: node.summary.clone(),
            shape: Shape::from_core(&node.shape),
            type_references: node
                .resolved_type_references
                .iter()
                .map(TypeReference::from_core)
                .collect(),
            labels: node.labels.clone(),
            extended_documentation: node.extended_documentation.clone(),
            doc_links: node.doc_links.clone(),
            ancestors,
            source,
            in_projection,
            item_id,
        }
    }
}

/// One symbol-owned Markdown note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteView {
    /// The exact canonical symbol key this note belongs to.
    pub symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Whether the file currently exists.
    pub exists: bool,
    /// SHA-256 of the file's exact bytes, `null` when the note does not exist.
    pub revision: Option<String>,
    /// Raw Markdown body with the front matter stripped.
    pub body: String,
}

impl NoteView {
    /// Project an engine note onto the wire.
    pub fn from_note(note: &EngineNote) -> NoteView {
        NoteView {
            symbol_key: note.symbol_key.clone(),
            path: note.path.clone(),
            exists: note.exists,
            revision: note.content_digest.clone(),
            body: note.body.clone(),
        }
    }
}

/// The authoritative replacement state every mutation returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationResult {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// The session revision after the mutation.
    pub revision: u64,
    /// The single row that changed, `null` when the whole projection was replaced.
    pub item: Option<ReviewItemView>,
    /// Whether the client must refetch `GET /session`.
    pub session_replaced: bool,
}

impl MutationResult {
    /// A mutation that changed exactly one item.
    pub fn item(revision: u64, item: ReviewItemView) -> MutationResult {
        MutationResult {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            revision,
            item: Some(item),
            session_replaced: false,
        }
    }

    /// A mutation that replaced the whole projection.
    pub fn replaced(revision: u64) -> MutationResult {
        MutationResult {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            revision,
            item: None,
            session_replaced: true,
        }
    }
}

/// The outcome of `POST /sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SignResult {
    /// The signer produced a signature and the approval advanced.
    Signed {
        /// Digest of the canonical surface that was signed.
        surface_digest: String,
        /// The approval sequence this signature advanced to.
        sequence: u64,
        /// The `npub` that signed.
        ///
        /// Public information, and the only key identity that reaches the
        /// browser. Never rendered as an identity claim: a valid signature
        /// proves possession of a key, not that a named person reviewed
        /// anything — which an `npub` invites in a way a fingerprint did not.
        signer_pubkey: String,
        /// The session revision after signing.
        revision: u64,
    },
    /// Readiness refused the attempt; nothing was signed.
    Blocked {
        /// Why the session is not ready.
        readiness: Readiness,
        /// One sanitized line naming the blocker.
        message: String,
    },
    /// The pre-sign rescan changed the item set; every decision survives.
    Stale {
        /// The session revision after the rescan.
        revision: u64,
        /// One sanitized line explaining that the work changed underfoot.
        message: String,
    },
    /// The signature verified, but its key is not trusted.
    ///
    /// Distinct from an invalid signature: the cryptography was fine and the
    /// key is the problem, and a reviewer who cannot tell those apart cannot
    /// tell "add this key" from "something is wrong".
    SignerUntrusted {
        /// One sanitized line naming the untrusted key.
        message: String,
    },
    /// The event did not verify, or was not the one this session issued.
    SignatureInvalid {
        /// One sanitized line. Never raw signer output and never a path.
        message: String,
    },
}

impl SignResult {
    /// A successful signing.
    pub fn signed(outcome: &EngineSignOutcome, revision: u64) -> SignResult {
        SignResult::Signed {
            surface_digest: outcome.surface_digest.clone(),
            sequence: outcome.sequence,
            // Not sanitized: a pubkey is 64 hex characters or an `npub`, both
            // produced by this process from a verified signature rather than
            // copied out of signer-supplied text.
            signer_pubkey: outcome.signer_pubkey.clone(),
            revision,
        }
    }

    /// A refusal on readiness grounds.
    pub fn blocked(readiness: Readiness, message: &str) -> SignResult {
        SignResult::Blocked { readiness, message: sanitize_message(message) }
    }

    /// A refusal because the pre-sign rescan moved the work.
    pub fn stale(revision: u64, message: &str) -> SignResult {
        SignResult::Stale { revision, message: sanitize_message(message) }
    }

    /// A signature that verified under a key nobody trusts.
    pub fn signer_untrusted(message: &str) -> SignResult {
        SignResult::SignerUntrusted { message: sanitize_message(message) }
    }

    /// A signature that did not verify, or an event this session never issued.
    pub fn signature_invalid(message: &str) -> SignResult {
        SignResult::SignatureInvalid { message: sanitize_message(message) }
    }
}

/// A Nostr event awaiting the reviewer's NIP-07 signature.
///
/// Handed to the page and passed to `window.nostr.signEvent()` **unmodified**.
/// The event id is the SHA-256 of the NIP-01 serialization of exactly these
/// values, so a field the page adds, drops, reorders, or re-serializes produces
/// a signature over something this process never issued — and `complete_sign`
/// refuses exactly that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedEventView {
    /// The Nostr event kind. Always 29999 for a Symbol Gate approval.
    ///
    /// The kind and the `["symbol-gate", "v1"]` tag together are what stop a
    /// note the reviewer signed for some other purpose from ever verifying as
    /// an approval.
    pub kind: u32,
    /// Seconds since the Unix epoch, chosen by this process.
    pub created_at: u64,
    /// Indexable tags: `[["d", <repository_id>], ["symbol-gate", "v1"]]`.
    pub tags: Vec<Vec<String>>,
    /// The canonical approval statement, verbatim.
    pub content: String,
}

impl UnsignedEventView {
    /// Project the engine's event onto the wire.
    ///
    /// A field-by-field copy, deliberately: the browser must receive precisely
    /// what the engine will later compare against.
    pub fn from_engine(event: &UnsignedEvent) -> UnsignedEventView {
        UnsignedEventView {
            kind: event.kind,
            created_at: event.created_at,
            tags: event.tags.clone(),
            content: event.content.clone(),
        }
    }
}

/// A signed Nostr event as a NIP-07 extension returned it.
///
/// Every field is caller-supplied and none of it is believed: the engine
/// recomputes the id, verifies the signature, checks the key against the
/// trusted set, and refuses an event this process did not issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEventView {
    /// Lowercase hex event id, recomputed rather than trusted.
    pub id: String,
    /// Lowercase hex x-only public key of the signer.
    pub pubkey: String,
    /// The Nostr event kind.
    pub kind: u32,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    /// Indexable tags.
    pub tags: Vec<Vec<String>>,
    /// The canonical approval statement.
    pub content: String,
    /// Lowercase hex BIP-340 Schnorr signature.
    pub sig: String,
}

impl SignedEventView {
    /// Convert the caller's event into the engine's form for verification.
    pub fn into_engine(self) -> SignedEvent {
        SignedEvent {
            id: self.id,
            pubkey: self.pubkey,
            kind: self.kind,
            created_at: self.created_at,
            tags: self.tags,
            content: self.content,
            sig: self.sig,
        }
    }
}

/// What `POST /sign/prepare` produced.
///
/// Signing is two round trips because the signature is made in the browser by
/// the reviewer's NIP-07 extension. This is the first: it states what must be
/// signed, and signs nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrepareResult {
    /// The session is ready and this is the exact event to sign.
    Ready {
        /// The event to hand `window.nostr.signEvent()` unmodified.
        unsigned_event: UnsignedEventView,
        /// The session revision the event was built from.
        session_revision: u64,
    },
    /// Readiness or a missing confirmation refused the attempt.
    Blocked {
        /// Why the session is not ready.
        readiness: Readiness,
        /// One sanitized line naming the blocker.
        message: String,
    },
    /// The pre-sign rescan changed the work; every decision survives.
    Stale {
        /// The session revision after the rescan.
        revision: u64,
        /// One sanitized line explaining that the work changed underfoot.
        message: String,
    },
}

impl PrepareResult {
    /// An event ready for the reviewer's extension.
    pub fn ready(unsigned_event: UnsignedEventView, session_revision: u64) -> PrepareResult {
        PrepareResult::Ready { unsigned_event, session_revision }
    }

    /// A refusal on readiness or a missing confirmation.
    pub fn blocked(readiness: Readiness, message: &str) -> PrepareResult {
        PrepareResult::Blocked { readiness, message: sanitize_message(message) }
    }

    /// A refusal because the pre-sign rescan moved the work.
    pub fn stale(revision: u64, message: &str) -> PrepareResult {
        PrepareResult::Stale { revision, message: sanitize_message(message) }
    }
}

/// The body of `POST /sign/complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignCompleteRequest {
    /// The session revision the reviewer believes is current.
    pub session_revision: u64,
    /// The signed event exactly as the extension returned it.
    pub event: SignedEventView,
}

/// One reusable feedback message the reviewer saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    /// Stable identity of this preset within the reviewer's set.
    pub id: String,
    /// The message text inserted into the composer.
    pub text: String,
}

impl Preset {
    /// Project a user-local preset onto the wire.
    pub fn from_core(preset: &FeedbackPreset) -> Preset {
        Preset { id: preset.id.clone(), text: preset.text.clone() }
    }

    /// Convert a wire preset back into the engine's form.
    pub fn into_core(self) -> FeedbackPreset {
        FeedbackPreset { id: self.id, text: self.text }
    }
}

/// The response to `GET /presets` and `POST /presets/save`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetsResponse {
    /// The reviewer's complete preset set, in saved order.
    pub presets: Vec<Preset>,
}

impl PresetsResponse {
    /// Project a set of user-local presets onto the wire.
    pub fn from_core(presets: &[FeedbackPreset]) -> PresetsResponse {
        PresetsResponse { presets: presets.iter().map(Preset::from_core).collect() }
    }
}

// ---------------------------------------------------------------------------
// Error envelope
// ---------------------------------------------------------------------------

/// What one structured error detail identifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailKind {
    /// A canonical symbol key.
    Symbol,
    /// A review item id.
    Item,
    /// A repository-relative source path.
    File,
    /// Free-form supplementary context.
    Note,
    /// A configured extractor id.
    ///
    /// `docs/REVIEW-API.md` omits this kind, but `ErrorDetail::Extractor`
    /// exists and dropping it would hide which extractor failed.
    Extractor,
}

/// One structured identifier the frontend can act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireErrorDetail {
    /// What the value identifies.
    pub kind: DetailKind,
    /// The identifier itself, sanitized.
    pub value: String,
}

impl WireErrorDetail {
    /// Project one core error detail onto the wire.
    pub fn from_core(detail: &ErrorDetail) -> WireErrorDetail {
        let (kind, value) = match detail {
            ErrorDetail::File(value) => (DetailKind::File, value),
            ErrorDetail::Symbol(value) => (DetailKind::Symbol, value),
            ErrorDetail::Item(value) => (DetailKind::Item, value),
            ErrorDetail::Extractor(value) => (DetailKind::Extractor, value),
            ErrorDetail::Note(value) => (DetailKind::Note, value),
        };
        // `Error::io` builds a `File` detail from an absolute path, so details
        // are redacted on exactly the same terms as messages.
        WireErrorDetail { kind, value: sanitize_message(value) }
    }
}

/// The body of a failing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireError {
    /// A core or web-layer error code wire string.
    pub code: String,
    /// One sanitized line. Never a path, never signer output, never key material.
    pub message: String,
    /// Structured identifiers implicated in the failure.
    pub details: Vec<WireErrorDetail>,
}

/// The complete error envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// What failed.
    pub error: WireError,
}

impl ErrorResponse {
    /// Project a core error into an HTTP status and an envelope.
    pub fn from_core(error: &Error) -> (u16, ErrorResponse) {
        let response = ErrorResponse {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            error: WireError {
                code: error.code.as_str().to_string(),
                message: sanitize_message(&error.message),
                details: error.details.iter().map(WireErrorDetail::from_core).collect(),
            },
        };
        (http_status_for(error.code), response)
    }

    /// Build an envelope for a web-layer failure.
    pub fn from_web(code: WebErrorCode, message: &str) -> (u16, ErrorResponse) {
        let response = ErrorResponse {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            error: WireError {
                code: code.wire_name().to_string(),
                message: sanitize_message(message),
                details: Vec::new(),
            },
        };
        (code.http_status(), response)
    }
}

/// Failures the web layer classifies itself, before the core is ever reached.
///
/// `session_stale` and `note_stale` are absent *from this enum only*; they are
/// still first-class wire codes, emitted through [`ErrorResponse::from_core`]
/// from `ErrorCode::SessionStale` and `ErrorCode::NoteStale`, and they are in
/// the TypeScript `WireErrorCode` union the client branches on. They are kept
/// out of here because staleness is the core's finding: a web-layer copy would
/// let a route declare a write stale that the core never refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebErrorCode {
    /// `X-Symbol-Gate-Api` is not the version this build speaks.
    IncompatibleVersion,
    /// Malformed JSON, missing field, or wrong method.
    BadRequest,
    /// Unknown route, or unknown symbol key.
    NotFound,
    /// Request body over the limit.
    PayloadTooLarge,
    /// Unexpected failure.
    Internal,
}

impl WebErrorCode {
    /// The stable snake_case wire string for this code.
    pub fn wire_name(self) -> &'static str {
        match self {
            WebErrorCode::IncompatibleVersion => "incompatible_version",
            WebErrorCode::BadRequest => "bad_request",
            WebErrorCode::NotFound => "not_found",
            WebErrorCode::PayloadTooLarge => "payload_too_large",
            WebErrorCode::Internal => "internal",
        }
    }

    /// The HTTP status this code is returned with.
    pub fn http_status(self) -> u16 {
        match self {
            WebErrorCode::IncompatibleVersion => 400,
            WebErrorCode::BadRequest => 400,
            WebErrorCode::NotFound => 404,
            WebErrorCode::PayloadTooLarge => 413,
            WebErrorCode::Internal => 500,
        }
    }

    /// Every web-layer code, in stable order.
    pub fn all() -> &'static [WebErrorCode] {
        use WebErrorCode::*;
        &[IncompatibleVersion, BadRequest, NotFound, PayloadTooLarge, Internal]
    }
}

/// The HTTP status a core error code is returned with.
///
/// Exhaustive on purpose: a new core variant must not silently inherit a status.
pub fn http_status_for(code: ErrorCode) -> u16 {
    use ErrorCode::*;
    match code {
        // The request itself was wrong.
        InvalidArgument | Malformed => 400,

        // No such item in the current session.
        ItemNotFound => 404,

        // The client's view is out of date; refetch and retry.
        SessionStale | NoteStale | SessionMissing => 409,

        // Stored evidence disagrees with the current state: a finding, not a
        // fault on either side.
        SignatureInvalid
        | SignerUntrusted
        | ApprovalEvidenceInvalid
        | SurfaceMismatch
        | RepositoryMismatch
        | ApprovalStale
        | NoBaseline => 409,

        // Surfaced as the `state: "blocked"` screen, which names the concrete
        // cause and its recovery command.
        CoverageUncovered
        | CoverageDuplicateClaim
        | CoverageUnindexed
        | CoverageUnsupported
        | ExtractionFailed
        | ExtractionIncomplete
        | PolicyInvalid
        | PolicyChanged
        | NotInitialized
        | AlreadyInitialized
        | TrustedKeyMissing => 409,

        // Well-formed, refused on the current state's merits: the reviewer's
        // move, not a bug. A 500 here would send an operator hunting a crash
        // that did not happen.
        SummaryMissing | NotReadyToSign => 422,

        // An external process this server delegated to failed. The browser
        // renders it as a signer outcome, not as a server fault.
        SignerFailed => 502,

        // A genuine local failure.
        Io => 500,
    }
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/// The body of every item mutation that carries no extra data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMutation {
    /// The item to act on.
    pub item_id: String,
    /// The digest the reviewer actually looked at.
    pub item_digest: String,
    /// The session revision the reviewer believes is current.
    pub session_revision: u64,
}

/// The body of `POST /items/feedback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackMutation {
    /// The item to act on.
    pub item_id: String,
    /// The digest the reviewer actually looked at.
    pub item_digest: String,
    /// The session revision the reviewer believes is current.
    pub session_revision: u64,
    /// What needs to change, in the reviewer's own words.
    pub message: String,
}

/// The body of `POST /labels/set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelMutation {
    /// The session revision the reviewer believes is current.
    pub session_revision: u64,
    /// The exact symbol whose labels are replaced.
    pub symbol_key: SymbolKey,
    /// The complete replacement label set.
    pub values: Vec<String>,
}

/// The body of `POST /notes/save`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSave {
    /// The symbol whose note is written.
    pub symbol_key: SymbolKey,
    /// The content digest the editor loaded, `null` when creating the note.
    #[serde(default)]
    pub base_revision: Option<String>,
    /// The complete replacement Markdown body.
    pub body: String,
}

/// The body of `POST /presets/save`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetsSave {
    /// The complete replacement preset set.
    pub presets: Vec<Preset>,
}

/// The body of `POST /sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignRequest {
    /// The session revision the reviewer believes is current.
    pub session_revision: u64,
    /// The baseline grandfathering confirmation.
    pub accept_baseline: bool,
    /// The policy-change confirmation.
    ///
    /// Separate from `accept_baseline` because they answer different questions:
    /// one adopts an unreviewed surface, the other accepts a policy edit that
    /// may have produced no surface change at all.
    pub accept_policy_change: bool,
}

/// The body of `POST /rescan`, which carries no arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RescanRequest {}

// ---------------------------------------------------------------------------
// Canonical change rendering
// ---------------------------------------------------------------------------

/// Render the canonical fields that differ between two nodes.
///
/// Additions and removals return early on the operation rather than on an
/// empty `changed_fields`: for those two the core leaves the list empty *by
/// construction*, so branching on the operation says that the detail block does
/// not exist, where branching on emptiness would say it happens to be empty.
pub fn render_changes(
    operation: DiffOp,
    before: Option<&CanonicalNode>,
    after: Option<&CanonicalNode>,
    changed_fields: &[String],
) -> Vec<CanonicalChange> {
    if matches!(operation, DiffOp::Added | DiffOp::Removed) {
        return Vec::new();
    }
    let (Some(before), Some(after)) = (before, after) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for field in changed_fields {
        // `changed_fields` names both `shape` and the `shape.*` sub-fields that
        // moved, and the umbrella can never appear without at least one of them.
        // Rendering it would put an unreadable whole-shape line above the exact
        // lines the reviewer needs.
        if field == "shape" {
            continue;
        }
        match (render_field(before, field), render_field(after, field)) {
            (Some(before_value), Some(after_value)) => {
                if before_value != after_value {
                    out.push(CanonicalChange {
                        field: field.clone(),
                        before: before_value,
                        after: after_value,
                    });
                }
            }
            // A field name this build cannot render. Fail closed: show that
            // something changed rather than hide it, and let the otherwise
            // impossible null/null pair be the alarm.
            _ => out.push(CanonicalChange {
                field: field.clone(),
                before: None,
                after: None,
            }),
        }
    }
    out
}

/// Render one canonical field of one node as a single line.
///
/// The outer `Option` distinguishes an unrecognized field name from a field
/// that is genuinely absent on this side.
fn render_field(node: &CanonicalNode, field: &str) -> Option<Option<String>> {
    let value = match field {
        "language" => Some(node.language.clone()),
        "parent_key" => node.parent_key.as_ref().map(|key| key.to_string()),
        "name" => Some(node.name.clone()),
        "kind" => Some(node.kind.wire_name().to_string()),
        "disambiguator" => node.disambiguator.clone(),
        "position_within_parent" => node.position_within_parent.map(|p| p.to_string()),
        "visibility" => Some(visibility_name(node.visibility).to_string()),
        "summary" => node.summary.clone(),
        "shape.form" => Some(shape_form_name(node.shape.form).to_string()),
        "shape.declared_type" => node.shape.declared_type.clone(),
        "shape.return_type" => node.shape.return_type.clone(),
        "shape.payload" => node.shape.payload.clone(),
        "shape.default_value" => node.shape.default_value.clone(),
        "shape.modifiers" => render_list(&node.shape.modifiers),
        "shape.bounds" => render_list(&node.shape.bounds),
        "resolved_type_references" => render_type_references(&node.resolved_type_references),
        "labels" => render_list(&node.labels),
        "origin" => Some(render_origin(&node.origin)),
        _ => return None,
    };
    Some(value)
}

/// A comma-joined list, or `None` when the list is empty.
fn render_list(values: &[String]) -> Option<String> {
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

/// Type occurrences as `text (role)`, comma-joined, `None` when there are none.
fn render_type_references(
    references: &[symbol_gate_core::symbol::TypeReference],
) -> Option<String> {
    if references.is_empty() {
        return None;
    }
    Some(
        references
            .iter()
            .map(|r| format!("{} ({})", r.text, type_ref_role_name(r.role)))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// Origin as one line, naming the generator when the extractor reported one.
fn render_origin(origin: &Origin) -> String {
    match origin {
        Origin::SourceAuthored => "source_authored".to_string(),
        Origin::Generated { generator: Some(generator) } => format!("generated ({generator})"),
        Origin::Generated { generator: None } => "generated".to_string(),
    }
}

/// The wire string for a visibility.
fn visibility_name(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "public",
        Visibility::Package => "package",
        Visibility::Module => "module",
        Visibility::Protected => "protected",
        Visibility::Private => "private",
        Visibility::Unspecified => "unspecified",
    }
}

/// The wire string for a shape form.
fn shape_form_name(form: ShapeForm) -> &'static str {
    match form {
        ShapeForm::Container => "container",
        ShapeForm::TypeDecl => "type_decl",
        ShapeForm::ContractDecl => "contract_decl",
        ShapeForm::Callable => "callable",
        ShapeForm::DataMember => "data_member",
        ShapeForm::Variant => "variant",
        ShapeForm::ParameterDecl => "parameter_decl",
        ShapeForm::MacroDecl => "macro_decl",
        ShapeForm::Unclassified => "unclassified",
    }
}

/// The wire string for a type reference role.
fn type_ref_role_name(role: TypeRefRole) -> &'static str {
    match role {
        TypeRefRole::DeclaredType => "declared_type",
        TypeRefRole::ReturnType => "return_type",
        TypeRefRole::Payload => "payload",
        TypeRefRole::Bound => "bound",
        TypeRefRole::Implements => "implements",
        TypeRefRole::Extends => "extends",
    }
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

/// Reduce arbitrary text to one bounded line with no absolute filesystem paths.
///
/// Applied to every message that reaches the browser. A signer's stderr, a
/// serde parse failure, and an `Error::io` message all carry absolute paths and
/// can all be kilobytes long; the contract allows exactly one sanitized line.
pub fn sanitize_message(raw: &str) -> String {
    // Collapse first, so a path run can only ever end at a single space and the
    // scanner never has to reason about line endings inside one.
    let one_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = one_line
        .split(' ')
        .map(redact_paths_in_token)
        .collect::<Vec<_>>()
        .join(" ");
    truncate_chars(&redacted, MAX_MESSAGE_CHARS)
}

/// Replace every absolute-path-shaped run inside one whitespace-free token.
fn redact_paths_in_token(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    let mut out = String::with_capacity(token.len());
    let mut index = 0usize;
    while index < chars.len() {
        match path_run_length(&chars, index) {
            Some(length) => {
                out.push_str(REDACTED_PATH);
                index += length;
            }
            None => {
                out.push(chars[index]);
                index += 1;
            }
        }
    }
    out
}

/// Length in characters of an absolute path starting at `start`, if one does.
fn path_run_length(chars: &[char], start: usize) -> Option<usize> {
    if !starts_absolute_path(chars, start) {
        return None;
    }
    let mut end = start;
    while end < chars.len() && !is_path_terminator(chars[end]) {
        end += 1;
    }
    // A sentence's punctuation is not part of its path.
    while end > start && matches!(chars[end - 1], '.' | ',' | ':' | ';') {
        end -= 1;
    }
    let length = end - start;
    if length < 2 {
        None
    } else {
        Some(length)
    }
}

/// Whether an absolute path can begin at `start`.
fn starts_absolute_path(chars: &[char], start: usize) -> bool {
    // A path may only begin the token or follow an opening delimiter; otherwise
    // `and/or`, `3/4`, and `http://host/path` would all be read as paths.
    if start > 0 && !is_path_prefix_delimiter(chars[start - 1]) {
        return false;
    }
    let current = chars[start];
    let next = chars.get(start + 1).copied();
    match current {
        // `//host/share` is a URL authority far more often than a UNC path.
        '/' => matches!(next, Some(c) if c != '/' && !is_path_terminator(c)),
        '~' => matches!(next, Some('/') | Some('\\')),
        c if c.is_ascii_alphabetic() => {
            next == Some(':') && matches!(chars.get(start + 2).copied(), Some('/') | Some('\\'))
        }
        _ => false,
    }
}

/// Whether a character may immediately precede the start of a path.
fn is_path_prefix_delimiter(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '<' | '"' | '\'' | '=' | ',' | ';' | ':')
}

/// Whether a character ends a path run.
fn is_path_terminator(c: char) -> bool {
    c.is_whitespace() || matches!(c, ')' | ']' | '}' | '>' | '"' | '\'')
}

/// Truncate to at most `max` characters, marking that text was dropped.
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbol_gate_core::feedback::Feedback;
    use symbol_gate_core::symbol::Shape as CoreShape;

    fn node(key: &str, name: &str, kind: SymbolKind) -> CanonicalNode {
        let key = SymbolKey::new(key);
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent(),
            key,
            name: name.into(),
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A thing.".into()),
            shape: CoreShape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            extended_documentation: None,
            doc_links: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn item() -> ReviewItem {
        let after = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut before = after.clone();
        before.summary = Some("An older thing.".into());
        ReviewItem {
            members: Vec::new(),
            id: "item-0123456789abcdef".into(),
            operation: DiffOp::Changed,
            symbol_key: after.key.clone(),
            before: Some(before),
            after: Some(after),
            changed_fields: vec!["summary".into()],
            ancestors: Vec::new(),
            digest: "0123456789abcdef".into(),
            completeness: Completeness::Complete,
            decision: Decision::Pending,
            feedback: None,
            carried_feedback: Vec::new(),
            note_path: ".symbol-gate/notes/ab.md".into(),
            location: None,
        }
    }

    fn readiness(pending: &[&str], feedback: &[&str], incomplete: &[&str]) -> SigningReadiness {
        let to_vec = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        SigningReadiness {
            ready: pending.is_empty() && feedback.is_empty() && incomplete.is_empty(),
            pending: to_vec(pending),
            feedback_requested: to_vec(feedback),
            incomplete: to_vec(incomplete),
        }
    }

    // ---- golden JSON: the drift alarm -------------------------------------

    #[test]
    fn golden_shape() {
        let shape = Shape {
            form: ShapeForm::Callable,
            declared_type: None,
            return_type: Some("u32".into()),
            payload: None,
            default_value: None,
            modifiers: vec!["async".into()],
            bounds: vec![],
        };
        assert_eq!(
            serde_json::to_string(&shape).unwrap(),
            r#"{"form":"callable","return_type":"u32","modifiers":["async"],"bounds":[]}"#
        );
    }

    #[test]
    fn golden_type_reference() {
        let resolved = TypeReference {
            role: TypeRefRole::DeclaredType,
            text: "Relay".into(),
            target: TypeRefTarget::Resolved {
                symbol_key: SymbolKey::new("rust::struct:Relay"),
            },
        };
        assert_eq!(
            serde_json::to_string(&resolved).unwrap(),
            r#"{"role":"declared_type","text":"Relay","target":{"kind":"resolved","symbol_key":"rust::struct:Relay"}}"#
        );

        let external = TypeReference {
            role: TypeRefRole::ReturnType,
            text: "serde_json::Value".into(),
            target: TypeRefTarget::External { moniker: "serde_json::Value".into() },
        };
        assert_eq!(
            serde_json::to_string(&external).unwrap(),
            r#"{"role":"return_type","text":"serde_json::Value","target":{"kind":"external","moniker":"serde_json::Value"}}"#
        );

        let unresolved = TypeReference {
            role: TypeRefRole::Bound,
            text: "T".into(),
            target: TypeRefTarget::Unresolved,
        };
        assert_eq!(
            serde_json::to_string(&unresolved).unwrap(),
            r#"{"role":"bound","text":"T","target":{"kind":"unresolved"}}"#
        );
    }

    #[test]
    fn golden_tree_node() {
        let tree_node = TreeNode::from_node(
            &node("rust::struct:A", "A", SymbolKind::Struct),
            Presence::Current,
            Some("item-1".into()),
            true,
            Vec::new(),
        );
        assert_eq!(
            serde_json::to_string(&tree_node).unwrap(),
            r#"{"key":"rust::struct:A","parent_key":"rust::","name":"A","kind":"struct","visibility":"public","summary":"A thing.","shape":{"form":"unclassified","modifiers":[],"bounds":[]},"type_references":[],"labels":[],"generated":false,"presence":"current","reviewable":true,"item_id":"item-1","has_children":true,"members":[],"extended_documentation":null,"doc_links":[]}"#
        );
    }

    #[test]
    fn golden_member_view() {
        let member = MemberView {
            key: SymbolKey::new("rust::fn:f/param:relay"),
            name: "relay".into(),
            kind: SymbolKind::Parameter,
            shape: Shape { declared_type: Some("&Relay".into()), ..Shape::default() },
            summary: Some("Where to publish.".into()),
            type_references: Vec::new(),
            presence: Presence::Current,
            changed: true,
        };
        assert_eq!(
            serde_json::to_string(&member).unwrap(),
            r#"{"key":"rust::fn:f/param:relay","name":"relay","kind":"parameter","shape":{"form":"unclassified","declared_type":"&Relay","modifiers":[],"bounds":[]},"summary":"Where to publish.","type_references":[],"presence":"current","changed":true}"#
        );
    }

    #[test]
    fn a_tree_node_serializes_its_members_inline_and_never_omits_the_array() {
        let empty = TreeNode::from_node(
            &node("rust::fn:f", "f", SymbolKind::Function),
            Presence::Current,
            None,
            false,
            Vec::new(),
        );
        assert!(serde_json::to_string(&empty).unwrap().contains(r#""members":[]"#));

        let mut source = node("rust::fn:f/param:relay", "relay", SymbolKind::Parameter);
        source.kind = SymbolKind::Parameter;
        let filled = TreeNode::from_node(
            &node("rust::fn:f", "f", SymbolKind::Function),
            Presence::Current,
            None,
            false,
            vec![MemberView {
                key: source.key.clone(),
                name: source.name.clone(),
                kind: source.kind,
                shape: Shape::from_core(&source.shape),
                summary: source.summary.clone(),
                type_references: Vec::new(),
                presence: Presence::Removed,
                changed: true,
            }],
        );
        let json = serde_json::to_string(&filled).unwrap();
        assert!(json.contains(r#""members":[{"key":"rust::fn:f/param:relay""#), "{json}");
        // A member carries no decision of its own: the owning row does.
        assert!(!json.contains(r#""item_id":"item"#), "{json}");
    }

    #[test]
    fn golden_canonical_change() {
        let change = CanonicalChange {
            field: "summary".into(),
            before: None,
            after: Some("A thing.".into()),
        };
        assert_eq!(
            serde_json::to_string(&change).unwrap(),
            r#"{"field":"summary","before":null,"after":"A thing."}"#
        );
    }

    #[test]
    fn golden_review_item_view() {
        let mut source = item();
        source.feedback = Some(Feedback {
            message: "Name the unit.".into(),
            item_digest: "0123456789abcdef".into(),
        });
        source.decision = Decision::FeedbackRequested;
        let view = ReviewItemView::from_item(&source);
        assert_eq!(
            serde_json::to_string(&view).unwrap(),
            r#"{"id":"item-0123456789abcdef","digest":"0123456789abcdef","operation":"changed","symbol_key":"rust::struct:A","decision":"feedback_requested","approvable":true,"completeness":{"state":"complete"},"changes":[{"field":"summary","before":"An older thing.","after":"A thing."}],"feedback":{"message":"Name the unit."},"carried_feedback":[],"note_path":".symbol-gate/notes/ab.md"}"#
        );
    }

    #[test]
    fn golden_review_item_view_missing_summary() {
        let mut source = item();
        source.completeness =
            Completeness::MissingSummary { symbol_key: SymbolKey::new("rust::struct:A") };
        let view = ReviewItemView::from_item(&source);
        assert!(!view.approvable);
        let json = serde_json::to_string(&view).unwrap();
        assert!(
            json.contains(
                r#""completeness":{"state":"missing_summary","symbol_key":"rust::struct:A"}"#
            ),
            "{json}"
        );
    }

    #[test]
    fn review_item_view_never_leaks_the_source_location() {
        let mut source = item();
        source.location = Some(symbol_gate_core::symbol::SourceLocation {
            path: "src/query/read_source.rs".into(),
            start_line: 4242,
            start_column: 17,
        });
        let json = serde_json::to_string(&ReviewItemView::from_item(&source)).unwrap();
        // The review surface shows no paths and no line numbers, so none of the
        // three parts may appear anywhere in the serialized view.
        assert!(!json.contains("src/query/read_source.rs"), "{json}");
        assert!(!json.contains("4242"), "{json}");
        assert!(!json.contains("location"), "{json}");
        // The note path is repository-relative and is the one path that is
        // allowed through, so this is not asserting "no path-shaped string".
        assert!(json.contains(".symbol-gate/notes/ab.md"), "{json}");
    }

    #[test]
    fn golden_policy_state() {
        let unchanged = PolicyState {
            digest: "bbb".into(),
            changed_since_signed: false,
            changed_fields: Vec::new(),
            review: Some(ReviewPolicyState::from_core(&ReviewablePolicy::default())),
        };
        assert_eq!(
            serde_json::to_string(&unchanged).unwrap(),
            r#"{"digest":"bbb","changed_since_signed":false,"changed_fields":[],"review":{"excluded_kinds":["parameter","enum_variant"],"exclude_non_public":true}}"#
        );

        // A policy field name this build has never seen is carried through as
        // itself; there is no lookup table to fall out of.
        let changed = PolicyState {
            digest: "ccc".into(),
            changed_since_signed: true,
            changed_fields: vec!["unindexed_files".into(), "extractors.rust.env".into()],
            review: None,
        };
        assert_eq!(
            serde_json::to_string(&changed).unwrap(),
            r#"{"digest":"ccc","changed_since_signed":true,"changed_fields":["unindexed_files","extractors.rust.env"],"review":null}"#
        );
    }

    /// A session document written before `review` existed still parses, and
    /// says so — `None`, not a fabricated default. A client that is not told
    /// which symbols the policy excludes must elide none of them, and it can
    /// only make that choice if absence stays distinguishable.
    #[test]
    fn a_policy_state_without_a_review_rule_parses_as_unstated() {
        let parsed: PolicyState = serde_json::from_str(
            r#"{"digest":"bbb","changed_since_signed":false,"changed_fields":[]}"#,
        )
        .unwrap();
        assert_eq!(parsed.review, None);
    }

    /// The wire projection is the core policy, whole. Every rule the core uses
    /// to decide what is separately approvable reaches the browser, so the two
    /// cannot answer the same question differently.
    #[test]
    fn the_review_policy_reaches_the_wire_intact() {
        let core = ReviewablePolicy {
            excluded_kinds: vec![SymbolKind::Field, SymbolKind::Parameter],
            exclude_non_public: false,
        };
        let wire = ReviewPolicyState::from_core(&core);
        assert_eq!(wire.excluded_kinds, core.excluded_kinds);
        assert_eq!(wire.exclude_non_public, core.exclude_non_public);
    }

    #[test]
    fn golden_readiness() {
        let ready = Readiness::from_core(&readiness(&[], &[], &[]));
        assert_eq!(
            serde_json::to_string(&ready).unwrap(),
            r#"{"ready":true,"pending":[],"feedback_requested":[],"incomplete":[],"blocking_reason":null}"#
        );
    }

    #[test]
    fn golden_session_response_ready() {
        let session = SessionView {
            repository: RepositoryView { id: "repo-1".into(), display_name: "nmp".into() },
            mode: SessionMode::Change,
            revision: 7,
            surface_digest: "aaa".into(),
            policy: PolicyState {
                digest: "bbb".into(),
                changed_since_signed: false,
                changed_fields: Vec::new(),
                review: Some(ReviewPolicyState::from_core(&ReviewablePolicy::default())),
            },
            readiness: Readiness::from_core(&readiness(&[], &[], &[])),
            nodes: Vec::new(),
            items: Vec::new(),
        };
        assert_eq!(
            serde_json::to_string(&SessionResponse::ready(session)).unwrap(),
            r#"{"state":"ready","schema_version":1,"api_version":1,"session":{"repository":{"id":"repo-1","display_name":"nmp"},"mode":"change","revision":7,"surface_digest":"aaa","policy":{"digest":"bbb","changed_since_signed":false,"changed_fields":[],"review":{"excluded_kinds":["parameter","enum_variant"],"exclude_non_public":true}},"readiness":{"ready":true,"pending":[],"feedback_requested":[],"incomplete":[],"blocking_reason":null},"nodes":[],"items":[]}}"#
        );
    }

    #[test]
    fn golden_session_response_blocked() {
        let response = SessionResponse::blocked(
            ErrorCode::NotInitialized,
            "this repository is not initialized",
            Some("symbol-gate init".into()),
        );
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"state":"blocked","schema_version":1,"api_version":1,"blocking":{"code":"not_initialized","message":"this repository is not initialized","remedy":"symbol-gate init"}}"#
        );
    }

    #[test]
    fn golden_symbol_view() {
        let view = SymbolView::from_node(
            &node("rust::struct:A", "A", SymbolKind::Struct),
            vec![AncestorView {
                key: SymbolKey::new("rust::"),
                name: "rust".into(),
                kind: SymbolKind::Repository,
            }],
            SymbolSource::Current,
            true,
            None,
        );
        assert_eq!(
            serde_json::to_string(&view).unwrap(),
            r#"{"key":"rust::struct:A","name":"A","kind":"struct","visibility":"public","summary":"A thing.","shape":{"form":"unclassified","modifiers":[],"bounds":[]},"type_references":[],"labels":[],"ancestors":[{"key":"rust::","name":"rust","kind":"repository"}],"source":"current","in_projection":true,"item_id":null,"extended_documentation":null,"doc_links":[]}"#
        );
    }

    #[test]
    fn golden_note_view() {
        let view = NoteView::from_note(&EngineNote {
            symbol_key: SymbolKey::new("rust::struct:A"),
            path: ".symbol-gate/notes/ab.md".into(),
            exists: true,
            content_digest: Some("deadbeef".into()),
            body: "Why this exists.".into(),
        });
        assert_eq!(
            serde_json::to_string(&view).unwrap(),
            r#"{"symbol_key":"rust::struct:A","path":".symbol-gate/notes/ab.md","exists":true,"revision":"deadbeef","body":"Why this exists."}"#
        );
    }

    #[test]
    fn golden_mutation_result() {
        assert_eq!(
            serde_json::to_string(&MutationResult::replaced(9)).unwrap(),
            r#"{"schema_version":1,"api_version":1,"revision":9,"item":null,"session_replaced":true}"#
        );
        let single = MutationResult::item(10, ReviewItemView::from_item(&item()));
        let json = serde_json::to_string(&single).unwrap();
        assert!(json.starts_with(r#"{"schema_version":1,"api_version":1,"revision":10,"item":{"#));
        assert!(json.ends_with(r#","session_replaced":false}"#), "{json}");
    }

    #[test]
    fn golden_sign_result() {
        let signed = SignResult::signed(
            &EngineSignOutcome {
                surface_digest: "aaa".into(),
                sequence: 3,
                signer_pubkey: "npub1fake".to_string(),
            },
            11,
        );
        assert_eq!(
            serde_json::to_string(&signed).unwrap(),
            r#"{"state":"signed","surface_digest":"aaa","sequence":3,"signer_pubkey":"npub1fake","revision":11}"#
        );
        assert_eq!(
            serde_json::to_string(&SignResult::stale(12, "the work changed")).unwrap(),
            r#"{"state":"stale","revision":12,"message":"the work changed"}"#
        );
        assert_eq!(
            serde_json::to_string(&SignResult::signature_invalid("the event did not verify"))
                .unwrap(),
            r#"{"state":"signature_invalid","message":"the event did not verify"}"#
        );
        assert_eq!(
            serde_json::to_string(&SignResult::blocked(
                Readiness::from_core(&readiness(&["item-1"], &[], &[])),
                "one item is still pending",
            ))
            .unwrap(),
            r#"{"state":"blocked","readiness":{"ready":false,"pending":["item-1"],"feedback_requested":[],"incomplete":[],"blocking_reason":"1 item is still pending"},"message":"one item is still pending"}"#
        );
    }

    #[test]
    fn golden_presets_response() {
        let response = PresetsResponse::from_core(&[FeedbackPreset {
            id: "p1".into(),
            text: "Name the unit.".into(),
        }]);
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"presets":[{"id":"p1","text":"Name the unit."}]}"#
        );
    }

    #[test]
    fn golden_error_response() {
        let error = Error::new(ErrorCode::ItemNotFound, "no such item")
            .with_detail(ErrorDetail::Item("item-1".into()));
        let (status, response) = ErrorResponse::from_core(&error);
        assert_eq!(status, 404);
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"schema_version":1,"api_version":1,"error":{"code":"item_not_found","message":"no such item","details":[{"kind":"item","value":"item-1"}]}}"#
        );

        let stale = Error::new(ErrorCode::SessionStale, "the session moved on");
        let (status, response) = ErrorResponse::from_core(&stale);
        assert_eq!(status, 409);
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"schema_version":1,"api_version":1,"error":{"code":"session_stale","message":"the session moved on","details":[]}}"#
        );

        let (status, response) =
            ErrorResponse::from_web(WebErrorCode::BadRequest, "malformed request body");
        assert_eq!(status, 400);
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"schema_version":1,"api_version":1,"error":{"code":"bad_request","message":"malformed request body","details":[]}}"#
        );
    }

    #[test]
    fn request_bodies_parse_from_their_documented_json() {
        let mutation: ItemMutation = serde_json::from_str(
            r#"{"item_id":"item-1","item_digest":"aa","session_revision":4}"#,
        )
        .unwrap();
        assert_eq!(mutation.session_revision, 4);

        let feedback: FeedbackMutation = serde_json::from_str(
            r#"{"item_id":"item-1","item_digest":"aa","session_revision":4,"message":"why"}"#,
        )
        .unwrap();
        assert_eq!(feedback.message, "why");

        let labels: LabelMutation = serde_json::from_str(
            r#"{"session_revision":4,"symbol_key":"rust::struct:A","values":["public-api"]}"#,
        )
        .unwrap();
        assert_eq!(labels.symbol_key.as_str(), "rust::struct:A");

        // A note that does not exist yet has no base revision to carry.
        let create: NotesSave =
            serde_json::from_str(r#"{"symbol_key":"rust::struct:A","body":"hi"}"#).unwrap();
        assert_eq!(create.base_revision, None);

        let save: NotesSave = serde_json::from_str(
            r#"{"symbol_key":"rust::struct:A","base_revision":"aa","body":"hi"}"#,
        )
        .unwrap();
        assert_eq!(save.base_revision.as_deref(), Some("aa"));

        let presets: PresetsSave =
            serde_json::from_str(r#"{"presets":[{"id":"p1","text":"t"}]}"#).unwrap();
        assert_eq!(presets.presets.len(), 1);

        let sign: SignRequest =
            serde_json::from_str(
                r#"{"session_revision":4,"accept_baseline":true,"accept_policy_change":false}"#,
            )
            .unwrap();
        assert!(sign.accept_baseline);
        assert!(!sign.accept_policy_change);

        let rescan: RescanRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(rescan, RescanRequest {});
    }

    // ---- reused core enums serialize to the documented names ---------------

    #[test]
    fn every_symbol_kind_serializes_to_its_documented_name() {
        let documented = [
            "repository",
            "package",
            "module",
            "namespace",
            "struct",
            "class",
            "enum",
            "union",
            "interface",
            "trait",
            "type_alias",
            "function",
            "method",
            "constructor",
            "field",
            "property",
            "constant",
            "static",
            "enum_variant",
            "parameter",
            "type_parameter",
            "lifetime_parameter",
            "macro",
            "local",
            "other",
        ];
        let kinds = SymbolKind::all();
        assert_eq!(kinds.len(), documented.len());
        for (kind, name) in kinds.iter().zip(documented) {
            assert_eq!(serde_json::to_string(kind).unwrap(), format!("\"{name}\""));
            assert_eq!(kind.wire_name(), name);
            assert_eq!(SymbolKind::from_wire(name), Some(*kind));
        }
    }

    #[test]
    fn every_reused_enum_serializes_to_its_documented_name() {
        let visibilities = [
            (Visibility::Public, "public"),
            (Visibility::Package, "package"),
            (Visibility::Module, "module"),
            (Visibility::Protected, "protected"),
            (Visibility::Private, "private"),
            (Visibility::Unspecified, "unspecified"),
        ];
        for (value, name) in visibilities {
            assert_eq!(serde_json::to_string(&value).unwrap(), format!("\"{name}\""));
            assert_eq!(visibility_name(value), name);
        }

        let forms = [
            (ShapeForm::Container, "container"),
            (ShapeForm::TypeDecl, "type_decl"),
            (ShapeForm::ContractDecl, "contract_decl"),
            (ShapeForm::Callable, "callable"),
            (ShapeForm::DataMember, "data_member"),
            (ShapeForm::Variant, "variant"),
            (ShapeForm::ParameterDecl, "parameter_decl"),
            (ShapeForm::MacroDecl, "macro_decl"),
            (ShapeForm::Unclassified, "unclassified"),
        ];
        for (value, name) in forms {
            assert_eq!(serde_json::to_string(&value).unwrap(), format!("\"{name}\""));
            assert_eq!(shape_form_name(value), name);
        }

        let roles = [
            (TypeRefRole::DeclaredType, "declared_type"),
            (TypeRefRole::ReturnType, "return_type"),
            (TypeRefRole::Payload, "payload"),
            (TypeRefRole::Bound, "bound"),
            (TypeRefRole::Implements, "implements"),
            (TypeRefRole::Extends, "extends"),
        ];
        for (value, name) in roles {
            assert_eq!(serde_json::to_string(&value).unwrap(), format!("\"{name}\""));
            assert_eq!(type_ref_role_name(value), name);
        }

        let ops = [
            (DiffOp::Added, "added"),
            (DiffOp::Removed, "removed"),
            (DiffOp::Changed, "changed"),
        ];
        for (value, name) in ops {
            assert_eq!(serde_json::to_string(&value).unwrap(), format!("\"{name}\""));
        }

        let decisions = [
            (Decision::Pending, "pending"),
            (Decision::Approved, "approved"),
            (Decision::FeedbackRequested, "feedback_requested"),
        ];
        for (value, name) in decisions {
            assert_eq!(serde_json::to_string(&value).unwrap(), format!("\"{name}\""));
        }

        assert_eq!(
            serde_json::to_string(&Completeness::Complete).unwrap(),
            r#"{"state":"complete"}"#
        );
        assert_eq!(
            serde_json::to_string(&SessionMode::from(ApprovalKind::Baseline)).unwrap(),
            r#""baseline""#
        );
        assert_eq!(
            serde_json::to_string(&SessionMode::from(ApprovalKind::Change)).unwrap(),
            r#""change""#
        );
    }

    // ---- absent versus null ------------------------------------------------

    #[test]
    fn absent_shape_fields_are_omitted_and_null_fields_are_emitted() {
        let shape = Shape::default();
        let json = serde_json::to_string(&shape).unwrap();
        assert!(!json.contains("declared_type"), "{json}");
        assert!(!json.contains("return_type"), "{json}");
        assert!(!json.contains("arity"), "{json}");
        assert!(json.contains(r#""modifiers":[]"#), "{json}");

        let session = SessionView {
            repository: RepositoryView { id: "r".into(), display_name: "r".into() },
            mode: SessionMode::Baseline,
            revision: 1,
            surface_digest: "a".into(),
            policy: PolicyState {
                digest: "b".into(),
                changed_since_signed: true,
                changed_fields: vec!["unindexed_files".into()],
                review: Some(ReviewPolicyState::from_core(&ReviewablePolicy::default())),
            },
            readiness: Readiness::from_core(&readiness(&[], &[], &[])),
            nodes: Vec::new(),
            items: Vec::new(),
        };
        assert!(session.readiness.blocking_reason.is_none());
        let json = serde_json::to_string(&session).unwrap();
        assert!(json.contains(r#""blocking_reason":null"#), "{json}");
    }

    #[test]
    fn always_present_null_fields_survive_a_none() {
        let tree_node = TreeNode::from_node(
            &node("rust::", "rust", SymbolKind::Repository),
            Presence::Removed,
            None,
            false,
            Vec::new(),
        );
        assert!(!tree_node.reviewable);
        let json = serde_json::to_string(&tree_node).unwrap();
        assert!(json.contains(r#""parent_key":null"#), "{json}");
        assert!(json.contains(r#""item_id":null"#), "{json}");
        assert!(json.contains(r#""members":[]"#), "{json}");
        assert!(json.contains(r#""presence":"removed""#), "{json}");
    }

    // ---- render_changes ----------------------------------------------------

    #[test]
    fn one_differing_field_renders_one_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.visibility = Visibility::Private;
        let changes = render_changes(
            DiffOp::Changed,
            Some(&before),
            Some(&after),
            &symbol_gate_core::diff::changed_fields(&before, &after),
        );
        assert_eq!(
            changes,
            vec![CanonicalChange {
                field: "visibility".into(),
                before: Some("public".into()),
                after: Some("private".into()),
            }]
        );
    }

    #[test]
    fn a_shape_sub_field_renders_one_change_not_two() {
        let mut before = node("rust::struct:S/field:x", "x", SymbolKind::Field);
        before.shape.declared_type = Some("u32".into());
        let mut after = before.clone();
        after.shape.declared_type = Some("u64".into());
        let fields = symbol_gate_core::diff::changed_fields(&before, &after);
        // The core names both the umbrella and the sub-field.
        assert_eq!(fields, vec!["shape".to_string(), "shape.declared_type".to_string()]);
        let changes = render_changes(DiffOp::Changed, Some(&before), Some(&after), &fields);
        assert_eq!(
            changes,
            vec![CanonicalChange {
                field: "shape.declared_type".into(),
                before: Some("u32".into()),
                after: Some("u64".into()),
            }]
        );
    }

    #[test]
    fn an_absent_side_renders_as_null() {
        let mut before = node("rust::struct:A", "A", SymbolKind::Struct);
        before.summary = None;
        let mut after = before.clone();
        after.summary = Some("A thing.".into());
        let changes = render_changes(
            DiffOp::Changed,
            Some(&before),
            Some(&after),
            &symbol_gate_core::diff::changed_fields(&before, &after),
        );
        assert_eq!(
            changes,
            vec![CanonicalChange {
                field: "summary".into(),
                before: None,
                after: Some("A thing.".into()),
            }]
        );
    }

    #[test]
    fn identical_nodes_render_no_changes() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let after = before.clone();
        assert!(symbol_gate_core::diff::changed_fields(&before, &after).is_empty());
        assert!(render_changes(DiffOp::Changed, Some(&before), Some(&after), &[]).is_empty());
    }

    #[test]
    fn additions_and_removals_render_no_changes() {
        let node = node("rust::struct:A", "A", SymbolKind::Struct);
        assert!(render_changes(DiffOp::Added, None, Some(&node), &[]).is_empty());
        assert!(render_changes(DiffOp::Removed, Some(&node), None, &[]).is_empty());

        // The operation decides, not the emptiness of the list: an addition
        // carrying fields would still render no detail block, because for an
        // addition there is nothing to have changed from.
        let other = node.clone();
        assert!(render_changes(
            DiffOp::Added,
            Some(&other),
            Some(&node),
            &["summary".to_string()]
        )
        .is_empty());
        assert!(render_changes(
            DiffOp::Removed,
            Some(&other),
            Some(&node),
            &["summary".to_string()]
        )
        .is_empty());
    }

    #[test]
    fn an_unrenderable_field_is_shown_rather_than_dropped() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let changes = render_changes(
            DiffOp::Changed,
            Some(&before),
            Some(&before.clone()),
            &["future_field".to_string()],
        );
        assert_eq!(
            changes,
            vec![CanonicalChange { field: "future_field".into(), before: None, after: None }]
        );
    }

    #[test]
    fn lists_and_origin_render_as_one_line() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.labels = vec!["public-api".into(), "unstable".into()];
        after.origin = Origin::Generated { generator: Some("prost".into()) };
        after.resolved_type_references = vec![symbol_gate_core::symbol::TypeReference {
            role: TypeRefRole::Bound,
            text: "Send".into(),
            target: TypeRefTarget::Unresolved,
        }];
        let changes = render_changes(
            DiffOp::Changed,
            Some(&before),
            Some(&after),
            &symbol_gate_core::diff::changed_fields(&before, &after),
        );
        assert_eq!(
            changes,
            vec![
                CanonicalChange {
                    field: "labels".into(),
                    before: None,
                    after: Some("public-api, unstable".into()),
                },
                CanonicalChange {
                    field: "origin".into(),
                    before: Some("source_authored".into()),
                    after: Some("generated (prost)".into()),
                },
                CanonicalChange {
                    field: "resolved_type_references".into(),
                    before: None,
                    after: Some("Send (bound)".into()),
                },
            ]
        );
    }

    // ---- readiness ---------------------------------------------------------

    #[test]
    fn a_ready_session_has_no_blocking_reason() {
        assert_eq!(Readiness::from_core(&readiness(&[], &[], &[])).blocking_reason, None);
    }

    #[test]
    fn each_blocker_combination_has_its_exact_sentence() {
        let reason = |p: &[&str], f: &[&str], i: &[&str]| {
            Readiness::from_core(&readiness(p, f, i)).blocking_reason.unwrap()
        };
        assert_eq!(reason(&["a"], &[], &[]), "1 item is still pending");
        assert_eq!(reason(&["a", "b", "c"], &[], &[]), "3 items are still pending");
        assert_eq!(reason(&[], &["a"], &[]), "1 item has unresolved feedback");
        assert_eq!(reason(&[], &["a", "b"], &[]), "2 items have unresolved feedback");
        assert_eq!(reason(&[], &[], &["a"]), "1 item is missing a required summary");
        assert_eq!(reason(&[], &[], &["a", "b"]), "2 items are missing a required summary");
        assert_eq!(
            reason(&["a"], &["b"], &[]),
            "1 item is still pending; 1 item has unresolved feedback"
        );
        assert_eq!(
            reason(&["a", "b", "c"], &["d", "e"], &["f"]),
            "3 items are still pending; 2 items have unresolved feedback; \
             1 item is missing a required summary"
        );

        // Not ready with nothing named cannot leave the tooltip empty.
        let contradictory = SigningReadiness {
            ready: false,
            pending: Vec::new(),
            feedback_requested: Vec::new(),
            incomplete: Vec::new(),
        };
        assert_eq!(
            Readiness::from_core(&contradictory).blocking_reason.as_deref(),
            Some("this session is not ready to sign")
        );
    }

    // ---- redaction ---------------------------------------------------------

    #[test]
    fn posix_paths_are_stripped() {
        assert_eq!(
            sanitize_message(
                "failed to read /Users/someone/secret/repo/.symbol-gate/policy.toml"
            ),
            "failed to read <path>"
        );
        assert_eq!(sanitize_message("open (/Users/someone/x.rs) failed"), "open (<path>) failed");
        assert_eq!(sanitize_message("at /etc/hosts."), "at <path>.");

        // Core messages embed paths mid-sentence with trailing punctuation, and
        // a path is how a reader learns where the trust root lives.
        assert_eq!(
            sanitize_message(
                "cannot read trusted keys /Users/x/.config/symbol-gate/trusted_keys: No such file or directory"
            ),
            "cannot read trusted keys <path>: No such file or directory"
        );
        assert_eq!(
            sanitize_message("policy at /Users/x/repo/.symbol-gate/policy.toml is malformed"),
            "policy at <path> is malformed"
        );
        assert_eq!(
            sanitize_message("wrote /Users/x/a.json, read /Users/x/b.json"),
            "wrote <path>, read <path>"
        );
    }

    #[test]
    fn windows_and_home_paths_are_stripped() {
        assert_eq!(
            sanitize_message(r"cannot open C:\Users\someone\repo\.symbol-gate\policy.toml"),
            "cannot open <path>"
        );
        assert_eq!(sanitize_message("cannot open C:/Users/someone/x"), "cannot open <path>");
        assert_eq!(
            sanitize_message("configured signer ~/.local/bin/approve-sign"),
            "configured signer <path>"
        );
    }

    #[test]
    fn non_paths_survive_redaction() {
        assert_eq!(sanitize_message("and/or 3/4 either way"), "and/or 3/4 either way");
        assert_eq!(
            sanitize_message("see https://example.com/docs/policy for details"),
            "see https://example.com/docs/policy for details"
        );
        assert_eq!(
            sanitize_message("the note is at .symbol-gate/notes/ab.md"),
            "the note is at .symbol-gate/notes/ab.md"
        );
        assert_eq!(sanitize_message("split a / b"), "split a / b");
    }

    #[test]
    fn a_signer_transcript_collapses_to_one_bounded_line() {
        let transcript = "Signing failed.\n\tstderr: approve-sign: \
             cannot open /Users/someone/.config/nostr/bunker.json\n\nexit status 1\r\n";
        let sanitized = sanitize_message(transcript);
        assert!(!sanitized.contains('\n'));
        assert!(!sanitized.contains('\r'));
        assert!(!sanitized.contains('\t'));
        assert!(!sanitized.contains("/Users"));
        assert_eq!(
            sanitized,
            "Signing failed. stderr: approve-sign: cannot open <path> exit status 1"
        );
    }

    #[test]
    fn long_messages_are_truncated() {
        let long = "x".repeat(MAX_MESSAGE_CHARS * 3);
        let sanitized = sanitize_message(&long);
        assert_eq!(sanitized.chars().count(), MAX_MESSAGE_CHARS);
        assert!(sanitized.ends_with('…'));

        // Truncation must land on a character boundary, not a byte one.
        let wide = "é".repeat(MAX_MESSAGE_CHARS * 2);
        assert_eq!(sanitize_message(&wide).chars().count(), MAX_MESSAGE_CHARS);
    }

    #[test]
    fn error_details_are_redacted_too() {
        let error = Error::new(ErrorCode::Io, "boom")
            .with_detail(ErrorDetail::File("/Users/someone/repo/src/lib.rs".into()));
        let (_, response) = ErrorResponse::from_core(&error);
        assert_eq!(response.error.details[0].value, "<path>");
    }

    // ---- status table ------------------------------------------------------

    #[test]
    fn every_core_code_maps_to_its_documented_status() {
        // Transcribed from the § Error codes table in docs/REVIEW-API.md, one
        // row per code and no wildcard: a new core variant must fail here as
        // well as in `http_status_for`, so nobody can silently inherit a status.
        let documented = [
            ("not_initialized", 409),
            ("already_initialized", 409),
            ("policy_invalid", 409),
            ("policy_changed", 409),
            ("coverage_uncovered", 409),
            ("coverage_duplicate_claim", 409),
            ("coverage_unindexed", 409),
            ("coverage_unsupported", 409),
            ("extraction_failed", 409),
            ("extraction_incomplete", 409),
            ("no_baseline", 409),
            ("session_missing", 409),
            ("session_stale", 409),
            ("note_stale", 409),
            ("not_ready_to_sign", 422),
            ("item_not_found", 404),
            ("summary_missing", 422),
            ("signer_failed", 502),
            ("signature_invalid", 409),
            ("signer_untrusted", 409),
            ("trusted_key_missing", 409),
            ("approval_evidence_invalid", 409),
            ("repository_mismatch", 409),
            ("approval_stale", 409),
            ("surface_mismatch", 409),
            ("io", 500),
            ("malformed", 400),
            ("invalid_argument", 400),
        ];
        let codes = ErrorCode::all();
        assert_eq!(
            codes.len(),
            documented.len(),
            "a core error code was added or removed; reconcile against the doc"
        );
        for (code, (name, status)) in codes.iter().zip(documented) {
            assert_eq!(code.as_str(), name, "ErrorCode::all() order moved");
            assert_eq!(http_status_for(*code), status, "{name}");
        }
    }

    #[test]
    fn core_code_names_agree_with_serde() {
        for code in ErrorCode::all() {
            assert_eq!(serde_json::to_string(code).unwrap(), format!("\"{}\"", code.as_str()));
        }
    }

    #[test]
    fn every_web_code_maps_to_its_documented_status() {
        let documented = [
            (WebErrorCode::IncompatibleVersion, "incompatible_version", 400),
            (WebErrorCode::BadRequest, "bad_request", 400),
            (WebErrorCode::NotFound, "not_found", 404),
            (WebErrorCode::PayloadTooLarge, "payload_too_large", 413),
            (WebErrorCode::Internal, "internal", 500),
        ];
        assert_eq!(WebErrorCode::all().len(), documented.len());
        for (code, name, status) in documented {
            assert_eq!(code.wire_name(), name);
            assert_eq!(code.http_status(), status);
            assert_eq!(serde_json::to_string(&code).unwrap(), format!("\"{name}\""));
        }
    }

    #[test]
    fn detail_kinds_serialize_to_their_wire_names() {
        let documented = [
            (DetailKind::Symbol, "symbol"),
            (DetailKind::Item, "item"),
            (DetailKind::File, "file"),
            (DetailKind::Note, "note"),
            (DetailKind::Extractor, "extractor"),
        ];
        for (kind, name) in documented {
            assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{name}\""));
        }
    }
}

//! The versioned review protocol types.
//!
//! Source of truth: `docs/REVIEW-API.md`. This is the Rust half of that
//! contract; `frontend/src/api/types.ts` is the TypeScript half. They are
//! written together and must stay byte-compatible. When they disagree, the
//! document wins.
//!
//! # What is not here any more
//!
//! There is no review item, no decision, no readiness, no revision and no
//! session digest, because there is no review state. A symbol is approved when
//! a trusted key has signed exactly its current declaration, which is derived
//! from the repository rather than tracked here.
//!
//! What the browser needs is therefore small: the symbols, the exact text to
//! sign for each, and whether something already covers it.

use serde::{Deserialize, Serialize};

use symbol_gate_core::policy::ReviewablePolicy;
use symbol_gate_core::symbol::{
    CanonicalNode, DocLink, DocLinkTarget, Shape as CoreShape, ShapeForm, SymbolKind, TypeRefRole,
    TypeRefTarget, TypeReference as CoreTypeReference, Visibility,
};
use symbol_gate_core::{ErrorCode, ErrorDetail};

use crate::engine::{EngineSymbol, RepositoryIdentity};
use crate::{API_VERSION, SCHEMA_VERSION};

/// A canonical symbol key, as it travels on the wire.
pub type SymbolKey = String;

/// Longest message any response carries, in characters.
///
/// A signer transcript or an I/O error can be arbitrarily long; the contract
/// promises one bounded line.
pub const MAX_MESSAGE_CHARS: usize = 200;

/// The placeholder every absolute path is replaced with.
pub const REDACTED_PATH: &str = "<path>";

// ---------------------------------------------------------------------------
// Symbols
// ---------------------------------------------------------------------------

/// A language-neutral description of what a declaration declares.
///
/// Distinct from `symbol_gate_core::symbol::Shape` because the wire contract
/// makes `modifiers` and `bounds` always-present arrays, while the canonical
/// form omits them when empty.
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
    /// Normalized enum variant payload text, absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// Normalized default value text, absent when there is none.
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
    pub fn from_core(shape: &CoreShape) -> Shape {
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
    /// The type text as written.
    pub text: String,
    /// What the occurrence resolves to.
    pub target: TypeRefTarget,
}

impl TypeReference {
    /// Project a canonical type reference onto the wire.
    pub fn from_core(reference: &CoreTypeReference) -> TypeReference {
        TypeReference {
            role: reference.role,
            text: reference.text.clone(),
            target: reference.target.clone(),
        }
    }
}

/// One intra-doc link from a symbol's documentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocLinkView {
    /// The link text as written.
    pub text: String,
    /// What the link resolves to.
    pub target: DocLinkTarget,
}

impl DocLinkView {
    /// Project a canonical doc link onto the wire.
    pub fn from_core(link: &DocLink) -> DocLinkView {
        DocLinkView { text: link.text.clone(), target: link.target.clone() }
    }
}

/// One declaration shown inline on the row of the declaration that owns it.
///
/// A parameter, a variant and a field are part of the declaration that owns
/// them: they are inside its signed text, so approving the owner covers them
/// and nothing is ever signed twice. They are shown, never approved separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberView {
    /// The member's own canonical key.
    pub key: SymbolKey,
    /// The declared name.
    pub name: String,
    /// The declaration role.
    pub kind: SymbolKind,
    /// The normalized declaration shape.
    pub shape: Shape,
    /// The one-line source-owned summary.
    pub summary: Option<String>,
    /// Sorted type occurrences from this member's declaration.
    pub type_references: Vec<TypeReference>,
}

impl MemberView {
    /// Project one member node onto the wire.
    pub fn from_node(node: &CanonicalNode) -> MemberView {
        MemberView {
            key: node.key.to_string(),
            name: node.name.clone(),
            kind: node.kind,
            shape: Shape::from_core(&node.shape),
            summary: node.summary.clone(),
            type_references: node
                .resolved_type_references
                .iter()
                .map(TypeReference::from_core)
                .collect(),
        }
    }
}

/// One row of the deterministic projection.
///
/// The frontend never invents rows and never inserts a node the server did not
/// send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    /// The canonical key.
    pub key: SymbolKey,
    /// The row's parent, or null for a root.
    pub parent_key: Option<SymbolKey>,
    /// The declared name.
    pub name: String,
    /// The declaration role.
    pub kind: SymbolKind,
    /// The declared visibility.
    pub visibility: Visibility,
    /// The one-line source-owned summary.
    pub summary: Option<String>,
    /// The normalized declaration shape.
    pub shape: Shape,
    /// Sorted type occurrences from this declaration.
    pub type_references: Vec<TypeReference>,
    /// Signed labels attached to this exact symbol.
    pub labels: Vec<String>,
    /// Whether the declaration was generated rather than authored.
    pub generated: bool,
    /// Whether any other row names this key as its parent.
    pub has_children: bool,
    /// Declarations that are part of this one, in declaration order.
    pub members: Vec<MemberView>,
    /// Extended Markdown documentation beyond the summary.
    pub extended_documentation: Option<String>,
    /// Intra-doc links written in this symbol's own documentation.
    pub doc_links: Vec<DocLinkView>,

    // -- review state, all of it derived ------------------------------------
    /// Whether a human approves this declaration on its own.
    ///
    /// False for a row that is part of another declaration, and for a row the
    /// policy excludes. Such a row is context: selectable, readable, and never
    /// signed.
    pub reviewable: bool,
    /// The readable path, and the `symbol` tag on this declaration's event.
    ///
    /// Null when the row is not separately approvable.
    pub symbol: Option<String>,
    /// The exact text a signature must cover, null when not approvable.
    ///
    /// Signed **verbatim**. The page must not reformat, re-indent, or
    /// re-serialize it: a signature covers bytes, and one changed space is a
    /// different declaration.
    pub declaration: Option<String>,
    /// Whether some stored event already covers this exact declaration.
    ///
    /// **Stored evidence, never authorization.** Nothing behind this consulted
    /// a trusted key, and a coding agent that controls the repository can write
    /// any event it likes. `symbol-gate verify` is the only thing that decides.
    pub signed: bool,
    /// The reviewer's open question about this symbol, if any.
    pub question: Option<String>,
    /// The agent's answer, read from the note file, if one has been written.
    pub note: Option<String>,
}

impl TreeNode {
    /// Project one canonical node onto a row, with no review state yet.
    pub fn from_node(
        node: &CanonicalNode,
        has_children: bool,
        members: Vec<MemberView>,
    ) -> TreeNode {
        TreeNode {
            key: node.key.to_string(),
            parent_key: node.parent_key.as_ref().map(|key| key.to_string()),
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
            generated: matches!(node.origin, symbol_gate_core::symbol::Origin::Generated { .. }),
            has_children,
            members,
            extended_documentation: node.extended_documentation.clone(),
            doc_links: node.doc_links.iter().map(DocLinkView::from_core).collect(),
            reviewable: false,
            symbol: None,
            declaration: None,
            signed: false,
            question: None,
            note: None,
        }
    }

    /// Attach the review state the engine derived for this symbol.
    pub fn with_review_state(mut self, symbol: Option<&EngineSymbol>) -> TreeNode {
        if let Some(state) = symbol {
            self.reviewable = true;
            self.symbol = Some(state.symbol.clone());
            self.declaration = Some(state.declaration.clone());
            self.signed = state.signed;
            self.question = state.question.clone();
            self.note = state.note.clone();
        }
        self
    }
}

// ---------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------

/// The repository under review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryView {
    /// The repository's stable identity.
    pub id: String,
    /// The repository root directory's file name. Never an absolute path.
    pub display_name: String,
}

impl RepositoryView {
    /// Project the engine's identity onto the wire.
    pub fn from_identity(identity: &RepositoryIdentity) -> RepositoryView {
        RepositoryView { id: identity.id.clone(), display_name: identity.display_name.clone() }
    }
}

/// The extraction policy in force.
///
/// The policy decides which symbols are reviewable at all, so it is signed like
/// any declaration — unsigned, an attacker edits it, symbols vanish from review,
/// and nothing notices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyState {
    /// Digest of the canonical policy projection.
    pub digest: String,
    /// Whether some stored event covers the current policy projection.
    pub signed: bool,
    /// Which symbols the policy makes separately approvable.
    pub review: ReviewPolicyState,
}

/// Which symbols the policy makes separately approvable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPolicyState {
    /// Kinds that are extracted but are never approved on their own.
    pub excluded_kinds: Vec<SymbolKind>,
    /// Whether a symbol whose declared visibility is private is excluded.
    pub exclude_non_public: bool,
}

impl ReviewPolicyState {
    /// Project the core's reviewable policy onto the wire.
    pub fn from_core(policy: &ReviewablePolicy) -> ReviewPolicyState {
        ReviewPolicyState {
            excluded_kinds: policy.excluded_kinds.clone(),
            exclude_non_public: policy.exclude_non_public,
        }
    }
}

/// The complete review surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionView {
    /// The repository under review.
    pub repository: RepositoryView,
    /// The policy in force, and whether it is signed.
    pub policy: PolicyState,
    /// The deterministic symbol tree, in pre-order.
    pub nodes: Vec<TreeNode>,
}

/// Why the webapp cannot show a tree at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockingView {
    /// A core `ErrorCode` wire string.
    pub code: String,
    /// One sanitized line naming the concrete cause.
    pub message: String,
    /// A runnable recovery command, when one applies.
    pub remedy: Option<String>,
}

/// The response to `GET /session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionResponse {
    /// The tree, ready to render.
    Ready {
        /// Payload schema version.
        schema_version: u32,
        /// Protocol version.
        api_version: u32,
        /// The review surface.
        session: SessionView,
    },
    /// The one blocking screen, with HTTP 200: an application state, not a
    /// transport error.
    Blocked {
        /// Payload schema version.
        schema_version: u32,
        /// Protocol version.
        api_version: u32,
        /// Why nothing can be shown.
        blocking: BlockingView,
    },
}

impl SessionResponse {
    /// A ready session.
    pub fn ready(session: SessionView) -> SessionResponse {
        SessionResponse::Ready { schema_version: SCHEMA_VERSION, api_version: API_VERSION, session }
    }

    /// The blocking screen.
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

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------

/// A signed Nostr event, exactly as the extension returned it.
///
/// Every field is caller-supplied and none of it is examined. An event whose
/// content matches no declaration approves nothing, so there is nothing to
/// check here and nothing a check could establish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEventView {
    /// Lowercase hex event id.
    pub id: String,
    /// Lowercase hex x-only public key of the signer.
    pub pubkey: String,
    /// The Nostr event kind. 29999 for a Symbol Gate approval.
    pub kind: u32,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    /// Indexable tags: `[["symbol", "<path>"]]`.
    pub tags: Vec<Vec<String>>,
    /// One declaration, verbatim, exactly as displayed and signed.
    pub content: String,
    /// Lowercase hex BIP-340 Schnorr signature.
    pub sig: String,
}

impl SignedEventView {
    /// Convert the caller's event into the engine's form.
    pub fn into_engine(self) -> crate::engine::SignedEvent {
        crate::engine::SignedEvent {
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

/// The body of `POST /sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignRequest {
    /// Every event the reviewer signed in this sitting.
    ///
    /// One per symbol. Batching exists so the extension prompts once rather
    /// than once per declaration; each event stands alone as evidence.
    pub events: Vec<SignedEventView>,
}

/// The result of `POST /sign`.
///
/// No `note`: the caller already knows storing is not verifying — the extension
/// says so at the point where it means something (`SignButton`'s own toast,
/// `docs/getting-started.md`), and a disclaimer riding along on every 200 that
/// nothing in the frontend ever read was inert weight on the wire, not a
/// safeguard. `symbol-gate verify` remains the only answer that means anything;
/// this endpoint still decides nothing about the signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignResult {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// How many events were written into the repository.
    pub stored: usize,
}

impl SignResult {
    /// A successful store.
    pub fn stored(stored: usize) -> SignResult {
        SignResult { schema_version: SCHEMA_VERSION, api_version: API_VERSION, stored }
    }
}

/// The response to `POST /auth`: a bearer token and who it belongs to.
///
/// The token is opaque — a random handle the server maps to a session, not a
/// signed claim the client can read. `npub` is the key that logged in, echoed
/// so the application can show whose session this is; `expires` is when the
/// token stops being honoured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResult {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// The bearer token to send as `Authorization: Bearer <token>`.
    pub token: String,
    /// The trusted key that logged in, as an `npub`.
    pub npub: String,
    /// Unix time the token stops being honoured.
    pub expires: u64,
}

impl AuthResult {
    /// The response for a login the server accepted.
    pub fn from_login(login: &crate::auth::Login) -> AuthResult {
        AuthResult {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            token: login.token.clone(),
            npub: login.pubkey.to_npub(),
            expires: login.expires,
        }
    }
}

/// The body of `POST /ask`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskRequest {
    /// The readable symbol path being asked about.
    pub symbol: String,
    /// What the reviewer wants explained.
    pub question: String,
}

/// The result of `POST /ask`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskResult {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// How the answer reaches the reviewer.
    pub note: String,
}

impl AskResult {
    /// A recorded question.
    pub fn recorded() -> AskResult {
        AskResult {
            schema_version: SCHEMA_VERSION,
            api_version: API_VERSION,
            note: "recorded. An agent running `symbol-gate feedback` will be told what you asked \
                   and where to write the answer."
                .to_string(),
        }
    }
}

/// The body of `POST /rescan`, which carries no arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RescanRequest {}

/// One open pull request offered for review on the index page.
///
/// The title and author come from outside the process — whatever the PR-list
/// script printed — so both are put through [`sanitize_message`] on the way in:
/// collapsed to one bounded line with no absolute path, the same hygiene every
/// other externally sourced string on the wire gets. The number and the date
/// are the script's own, not the PR author's, and pass through unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullView {
    /// The pull request number, as `#<number>` and as the `pr` query value.
    pub number: u64,
    /// The pull request title.
    pub title: String,
    /// Who opened it, as a plain account handle.
    pub author: String,
    /// When it last changed, an ISO-8601 instant from the listing tool.
    pub updated_at: String,
}

impl PullView {
    /// Build one entry, sanitizing the two externally sourced strings.
    pub fn new(number: u64, title: &str, author: &str, updated_at: &str) -> PullView {
        PullView {
            number,
            title: sanitize_message(title),
            author: sanitize_message(author),
            updated_at: sanitize_message(updated_at),
        }
    }
}

/// The response to `GET /pulls`: the open pull requests, newest listing first.
///
/// Empty — never an error — when this deployment has no PR-list script: a
/// review server for one checkout simply offers no pull requests to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsResponse {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// The open pull requests, in the order the listing tool returned them.
    pub pulls: Vec<PullView>,
}

impl PullsResponse {
    /// Wrap a list of pull requests.
    pub fn new(pulls: Vec<PullView>) -> PullsResponse {
        PullsResponse { schema_version: SCHEMA_VERSION, api_version: API_VERSION, pulls }
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Every code the web layer classifies itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebErrorCode {
    /// `X-Symbol-Gate-Api` is not the version this build speaks.
    IncompatibleVersion,
    /// Malformed JSON, a missing field, or the wrong method.
    BadRequest,
    /// No live session token, so the request may not proceed.
    Unauthorized,
    /// No such route, or no such symbol.
    NotFound,
    /// The request body is over the limit.
    PayloadTooLarge,
    /// An unexpected failure.
    Internal,
}

impl WebErrorCode {
    /// The stable wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            WebErrorCode::IncompatibleVersion => "incompatible_version",
            WebErrorCode::BadRequest => "bad_request",
            WebErrorCode::Unauthorized => "unauthorized",
            WebErrorCode::NotFound => "not_found",
            WebErrorCode::PayloadTooLarge => "payload_too_large",
            WebErrorCode::Internal => "internal",
        }
    }

    /// The HTTP status this code is reported with.
    pub fn status(self) -> u16 {
        match self {
            WebErrorCode::IncompatibleVersion | WebErrorCode::BadRequest => 400,
            WebErrorCode::Unauthorized => 401,
            WebErrorCode::NotFound => 404,
            WebErrorCode::PayloadTooLarge => 413,
            WebErrorCode::Internal => 500,
        }
    }
}

/// One structured identifier attached to a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailView {
    /// What the value identifies.
    pub kind: String,
    /// The identifier itself.
    pub value: String,
}

impl DetailView {
    /// Project one core detail onto the wire.
    pub fn from_core(detail: &ErrorDetail) -> DetailView {
        let (kind, value) = match detail {
            ErrorDetail::Symbol(value) => ("symbol", value.clone()),
            ErrorDetail::Item(value) => ("item", value.clone()),
            ErrorDetail::File(value) => ("file", value.clone()),
            ErrorDetail::Note(value) => ("note", value.clone()),
            ErrorDetail::Extractor(value) => ("extractor", value.clone()),
        };
        DetailView { kind: kind.to_string(), value: sanitize_message(&value) }
    }
}

/// A failure, as the browser sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// A stable wire code.
    pub code: String,
    /// One sanitized line. Never a path, signer output, or key material.
    pub message: String,
    /// Structured identifiers, when the failure names any.
    pub details: Vec<DetailView>,
}

/// The body of any failing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    /// Payload schema version.
    pub schema_version: u32,
    /// Protocol version.
    pub api_version: u32,
    /// The failure itself.
    pub error: ErrorBody,
}

impl ErrorResponse {
    /// Build a failure the web layer classified itself.
    pub fn from_web(code: WebErrorCode, message: &str) -> (u16, ErrorResponse) {
        (
            code.status(),
            ErrorResponse {
                schema_version: SCHEMA_VERSION,
                api_version: API_VERSION,
                error: ErrorBody {
                    code: code.as_str().to_string(),
                    message: sanitize_message(message),
                    details: Vec::new(),
                },
            },
        )
    }

    /// Build a failure the core classified.
    pub fn from_core(error: &symbol_gate_core::Error) -> (u16, ErrorResponse) {
        (
            status_for(error.code),
            ErrorResponse {
                schema_version: SCHEMA_VERSION,
                api_version: API_VERSION,
                error: ErrorBody {
                    code: error.code.as_str().to_string(),
                    message: sanitize_message(&error.message),
                    details: error.details.iter().map(DetailView::from_core).collect(),
                },
            },
        )
    }
}

/// The HTTP status one core code is reported with.
///
/// Exhaustive on purpose: a new core variant must be a compile error here,
/// never a silent 500, because a blanket 500 sends an operator hunting a crash
/// that did not happen.
pub fn status_for(code: ErrorCode) -> u16 {
    use ErrorCode::*;
    match code {
        InvalidArgument | Malformed => 400,
        Io => 500,
        // Stored evidence disagrees with the current state, or the repository
        // cannot be read at all: a finding, not a fault.
        SignatureInvalid | SignerUntrusted | ApprovalEvidenceInvalid | SurfaceMismatch
        | CoverageUncovered | CoverageDuplicateClaim | CoverageUnindexed | CoverageUnsupported
        | ExtractionFailed | ExtractionIncomplete | PolicyInvalid | PolicyChanged
        | NotInitialized | AlreadyInitialized | TrustedKeyMissing => 409,
    }
}

/// Collapse a message to one bounded line with no absolute path in it.
///
/// Applied to every message that reaches the browser. A signer's stderr, a
/// serde parse failure, and an `Error::io` message all carry absolute paths,
/// and all three can reach a route.
pub fn sanitize_message(message: &str) -> String {
    let single_line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = redact_paths(&single_line);
    truncate_chars(&redacted, MAX_MESSAGE_CHARS)
}

/// Replace every absolute-looking path with [`REDACTED_PATH`].
fn redact_paths(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    for token in message.split(' ') {
        if !out.is_empty() {
            out.push(' ');
        }
        if looks_absolute(token) {
            // Keep trailing punctuation: a redacted path in the middle of a
            // sentence should still read as a sentence.
            let trimmed = token.trim_end_matches(['.', ',', ':', ';']);
            out.push_str(REDACTED_PATH);
            out.push_str(&token[trimmed.len()..]);
        } else {
            out.push_str(token);
        }
    }
    out
}

/// Whether a token is a filesystem path this build must not disclose.
fn looks_absolute(token: &str) -> bool {
    if token.starts_with('/') || token.starts_with("~/") {
        return true;
    }
    // `C:/Users/...` and `C:\Users\...`.
    let bytes = token.as_bytes();
    bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

/// Truncate to a character count, never a byte offset.
fn truncate_chars(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((offset, _)) => text[..offset].to_string(),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_web_code_has_a_wire_string_and_a_status() {
        for (code, wire, status) in [
            (WebErrorCode::IncompatibleVersion, "incompatible_version", 400),
            (WebErrorCode::BadRequest, "bad_request", 400),
            (WebErrorCode::NotFound, "not_found", 404),
            (WebErrorCode::PayloadTooLarge, "payload_too_large", 413),
            (WebErrorCode::Internal, "internal", 500),
        ] {
            assert_eq!(code.as_str(), wire);
            assert_eq!(code.status(), status);
        }
    }

    #[test]
    fn an_absolute_path_never_reaches_the_browser() {
        assert_eq!(
            sanitize_message("cannot read /Users/x/.ssh/id_ed25519: No such file"),
            "cannot read <path>: No such file"
        );
        assert_eq!(sanitize_message("cannot open C:/Users/someone/x"), "cannot open <path>");
        assert_eq!(
            sanitize_message("configured signer ~/.local/bin/sign"),
            "configured signer <path>"
        );
    }

    #[test]
    fn a_repository_relative_path_is_left_alone_because_it_leaks_nothing() {
        assert_eq!(
            sanitize_message("policy at .symbol-gate/policy.toml is malformed"),
            "policy at .symbol-gate/policy.toml is malformed"
        );
    }

    #[test]
    fn a_transcript_collapses_to_one_bounded_line() {
        let transcript = "Signing failed.\n\tstderr: cannot open /Users/x/k.pem\n\nexit 1\r\n";
        let sanitized = sanitize_message(transcript);
        assert!(!sanitized.contains('\n'));
        assert!(!sanitized.contains("/Users"));
        assert_eq!(sanitized, "Signing failed. stderr: cannot open <path> exit 1");
    }

    #[test]
    fn truncation_counts_characters_not_bytes() {
        let wide = "é".repeat(MAX_MESSAGE_CHARS * 2);
        assert_eq!(sanitize_message(&wide).chars().count(), MAX_MESSAGE_CHARS);
    }

    /// Storing is not verifying, and the response says so in the response.
    #[test]
    fn a_sign_result_carries_only_the_count_and_the_versions() {
        let json = serde_json::to_string(&SignResult::stored(3)).unwrap();
        assert!(json.contains(r#""stored":3"#), "{json}");
        // No disclaimer riding along: nothing ever read it off this response.
        assert!(!json.contains("note"), "{json}");
    }

    #[test]
    fn a_sign_request_carries_a_batch_of_events() {
        let request: SignRequest = serde_json::from_str(
            r#"{"events":[{"id":"aa","pubkey":"bb","kind":29999,"created_at":1,
                "tags":[["symbol","a::B"]],"content":"pub struct B;","sig":"cc"}]}"#,
        )
        .unwrap();
        assert_eq!(request.events.len(), 1);
        assert_eq!(request.events[0].content, "pub struct B;");
    }

    #[test]
    fn every_core_code_maps_to_a_status_that_is_honest_about_whose_problem_it_is() {
        assert_eq!(status_for(ErrorCode::Io), 500);
        assert_eq!(status_for(ErrorCode::InvalidArgument), 400);
        assert_eq!(status_for(ErrorCode::NotInitialized), 409);
        assert_eq!(status_for(ErrorCode::SurfaceMismatch), 409);
    }
}

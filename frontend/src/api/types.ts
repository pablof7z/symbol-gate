/**
 * The versioned review protocol types.
 *
 * Source of truth: `docs/REVIEW-API.md`. This is the TypeScript half of that
 * contract; `crates/symbol-gate-web/src/wire.rs` is the Rust half. They are
 * written together and must stay byte-compatible. When they disagree, the
 * document wins.
 *
 * Pure type declarations and const arrays only: no imports and no runtime
 * dependencies, so this file is importable before the rest of the frontend
 * exists. `foo?: T` mirrors a Rust field that is omitted when absent;
 * `foo: T | null` mirrors one that is always emitted and may be null.
 *
 * # What is not here
 *
 * There is no review item, no decision, no readiness and no revision, because
 * there is no review state. A symbol is approved when a trusted key has signed
 * exactly its current declaration, which is derived from the repository rather
 * than tracked on the wire.
 */

/** The protocol version. A mismatch is a hard failure, never a degradation. */
export const API_VERSION = 1;

/** The payload schema version carried alongside {@link API_VERSION}. */
export const SCHEMA_VERSION = 1;

/** The request header that carries {@link API_VERSION}. */
export const API_VERSION_HEADER = "X-Symbol-Gate-Api";

// ---------------------------------------------------------------------------
// Enumerations
//
// Each is a const array plus a union derived from it, so runtime validation and
// exhaustive switches are both possible from one declaration.
// ---------------------------------------------------------------------------

/** Every declaration role Symbol Gate models, in the core's stable order. */
export const SYMBOL_KINDS = [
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
] as const;

/** The declaration role of a symbol, normalized across languages. */
export type SymbolKind = (typeof SYMBOL_KINDS)[number];

/** Every declared visibility, normalized across languages. */
export const VISIBILITIES = [
  "public",
  "package",
  "module",
  "protected",
  "private",
  "unspecified",
] as const;

/** Declared visibility, normalized across languages. */
export type Visibility = (typeof VISIBILITIES)[number];

/** Every normalized declaration role a shape can take. */
export const SHAPE_FORMS = [
  "container",
  "type_decl",
  "contract_decl",
  "callable",
  "data_member",
  "variant",
  "parameter_decl",
  "macro_decl",
  "unclassified",
] as const;

/** The normalized declaration role of a symbol. */
export type ShapeForm = (typeof SHAPE_FORMS)[number];

/** Every place in a declaration a type occurrence can appear. */
export const TYPE_REF_ROLES = [
  "declared_type",
  "return_type",
  "payload",
  "bound",
  "implements",
  "extends",
] as const;

/** Where in a declaration a type occurrence appeared. */
export type TypeRefRole = (typeof TYPE_REF_ROLES)[number];

/** Every kind of structured identifier an error detail can carry. */
export const DETAIL_KINDS = ["symbol", "item", "file", "note", "extractor"] as const;

/** What one structured error detail identifies. */
export type DetailKind = (typeof DETAIL_KINDS)[number];

/** Every core error code, in `symbol_gate_core::ErrorCode` declaration order. */
export const CORE_ERROR_CODES = [
  "not_initialized",
  "already_initialized",
  "policy_invalid",
  "policy_changed",
  "coverage_uncovered",
  "coverage_duplicate_claim",
  "coverage_unindexed",
  "coverage_unsupported",
  "extraction_failed",
  "extraction_incomplete",
  "signature_invalid",
  "signer_untrusted",
  "trusted_key_missing",
  "approval_evidence_invalid",
  "surface_mismatch",
  "io",
  "malformed",
  "invalid_argument",
] as const;

/** A core error code, passed through unchanged. */
export type CoreErrorCode = (typeof CORE_ERROR_CODES)[number];

/** Every code the web layer classifies itself, before the core is reached. */
export const WEB_ERROR_CODES = [
  "incompatible_version",
  "bad_request",
  "unauthorized",
  "not_found",
  "payload_too_large",
  "internal",
] as const;

/** A failure the web layer classified itself. */
export type WebErrorCode = (typeof WEB_ERROR_CODES)[number];

/** Every code that can appear in an error envelope. */
export const WIRE_ERROR_CODES = [...CORE_ERROR_CODES, ...WEB_ERROR_CODES] as const;

/**
 * Any code that can appear in an error envelope.
 *
 * Closed on purpose, so a `switch` over it narrows. A response carrying a code
 * this build does not know is a version mismatch, not a value to widen for.
 */
export type WireErrorCode = CoreErrorCode | WebErrorCode;

// ---------------------------------------------------------------------------
// Symbols
// ---------------------------------------------------------------------------

/** A language-neutral description of what a declaration declares. */
export interface Shape {
  /** The normalized declaration role. */
  form: ShapeForm;
  /** Normalized declared type text, absent when the declaration has none. */
  declared_type?: string;
  /** Normalized return type text, absent when the declaration has none. */
  return_type?: string;
  /** Normalized enum variant payload text, absent when there is none. */
  payload?: string;
  /** Normalized default value text, absent when the language declares none. */
  default_value?: string;
  /** Sorted declaration modifiers. Always present, possibly empty. */
  modifiers: string[];
  /** Sorted declared bounds or extends clauses. Always present, possibly empty. */
  bounds: string[];
}

/**
 * What a type occurrence resolves to.
 *
 * Only `resolved` is rendered as a navigable control; `external` and
 * `unresolved` stay plain, non-interactive text.
 */
export type TypeRefTarget =
  | { kind: "resolved"; symbol_key: string }
  | { kind: "external"; moniker: string }
  | { kind: "unresolved" };

/** One type occurrence from a declaration's shape. */
export interface TypeReference {
  /** Where in the declaration the occurrence appeared. */
  role: TypeRefRole;
  /** The type text as written. */
  text: string;
  /** What the occurrence resolves to. */
  target: TypeRefTarget;
}

/** What an intra-doc link resolves to. */
export type DocLinkTarget =
  | { kind: "resolved"; symbol_key: string }
  | { kind: "external"; moniker: string }
  | { kind: "unresolved" };

/** One intra-doc link from a symbol's documentation. */
export interface DocLink {
  /** The link text as written. */
  text: string;
  /** What the link resolves to. */
  target: DocLinkTarget;
}

/**
 * One declaration shown inline on the row of the declaration that owns it.
 *
 * A parameter, a variant and a field **are** the declaration that owns them:
 * they sit inside its signed text, so approving the owner covers them and
 * nothing is ever signed twice. They have no row and nothing to sign.
 *
 * `key` is the member's own canonical key, so a type occurrence that resolves
 * to a member is still findable — by scanning `nodes[].members[]` rather than
 * `nodes[]`.
 */
export interface MemberView {
  /** The member's own canonical key. */
  key: string;
  /** The declared name. */
  name: string;
  /** The declaration role. */
  kind: SymbolKind;
  /** The normalized declaration shape. */
  shape: Shape;
  /** The one-line source-owned summary. */
  summary: string | null;
  /** Sorted type occurrences from this member's declaration. */
  type_references: TypeReference[];
}

/**
 * One row of the deterministic projection.
 *
 * The frontend never invents rows and never inserts a node the server did not
 * send.
 */
export interface TreeNode {
  /** The canonical key. */
  key: string;
  /** The row's parent, or null for a root. */
  parent_key: string | null;
  /** The declared name. */
  name: string;
  /** The declaration role. */
  kind: SymbolKind;
  /** The declared visibility. */
  visibility: Visibility;
  /** The one-line source-owned summary. */
  summary: string | null;
  /** The normalized declaration shape. */
  shape: Shape;
  /** Sorted type occurrences from this declaration. */
  type_references: TypeReference[];
  /**
   * Signed labels attached to this exact symbol.
   *
   * Read-only: labels come from the policy, and nothing in this application
   * edits them.
   */
  labels: string[];
  /** Whether the declaration was generated rather than authored. */
  generated: boolean;
  /** Whether any other row names this key as its parent. */
  has_children: boolean;
  /** Declarations that are part of this one, in declaration order. */
  members: MemberView[];
  /** Extended Markdown documentation beyond the summary. */
  extended_documentation: string | null;
  /** Intra-doc links written in this symbol's own documentation. */
  doc_links: DocLink[];

  /**
   * Whether a human approves this declaration on its own.
   *
   * False for a row that is part of another declaration, and for a row the
   * policy excludes. Such a row is context: selectable, readable, never signed.
   */
  reviewable: boolean;
  /**
   * The readable path, and the `symbol` tag on this declaration's event.
   *
   * Null when the row is not separately approvable.
   */
  symbol: string | null;
  /**
   * The exact text a signature must cover, null when not approvable.
   *
   * **Signed verbatim.** The page must not reformat, re-indent, or
   * re-serialize it: a signature covers bytes, and one changed space is a
   * different declaration.
   */
  declaration: string | null;
  /**
   * Whether some stored event already covers this exact declaration.
   *
   * **Stored evidence, never authorization.** Nothing behind this consulted a
   * trusted key, and a coding agent that controls the repository can write any
   * event it likes. Never render it as "approved" — `symbol-gate verify` is the
   * only thing that decides.
   */
  signed: boolean;
  /** The reviewer's open question about this symbol, if any. */
  question: string | null;
  /** The agent's answer, read from the note file, if one has been written. */
  note: string | null;
}

// ---------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------

/** The repository under review. */
export interface RepositoryView {
  /** The repository's stable identity. */
  id: string;
  /** The repository root directory's file name. Never an absolute path. */
  display_name: string;
}

/** Which symbols the policy makes separately approvable. */
export interface ReviewPolicyState {
  /** Kinds that are extracted but are never approved on their own. */
  excluded_kinds: SymbolKind[];
  /** Whether a symbol whose declared visibility is private is excluded. */
  exclude_non_public: boolean;
}

/**
 * The extraction policy in force.
 *
 * The policy decides which symbols are reviewable at all, so it is signed like
 * any declaration. `signed` is the same kind of claim as a node's: stored
 * evidence, not authorization.
 */
export interface PolicyState {
  /** Digest of the canonical policy projection. */
  digest: string;
  /** Whether some stored event covers the current policy projection. */
  signed: boolean;
  /** Which symbols the policy makes separately approvable. */
  review: ReviewPolicyState;
}

/** The complete review surface. */
export interface SessionView {
  /** The repository under review. */
  repository: RepositoryView;
  /** The policy in force, and whether it is signed. */
  policy: PolicyState;
  /** The deterministic symbol tree, in pre-order. */
  nodes: TreeNode[];
}

/** Why the webapp cannot show a tree at all. */
export interface BlockingView {
  /** A core `ErrorCode` wire string. */
  code: string;
  /** One sanitized line naming the concrete cause. */
  message: string;
  /** A runnable recovery command, when one applies. */
  remedy: string | null;
}

/**
 * The response to `GET /session`.
 *
 * `blocked` is an application state, not a transport error: it arrives with
 * HTTP 200 and is the one blocking screen shown instead of a partial tree.
 */
export type SessionResponse =
  | { state: "ready"; schema_version: 1; api_version: 1; session: SessionView }
  | { state: "blocked"; schema_version: 1; api_version: 1; blocking: BlockingView };

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------

/**
 * A NIP-01 event awaiting the reviewer's signature.
 *
 * Kind 29999 is in the ephemeral range, which relays are specified not to
 * store: Symbol Gate publishes nothing, and an approval that leaked cannot
 * quietly become part of someone's feed.
 *
 * There is no `d` tag, no repository id, and no protocol marker. A signature
 * says a trusted key approved this declaration text, which is true wherever
 * that text appears.
 */
export interface UnsignedEvent {
  /** Always 29999. */
  kind: number;
  /** Seconds since the Unix epoch. Envelope metadata; never in a comparison. */
  created_at: number;
  /** `[["symbol", "<path>"]]`. */
  tags: string[][];
  /** One symbol's declaration, verbatim. Not a digest of it. */
  content: string;
}

/** A signed NIP-01 event, exactly as the extension returned it. */
export interface SignedEvent extends UnsignedEvent {
  /** Lowercase hex event id. */
  id: string;
  /** Lowercase hex x-only public key of the signer. */
  pubkey: string;
  /** Lowercase hex BIP-340 Schnorr signature. */
  sig: string;
}

/**
 * The body of `POST /sign`.
 *
 * One event per symbol. Batching exists only so the extension prompts once
 * rather than once per declaration; each event stands alone as evidence.
 */
export interface SignRequest {
  /** Every event the reviewer signed in this sitting. */
  events: SignedEvent[];
}

/**
 * The result of `POST /sign`.
 *
 * No `note`: storing was never verifying, but nothing here ever read a
 * disclaimer carried on this response to say so — `SignButton`'s own toast
 * (`VERIFY_NOTE`) says it where a reviewer actually sees it.
 */
export interface SignResult {
  /** Payload schema version. */
  schema_version: 1;
  /** Protocol version. */
  api_version: 1;
  /** How many events were written into the repository. */
  stored: number;
}

/** The body of `POST /ask`. */
export interface AskRequest {
  /** The readable symbol path being asked about. */
  symbol: string;
  /** What the reviewer wants explained. */
  question: string;
}

/** The result of `POST /ask`. */
export interface AskResult {
  /** Payload schema version. */
  schema_version: 1;
  /** Protocol version. */
  api_version: 1;
  /** How the answer reaches the reviewer. */
  note: string;
}

/** The body of `POST /rescan`, which carries no arguments. */
export type RescanRequest = Record<string, never>;

/** One open pull request offered for review on the index page. */
export interface PullView {
  /** The pull request number, shown as `#<number>` and used as the `pr` link. */
  number: number;
  /** The pull request title. */
  title: string;
  /** Who opened it, as a plain account handle. */
  author: string;
  /** When it last changed, an ISO-8601 instant from the listing tool. */
  updated_at: string;
}

/** The result of `GET /pulls`. */
export interface PullsResponse {
  /** Payload schema version. */
  schema_version: 1;
  /** Protocol version. */
  api_version: 1;
  /** The open pull requests, in the order the listing tool returned them. */
  pulls: PullView[];
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/** One structured identifier attached to a failure. */
export interface DetailView {
  /** What the value identifies. */
  kind: DetailKind;
  /** The identifier itself. */
  value: string;
}

/** A failure, as the browser sees it. */
export interface ErrorBody {
  /** A stable wire code. */
  code: WireErrorCode;
  /** One sanitized line. Never a path, signer output, or key material. */
  message: string;
  /** Structured identifiers, when the failure names any. */
  details: DetailView[];
}

/** The body of any failing request. */
export interface ErrorResponse {
  /** Payload schema version. */
  schema_version: 1;
  /** Protocol version. */
  api_version: 1;
  /** The failure itself. */
  error: ErrorBody;
}

// ---------------------------------------------------------------------------
// Event stream
//
// Events are advisory and carry no revision, because there is no session to be
// a revision of. The client never applies an incremental patch from an event;
// it refetches the complete session.
// ---------------------------------------------------------------------------

/** Every reason the session changed. */
export const EVENT_CATEGORIES = [
  "feedback",
  "rescan",
  "signing",
  "extraction",
  "blocked",
] as const;

/** Why the session changed. */
export type EventCategory = (typeof EVENT_CATEGORIES)[number];

/** The `session` event: an instruction to refetch, and nothing else. */
export interface SessionEvent {
  /** Why the session changed. */
  category: EventCategory;
}

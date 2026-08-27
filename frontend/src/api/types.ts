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

/** Every thing that can happen to one canonical key. */
export const DIFF_OPS = ["added", "removed", "changed"] as const;

/** What happened to one canonical key. */
export type DiffOp = (typeof DIFF_OPS)[number];

/** Every decision a reviewer can have recorded on one item digest. */
export const DECISIONS = ["pending", "approved", "feedback_requested"] as const;

/** The reviewer's decision on one exact review-item digest. */
export type Decision = (typeof DECISIONS)[number];

/** Whether a projected row is a current symbol or one the change removes. */
export const PRESENCES = ["current", "removed"] as const;

/** Which surface a projected row comes from. */
export type Presence = (typeof PRESENCES)[number];

/** Whether signing would adopt a baseline or accept a change. */
export const SESSION_MODES = ["baseline", "change"] as const;

/** What signing this session would produce. */
export type SessionMode = (typeof SESSION_MODES)[number];

/** Which surface a symbol lookup found the symbol in. */
export const SYMBOL_SOURCES = ["current", "approved"] as const;

/** Where `GET /symbol` found the symbol. */
export type SymbolSource = (typeof SYMBOL_SOURCES)[number];

/** Every kind of structured identifier an error detail can carry. */
export const DETAIL_KINDS = ["symbol", "item", "file", "note", "extractor"] as const;

/**
 * What one structured error detail identifies.
 *
 * `extractor` is absent from the table in `docs/REVIEW-API.md` but is a real
 * `symbol_gate_core::ErrorDetail` variant, so the Rust half emits it.
 */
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
  "no_baseline",
  "session_missing",
  "session_stale",
  "note_stale",
  "not_ready_to_sign",
  "item_not_found",
  "summary_missing",
  "signer_untrusted",
  "signature_invalid",
  "signature_invalid",
  "signer_untrusted",
  "trusted_key_missing",
  "approval_evidence_invalid",
  "repository_mismatch",
  "approval_stale",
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
// Response types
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
  /** Deterministic displayed text of the occurrence. */
  text: string;
  /** What the occurrence resolves to. */
  target: TypeRefTarget;
}

/** Where an intra-doc link resolves to. */
export type DocLinkTarget =
  | { kind: "resolved"; symbol_key: string }
  | { kind: "external"; moniker: string }
  | { kind: "unresolved" };

/** One intra-doc link from a symbol's documentation. */
export interface DocLink {
  /** The link text as written, e.g. `RelayUrl` from [`RelayUrl`]. */
  text: string;
  /** What the link resolves to. */
  target: DocLinkTarget;
}

/**
 * One row of the deterministic projection.
 *
 * `nodes` arrives in pre-order; the index in that array is the canonical tree
 * order. The frontend never invents a row and never inserts a node the server
 * did not send.
 */
export interface TreeNode {
  /** Canonical identity of the symbol. */
  key: string;
  /** Actual parent identity; `null` marks a root row. */
  parent_key: string | null;
  /** Declared name as written in source. */
  name: string;
  /** Declaration role. */
  kind: SymbolKind;
  /** Normalized declared visibility. */
  visibility: Visibility;
  /** Source-owned one-line summary; `null` when source supplies none. */
  summary: string | null;
  /** Normalized declaration shape. */
  shape: Shape;
  /** Sorted type occurrences from this declaration. */
  type_references: TypeReference[];
  /** Signed labels attached to this exact symbol. */
  labels: string[];
  /** Whether the declaration was produced by a repository-owned generator. */
  generated: boolean;
  /** Whether the row comes from the current or the approved surface. */
  presence: Presence;
  /** Whether this row is one independently approvable unit of review work. */
  reviewable: boolean;
  /** The review item this row decides; `null` exactly when not reviewable. */
  item_id: string | null;
  /** Whether another row in `nodes` names this key as its parent. */
  has_children: boolean;
  /**
   * Source-owned prose beyond the one-line summary, `null` when there is none.
   *
   * Never rendered in a tree row: the row carries one line, and a paragraph
   * there would bury the names the reviewer is scanning. The inspector shows it
   * for the selected symbol.
   */
  extended_documentation: string | null;
  /** Intra-doc links from the symbol's documentation. */
  doc_links: DocLink[];
}

/** One canonical field that differs between the approved and current node. */
export interface CanonicalChange {
  /** Canonical field name from `symbol_gate_core::diff::changed_fields`. */
  field: string;
  /** Rendered one-line value on the approved side; `null` when absent there. */
  before: string | null;
  /** Rendered one-line value on the current side; `null` when absent there. */
  after: string | null;
}

/** Whether a review item carries everything approval requires. */
export type Completeness =
  | { state: "complete" }
  | { state: "missing_summary"; symbol_key: string };

/** Reviewer feedback as the browser sees it. */
export interface FeedbackView {
  /** Reviewer-supplied text, exactly as the core normalized it. */
  message: string;
}

/** One unit of review work with its decision state. */
export interface ReviewItemView {
  /** Stable item id. */
  id: string;
  /** The digest an approval binds to. */
  digest: string;
  /** What happened to the symbol. */
  operation: DiffOp;
  /** The canonical key under review. */
  symbol_key: string;
  /** The reviewer's decision. */
  decision: Decision;
  /** Mirrors `Completeness::is_approvable()`. */
  approvable: boolean;
  /** Whether the item carries everything approval requires. */
  completeness: Completeness;
  /** Canonical fields that differ. Empty for `added` and `removed`. */
  changes: CanonicalChange[];
  /** Unresolved reviewer feedback; `null` when there is none. */
  feedback: FeedbackView | null;
  /** Feedback carried from a superseded item. Context only, never a decision. */
  carried_feedback: FeedbackView[];
  /** Repository-relative path of this symbol's Markdown note. */
  note_path: string;
}

/** Why a session is or is not ready to sign. */
export interface Readiness {
  /** Whether every current item is approved with no unresolved feedback. */
  ready: boolean;
  /** Ids of items still awaiting a decision. */
  pending: string[];
  /** Ids of items with unresolved feedback. */
  feedback_requested: string[];
  /** Ids of items that cannot be approved because a summary is missing. */
  incomplete: string[];
  /**
   * One concise sentence naming the blockers; `null` exactly when ready.
   *
   * Shown only on demand, in the disabled `Sign` button's tooltip.
   */
  blocking_reason: string | null;
}

/**
 * The extraction policy in force, and whether it moved since the signature.
 *
 * A signature binds the policy digest as well as the surface digest, and a
 * policy edit can be consequential while producing no symbol change at all.
 * When `changed_since_signed` is true the UI states that the policy changed and
 * lists `changed_fields`, even when `nodes` is otherwise unremarkable, and
 * `/sign` refuses without `accept_policy_change`.
 */
export interface PolicyState {
  /** Digest of the policy in force when the session was derived. */
  digest: string;
  /** Whether the policy differs from the one the last signature bound. */
  changed_since_signed: boolean;
  /**
   * Canonical policy field names that differ.
   *
   * Deliberately not a union: the vocabulary is the core's, and a name this
   * build does not recognize is rendered as itself rather than dropped — the
   * same rule as a review item's dotted `changed_fields`.
   */
  changed_fields: string[];
  /**
   * Which symbols this policy makes separately approvable at all.
   *
   * `null` — or absent — means the document does not state the rule, not that
   * every symbol is approvable. A session written before the field existed says
   * nothing here, and a client that was not told the rule applies none of it.
   */
  review?: ReviewPolicyState | null;
}

/**
 * Which symbols the signed policy makes separately approvable at all.
 *
 * A different question from whether a row has a review item *now*. A row with
 * `reviewable: false` is one of two unrelated things, and nothing else on the
 * wire separates them:
 *
 * - the policy includes it, so it could have had an item and simply did not
 *   change — unchanged context, worth a row;
 * - the policy excludes it, so nobody can ever approve it — noise in a review
 *   tree, and elided.
 *
 * The symbol stays in `nodes`, in search, and in the signed surface either way.
 * The surface is signed precisely so that a private symbol cannot change
 * silently; this decides only what gets a *row*.
 *
 * Mirrors `symbol_gate_core::policy::ReviewablePolicy`, which is the source of
 * truth for the rule {@link isPolicyReviewable} applies.
 */
export interface ReviewPolicyState {
  /** Kinds that are extracted and signed but are never their own review item. */
  excluded_kinds: SymbolKind[];
  /** Whether a symbol whose declared visibility is *known* private is excluded. */
  exclude_non_public: boolean;
}

/** How a repository identifies itself to the browser. */
export interface RepositoryView {
  /** The repository's stable identity from its policy. */
  id: string;
  /** The repository root directory's file name. Never an absolute path. */
  display_name: string;
}

/** The complete review surface for one revision. */
export interface SessionView {
  /** The repository under review. */
  repository: RepositoryView;
  /** Whether signing would adopt a baseline or accept a change. */
  mode: SessionMode;
  /**
   * The session revision every mutation is checked against.
   *
   * Owned by the core, starting at 1 and incremented on every mutation. The web
   * layer never computes it.
   */
  revision: number;
  /** Digest of the current canonical surface. */
  surface_digest: string;
  /** Where the next signature sits in this repository's approval history. */
  approval: ApprovalState;
  /** The policy in force, and whether it moved since the last signature. */
  policy: PolicyState;
  /** Why the session is or is not ready to sign. */
  readiness: Readiness;
  /** The deterministic symbol tree, in pre-order. */
  nodes: TreeNode[];
  /** One entry per unit of review work. */
  items: ReviewItemView[];
}

/**
 * Where the next signature sits in this repository's approval history.
 *
 * The page composes the statement it signs, so it needs every field that
 * statement carries. Almost all of them are already in the session — the
 * repository id, the surface digest, the policy digest, the mode, and every
 * node — but these two come from stored approval evidence, which the browser
 * has never seen and must not be asked to guess. Sending them trusts the
 * browser with nothing: what it signs is checked against a fresh scan on the
 * way back in, so a client that invents a sequence has forged a statement the
 * repository refuses.
 */
export interface ApprovalState {
  /** The sequence the next approval will claim. 1 for a baseline. */
  next_sequence: number;
  /** Digest of the surface the last signature approved; null for a baseline. */
  previous_surface_digest: string | null;
}

/** Why the webapp cannot show a tree at all. */
export interface BlockingView {
  /** A core `ErrorCode` wire string. */
  code: WireErrorCode;
  /** One sanitized line explaining the condition. */
  message: string;
  /** A runnable command such as `symbol-gate init`; `null` when none applies. */
  remedy: string | null;
}

/**
 * The response to `GET /session`.
 *
 * `blocked` is an application state, not a transport error: it arrives with
 * HTTP 200 and is the one screen shown instead of a partial tree.
 */
export type SessionResponse =
  | {
      state: "ready";
      schema_version: typeof SCHEMA_VERSION;
      api_version: typeof API_VERSION;
      session: SessionView;
    }
  | {
      state: "blocked";
      schema_version: typeof SCHEMA_VERSION;
      api_version: typeof API_VERSION;
      blocking: BlockingView;
    };

/** One ancestor of a looked-up symbol, nearest parent first. */
export interface AncestorView {
  /** The ancestor's canonical key. */
  key: string;
  /** The ancestor's declared name. */
  name: string;
  /** The ancestor's declaration role. */
  kind: SymbolKind;
}

/**
 * The response to `GET /symbol`.
 *
 * May describe a symbol outside the projected tree; `in_projection` tells the
 * frontend whether to move tree selection or open a read-only inspector view.
 */
export interface SymbolView {
  /** Canonical identity of the symbol. */
  key: string;
  /** Declared name as written in source. */
  name: string;
  /** Declaration role. */
  kind: SymbolKind;
  /** Normalized declared visibility. */
  visibility: Visibility;
  /** Source-owned one-line summary; `null` when source supplies none. */
  summary: string | null;
  /** Normalized declaration shape. */
  shape: Shape;
  /** Sorted type occurrences from this declaration. */
  type_references: TypeReference[];
  /** Signed labels attached to this exact symbol. */
  labels: string[];
  /** Actual ancestors, nearest parent first. */
  ancestors: AncestorView[];
  /** Which surface the symbol was found in. */
  source: SymbolSource;
  /** Whether the symbol is a row in the current projection. */
  in_projection: boolean;
  /** The review item deciding this symbol; `null` when it is not reviewable. */
  item_id: string | null;
  /**
   * Source-owned prose beyond the one-line summary, `null` when there is none.
   *
   * Never rendered in a tree row: the row carries one line, and a paragraph
   * there would bury the names the reviewer is scanning. The inspector shows it
   * for the selected symbol.
   */
  extended_documentation: string | null;
  /** Intra-doc links from the symbol's documentation. */
  doc_links: DocLink[];
}

/** One symbol-owned Markdown note. */
export interface NoteView {
  /** The exact canonical symbol key this note belongs to. */
  symbol_key: string;
  /** Repository-relative path with `/` separators. */
  path: string;
  /** Whether the file currently exists. */
  exists: boolean;
  /**
   * SHA-256 of the note file's exact bytes; `null` when the note does not exist.
   *
   * This is the conditional-write token echoed back as `base_revision`.
   */
  revision: string | null;
  /** Raw Markdown with the front matter stripped. */
  body: string;
}

/** The authoritative replacement state every mutation returns. */
export interface MutationResult {
  /** Payload schema version. */
  schema_version: typeof SCHEMA_VERSION;
  /** Protocol version. */
  api_version: typeof API_VERSION;
  /** The session revision after the mutation. */
  revision: number;
  /** The single row that changed; `null` when the projection was replaced. */
  item: ReviewItemView | null;
  /** When true the client must refetch `GET /session`. */
  session_replaced: boolean;
}

/**
 * The outcome of `POST /sign`.
 *
 * On every state but `signed`, and when the reviewer abandons the extension
 * prompt, each review decision survives untouched and no evidence is claimed.
 */
export type SignResult =
  | {
      state: "signed";
      /** Digest of the canonical surface that was signed. */
      surface_digest: string;
      /** The approval sequence this signature advanced to. */
      sequence: number;
      /**
       * The key that signed, as an `npub`.
       *
       * Public information, and the only key identity the browser handles.
       * Never render it as an identity claim: a valid signature proves
       * possession of a key, not that a named person reviewed anything — which
       * an `npub` invites in a way a fingerprint did not.
       */
      signer_pubkey: string;
      /** The session revision after signing. */
      revision: number;
    }
  | {
      state: "blocked";
      /** Why the session is not ready. */
      readiness: Readiness;
      /** One sanitized line naming the blocker. */
      message: string;
    }
  | {
      /**
       * What was signed is not what the repository contains.
       *
       * The finding this design exists to produce. The signature is genuine and
       * the key may well be trusted; the material differs, which means the
       * reviewer read and approved something other than what is here. Never
       * presented as a retry.
       */
      state: "mismatch";
      /** One sanitized line saying what differs. */
      message: string;
      /** The canonical keys of the symbols that differ, sorted. */
      symbols: string[];
    }
  | {
      /**
       * The signature verified, but its key is not trusted.
       *
       * Distinct from an invalid signature on purpose: the cryptography being
       * fine while the key is wrong is a different problem for the reviewer
       * than the cryptography being wrong, and someone who cannot tell them
       * apart cannot tell "add this key" from "something is wrong".
       */
      state: "signer_untrusted";
      /** One sanitized line naming the untrusted key. */
      message: string;
    }
  | {
      /** The event is not a Symbol Gate approval, or its signature is wrong. */
      state: "signature_invalid";
      /** One sanitized line. Never raw signer output and never a path. */
      message: string;
    };

/**
 * A NIP-01 event awaiting the reviewer's signature.
 *
 * Kind 29999 plus the `["symbol-gate", "v1"]` tag are the cross-protocol-reuse
 * defense: a Nostr note the reviewer signed for any other purpose must never
 * verify as an approval. Both are enforced on signing and on verification.
 */
export interface UnsignedEvent {
  /** Always 29999. */
  kind: number;
  /** Seconds since the Unix epoch. Envelope metadata; never in a digest. */
  created_at: number;
  /** `[["d", <repository_id>], ["symbol-gate", "v1"]]`. */
  tags: string[][];
  /**
   * The approval statement, in indented canonical JSON.
   *
   * The reviewed material itself: one entry per approved symbol, with its key,
   * name, kind, declaration shape, and description. Not a digest of it.
   */
  content: string;
}

/**
 * A signed NIP-01 event, exactly as the extension returned it.
 *
 * Sent back verbatim. The event id is the SHA-256 of the NIP-01 serialization
 * of exactly these values, so one re-serialization of `content` breaks the
 * signature by design.
 */
export interface SignedEvent extends UnsignedEvent {
  /** Lowercase hex event id, recomputed by the server rather than trusted. */
  id: string;
  /** Lowercase hex x-only public key of the signer. */
  pubkey: string;
  /** Lowercase hex BIP-340 Schnorr signature. */
  sig: string;
}

/** One reusable feedback message the reviewer saved. */
export interface Preset {
  /** Stable identity of this preset within the reviewer's set. */
  id: string;
  /** The message text inserted into the composer. */
  text: string;
}

/** The response to `GET /presets` and `POST /presets/save`. */
export interface PresetsResponse {
  /** The reviewer's complete preset set, in saved order. */
  presets: Preset[];
}

// ---------------------------------------------------------------------------
// Error envelope
// ---------------------------------------------------------------------------

/** One structured identifier the frontend can act on. */
export interface WireErrorDetail {
  /** What the value identifies. */
  kind: DetailKind;
  /** The identifier itself, sanitized. */
  value: string;
}

/** The body of a failing request. */
export interface WireError {
  /** A core or web-layer error code wire string. */
  code: WireErrorCode;
  /** One sanitized line. Never a path, signer output, or key material. */
  message: string;
  /** Structured identifiers implicated in the failure. */
  details: WireErrorDetail[];
}

/** The complete error envelope any failing request returns. */
export interface ErrorResponse {
  /** Payload schema version. */
  schema_version: typeof SCHEMA_VERSION;
  /** Protocol version. */
  api_version: typeof API_VERSION;
  /** What failed. */
  error: WireError;
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/**
 * The body of `POST /items/approve`, `/items/unapprove`, and
 * `/items/feedback/clear`.
 *
 * Both `item_digest` and `session_revision` are checked; either mismatch is
 * `session_stale` and nothing is written. Approving touches exactly one digest:
 * a UI that wants to approve several items issues several calls.
 */
export interface ItemMutation {
  /** The item to act on. */
  item_id: string;
  /** The digest the reviewer actually looked at. */
  item_digest: string;
  /** The session revision the reviewer believes is current. */
  session_revision: number;
}

/** The body of `POST /items/feedback`. */
export interface FeedbackMutation extends ItemMutation {
  /** What needs to change, in the reviewer's own words. */
  message: string;
}

/** The body of `POST /labels/set`. */
export interface LabelMutation {
  /** The session revision the reviewer believes is current. */
  session_revision: number;
  /** The exact symbol whose labels are replaced. */
  symbol_key: string;
  /** The complete replacement label set. */
  values: string[];
}

/** The body of `POST /notes/save`. */
export interface NotesSave {
  /** The symbol whose note is written. */
  symbol_key: string;
  /** The content digest the editor loaded; `null` when creating the note. */
  base_revision: string | null;
  /** The complete replacement Markdown body. */
  body: string;
}

/** The body of `POST /presets/save`. */
export interface PresetsSave {
  /** The complete replacement preset set. */
  presets: Preset[];
}

/**
 * The body of `POST /sign`.
 *
 * One round trip. The page composes the statement, the extension signs it, and
 * the whole signed event travels here; the local process checks that material
 * against a scan of the repository taken after the signature arrived.
 */
export interface SignRequest {
  /** The session revision the reviewer believes is current. */
  session_revision: number;
  /** The signed event exactly as the extension returned it. */
  event: SignedEvent;
  /**
   * The baseline grandfathering confirmation.
   *
   * Must be true when `mode === "baseline"`; otherwise `/sign` returns
   * `blocked`.
   */
  accept_baseline: boolean;
  /**
   * The policy-change confirmation.
   *
   * Must be true when `policy.changed_since_signed` is true; otherwise `/sign`
   * returns `blocked`. A policy edit that produced no surface change is
   * otherwise invisible to a reviewer looking at an empty diff. These two are
   * the only confirmations in the signing flow; an ordinary reviewed change
   * has neither.
   */
  accept_policy_change: boolean;
}

/** The body of `POST /rescan`, which carries no arguments. */
export type RescanRequest = Record<string, never>;

// ---------------------------------------------------------------------------
// Event stream
//
// Events are advisory. The client never applies an incremental patch from an
// event; it refetches the complete session, and does so again after any
// reconnect rather than assuming it missed nothing.
// ---------------------------------------------------------------------------

/** Every reason the server asks the client to refetch the session. */
export const SESSION_EVENT_CATEGORIES = [
  "approval",
  "feedback",
  "labels",
  "rescan",
  "signing",
  "extraction",
  "blocked",
] as const;

/** Why the session changed. */
export type SessionEventCategory = (typeof SESSION_EVENT_CATEGORIES)[number];

/** Every state the signing flow reports over the event stream. */
export const SIGNING_EVENT_STATES = ["started", "succeeded", "failed"] as const;

/** Where the signing flow has got to. */
export type SigningEventState = (typeof SIGNING_EVENT_STATES)[number];

/** The `hello` event, sent immediately on connect. */
export interface HelloEvent {
  /** The session revision at the moment the stream opened. */
  revision: number;
}

/** The `session` event: refetch `GET /session`. */
export interface SessionEvent {
  /** The session revision the server has advanced to. */
  revision: number;
  /** Why the session changed. */
  category: SessionEventCategory;
}

/** The `note` event: that note changed on disk. */
export interface NoteEvent {
  /** The symbol whose note changed. */
  symbol_key: string;
  /** The note's new content digest; `null` when the note was deleted. */
  revision: string | null;
}

/** The `signing` event. */
export interface SigningEvent {
  /** Where the signing flow has got to. */
  state: SigningEventState;
  /** One sanitized line. Never raw signer output and never a path. */
  message: string;
}

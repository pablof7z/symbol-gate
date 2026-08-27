/**
 * Type-level assertions for `./types`.
 *
 * No runtime behaviour: nothing here is executed, and nothing is exported for
 * anyone to execute. Every check is a compile error waiting to happen — a
 * renamed field, a dropped union member, or an absent-versus-null mistake in
 * `crates/symbol-gate-web/src/wire.rs` makes `tsc` fail here.
 */

import type {
  AskRequest,
  AskResult,
  ErrorResponse,
  MemberView,
  PolicyState,
  RescanRequest,
  SessionResponse,
  SessionView,
  Shape,
  SignedEvent,
  SignRequest,
  SignResult,
  TreeNode,
  TypeRefTarget,
  UnsignedEvent,
} from "./types";
import {
  API_VERSION,
  CORE_ERROR_CODES,
  DETAIL_KINDS,
  SCHEMA_VERSION,
  SHAPE_FORMS,
  SYMBOL_KINDS,
  TYPE_REF_ROLES,
  VISIBILITIES,
  WEB_ERROR_CODES,
} from "./types";

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

const _apiVersion: 1 = API_VERSION;
const _schemaVersion: 1 = SCHEMA_VERSION;

// ---------------------------------------------------------------------------
// Exhaustive switches. Each `never` binding fails to compile the moment a
// union gains a member the switch does not handle.
// ---------------------------------------------------------------------------

function _narrowSessionResponse(response: SessionResponse): string {
  switch (response.state) {
    case "ready":
      return response.session.repository.display_name;
    case "blocked":
      return response.blocking.code;
    default: {
      const unreachable: never = response;
      return unreachable;
    }
  }
}

function _narrowTypeRefTarget(target: TypeRefTarget): string | null {
  switch (target.kind) {
    // Only a resolved target is rendered as a navigable control.
    case "resolved":
      return target.symbol_key;
    case "external":
      return target.moniker;
    case "unresolved":
      return null;
    default: {
      const unreachable: never = target;
      return unreachable;
    }
  }
}

// ---------------------------------------------------------------------------
// Const unions cover every documented member.
// ---------------------------------------------------------------------------

const _symbolKindCount: 25 = SYMBOL_KINDS.length;
const _visibilityCount: 6 = VISIBILITIES.length;
const _shapeFormCount: 9 = SHAPE_FORMS.length;
const _typeRefRoleCount: 6 = TYPE_REF_ROLES.length;
const _detailKindCount: 5 = DETAIL_KINDS.length;
const _coreErrorCodeCount: 19 = CORE_ERROR_CODES.length;
const _webErrorCodeCount: 5 = WEB_ERROR_CODES.length;

// ---------------------------------------------------------------------------
// Shapes. Absent-versus-null is asserted by construction: an omitted `?` field
// compiles, an omitted `| null` field does not.
// ---------------------------------------------------------------------------

/** A shape with every optional field omitted, as the Rust half serializes it. */
const _minimalShape: Shape = {
  form: "unclassified",
  modifiers: [],
  bounds: [],
};

/** A shape with every optional field present. */
const _fullShape: Shape = {
  form: "callable",
  declared_type: "u32",
  return_type: "Result<()>",
  payload: "(u8)",
  default_value: "0",
  modifiers: ["async"],
  bounds: ["Send"],
};

/**
 * A root row.
 *
 * `parent_key`, `symbol`, `declaration`, `question` and `note` are all present
 * and null rather than omitted — a row that is not separately approvable has
 * nothing to sign, and the wire says so explicitly rather than by absence.
 */
const _contextRow: TreeNode = {
  key: "rust::",
  parent_key: null,
  name: "rust",
  kind: "repository",
  visibility: "unspecified",
  summary: null,
  shape: _minimalShape,
  type_references: [],
  labels: [],
  generated: false,
  has_children: true,
  members: [],
  extended_documentation: null,
  doc_links: [],
  reviewable: false,
  symbol: null,
  declaration: null,
  signed: false,
  question: null,
  note: null,
};

/**
 * A reviewable row: `symbol` and `declaration` are non-null exactly when
 * `reviewable` is true, because those two are what an event is built from.
 */
const _reviewableRow: TreeNode = {
  ..._contextRow,
  key: "rust::struct:ReadSource",
  parent_key: "rust::",
  name: "ReadSource",
  kind: "struct",
  visibility: "public",
  summary: "Where a query reads from.",
  has_children: false,
  reviewable: true,
  symbol: "rust::ReadSource",
  declaration: "pub struct ReadSource {\n    relay: Relay,\n}",
  signed: true,
};

/** A row whose declaration the reviewer has asked about and had answered. */
const _answeredRow: TreeNode = {
  ..._reviewableRow,
  question: "Why is this not called Source?",
  note: "`Source` is taken by the trait in `mod source`.",
};

/**
 * A part of a declaration. It has its own key — so a resolved type reference
 * can land on one — and no `reviewable`, `declaration`, or `signed` of its own:
 * it sits inside the owner's signed text.
 */
const _member: MemberView = {
  key: "rust::struct:ReadSource/field:relay",
  name: "relay",
  kind: "field",
  shape: { form: "data_member", declared_type: "Relay", modifiers: [], bounds: [] },
  summary: "The relay to read from.",
  type_references: [
    {
      role: "declared_type",
      text: "Relay",
      target: { kind: "resolved", symbol_key: "rust::struct:Relay" },
    },
  ],
};

const _rowWithMembers: TreeNode = { ..._reviewableRow, members: [_member] };

const _policy: PolicyState = {
  digest: "bbb",
  signed: false,
  review: { excluded_kinds: ["parameter", "enum_variant"], exclude_non_public: true },
};

const _session: SessionView = {
  repository: { id: "repo-1", display_name: "nmp" },
  policy: _policy,
  nodes: [_contextRow, _rowWithMembers],
};

const _readyResponse: SessionResponse = {
  state: "ready",
  schema_version: 1,
  api_version: 1,
  session: _session,
};

const _blockedResponse: SessionResponse = {
  state: "blocked",
  schema_version: 1,
  api_version: 1,
  blocking: {
    code: "not_initialized",
    message: "this repository is not initialized",
    remedy: "symbol-gate init",
  },
};

/** A blocking condition with no runnable remedy still carries the key. */
const _blockedWithoutRemedy: SessionResponse = {
  state: "blocked",
  schema_version: 1,
  api_version: 1,
  blocking: { code: "extraction_failed", message: "the extractor failed", remedy: null },
};

const _errorResponse: ErrorResponse = {
  schema_version: 1,
  api_version: 1,
  error: {
    code: "payload_too_large",
    message: "that batch was too large",
    details: [{ kind: "symbol", value: "rust::struct:ReadSource" }],
  },
};

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------

/**
 * The event a browser hands the extension.
 *
 * One `symbol` tag and nothing else: no `d` tag, no repository id, no protocol
 * marker. `content` is the declaration text verbatim, never a digest of it.
 */
const _unsignedEvent: UnsignedEvent = {
  kind: 29999,
  created_at: 1_735_689_600,
  tags: [["symbol", "rust::ReadSource"]],
  content: "pub struct ReadSource {\n    relay: Relay,\n}",
};

/** A signed event, exactly as a NIP-07 extension returns one. */
const _signedEvent: SignedEvent = {
  ..._unsignedEvent,
  id: "a".repeat(64),
  pubkey: "b".repeat(64),
  sig: "c".repeat(128),
};

/** The whole request body: the events, and nothing that could be stale. */
const _sign: SignRequest = { events: [_signedEvent] };

const _signResult: SignResult = {
  schema_version: 1,
  api_version: 1,
  stored: 1,
  note: "Stored, not verified. Run symbol-gate verify against a trusted key.",
};

const _ask: AskRequest = {
  symbol: "rust::ReadSource",
  question: "Why is this not called Source?",
};

const _askResult: AskResult = {
  schema_version: 1,
  api_version: 1,
  note: "Run symbol-gate ask to read it and answer at the path it prints.",
};

const _rescan: RescanRequest = {};

// Reference every binding so `noUnusedLocals` cannot reject this file.
export type _TypeChecks = [
  typeof _apiVersion,
  typeof _schemaVersion,
  typeof _narrowSessionResponse,
  typeof _narrowTypeRefTarget,
  typeof _symbolKindCount,
  typeof _visibilityCount,
  typeof _shapeFormCount,
  typeof _typeRefRoleCount,
  typeof _detailKindCount,
  typeof _coreErrorCodeCount,
  typeof _webErrorCodeCount,
  typeof _minimalShape,
  typeof _fullShape,
  typeof _contextRow,
  typeof _reviewableRow,
  typeof _answeredRow,
  typeof _member,
  typeof _rowWithMembers,
  typeof _policy,
  typeof _session,
  typeof _readyResponse,
  typeof _blockedResponse,
  typeof _blockedWithoutRemedy,
  typeof _errorResponse,
  typeof _unsignedEvent,
  typeof _signedEvent,
  typeof _sign,
  typeof _signResult,
  typeof _ask,
  typeof _askResult,
  typeof _rescan,
];

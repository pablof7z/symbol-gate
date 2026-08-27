/**
 * Type-level assertions for `./types`.
 *
 * No runtime behaviour: nothing here is executed, and nothing is exported for
 * anyone to execute. Every check is a compile error waiting to happen — a
 * renamed field, a dropped union member, or an absent-versus-null mistake in
 * `crates/symbol-gate-web/src/wire.rs` makes `tsc` fail here.
 *
 * The frontend workspace does not exist yet, so this file has never been
 * type-checked. It is picked up by `npm run typecheck` once F-SCAFFOLD lands.
 */

import type {
  Completeness,
  ErrorResponse,
  FeedbackMutation,
  ItemMutation,
  LabelMutation,
  MutationResult,
  NoteView,
  NotesSave,
  PolicyState,
  PresetsResponse,
  PresetsSave,
  Readiness,
  RescanRequest,
  ReviewItemView,
  SessionResponse,
  SessionView,
  Shape,
  SignedEvent,
  SignRequest,
  SignResult,
  SymbolView,
  TreeNode,
  TypeRefTarget,
} from "./types";
import {
  API_VERSION,
  CORE_ERROR_CODES,
  DECISIONS,
  DETAIL_KINDS,
  DIFF_OPS,
  PRESENCES,
  SCHEMA_VERSION,
  SESSION_MODES,
  SHAPE_FORMS,
  SYMBOL_KINDS,
  SYMBOL_SOURCES,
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

function _narrowSignResult(result: SignResult): string {
  switch (result.state) {
    case "signed":
      return result.surface_digest;
    case "blocked":
      return result.readiness.blocking_reason ?? result.message;
    case "mismatch":
      return result.symbols.join(", ");
    case "signer_untrusted":
      return result.message;
    case "signature_invalid":
      return result.message;
    default: {
      const unreachable: never = result;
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

function _narrowCompleteness(completeness: Completeness): string | null {
  switch (completeness.state) {
    case "complete":
      return null;
    case "missing_summary":
      return completeness.symbol_key;
    default: {
      const unreachable: never = completeness;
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
const _diffOpCount: 3 = DIFF_OPS.length;
const _decisionCount: 3 = DECISIONS.length;
const _presenceCount: 2 = PRESENCES.length;
const _sessionModeCount: 2 = SESSION_MODES.length;
const _symbolSourceCount: 2 = SYMBOL_SOURCES.length;
const _detailKindCount: 5 = DETAIL_KINDS.length;
const _coreErrorCodeCount: 29 = CORE_ERROR_CODES.length;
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

/** A root row: `parent_key` and `item_id` are present and null, not omitted. */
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
  presence: "current",
  reviewable: false,
  item_id: null,
  has_children: true,
  extended_documentation: null,
  doc_links: [],
};

/** A reviewable row: `item_id` is non-null exactly when `reviewable` is true. */
const _reviewableRow: TreeNode = {
  ..._contextRow,
  key: "rust::struct:ReadSource",
  parent_key: "rust::",
  name: "ReadSource",
  kind: "struct",
  visibility: "public",
  summary: "Where a query reads from.",
  presence: "current",
  reviewable: true,
  item_id: "item-0123456789abcdef",
  has_children: false,
};

const _item: ReviewItemView = {
  id: "item-0123456789abcdef",
  digest: "0123456789abcdef",
  operation: "changed",
  symbol_key: "rust::struct:ReadSource",
  decision: "pending",
  approvable: true,
  completeness: { state: "complete" },
  changes: [{ field: "summary", before: null, after: "Where a query reads from." }],
  feedback: null,
  carried_feedback: [],
  note_path: ".symbol-gate/notes/ab.md",
};

const _blockedItem: ReviewItemView = {
  ..._item,
  approvable: false,
  completeness: { state: "missing_summary", symbol_key: "rust::struct:ReadSource" },
  feedback: { message: "Name the unit." },
  carried_feedback: [{ message: "An earlier concern." }],
};

/** Ready: `blocking_reason` is null, and it is still a required key. */
const _readyReadiness: Readiness = {
  ready: true,
  pending: [],
  feedback_requested: [],
  incomplete: [],
  blocking_reason: null,
};

const _blockedReadiness: Readiness = {
  ready: false,
  pending: ["item-1", "item-2", "item-3"],
  feedback_requested: ["item-4", "item-5"],
  incomplete: ["item-6"],
  blocking_reason:
    "3 items are still pending; 2 items have unresolved feedback; " +
    "1 item is missing a required summary",
};

const _session: SessionView = {
  repository: { id: "repo-1", display_name: "nmp" },
  mode: "change",
  revision: 7,
  surface_digest: "aaa",
  approval: { next_sequence: 4, previous_surface_digest: "999" },
  policy: { digest: "bbb", changed_since_signed: false, changed_fields: [] },
  readiness: _readyReadiness,
  nodes: [_contextRow, _reviewableRow],
  items: [_item],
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

const _symbol: SymbolView = {
  extended_documentation: null,
  doc_links: [],
  key: "rust::struct:ReadSource/field:relay",
  name: "relay",
  kind: "field",
  visibility: "public",
  summary: null,
  shape: { form: "data_member", declared_type: "Relay", modifiers: [], bounds: [] },
  type_references: [
    {
      role: "declared_type",
      text: "Relay",
      target: { kind: "resolved", symbol_key: "rust::struct:Relay" },
    },
    { role: "bound", text: "T", target: { kind: "unresolved" } },
  ],
  labels: ["public-api"],
  ancestors: [{ key: "rust::struct:ReadSource", name: "ReadSource", kind: "struct" }],
  source: "current",
  in_projection: true,
  item_id: null,
};

/** A note that does not exist yet: `revision` is null, `body` is empty. */
const _missingNote: NoteView = {
  symbol_key: "rust::struct:ReadSource",
  path: ".symbol-gate/notes/ab.md",
  exists: false,
  revision: null,
  body: "",
};

const _existingNote: NoteView = { ..._missingNote, exists: true, revision: "deadbeef" };

const _singleItemMutation: MutationResult = {
  schema_version: 1,
  api_version: 1,
  revision: 8,
  item: _item,
  session_replaced: false,
};

const _replacedMutation: MutationResult = {
  schema_version: 1,
  api_version: 1,
  revision: 9,
  item: null,
  session_replaced: true,
};

const _signed: SignResult = {
  state: "signed",
  surface_digest: "aaa",
  sequence: 3,
  signer_pubkey: "npub1example",
  revision: 11,
};

const _signBlocked: SignResult = {
  state: "blocked",
  readiness: _blockedReadiness,
  message: "the session is not ready to sign",
};

const _signMismatch: SignResult = {
  state: "mismatch",
  message: "what was signed is not what this repository contains",
  symbols: ["rust::mod:auth/fn:check"],
};

const _signerUntrusted: SignResult = {
  state: "signer_untrusted",
  message: "the signature verified under a key that is not trusted",
};

const _signatureInvalid: SignResult = {
  state: "signature_invalid",
  message: "the event did not verify",
};

const _presets: PresetsResponse = { presets: [{ id: "p1", text: "Name the unit." }] };

const _errorResponse: ErrorResponse = {
  schema_version: 1,
  api_version: 1,
  error: {
    code: "session_stale",
    message: "the session moved on",
    details: [{ kind: "item", value: "item-1" }],
  },
};

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

const _approve: ItemMutation = {
  item_id: "item-1",
  item_digest: "aa",
  session_revision: 4,
};

const _feedback: FeedbackMutation = { ..._approve, message: "Name the unit." };

const _labels: LabelMutation = {
  session_revision: 4,
  symbol_key: "rust::struct:ReadSource",
  values: ["public-api"],
};

const _createNote: NotesSave = {
  symbol_key: "rust::struct:ReadSource",
  base_revision: null,
  body: "Why this exists.",
};

const _updateNote: NotesSave = { ..._createNote, base_revision: "deadbeef" };

const _savePresets: PresetsSave = { presets: [{ id: "p1", text: "Name the unit." }] };

/** A signed event, exactly as a NIP-07 extension returns one. */
const _signedEvent: SignedEvent = {
  id: "a".repeat(64),
  pubkey: "b".repeat(64),
  kind: 29999,
  created_at: 1_735_689_600,
  tags: [
    ["d", "repo-1"],
    ["symbol-gate", "v1"],
  ],
  content: '{\n  "format_version": 1\n}',
  sig: "c".repeat(128),
};

const _sign: SignRequest = {
  session_revision: 4,
  event: _signedEvent,
  accept_baseline: false,
  accept_policy_change: false,
};

/** A policy edit with no surface change: the case the confirmation exists for. */
const _policyChanged: PolicyState = {
  digest: "ccc",
  changed_since_signed: true,
  changed_fields: ["unindexed_files", "extractors.rust.env"],
};

const _signAcceptingPolicy: SignRequest = {
  session_revision: 4,
  event: _signedEvent,
  accept_baseline: false,
  accept_policy_change: true,
};

const _rescan: RescanRequest = {};

// Reference every binding so `noUnusedLocals` cannot reject this file.
export type _TypeChecks = [
  typeof _apiVersion,
  typeof _schemaVersion,
  typeof _narrowSessionResponse,
  typeof _narrowSignResult,
  typeof _narrowTypeRefTarget,
  typeof _narrowCompleteness,
  typeof _symbolKindCount,
  typeof _visibilityCount,
  typeof _shapeFormCount,
  typeof _typeRefRoleCount,
  typeof _diffOpCount,
  typeof _decisionCount,
  typeof _presenceCount,
  typeof _sessionModeCount,
  typeof _symbolSourceCount,
  typeof _detailKindCount,
  typeof _coreErrorCodeCount,
  typeof _webErrorCodeCount,
  typeof _minimalShape,
  typeof _fullShape,
  typeof _contextRow,
  typeof _reviewableRow,
  typeof _item,
  typeof _blockedItem,
  typeof _readyReadiness,
  typeof _blockedReadiness,
  typeof _session,
  typeof _readyResponse,
  typeof _blockedResponse,
  typeof _blockedWithoutRemedy,
  typeof _symbol,
  typeof _missingNote,
  typeof _existingNote,
  typeof _singleItemMutation,
  typeof _replacedMutation,
  typeof _signed,
  typeof _signBlocked,
  typeof _signMismatch,
  typeof _signedEvent,
  typeof _signerUntrusted,
  typeof _signatureInvalid,
  typeof _presets,
  typeof _errorResponse,
  typeof _approve,
  typeof _feedback,
  typeof _labels,
  typeof _createNote,
  typeof _updateNote,
  typeof _savePresets,
  typeof _sign,
  typeof _policyChanged,
  typeof _signAcceptingPolicy,
  typeof _rescan,
];

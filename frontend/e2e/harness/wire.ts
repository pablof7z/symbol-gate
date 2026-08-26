/**
 * The wire vocabulary, borrowed from the application itself.
 *
 * The stub server is only worth running if it speaks the same protocol the app
 * does, so it types itself against `src/api/types.ts` rather than against a
 * second, drifting copy. Everything here is a type-only re-export, so nothing
 * from `src/` is actually loaded at run time — the harness stays a Node program
 * that happens to agree with the browser about the contract.
 *
 * `docs/REVIEW-API.md` remains the authority over both.
 */

export type {
  AncestorView,
  BlockingView,
  CanonicalChange,
  Completeness,
  Decision,
  DiffOp,
  ErrorResponse,
  FeedbackMutation,
  FeedbackView,
  ItemMutation,
  LabelMutation,
  MutationResult,
  NoteView,
  NotesSave,
  PolicyState,
  Preset,
  PresetsResponse,
  PresetsSave,
  Readiness,
  RepositoryView,
  ReviewItemView,
  SessionEvent,
  SessionEventCategory,
  SessionMode,
  SessionResponse,
  SessionView,
  Shape,
  ShapeForm,
  SignRequest,
  SignResult,
  SigningEvent,
  SymbolKind,
  SymbolView,
  TreeNode,
  TypeReference,
  Visibility,
  WireError,
  WireErrorCode,
} from "../../src/api/types.ts";

/** Payload schema version every response carries. */
export const SCHEMA_VERSION = 1;

/** Protocol version every request and response carries. */
export const API_VERSION = 1;

/** The header the frontend must send on every request. */
export const API_VERSION_HEADER = "x-symbol-gate-api";

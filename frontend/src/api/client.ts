/**
 * The typed client for the local review API.
 *
 * One function per endpoint in `docs/REVIEW-API.md` § Endpoints. That document
 * is law: if this file and it disagree, this file is wrong.
 *
 * Rules this module enforces so no caller has to remember them:
 *
 * - Every request carries `X-Symbol-Gate-Api: 1`. There is no request-level
 *   auth: the server's entire access-control story is binding to `127.0.0.1`.
 * - Every URL is relative and same-origin. The CSP is `connect-src 'self'`, and
 *   an absolute URL is exactly how that gets violated by accident.
 * - `credentials: "omit"`, `cache: "no-store"`, `redirect: "error"`. A redirect
 *   on a loopback API is not something to follow.
 * - Failures arrive as typed values from `errors.ts`. Never a `Response`, never
 *   a string.
 * - **Mutations are never retried.** A retried approval against a changed
 *   session is precisely the bug the digest + revision protocol exists to
 *   prevent. A read may retry once on a transport failure; a `POST` never does.
 */

import {
  IncompatibleVersionError,
  MalformedResponseError,
  TransportError,
  errorFromEnvelope,
  isAbortError,
} from "./errors";
import { API_VERSION, API_VERSION_HEADER } from "./types";
import type {
  ItemMutation,
  LabelMutation,
  MutationResult,
  NoteView,
  NotesSave,
  Preset,
  PresetsResponse,
  SessionResponse,
  SignRequest,
  SignResult,
  SymbolView,
} from "./types";

export { API_VERSION, API_VERSION_HEADER };

/** Every endpoint lives under this prefix. Relative on purpose. */
const API_BASE = "/api/v1";

/** Options accepted by every read. Mutations deliberately take no signal. */
export interface ReadOptions {
  /** Cancels the request when the calling component unmounts. */
  signal?: AbortSignal;
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

/** `GET /session` — the whole authoritative view, or the blocked screen. */
export function getSession(options: ReadOptions = {}): Promise<SessionResponse> {
  return request<SessionResponse>("GET", path("/session"), options);
}

/**
 * `GET /symbol?key=…` — one symbol by canonical key, for type navigation.
 *
 * The symbol may sit outside the projected tree; `in_projection` says which.
 * Rejects with an `ApiError` whose code is `not_found` for an unknown key.
 */
export function getSymbol(key: string, options: ReadOptions = {}): Promise<SymbolView> {
  return request<SymbolView>("GET", path("/symbol", { key }), options);
}

/** `GET /notes?key=…` — the symbol-owned note and its content revision. */
export function getNote(key: string, options: ReadOptions = {}): Promise<NoteView> {
  return request<NoteView>("GET", path("/notes", { key }), options);
}

/**
 * `GET /presets` — the reviewer's user-local feedback presets.
 *
 * The `{ presets: … }` envelope is unwrapped; the array is what every caller
 * wants.
 */
export async function getPresets(options: ReadOptions = {}): Promise<Preset[]> {
  const body = await request<PresetsResponse>("GET", path("/presets"), options);
  return body.presets;
}

// ---------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------

/**
 * `POST /items/approve` — approve exactly one item digest.
 *
 * Approving touches one item and one item only. No parent, child, sibling,
 * label peer, or referenced type inherits it, and there is no bulk endpoint.
 */
export function approveItem(target: ItemMutation): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/items/approve"), { body: target });
}

/** `POST /items/unapprove` — withdraw an approval from the exact current item. */
export function unapproveItem(target: ItemMutation): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/items/unapprove"), { body: target });
}

/** `POST /items/feedback` — attach or replace feedback on the exact current item. */
export function requestFeedback(target: ItemMutation, message: string): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/items/feedback"), {
    body: { ...target, message },
  });
}

/**
 * `POST /items/feedback/clear` — remove feedback.
 *
 * This returns the item to `pending`. It does not approve it.
 */
export function clearFeedback(target: ItemMutation): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/items/feedback/clear"), { body: target });
}

/**
 * `POST /notes/save` — conditional write of a symbol-owned note.
 *
 * `base_revision` is the `revision` from the `NoteView` that was read, or `null`
 * when the note did not exist. A mismatch is `note_stale` (409) and nothing is
 * written: an external agent edited the note first.
 */
export function saveNote(input: NotesSave): Promise<NoteView> {
  return request<NoteView>("POST", path("/notes/save"), { body: input });
}

/**
 * `POST /labels/set` — replace a symbol's labels.
 *
 * Regenerates the surface, so the result always carries
 * `session_replaced: true` and the caller must refetch the session.
 */
export function setLabels(input: LabelMutation): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/labels/set"), { body: input });
}

/** `POST /presets/save` — replace the user-local preset list. */
export async function savePresets(presets: Preset[]): Promise<Preset[]> {
  const body = await request<PresetsResponse>("POST", path("/presets/save"), {
    body: { presets },
  });
  return body.presets;
}

/** `POST /rescan` — re-derive the session from disk. Always replaces it. */
export function rescan(): Promise<MutationResult> {
  return request<MutationResult>("POST", path("/rescan"), { body: {} });
}

/**
 * `POST /sign` — hand the local process the event the reviewer already signed.
 *
 * One round trip. The signature was made in the browser by the reviewer's
 * NIP-07 extension over material the page composed, so this posts the finished
 * event and the local process decides whether that material is what the
 * repository contains.
 *
 * The server always rescans first. If the reviewed work moved underneath, the
 * answer is a 409 `session_stale` — a thrown `ApiError`, like any other stale
 * write — and nothing is stored. `accept_baseline` must be `true` when the
 * session's `mode` is `"baseline"`; that is the single grandfathering
 * confirmation.
 *
 * Every other outcome — a refusal on readiness, an untrusted key, an invalid
 * signature, and above all a mismatch between the signed material and the
 * repository — arrives as a `SignResult`, not as a thrown error, because each
 * one is a state the reviewer must read rather than a transport fault.
 */
export function sign(input: SignRequest): Promise<SignResult> {
  return request<SignResult>("POST", path("/sign"), { body: input });
}

/**
 * The event stream's path, without its token.
 *
 * Exported so `events.ts` builds its URL from the same base as everything else
 * rather than hard-coding a second copy of `/api/v1`.
 */
export function eventStreamPath(): string {
  return path("/events");
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

interface RequestOptions {
  signal?: AbortSignal;
  body?: unknown;
}

/**
 * Build a relative same-origin path with a percent-encoded query.
 *
 * Canonical symbol keys contain `:`, `/`, `#`, and `%`; without
 * `encodeURIComponent` a key would silently truncate at its first `#` or split
 * the path at its first `/`.
 */
function path(endpoint: string, query?: Record<string, string>): string {
  const base = `${API_BASE}${endpoint}`;
  if (query === undefined) return base;

  const parts: string[] = [];
  for (const [name, value] of Object.entries(query)) {
    parts.push(`${encodeURIComponent(name)}=${encodeURIComponent(value)}`);
  }
  return parts.length === 0 ? base : `${base}?${parts.join("&")}`;
}

async function request<T>(
  method: "GET" | "POST",
  requestPath: string,
  options: RequestOptions = {},
): Promise<T> {
  // A read may retry once: a transport failure on a `GET` changed nothing, so
  // repeating it is safe. A mutation may not, under any circumstance.
  const attempts = method === "GET" ? 2 : 1;

  let lastTransportFailure: unknown;
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    let response: Response;
    try {
      response = await fetch(requestPath, buildInit(method, options));
    } catch (cause) {
      // An abort is the caller's own decision, not a failure to retry around.
      if (isAbortError(cause)) throw cause;
      lastTransportFailure = cause;
      continue;
    }
    return await readResponse<T>(method, requestPath, response);
  }

  throw new TransportError(method, requestPath, lastTransportFailure);
}

function buildInit(method: "GET" | "POST", options: RequestOptions): RequestInit {
  const headers: Record<string, string> = {
    [API_VERSION_HEADER]: String(API_VERSION),
    Accept: "application/json",
  };
  if (options.body !== undefined) {
    headers["Content-Type"] = "application/json";
  }

  return {
    method,
    headers,
    credentials: "omit",
    cache: "no-store",
    redirect: "error",
    mode: "same-origin",
    ...(options.body === undefined ? {} : { body: JSON.stringify(options.body) }),
    ...(options.signal === undefined ? {} : { signal: options.signal }),
  };
}

async function readResponse<T>(
  method: string,
  requestPath: string,
  response: Response,
): Promise<T> {
  const body = await readJson(response);

  if (!response.ok) {
    throw errorFromEnvelope(response.status, body);
  }
  if (body === undefined) {
    throw new MalformedResponseError(method, requestPath, "the body was not JSON");
  }

  assertCompatibleVersion(body);
  return body as T;
}

/**
 * Parse the body, tolerating a failure.
 *
 * Returns `undefined` rather than throwing so that a non-JSON error page still
 * produces a status-derived typed error instead of a parse crash.
 */
async function readJson(response: Response): Promise<unknown> {
  try {
    const text = await response.text();
    if (text.length === 0) return undefined;
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

/**
 * A payload that claims a different API version is a hard failure.
 *
 * The header check happens server-side; this is the same check from the other
 * end, and it is what stops a mismatched build from rendering review work that
 * means something else. Never a retry, never a downgrade.
 */
function assertCompatibleVersion(body: unknown): void {
  if (typeof body !== "object" || body === null) return;
  const version = (body as { api_version?: unknown }).api_version;
  if (version === undefined) return;
  if (version !== API_VERSION) {
    throw new IncompatibleVersionError(
      `This page speaks review API version ${API_VERSION}, but the local server answered with version ${String(version)}. Restart \`symbol-gate review\` with a matching build.`,
      null,
    );
  }
}

/**
 * The shape every consumer of this module can be swapped against in a test.
 *
 * `session.ts` takes this rather than importing the functions directly, so a
 * store test never touches `fetch`.
 */
export interface ReviewApiClient {
  getSession(options?: ReadOptions): Promise<SessionResponse>;
  getSymbol(key: string, options?: ReadOptions): Promise<SymbolView>;
  getNote(key: string, options?: ReadOptions): Promise<NoteView>;
  getPresets(options?: ReadOptions): Promise<Preset[]>;
  approveItem(target: ItemMutation): Promise<MutationResult>;
  unapproveItem(target: ItemMutation): Promise<MutationResult>;
  requestFeedback(target: ItemMutation, message: string): Promise<MutationResult>;
  clearFeedback(target: ItemMutation): Promise<MutationResult>;
  saveNote(input: NotesSave): Promise<NoteView>;
  setLabels(input: LabelMutation): Promise<MutationResult>;
  savePresets(presets: Preset[]): Promise<Preset[]>;
  rescan(): Promise<MutationResult>;
  sign(input: SignRequest): Promise<SignResult>;
}

/** The real client, bound to `fetch`. */
export const reviewApi: ReviewApiClient = {
  getSession,
  getSymbol,
  getNote,
  getPresets,
  approveItem,
  unapproveItem,
  requestFeedback,
  clearFeedback,
  saveNote,
  setLabels,
  savePresets,
  rescan,
  sign,
};

/**
 * The typed client for the local review API.
 *
 * One function per endpoint in `docs/REVIEW-API.md` § Endpoints. That document
 * is law: if this file and it disagree, this file is wrong.
 *
 * Rules this module enforces so no caller has to remember them:
 *
 * - Every request carries `X-Symbol-Gate-Api: 1`, and the session bearer token
 *   once this browser has signed in. A per-target endpoint also carries
 *   `?target=` for the pull request or `main` this page is reviewing.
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
import { activeReviewTarget } from "./target";
import { storedToken } from "./token";
import { API_VERSION, API_VERSION_HEADER } from "./types";
import type {
  AskRequest,
  AskResult,
  PullsResponse,
  SessionResponse,
  SignRequest,
  SignResult,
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

/**
 * `GET /session` — every symbol, with the exact text to sign for each.
 *
 * Or the blocked screen, which arrives with HTTP 200 because it is an
 * application state rather than a transport error.
 */
export function getSession(options: ReadOptions = {}): Promise<SessionResponse> {
  return request<SessionResponse>("GET", targeted("/session"), options);
}

/**
 * `GET /pulls` — the open pull requests to offer on the index page.
 *
 * Global, not per-target: no `?target=`. A deployment that lists none answers an
 * empty list rather than an error, so the index falls back to offering `main`.
 */
export function getPulls(options: ReadOptions = {}): Promise<PullsResponse> {
  return request<PullsResponse>("GET", path("/pulls"), options);
}

// ---------------------------------------------------------------------------
// Writes
// ---------------------------------------------------------------------------

/**
 * `POST /sign` — hand the local process the events the reviewer already signed.
 *
 * The entire write path for an approval, and the server decides nothing about
 * it: an event whose content matches no declaration is inert, so there is
 * nothing to refuse and nothing a refusal could establish.
 *
 * **A 200 means stored, not verified.** The response says so in its own `note`.
 * Nothing here checked a signature or consulted a key; `symbol-gate verify`
 * against a key from outside the repository is the only thing that decides.
 */
export function sign(input: SignRequest): Promise<SignResult> {
  return request<SignResult>("POST", targeted("/sign"), { body: input });
}

/**
 * `POST /ask` — record a question about one symbol.
 *
 * The server writes the question and nothing else. An agent running
 * `symbol-gate feedback` is told what was asked and which file to answer in,
 * and writes that file directly; nothing in this application mediates it.
 *
 * Answering can never invalidate a signature, because what is signed is the
 * declaration and a note is not part of one. That is what lets the loop
 * terminate.
 */
export function ask(input: AskRequest): Promise<AskResult> {
  return request<AskResult>("POST", targeted("/ask"), { body: input });
}

/** `POST /rescan` — tell the server to read the source again. */
export function rescan(): Promise<SessionResponse> {
  return request<SessionResponse>("POST", targeted("/rescan"), { body: {} });
}

/**
 * The event stream's path.
 *
 * Exported so `events.ts` builds its URL from the same base as everything else
 * rather than hard-coding a second copy of `/api/v1`.
 */
export function eventStreamPath(): string {
  return targeted("/events");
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

/**
 * The `?target=` for the review target this page is showing, or nothing for the
 * default `main`. Every per-target endpoint carries it; `/pulls` and `/auth`,
 * which are global, do not.
 */
function targetQuery(): Record<string, string> {
  const target = activeReviewTarget();
  return target === null ? {} : { target };
}

/** A per-target endpoint path, carrying `?target=` when one is active. */
function targeted(endpoint: string): string {
  return path(endpoint, targetQuery());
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
  // The session token, when this browser has signed in. A server that requires
  // no login ignores it; one that does answers 401 without it, which the store
  // turns into the sign-in screen.
  const token = storedToken();
  if (token !== null) {
    headers["Authorization"] = `Bearer ${token}`;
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
  getPulls(options?: ReadOptions): Promise<PullsResponse>;
  sign(input: SignRequest): Promise<SignResult>;
  ask(input: AskRequest): Promise<AskResult>;
  rescan(): Promise<SessionResponse>;
}

/** The real client, bound to `fetch`. */
export const reviewApi: ReviewApiClient = { getSession, getPulls, sign, ask, rescan };

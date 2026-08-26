/**
 * The review API's error envelope, as typed values.
 *
 * `docs/REVIEW-API.md` § Error envelope defines exactly one failure shape, and
 * every failing request returns it. This module turns that shape into throwable
 * values so callers can `switch` on a stable machine code instead of sniffing
 * HTTP status numbers or matching on prose. Nothing here ever throws a bare
 * `Response` or a string.
 *
 * A deliberate rule: no error constructed here ever embeds a session token, a
 * URL query string, or an absolute path. The token appears in exactly one URL in
 * the whole application (`events.ts`), and an error message is the easiest way
 * for it to escape into a log, a toast, or a screenshot.
 */

import type { DetailKind, WireErrorCode, WireErrorDetail } from "./types";

/**
 * One `details` entry in the error envelope.
 *
 * Re-exported under a client-facing name so components never have to reach into
 * the wire module for a value this one already hands them.
 */
export type ApiErrorDetail = WireErrorDetail;

/** What one {@link ApiErrorDetail} identifies. */
export type ApiErrorDetailKind = DetailKind;

/**
 * Failures that never reach the wire: the request could not be made, or the
 * response could not be believed. They are given codes so that callers have a
 * single `switch` over one union rather than a `switch` plus a `try`/`catch`.
 */
export type ClientErrorCode =
  /** The request never completed: offline, server gone, connection refused. */
  | "transport_failure"
  /** A 2xx response whose body was not the JSON this endpoint promises. */
  | "malformed_response"
  /** No session token was delivered in the URL fragment. Unrecoverable. */
  | "missing_session_token";

/**
 * Every code an {@link ApiError} may carry.
 *
 * `WireErrorCode` is deliberately widened in `types.ts`, so an unrecognised code
 * from a newer core still round-trips as itself instead of being flattened; the
 * UI's default branch handles it.
 */
export type ApiErrorCode = WireErrorCode | ClientErrorCode;

/**
 * Base class for every failure this client produces.
 *
 * `code` is the value callers branch on. `status` is the HTTP status when there
 * was a response, and `null` for client-side failures.
 */
export class ApiError extends Error {
  readonly code: ApiErrorCode;
  readonly status: number | null;
  readonly details: readonly ApiErrorDetail[];

  constructor(
    code: ApiErrorCode,
    message: string,
    status: number | null = null,
    details: readonly ApiErrorDetail[] = [],
  ) {
    super(message);
    this.name = "ApiError";
    this.code = code;
    this.status = status;
    this.details = details;
  }
}

/**
 * HTTP 409 `session_stale` or `note_stale`: the client's view is out of date.
 *
 * This is its own class because it is the only failure whose correct response is
 * "refetch and show the reviewer what the core actually holds now" rather than
 * "tell the reviewer something went wrong". Collapsing it into the generic case
 * is how a decision ends up displayed on an item digest that no longer exists.
 */
export class StaleWriteError extends ApiError {
  declare readonly code: "session_stale" | "note_stale";

  constructor(
    code: "session_stale" | "note_stale",
    message: string,
    details: readonly ApiErrorDetail[] = [],
  ) {
    super(code, message, 409, details);
    this.name = "StaleWriteError";
  }
}

/** HTTP 401: the bearer token was missing or wrong. */
export class UnauthorizedError extends ApiError {
  declare readonly code: "unauthorized";

  constructor(message: string, details: readonly ApiErrorDetail[] = []) {
    super("unauthorized", message, 401, details);
    this.name = "UnauthorizedError";
  }
}

/**
 * HTTP 400 `incompatible_version`, or a response body whose `api_version` is not
 * 1. Hard failure, never a retry: the spec requires an explicit compatibility
 * error rather than silently misrendering review work.
 */
export class IncompatibleVersionError extends ApiError {
  declare readonly code: "incompatible_version";

  constructor(message: string, status: number | null = 400) {
    super("incompatible_version", message, status);
    this.name = "IncompatibleVersionError";
  }
}

/**
 * The request never produced a response.
 *
 * The message carries the method and the path only. The query string is dropped
 * on purpose: `/api/v1/events` carries the session token there.
 */
export class TransportError extends ApiError {
  declare readonly code: "transport_failure";
  /** The originating `fetch` rejection, for the console only. Never rendered. */
  override readonly cause: unknown;

  constructor(method: string, path: string, cause: unknown) {
    super(
      "transport_failure",
      `${method} ${stripQuery(path)} could not reach the local review server`,
    );
    this.name = "TransportError";
    this.cause = cause;
  }
}

/** A 2xx response whose body was not the JSON the endpoint promises. */
export class MalformedResponseError extends ApiError {
  declare readonly code: "malformed_response";

  constructor(method: string, path: string, detail: string) {
    super(
      "malformed_response",
      `${method} ${stripQuery(path)} returned a response this client cannot read: ${detail}`,
    );
    this.name = "MalformedResponseError";
  }
}

/**
 * The page was opened without `#t=<token>` in the fragment.
 *
 * Unrecoverable by design: there is nothing to retry and nothing to prompt for.
 * The shell renders it as a blocking screen telling the reviewer to reopen the
 * URL the CLI printed.
 */
export class MissingSessionTokenError extends ApiError {
  // Not decoration: without a narrower member than `ApiError`'s, this subclass
  // is structurally identical to its base, and a failed `instanceof` guard then
  // narrows the base type to `never` for everything downstream.
  declare readonly code: "missing_session_token";

  constructor() {
    super(
      "missing_session_token",
      "This page was opened without its session token. Reopen the URL that `symbol-gate review` printed.",
    );
    this.name = "MissingSessionTokenError";
  }
}

/** True for any failure this client produces. */
export function isApiError(value: unknown): value is ApiError {
  return value instanceof ApiError;
}

/** True for HTTP 409 `session_stale` / `note_stale`. */
export function isStaleWriteError(value: unknown): value is StaleWriteError {
  return value instanceof StaleWriteError;
}

/** True for HTTP 401. */
export function isUnauthorizedError(value: unknown): value is UnauthorizedError {
  return value instanceof UnauthorizedError;
}

/** True for a version mismatch, from either the envelope or the payload. */
export function isIncompatibleVersionError(value: unknown): value is IncompatibleVersionError {
  return value instanceof IncompatibleVersionError;
}

/** True when the request never reached the local server. */
export function isTransportError(value: unknown): value is TransportError {
  return value instanceof TransportError;
}

/** True when the page has no session token at all. */
export function isMissingSessionTokenError(value: unknown): value is MissingSessionTokenError {
  return value instanceof MissingSessionTokenError;
}

/**
 * The four conditions the UI must not collapse together, plus a catch-all.
 *
 * Returned by {@link classifyApiError} so a component can branch once instead of
 * repeating the same chain of `instanceof` checks.
 */
export type ApiFailureKind =
  | "stale"
  | "unauthorized"
  | "incompatible_version"
  | "transport"
  | "other";

/** Bucket an unknown thrown value into the condition the UI must react to. */
export function classifyApiError(value: unknown): ApiFailureKind {
  if (isStaleWriteError(value)) return "stale";
  if (isUnauthorizedError(value)) return "unauthorized";
  if (isIncompatibleVersionError(value)) return "incompatible_version";
  if (isTransportError(value)) return "transport";
  return "other";
}

/**
 * Coerce anything thrown into an {@link ApiError}.
 *
 * Used at store boundaries so nothing downstream ever has to handle a raw
 * `unknown`.
 */
export function toApiError(value: unknown): ApiError {
  if (isApiError(value)) return value;
  return new ApiError("internal", value instanceof Error ? value.message : "Unexpected failure");
}

/** True when a rejection came from an `AbortSignal`, not from a real failure. */
export function isAbortError(value: unknown): boolean {
  return (
    typeof value === "object" &&
    value !== null &&
    "name" in value &&
    (value as { name?: unknown }).name === "AbortError"
  );
}

/**
 * The one place an envelope becomes a value.
 *
 * `body` is whatever JSON came back; it is not trusted to have the right shape,
 * because a malformed error body must still produce a usable typed error rather
 * than a second, different crash.
 */
export function errorFromEnvelope(status: number, body: unknown): ApiError {
  const parsed = readEnvelope(body);
  const code = parsed?.code ?? fallbackCodeForStatus(status);
  const message = parsed?.message ?? defaultMessageForStatus(status);
  const details = parsed?.details ?? [];

  if (code === "session_stale" || code === "note_stale") {
    // `WireErrorCode` is widened with `string & {}` so an unknown future code
    // still parses; that widening also defeats narrowing to a literal here.
    return new StaleWriteError(code as "session_stale" | "note_stale", message, details);
  }
  if (code === "unauthorized") {
    return new UnauthorizedError(message, details);
  }
  if (code === "incompatible_version") {
    return new IncompatibleVersionError(message, status);
  }
  return new ApiError(code, message, status, details);
}

interface ParsedEnvelope {
  code: ApiErrorCode;
  message: string;
  details: ApiErrorDetail[];
}

function readEnvelope(body: unknown): ParsedEnvelope | null {
  if (typeof body !== "object" || body === null) return null;
  const error = (body as { error?: unknown }).error;
  if (typeof error !== "object" || error === null) return null;

  const rawCode = (error as { code?: unknown }).code;
  const rawMessage = (error as { message?: unknown }).message;
  if (typeof rawCode !== "string") return null;

  return {
    code: rawCode as ApiErrorCode,
    message: typeof rawMessage === "string" && rawMessage.length > 0 ? rawMessage : rawCode,
    details: readDetails((error as { details?: unknown }).details),
  };
}

function readDetails(value: unknown): ApiErrorDetail[] {
  if (!Array.isArray(value)) return [];
  const out: ApiErrorDetail[] = [];
  for (const entry of value) {
    if (typeof entry !== "object" || entry === null) continue;
    const kind = (entry as { kind?: unknown }).kind;
    const detailValue = (entry as { value?: unknown }).value;
    if (typeof kind !== "string" || typeof detailValue !== "string") continue;
    out.push({ kind: kind as DetailKind, value: detailValue });
  }
  return out;
}

function fallbackCodeForStatus(status: number): ApiErrorCode {
  switch (status) {
    case 400:
      return "bad_request";
    case 401:
      return "unauthorized";
    case 403:
      return "origin_rejected";
    case 404:
      return "not_found";
    case 409:
      return "session_stale";
    case 413:
      return "payload_too_large";
    default:
      return "internal";
  }
}

function defaultMessageForStatus(status: number): string {
  return `The local review server returned HTTP ${status}.`;
}

/** Drop a query string so a token can never ride along inside a message. */
function stripQuery(path: string): string {
  const cut = path.indexOf("?");
  return cut === -1 ? path : path.slice(0, cut);
}

/**
 * Custody of the process-scoped session token.
 *
 * `symbol-gate review` mints a high-entropy token per process and delivers it
 * exactly once, in the URL fragment of the page it opens:
 * `http://127.0.0.1:PORT/#t=<token>`. The fragment is never sent to the server,
 * so the fragment is the only channel that hands the browser a secret without
 * writing it to a repository file or a request log.
 *
 * Everything below exists to make that secret hard to leak:
 *
 * - It is read once, at module init, and the fragment is stripped immediately so
 *   it does not survive in the address bar, the back/forward stack, a bookmark,
 *   or a screenshot of the window.
 * - It lives in a module-private binding. Never `localStorage`, never
 *   `sessionStorage`, never a cookie, never a global, and never a React context
 *   value — a context value shows up in the devtools component tree.
 * - There is no setter. Nothing outside this module can install a token.
 * - It is never logged and never placed in an error message.
 *
 * The single exception is `events.ts`: `EventSource` cannot set headers, so the
 * event stream takes `?token=` in its URL. That is confined to that one file and
 * commented there.
 */

import { MissingSessionTokenError } from "./errors";

/** The fragment parameter the server uses. `docs/REVIEW-API.md` § Transport. */
const FRAGMENT_PARAM = "t";

/**
 * The token, or `null` when the page was opened without one.
 *
 * Module-private and never exported, directly or by reference.
 */
let sessionToken: string | null = null;

/**
 * Whether the fragment was successfully stripped from the address bar.
 *
 * Tracked only so a test can assert the strip actually happened; it carries no
 * part of the secret.
 */
let fragmentStripped = false;

/**
 * Read the token out of `location.hash` and strip the fragment.
 *
 * Runs once, at module evaluation, before any component can render or any
 * request can be made.
 */
function initializeSessionToken(): void {
  if (typeof window === "undefined") return;

  const hash = window.location.hash;
  if (hash.length > 1) {
    // `URLSearchParams` handles `#t=x`, `#t=x&debug=1`, and percent-encoding
    // consistently, which hand-splitting on `=` does not.
    const raw = new URLSearchParams(hash.slice(1)).get(FRAGMENT_PARAM);
    const trimmed = raw?.trim() ?? "";
    if (trimmed.length > 0) {
      sessionToken = trimmed;
    }
  }

  stripFragment();
}

/**
 * Remove the fragment from the visible URL without adding a history entry.
 *
 * Unconditional: even a fragment that carried no token is removed, so there is
 * exactly one code path and no way for a malformed `#t=` to be left behind.
 */
function stripFragment(): void {
  try {
    const { pathname, search } = window.location;
    window.history.replaceState(window.history.state, "", `${pathname}${search}`);
    fragmentStripped = true;
  } catch {
    // A browser that refuses `replaceState` (an exotic sandbox) must not take
    // the application down; the token is already out of the DOM-visible URL as
    // far as this code is concerned, and the request path still works.
    fragmentStripped = false;
  }
}

initializeSessionToken();

/**
 * The session token, for an `Authorization: Bearer` header.
 *
 * @throws {MissingSessionTokenError} when the page was opened without a token.
 * The error's message never contains the token — there is none to contain — and
 * no other code path in this module produces a message at all.
 */
export function getToken(): string {
  if (sessionToken === null) {
    throw new MissingSessionTokenError();
  }
  return sessionToken;
}

/** Whether a session token was delivered. */
export function hasToken(): boolean {
  return sessionToken !== null;
}

/**
 * The application's startup gate.
 *
 * `"missing"` is unrecoverable: there is nothing to retry and nothing to prompt
 * for, because the token only ever exists in the URL the CLI printed. The shell
 * renders it as a blocking screen.
 */
export type TokenState = "present" | "missing";

/** Whether the app has the credential it needs to talk to the local server. */
export function tokenState(): TokenState {
  return sessionToken === null ? "missing" : "present";
}

/**
 * Whether the URL fragment was removed at init.
 *
 * Exposed for tests and for a dev-time assertion. It reveals nothing about the
 * token's value.
 */
export function isFragmentStripped(): boolean {
  return fragmentStripped;
}

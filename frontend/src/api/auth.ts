/**
 * Signing in with a Nostr key.
 *
 * The server requires a session token for a repository that names trusted keys.
 * This obtains one the same way an approval is made: a NIP-98 HTTP-auth event
 * (kind 27235) is signed by the reviewer's extension and sent to the server,
 * which checks the signature and that the key is one of the repository's trusted
 * keys, then returns a bearer token. The private key never leaves the extension.
 */

import type { NostrProvider } from "./nostr";
import { activeProvider } from "./provider";
import { storeToken } from "./token";
import { API_VERSION, API_VERSION_HEADER, type UnsignedEvent } from "./types";

/** NIP-98 HTTP Auth event kind. */
export const NIP98_KIND = 27235;

/** Where a login is posted. Relative and same-origin, like every other call. */
const AUTH_PATH = "/api/v1/auth";

/** What one sign-in attempt produced. */
export type SignInResult =
  /** Signed in; `npub` names the key that did. */
  | { kind: "signed-in"; npub: string }
  /** No NIP-07 extension is installed to sign with. */
  | { kind: "no-extension" }
  /** The extension was asked and the reviewer declined. */
  | { kind: "refused" }
  /** The signature was valid but the key is not trusted for this repository. */
  | { kind: "untrusted" }
  /** The request did not complete, or the server answered unusably. */
  | { kind: "error"; message: string };

/**
 * Build the NIP-98 event that authorises this login.
 *
 * The `u` tag is the absolute URL the event is sent to and `method` is the
 * request it authorises; the server checks both, so an event captured for one
 * cannot be replayed for another.
 */
export function buildAuthEvent(origin: string, now: number): UnsignedEvent {
  return {
    kind: NIP98_KIND,
    created_at: now,
    tags: [
      ["u", `${origin}${AUTH_PATH}`],
      ["method", "POST"],
    ],
    content: "",
  };
}

/**
 * Sign in, storing the bearer token on success.
 *
 * `provider` and `fetcher` are injected for tests; production uses the browser's
 * `window.nostr` and `fetch`. Every outcome is a value, because each asks the
 * reviewer for a different next move — install an extension, approve the prompt,
 * or use a trusted key — and a thrown error would collapse them into one.
 */
export async function signIn(
  provider: NostrProvider | undefined = activeProvider(),
  fetcher: typeof fetch = fetch,
  origin: string = typeof window === "undefined" ? "" : window.location.origin,
  now: number = Math.floor(Date.now() / 1000),
  persist = true,
): Promise<SignInResult> {
  if (provider === undefined) {
    return { kind: "no-extension" };
  }

  let signed;
  try {
    signed = await provider.signEvent(buildAuthEvent(origin, now));
  } catch {
    return { kind: "refused" };
  }

  let response: Response;
  try {
    response = await fetcher(AUTH_PATH, {
      method: "POST",
      headers: { [API_VERSION_HEADER]: String(API_VERSION), "Content-Type": "application/json" },
      body: JSON.stringify(signed),
      credentials: "omit",
      cache: "no-store",
      mode: "same-origin",
    });
  } catch {
    return { kind: "error", message: "The server could not be reached." };
  }

  if (response.status === 401) {
    return { kind: "untrusted" };
  }
  if (!response.ok) {
    return { kind: "error", message: `The server answered with status ${response.status}.` };
  }

  let body: unknown;
  try {
    body = await response.json();
  } catch {
    return { kind: "error", message: "The server's answer was not readable." };
  }
  const token = (body as { token?: unknown }).token;
  const npub = (body as { npub?: unknown }).npub;
  if (typeof token !== "string" || typeof npub !== "string") {
    return { kind: "error", message: "The server did not return a session token." };
  }

  storeToken(token, persist);
  return { kind: "signed-in", npub };
}

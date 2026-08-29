/**
 * Which signer the application uses right now.
 *
 * By default that is the NIP-07 browser extension, `window.nostr`. When the
 * reviewer signs in with a private key instead, an in-memory signer built from
 * that key is set here, and every path that signs — the login event and each
 * approval — reads it through {@link activeProvider}. One switch changes them
 * all, so the choice of signer is made once, at login, not per action.
 *
 * The active provider lives only in this module, for this page load. It is never
 * stored, and the private key inside an in-memory signer never leaves the
 * closure that holds it.
 */

import type { NostrProvider } from "./nostr";

let active: NostrProvider | null = null;

/** Use `provider` for signing, or pass `null` to fall back to the extension. */
export function setActiveProvider(provider: NostrProvider | null): void {
  active = provider;
}

/**
 * The signer to use, or `undefined` when there is none.
 *
 * A provider set by a private-key login wins; otherwise the browser extension,
 * if one is installed. `undefined` means neither is available, which the callers
 * report as "no signer" rather than failing obscurely.
 */
export function activeProvider(): NostrProvider | undefined {
  if (active !== null) return active;
  return typeof window === "undefined" ? undefined : window.nostr;
}

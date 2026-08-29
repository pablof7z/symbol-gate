/**
 * The bearer token for this browser, if it has one.
 *
 * A repository with trusted keys makes the server require a token; a login mints
 * one and it is kept here so a reload does not force another. It is a per-browser
 * convenience, not shared state: `localStorage` is read and written through
 * try/catch because a private window, cleared site data, or a browser that
 * blocks storage each make it throw, and none of those is a reason to fail — the
 * page simply behaves as if signed out.
 *
 * This module imports nothing, so `client.ts` and the login flow can both use it
 * without a cycle.
 */

const TOKEN_KEY = "symbol-gate:auth-token";

/**
 * The token for this page load, kept in memory even when it is not persisted.
 *
 * A private-key login stores its token here only: the whole session — key and
 * token alike — is then memory-only and ends at a reload, which is what keeping
 * a key in memory implies. An extension login also persists to `localStorage`,
 * because an extension is there again on the next load to sign with.
 */
let memoryToken: string | null = null;

/** The token in force, from memory first, then persisted storage. */
export function storedToken(): string | null {
  if (memoryToken !== null) return memoryToken;
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

/**
 * Keep a token for this session, and — unless `persist` is false — across
 * reloads. A storage failure is silently tolerated; the memory copy still signs
 * the session in for this page load.
 */
export function storeToken(token: string, persist = true): void {
  memoryToken = token;
  if (!persist) return;
  try {
    localStorage.setItem(TOKEN_KEY, token);
  } catch {
    // No persistence available; the token lives only for this page load.
  }
}

/** Forget the token — after a logout, or when the server rejects it. */
export function clearToken(): void {
  memoryToken = null;
  try {
    localStorage.removeItem(TOKEN_KEY);
  } catch {
    // Nothing to clear if storage cannot be reached.
  }
}

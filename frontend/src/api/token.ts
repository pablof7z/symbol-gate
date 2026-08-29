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

/** The stored token, or `null` if there is none or storage is unreadable. */
export function storedToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

/** Remember a token across reloads; a storage failure is silently tolerated. */
export function storeToken(token: string): void {
  try {
    localStorage.setItem(TOKEN_KEY, token);
  } catch {
    // No persistence available; the token lives only for this page load, which
    // still signs the session in.
  }
}

/** Forget the token — after a logout, or when the server rejects it. */
export function clearToken(): void {
  try {
    localStorage.removeItem(TOKEN_KEY);
  } catch {
    // Nothing to clear if storage cannot be reached.
  }
}

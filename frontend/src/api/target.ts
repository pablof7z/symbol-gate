/**
 * Which review target the current URL names, in one place.
 *
 * A `symbol-gate serve` can review `main` and any open pull request. The browser
 * says which through the query string, and both the router (index vs review) and
 * the API client (`?target=` on every call) read it from here so the two can
 * never disagree about what the page is showing.
 *
 * The URL contract, from `docs/REVIEW-API.md` § Review targets:
 *
 * - `?pr=<n>` — review pull request `<n>`, sent to the server as `pr-<n>`.
 * - `?target=main` — review `main` explicitly, the link the index offers.
 * - anything else (a bare `/`) — no target: the index page.
 *
 * `main` is deliberately *not* the fallback for a bare URL. A bare URL is the
 * index, which offers the reviewer the choice; only an explicit `?target=main`
 * opens `main` for review.
 */

/**
 * The review target the query names, or `null` for the index.
 *
 * `pr-<n>` only for a strictly numeric `<n>`: the value becomes a git worktree
 * name and a server target, so a non-numeric `pr` is ignored rather than
 * forwarded as a target that cannot exist.
 */
export function targetFromSearch(search: string): string | null {
  const params = new URLSearchParams(search);
  const pr = params.get("pr");
  if (pr !== null && /^\d+$/.test(pr)) {
    return `pr-${pr}`;
  }
  const target = params.get("target");
  if (target !== null && target.trim() !== "") {
    return target;
  }
  return null;
}

/**
 * Whether this URL is a review of one target rather than the index.
 *
 * The router's whole decision: a named target renders the review shell, a bare
 * URL renders the index. Defined in terms of {@link targetFromSearch} so the
 * split the client sees and the split the router sees are the one split.
 */
export function isReviewRoute(search: string): boolean {
  return targetFromSearch(search) !== null;
}

/** The `?target=` value the API client should send, or `null` to send none. */
export function activeReviewTarget(): string | null {
  return targetFromSearch(readSearch());
}

/** The relative URL of the index page. */
export const INDEX_PATH = "/";

/** The relative URL that opens `main` for review. */
export const REVIEW_MAIN_PATH = "/?target=main";

/** The relative URL that opens pull request `number` for review. */
export function reviewPullPath(number: number): string {
  return `/?pr=${encodeURIComponent(String(number))}`;
}

/**
 * The current location's query string.
 *
 * Wrapped so a non-browser context (a unit test importing this module with no
 * `window`) reads an empty query rather than throwing.
 */
function readSearch(): string {
  if (typeof window === "undefined") {
    return "";
  }
  return window.location.search;
}

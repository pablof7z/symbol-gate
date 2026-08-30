/**
 * The top-level route: index or review.
 *
 * One decision, made from the URL once at mount: a bare `/` is the index, and a
 * URL that names a review target (`?pr=<n>` or `?target=main`) is the review
 * shell for that target. Both branches are full page loads — the index's links
 * navigate rather than swap client state — so there is no router to keep in sync
 * and nothing here re-reads the URL after mount.
 *
 * {@link App} is left exactly as it was: the review shell, driven by the session
 * store, unaware that an index now sits in front of it. That keeps every review
 * test rendering `App` directly, and keeps this file to the one thing it adds.
 */

import { App } from "./App";
import { isReviewRoute } from "./api/target";
import { IndexScreen } from "./shell/IndexScreen";

/** Render the index, or the review shell when the URL names a target. */
export function Root() {
  const search = typeof window === "undefined" ? "" : window.location.search;
  return isReviewRoute(search) ? <App /> : <IndexScreen />;
}

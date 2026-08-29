/**
 * Getting from a link to a list of unsigned declarations.
 *
 * Two GitHub reads at most — which pull requests a commit belongs to, then that
 * pull request's comments — followed by one parse of untrusted text. Every step
 * that can fail produces a distinct value, because the six ways this can end
 * ask six different things of the reviewer and a single "could not load" would
 * leave them guessing which.
 *
 * **Nothing here retries.** The unauthenticated GitHub API allows roughly sixty
 * requests an hour for the whole IP address, and an automatic retry spends
 * somebody else's budget to hide a failure they need to see. Trying again is a
 * button.
 */

import type { Fetcher } from "@/api/github";
import { parseRepository, pullRequestComments, pullRequestsForCommit, repositoryFile } from "@/api/github";

import type { Locator } from "./locator";
import { DEFAULT_SURFACE_URL } from "./locator";
import type { UnsignedPayload } from "./payload";
import { newestMarkedComment, readPayload, readPayloadJson } from "./payload";

/** What one load attempt produced. */
export type LoadResult =
  /** The comment was found and read. `payload` is untrusted text, and stays so. */
  | { kind: "ready"; payload: UnsignedPayload; pullRequest: number; commentId: number }
  /** The per-IP hourly budget is spent. `resetAt` is when GitHub said it returns. */
  | { kind: "rate_limited"; resetAt: Date | null }
  /** GitHub answered, and there is no such repository, commit or pull request. */
  | { kind: "not_found"; what: string }
  /** The request never completed. */
  | { kind: "unreachable"; message: string }
  /** GitHub answered with something unreadable. */
  | { kind: "unusable"; message: string }
  /** The commit belongs to no pull request GitHub will name. */
  | { kind: "no_pull_request" }
  /** The pull request has no Symbol Gate comment in the pages that were read. */
  | { kind: "no_comment"; pullRequest: number }
  /** The comment is there and cannot be read. */
  | { kind: "unreadable"; message: string; pullRequest: number };

/**
 * Read the unsigned declarations for one link.
 *
 * `fetcher` is injectable so tests never reach the network; nothing in the
 * application passes it.
 */
export async function loadUnsigned(
  locator: Locator,
  fetcher?: Fetcher,
  token?: string | null,
): Promise<LoadResult> {
  if (locator.file !== null) {
    return loadFromFile(locator, locator.file, fetcher, token);
  }

  let pullRequest = locator.pullRequest;

  if (pullRequest === null) {
    const found = await pullRequestsForCommit(locator.repository, locator.commit, fetcher);
    if (found.kind !== "ok") return found;
    const first = found.value[0];
    if (first === undefined) return { kind: "no_pull_request" };
    // GitHub lists these newest first. A commit in more than one pull request
    // is a real situation — a branch merged forward, a cherry-pick — and the
    // link can name the one it means with `&pr=`.
    pullRequest = first;
  }

  const comments = await pullRequestComments(locator.repository, pullRequest, fetcher);
  if (comments.kind !== "ok") return comments;

  const comment = newestMarkedComment(comments.value);
  if (comment === null) return { kind: "no_comment", pullRequest };

  const result = readPayload(comment.body);
  if (result.kind === "unreadable") {
    return { kind: "unreadable", message: result.message, pullRequest };
  }
  return { kind: "ready", payload: result.payload, pullRequest, commentId: comment.id };
}

/**
 * Read the payload out of a file committed at the reviewed commit.
 *
 * The whole-repository shape. There is no pull request to consult and no
 * comment to find, so a failure here is about the file: it is absent at that
 * commit, or it is not the payload. Neither is a rate limit and neither is
 * reported as one.
 */
async function loadFromFile(
  locator: Locator,
  file: string,
  fetcher?: Fetcher,
  token?: string | null,
): Promise<LoadResult> {
  const contents = await repositoryFile(
    locator.repository,
    locator.commit,
    file,
    fetcher,
    token,
  );
  if (contents.kind !== "ok") return contents;

  const result = readPayloadJson(contents.value, file);
  if (result.kind === "unreadable") {
    return { kind: "unreadable", message: result.message, pullRequest: 0 };
  }
  return { kind: "ready", payload: result.payload, pullRequest: 0, commentId: 0 };
}


/** A served surface, plus the locator synthesized from what it names. */
export interface ServedSurface {
  /** The declarations to sign, or why they could not be read. */
  result: LoadResult;
  /**
   * Where the payload says it came from, built from its own `repository` and
   * `commit`. The page shows this the way it shows a link's provenance; a
   * payload that names neither cannot be shown and returns `null` with an
   * `unreadable` result.
   */
  locator: Locator | null;
}

/**
 * Read the surface this deployment serves for the bare home page.
 *
 * Same origin, no GitHub, no token: this is the path a private repository takes,
 * because an unauthenticated page cannot read one from GitHub. The payload is
 * published here as a static file instead, and carries the repository and commit
 * it describes so the page can say what is being signed.
 *
 * `url` is injectable for tests; production reads {@link DEFAULT_SURFACE_URL}.
 */
export async function loadServedSurface(
  fetcher: Fetcher = fetch,
  url: string = DEFAULT_SURFACE_URL,
): Promise<ServedSurface> {
  let response: Response;
  try {
    response = await fetcher(url, { cache: "no-store" });
  } catch {
    return {
      result: { kind: "unreachable", message: "The surface could not be loaded from this page." },
      locator: null,
    };
  }
  if (response.status === 404) {
    return {
      result: { kind: "not_found", what: "the published surface" },
      locator: null,
    };
  }
  if (!response.ok) {
    return {
      result: { kind: "unusable", message: `The surface answered with status ${response.status}.` },
      locator: null,
    };
  }

  const text = await response.text();
  const parsed = readPayloadJson(text, "published surface");
  if (parsed.kind === "unreadable") {
    return { result: { kind: "unreadable", message: parsed.message, pullRequest: 0 }, locator: null };
  }

  const payload = parsed.payload;
  const repository = payload.repository === null ? null : parseRepository(payload.repository);
  if (repository === null || payload.commit === null) {
    return {
      result: {
        kind: "unreadable",
        message: "The published surface does not say which repository and commit it describes.",
        pullRequest: 0,
      },
      locator: null,
    };
  }

  return {
    result: { kind: "ready", payload, pullRequest: 0, commentId: 0 },
    locator: {
      repository,
      commit: payload.commit,
      pullRequest: payload.pullRequest,
      file: null,
    },
  };
}

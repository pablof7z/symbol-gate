/**
 * What the page was opened to look at, read out of its own query string.
 *
 * The link a reviewer follows is
 * `https://sign.f7z.io/?repo=<repo-url>&commit=<sha>`, and an optional
 * `&pr=<number>` names the pull request directly.
 *
 * `&file=<path>` switches where the payload comes from. Without it the page
 * reads the sticky pull request comment, which is the right shape for a change:
 * a handful of declarations, quoted where they are being discussed. With it the
 * page reads a file committed at that commit, which is the only shape that works
 * for a repository signing its whole surface -- that payload is measured in
 * hundreds of kilobytes and no comment holds it.
 *
 * `pr` is worth having. Without it the page must ask GitHub which pull requests
 * a commit belongs to before it can read any comment, and that is one request
 * out of an hourly budget of about sixty for the whole IP address. With it,
 * loading the page costs one request instead of two.
 */

import type { RepoRef } from "@/api/github";
import { isCommitSha, parseRepository } from "@/api/github";

/** Everything the page needs to find the comment. */
export interface Locator {
  /** The repository, as GitHub addresses it. */
  repository: RepoRef;
  /** The commit the reviewer is looking at, lowercase hex. */
  commit: string;
  /** The pull request, when the link named one; `null` means look it up. */
  pullRequest: number | null;
  /**
   * The committed payload file to read, when the link named one.
   *
   * `null` means read the pull request comment instead.
   */
  file: string | null;
}

/** What reading the query string produced. */
export type LocatorResult =
  | { kind: "locator"; locator: Locator }
  /**
   * The link named nothing, so the page shows the surface this deployment
   * serves — the repository it was built to sign. This is the bare
   * `sign.f7z.io` home state, not an error.
   */
  | { kind: "default" }
  /** The link cannot be acted on, and here is the one thing wrong with it. */
  | { kind: "invalid"; message: string };

/**
 * The payload the deployment serves for a link that names no repository.
 *
 * Same origin, so `connect-src 'self'` reads it with no token and no GitHub
 * request. It is how a private repository — which an unauthenticated page
 * cannot fetch from GitHub — reaches this page at all: the surface is published
 * here as a static file instead.
 */
export const DEFAULT_SURFACE_URL = "/surface.json";

/**
 * Read a `Locator` from a query string.
 *
 * Each refusal says which parameter is wrong. A single "bad link" would leave a
 * reviewer editing a URL by guesswork.
 */
export function readLocator(search: string): LocatorResult {
  const params = new URLSearchParams(search);
  const repo = params.get("repo");
  const commit = params.get("commit");

  if (repo === null && commit === null) {
    return { kind: "default" };
  }
  if (repo === null || repo.trim() === "") {
    return { kind: "invalid", message: "This link names no repository." };
  }
  const repository = parseRepository(repo);
  if (repository === null) {
    return {
      kind: "invalid",
      message: "This link's repository is not a github.com repository this page can read.",
    };
  }
  if (commit === null || commit.trim() === "") {
    return { kind: "invalid", message: "This link names no commit." };
  }
  const sha = commit.trim().toLowerCase();
  if (!isCommitSha(sha)) {
    return { kind: "invalid", message: "This link's commit is not a Git object name." };
  }

  const pr = params.get("pr");
  let pullRequest: number | null = null;
  if (pr !== null && pr.trim() !== "") {
    const parsed = Number(pr.trim());
    if (!Number.isSafeInteger(parsed) || parsed <= 0) {
      return { kind: "invalid", message: "This link's pull request is not a number." };
    }
    pullRequest = parsed;
  }

  const rawFile = params.get("file");
  let file: string | null = null;
  if (rawFile !== null && rawFile.trim() !== "") {
    const candidate = rawFile.trim();
    // A repository-relative path and nothing else. This is not a security
    // control -- the contents API resolves paths inside one repository and
    // cannot be walked out of -- it is so that a mistyped link says which part
    // is wrong instead of reporting that GitHub has no such file.
    if (candidate.startsWith("/") || candidate.split("/").includes("..")) {
      return {
        kind: "invalid",
        message: "This link's file is not a path inside the repository.",
      };
    }
    file = candidate;
  }

  return { kind: "locator", locator: { repository, commit: sha, pullRequest, file } };
}

/**
 * Whether two Git object names name the same commit.
 *
 * Either may be abbreviated — the link often carries a short one and the
 * comment a full one — so the shorter is compared as a prefix of the longer.
 * This decides whether to warn the reviewer that the comment describes a
 * different commit than their link; it decides nothing about a signature.
 */
export function sameCommit(left: string, right: string): boolean {
  const a = left.trim().toLowerCase();
  const b = right.trim().toLowerCase();
  if (a === "" || b === "") return false;
  return a.length <= b.length ? b.startsWith(a) : a.startsWith(b);
}

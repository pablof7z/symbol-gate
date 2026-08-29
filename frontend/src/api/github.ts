/**
 * The read-only GitHub client the hosted signing page uses, and the only place
 * it touches the network.
 *
 * It reads two public endpoints without credentials: the pull requests a commit
 * belongs to, and an issue's comments. There is no token, no OAuth, no cookie
 * and no write path — `credentials: "omit"` is set explicitly so that a
 * reviewer signed into github.com in the same browser does not have their
 * session silently attached to these requests.
 *
 * # Nothing it returns is trusted
 *
 * A comment body is text anyone with write access to the repository can edit.
 * This module makes no attempt to authenticate it and the page makes no claim
 * about it. `symbol-gate verify` re-derives every declaration from source and
 * compares byte for byte, so a signature produced over doctored text matches no
 * declaration and approves nothing. The value of reading the comment is that it
 * saves the reviewer a clone; the value of the signature comes from the text
 * matching, which is decided somewhere else entirely.
 *
 * # Failure is a value, never an exception
 *
 * Every call returns a {@link GithubOutcome}. The unauthenticated API allows
 * roughly sixty requests an hour per IP, and running out is an ordinary,
 * expected outcome that the reviewer has to be told about in words — not an
 * error to swallow and not something to retry behind their back. **Nothing here
 * retries.** A request that failed failed; asking again is the reviewer's
 * decision, because they are the one paying for it out of a budget of sixty.
 */

/** One repository, as GitHub addresses it. */
export interface RepoRef {
  /** The owner login, exactly as it appears in the URL. */
  owner: string;
  /** The repository name, without any `.git` suffix. */
  repo: string;
}

/** One comment on a pull request, reduced to what the page reads. */
export interface CommentView {
  /** GitHub's numeric comment id. */
  id: number;
  /** The comment body, verbatim and untrusted. */
  body: string;
  /** The ISO-8601 instant of the last edit, or of creation if never edited. */
  updatedAt: string;
}

/**
 * What one request produced.
 *
 * The five cases are kept apart because each asks something different of the
 * reviewer: wait, check the link, come back later, or nothing at all.
 */
export type GithubOutcome<T> =
  /** The request succeeded and the body was the shape this endpoint promises. */
  | { kind: "ok"; value: T }
  /**
   * The per-IP hourly budget is spent. `resetAt` is when GitHub says it comes
   * back, when it said; the page prints it and stops.
   */
  | { kind: "rate_limited"; resetAt: Date | null }
  /** GitHub answered, and there is no such repository, commit or pull request. */
  | { kind: "not_found"; what: string }
  /** The request never completed: offline, DNS, TLS, a blocked origin. */
  | { kind: "unreachable"; message: string }
  /** GitHub answered with something this client cannot read as the promised shape. */
  | { kind: "unusable"; message: string };

/** The API origin. Hard-coded: this page reads github.com and nothing else. */
const API_ORIGIN = "https://api.github.com";

/**
 * Comment pages to read before giving up.
 *
 * A sticky comment keeps the position it was created at, so it is not reliably
 * on the last page, and walking every page of a long thread would spend the
 * hourly budget on one pull request. Three pages of a hundred is three hundred
 * comments, which is past the point where anyone is still reading the thread.
 * Exceeding it reports that the comment was not found in what was read, which
 * is true, rather than that it does not exist, which would not be.
 */
export const COMMENT_PAGE_LIMIT = 3;

/** Comments per request. GitHub's maximum, so the fewest requests. */
const COMMENTS_PER_PAGE = 100;

/** The `fetch` this module calls. Injectable so tests never reach the network. */
export type Fetcher = typeof fetch;

/**
 * Read `owner` and `repo` out of whatever the reviewer was handed.
 *
 * Accepts the forms a person actually copies — the browser URL, a clone URL, an
 * `owner/repo` pair — and refuses everything else, including a host that is not
 * github.com. Refusing is not a security control: the client only ever builds
 * `api.github.com` URLs from the two extracted segments, so a hostile host name
 * has nowhere to go. It exists so that a reviewer who pasted the wrong link is
 * told that, rather than watching a request for a repository that cannot exist.
 */
export function parseRepository(raw: string): RepoRef | null {
  const text = raw.trim();
  if (text === "") return null;

  let path = text;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(text) || text.startsWith("git@")) {
    let url: URL;
    try {
      url = new URL(text.startsWith("git@") ? `ssh://${text.replace(":", "/")}` : text);
    } catch {
      return null;
    }
    if (url.hostname.toLowerCase() !== "github.com") return null;
    path = url.pathname;
  }

  const segments = path.split("/").filter((segment) => segment !== "");
  const owner = segments[0];
  const repo = segments[1];
  if (owner === undefined || repo === undefined) return null;

  const name = repo.replace(/\.git$/, "");
  if (!isSegment(owner) || !isSegment(name)) return null;
  return { owner, repo: name };
}

/** Whether a path segment is one GitHub could have produced. */
function isSegment(value: string): boolean {
  return /^[A-Za-z0-9._-]+$/.test(value) && value !== "." && value !== "..";
}

/**
 * Whether a string is a Git object name GitHub would resolve.
 *
 * Seven hex characters or more, which is what `git log --abbrev-commit` and
 * every link a person copies out of the GitHub UI produce. Requiring all forty
 * would refuse a link a reviewer pasted from a commit list for no benefit; the
 * commit is a lookup key here and never an authority.
 */
export function isCommitSha(value: string): boolean {
  return /^[0-9a-f]{7,40}$/.test(value.trim());
}

/**
 * The pull requests a commit belongs to, newest first as GitHub orders them.
 *
 * One request. The page needs a pull request number to read comments and the
 * URL it is opened with names a commit, so this is the cost of not asking the
 * reviewer to find the number themselves — and it is why the page accepts a
 * `pr=` parameter that skips it.
 */
export async function pullRequestsForCommit(
  ref: RepoRef,
  sha: string,
  fetcher: Fetcher = fetch,
): Promise<GithubOutcome<number[]>> {
  const url = `${API_ORIGIN}/repos/${encode(ref.owner)}/${encode(ref.repo)}/commits/${encode(sha)}/pulls`;
  const outcome = await request(url, fetcher, "that commit");
  if (outcome.kind !== "ok") return outcome;

  const body = outcome.value.body;
  if (!Array.isArray(body)) {
    return { kind: "unusable", message: "GitHub did not answer with a list of pull requests." };
  }
  const numbers: number[] = [];
  for (const entry of body) {
    const number = readNumber(entry, "number");
    if (number !== null) numbers.push(number);
  }
  return { kind: "ok", value: numbers };
}

/**
 * Every comment on a pull request, up to {@link COMMENT_PAGE_LIMIT} pages.
 *
 * Review comments on individual lines are a different endpoint and are not
 * read: the sticky comment is an issue comment on the conversation.
 */
export async function pullRequestComments(
  ref: RepoRef,
  pullRequest: number,
  fetcher: Fetcher = fetch,
): Promise<GithubOutcome<CommentView[]>> {
  const base = `${API_ORIGIN}/repos/${encode(ref.owner)}/${encode(ref.repo)}/issues/${pullRequest}/comments`;
  const comments: CommentView[] = [];

  for (let page = 1; page <= COMMENT_PAGE_LIMIT; page += 1) {
    const outcome = await request(
      `${base}?per_page=${COMMENTS_PER_PAGE}&page=${page}`,
      fetcher,
      "that pull request",
    );
    if (outcome.kind !== "ok") return outcome;

    const body = outcome.value.body;
    if (!Array.isArray(body)) {
      return { kind: "unusable", message: "GitHub did not answer with a list of comments." };
    }
    for (const entry of body) {
      const view = readComment(entry);
      if (view !== null) comments.push(view);
    }
    // A short page is the last page, whatever the Link header says.
    if (body.length < COMMENTS_PER_PAGE) break;
  }

  return { kind: "ok", value: comments };
}

/** A response body, plus the headers the caller is allowed to care about. */
interface RawResponse {
  body: unknown;
}

/**
 * One request, with every failure turned into a value.
 *
 * `credentials: "omit"` and `referrerPolicy: "no-referrer"` are both
 * deliberate: this page reads public data and has no reason to tell GitHub who
 * is reading it or which page they came from.
 */
/**
 * Read one file out of a repository at an exact commit.
 *
 * The pull request comment carries a payload inline, which caps it at what one
 * comment holds. A repository signing its whole surface for the first time is
 * far past that -- fava's is 203 KB against a comment's practical 60 KB -- so
 * the payload lives in a file and this reads it.
 *
 * Pinned to a commit, never a branch: the reviewer signs declaration text, and
 * a branch name would let the bytes change between the page rendering them and
 * the reviewer pressing sign.
 *
 * `token` is optional and only needed for a private repository. It is never
 * persisted by this module and never reaches any origin but `api.github.com`.
 */
export async function repositoryFile(
  repo: RepoRef,
  commit: string,
  path: string,
  fetcher: Fetcher = fetch,
  token?: string | null,
): Promise<GithubOutcome<string>> {
  const encoded = path.split("/").map(encodeURIComponent).join("/");
  const url = `${API_ORIGIN}/repos/${repo.owner}/${repo.repo}/contents/${encoded}?ref=${encodeURIComponent(commit)}`;
  const outcome = await request(url, fetcher, `${path} at ${commit.slice(0, 12)}`, token);
  if (outcome.kind !== "ok") return outcome;

  const body = outcome.value.body;
  if (typeof body !== "object" || body === null || Array.isArray(body)) {
    return { kind: "unusable", message: "GitHub's answer was not a file." };
  }
  const record = body as Record<string, unknown>;
  const content = record["content"];
  const encoding = record["encoding"];
  if (typeof content !== "string" || encoding !== "base64") {
    // A directory, a submodule, or a file past the size the contents API will
    // inline. Each is a different mistake in the link, and none is a failure to
    // reach GitHub.
    return {
      kind: "unusable",
      message: `${path} is not a file this page can read at that commit.`,
    };
  }

  try {
    // `atob` yields one character per byte; the payload is UTF-8, so the bytes
    // have to be decoded as such or every non-ASCII declaration is corrupted.
    const binary = atob(content.replace(/\s/g, ""));
    const bytes = Uint8Array.from(binary, (character) => character.charCodeAt(0));
    return { kind: "ok", value: new TextDecoder().decode(bytes) };
  } catch {
    return { kind: "unusable", message: `${path} could not be decoded.` };
  }
}

async function request(
  url: string,
  fetcher: Fetcher,
  what: string,
  token?: string | null,
): Promise<GithubOutcome<RawResponse>> {
  // `Authorization` is not CORS-safelisted, so sending one costs a preflight.
  // That is why a token is opt-in: without one the page keeps the single-request
  // read it was built around, and a reviewer only pays the extra round trip when
  // the repository cannot be read without it.
  const headers: Record<string, string> = { Accept: "application/vnd.github+json" };
  if (token !== undefined && token !== null && token !== "") {
    headers["Authorization"] = `Bearer ${token}`;
  }

  let response: Response;
  try {
    response = await fetcher(url, {
      method: "GET",
      headers,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      mode: "cors",
      cache: "no-store",
    });
  } catch {
    // The rejection itself is never surfaced or logged: it carries a URL, and a
    // URL is how incidental detail escapes into a screenshot.
    return { kind: "unreachable", message: "GitHub could not be reached from this browser." };
  }

  if (isRateLimited(response)) {
    return { kind: "rate_limited", resetAt: readResetAt(response) };
  }
  if (response.status === 404) {
    return { kind: "not_found", what };
  }
  if (!response.ok) {
    return { kind: "unusable", message: `GitHub answered with status ${response.status}.` };
  }

  let body: unknown;
  try {
    body = await response.json();
  } catch {
    return { kind: "unusable", message: "GitHub's answer was not JSON." };
  }
  return { kind: "ok", value: { body } };
}

/**
 * Whether this response is the budget running out.
 *
 * Both of GitHub's limits land here. The primary one is a 403 or 429 with
 * `x-ratelimit-remaining: 0`; the secondary abuse limit is a 403 carrying
 * `retry-after` instead. A 403 with neither is somebody's proxy or a private
 * repository, and must not be reported as a rate limit — telling a reviewer to
 * wait an hour for something waiting will not fix is worse than saying nothing.
 */
function isRateLimited(response: Response): boolean {
  if (response.status !== 403 && response.status !== 429) return false;
  return (
    response.headers.get("x-ratelimit-remaining") === "0" ||
    response.headers.get("retry-after") !== null
  );
}

/**
 * When GitHub says the budget comes back, if it said.
 *
 * `x-ratelimit-reset` is Unix seconds; `retry-after` is a delay in seconds.
 * Neither is required to be present and neither is believed beyond being a
 * number — a header that is not one produces `null`, and the page then says it
 * does not know when, which is the truth.
 */
function readResetAt(response: Response): Date | null {
  const reset = response.headers.get("x-ratelimit-reset");
  if (reset !== null) {
    const seconds = Number(reset);
    if (Number.isFinite(seconds) && seconds > 0) return new Date(seconds * 1000);
  }
  const retryAfter = response.headers.get("retry-after");
  if (retryAfter !== null) {
    const seconds = Number(retryAfter);
    if (Number.isFinite(seconds) && seconds >= 0) return new Date(Date.now() + seconds * 1000);
  }
  return null;
}

/** One comment, or `null` for an entry missing anything the page needs. */
function readComment(entry: unknown): CommentView | null {
  const id = readNumber(entry, "id");
  const body = readString(entry, "body");
  if (id === null || body === null) return null;
  return { id, body, updatedAt: readString(entry, "updated_at") ?? "" };
}

/** A finite number field, or `null`. */
function readNumber(entry: unknown, field: string): number | null {
  if (typeof entry !== "object" || entry === null) return null;
  const value = (entry as Record<string, unknown>)[field];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** A string field, or `null`. */
function readString(entry: unknown, field: string): string | null {
  if (typeof entry !== "object" || entry === null) return null;
  const value = (entry as Record<string, unknown>)[field];
  return typeof value === "string" ? value : null;
}

/** One path segment, escaped. */
function encode(value: string): string {
  return encodeURIComponent(value);
}

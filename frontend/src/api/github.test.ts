/**
 * The read-only GitHub client.
 *
 * Almost every test here is about a failure, because the hosted signing page's
 * whole relationship with GitHub is "ask once, and be honest about what came
 * back". The two that matter most are the rate limit — sixty requests an hour
 * for a whole IP address, spent by anyone behind it — and the refusal to guess:
 * a 403 that is not a rate limit must not be reported as one, because telling a
 * reviewer to wait an hour for something waiting will not fix wastes the hour.
 *
 * Nothing here reaches the network. `fetch` is injected.
 */

import { describe, expect, it, vi } from "vitest";

import type { Fetcher } from "./github";
import {
  COMMENT_PAGE_LIMIT,
  isCommitSha,
  parseRepository,
  pullRequestComments,
  pullRequestsForCommit,
} from "./github";

const REPO = { owner: "acme", repo: "widgets" };
const SHA = "8f14e45fceea167a5a36dedd4bea2543f7b3a8c1";

/** A `fetch` that answers every call with the same response. */
function answering(response: Response): Fetcher {
  return vi.fn(async () => response) as unknown as Fetcher;
}

/** A JSON response with the headers a test cares about. */
function json(body: unknown, init: ResponseInit = {}): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
    ...init,
  });
}

describe("parseRepository", () => {
  it("reads the forms a person actually pastes", () => {
    for (const raw of [
      "https://github.com/acme/widgets",
      "https://github.com/acme/widgets.git",
      "https://github.com/acme/widgets/pull/12",
      "http://github.com/acme/widgets",
      "git@github.com:acme/widgets.git",
      "acme/widgets",
      "  https://github.com/acme/widgets/  ",
    ]) {
      expect(parseRepository(raw), raw).toEqual(REPO);
    }
  });

  it("refuses a host that is not github.com", () => {
    expect(parseRepository("https://gitlab.com/acme/widgets")).toBeNull();
    expect(parseRepository("https://github.com.evil.test/acme/widgets")).toBeNull();
  });

  it("refuses anything that is not one owner and one repository", () => {
    for (const raw of ["", "   ", "acme", "https://github.com/acme", "acme/../etc", "a/b c"]) {
      expect(parseRepository(raw), raw).toBeNull();
    }
  });
});

describe("isCommitSha", () => {
  it("accepts an abbreviated object name and a full one", () => {
    expect(isCommitSha(SHA)).toBe(true);
    expect(isCommitSha("8f14e45")).toBe(true);
  });

  it("refuses anything else", () => {
    for (const raw of ["", "8f14e4", "8F14E45FCEEA167A", "main", `${SHA}0`]) {
      expect(isCommitSha(raw), raw).toBe(false);
    }
  });
});

describe("running out of requests", () => {
  it("reports the primary rate limit and when GitHub said it returns", async () => {
    const reset = Math.floor(Date.now() / 1000) + 900;
    const fetcher = answering(
      json(
        { message: "API rate limit exceeded" },
        { status: 403, headers: { "x-ratelimit-remaining": "0", "x-ratelimit-reset": `${reset}` } },
      ),
    );

    const outcome = await pullRequestsForCommit(REPO, SHA, fetcher);

    expect(outcome.kind).toBe("rate_limited");
    if (outcome.kind !== "rate_limited") return;
    expect(outcome.resetAt?.getTime()).toBe(reset * 1000);
  });

  it("reports a 429 the same way", async () => {
    const fetcher = answering(json({}, { status: 429, headers: { "x-ratelimit-remaining": "0" } }));
    const outcome = await pullRequestComments(REPO, 7, fetcher);
    expect(outcome).toEqual({ kind: "rate_limited", resetAt: null });
  });

  it("reports the secondary limit, which carries retry-after and no budget header", async () => {
    const outcome = await pullRequestComments(
      REPO,
      7,
      answering(json({}, { status: 403, headers: { "retry-after": "60" } })),
    );
    expect(outcome.kind).toBe("rate_limited");
    if (outcome.kind !== "rate_limited") return;
    expect(outcome.resetAt).not.toBeNull();
  });

  it("does not call a plain 403 a rate limit", async () => {
    const outcome = await pullRequestComments(REPO, 7, answering(json({}, { status: 403 })));
    expect(outcome.kind).toBe("unusable");
  });

  it("never retries a request that failed", async () => {
    const fetcher = vi.fn(async () =>
      json({}, { status: 403, headers: { "x-ratelimit-remaining": "0" } }),
    ) as unknown as Fetcher;

    await pullRequestsForCommit(REPO, SHA, fetcher);

    expect(fetcher).toHaveBeenCalledTimes(1);
  });
});

describe("what else can come back", () => {
  it("distinguishes a missing thing from a broken answer", async () => {
    expect(await pullRequestsForCommit(REPO, SHA, answering(json({}, { status: 404 })))).toEqual({
      kind: "not_found",
      what: "that commit",
    });
    expect(
      (await pullRequestsForCommit(REPO, SHA, answering(json({}, { status: 500 })))).kind,
    ).toBe("unusable");
  });

  it("turns a transport failure into a value, and says nothing about the URL", async () => {
    const fetcher = vi.fn(async () => {
      throw new TypeError("Failed to fetch https://api.github.com/repos/acme/widgets");
    }) as unknown as Fetcher;

    const outcome = await pullRequestsForCommit(REPO, SHA, fetcher);

    expect(outcome.kind).toBe("unreachable");
    if (outcome.kind !== "unreachable") return;
    expect(outcome.message).not.toContain("api.github.com");
  });

  it("refuses an answer that is not the promised shape", async () => {
    expect((await pullRequestsForCommit(REPO, SHA, answering(json({ nope: true })))).kind).toBe(
      "unusable",
    );
    const notJson = new Response("<html>", { status: 200 });
    expect((await pullRequestComments(REPO, 7, answering(notJson))).kind).toBe("unusable");
  });

  it("sends no credentials, so a signed-in reviewer's session is not attached", async () => {
    const fetcher = vi.fn(async () => json([])) as unknown as Fetcher;

    await pullRequestComments(REPO, 7, fetcher);

    const [, init] = (fetcher as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(init.credentials).toBe("omit");
    expect(init.referrerPolicy).toBe("no-referrer");
    // Only CORS-safelisted headers, so no preflight spends a second request.
    expect(Object.keys(init.headers as Record<string, string>)).toEqual(["Accept"]);
  });
});

describe("reading what came back", () => {
  it("keeps the pull request numbers and drops entries without one", async () => {
    const fetcher = answering(json([{ number: 12 }, { title: "no number" }, { number: 4 }]));
    expect(await pullRequestsForCommit(REPO, SHA, fetcher)).toEqual({ kind: "ok", value: [12, 4] });
  });

  it("keeps a comment's body verbatim", async () => {
    const body = "line one\n\n  indented\ttab\n";
    const fetcher = answering(json([{ id: 5, body, updated_at: "2026-01-01T00:00:00Z" }]));

    const outcome = await pullRequestComments(REPO, 7, fetcher);

    expect(outcome).toEqual({
      kind: "ok",
      value: [{ id: 5, body, updatedAt: "2026-01-01T00:00:00Z" }],
    });
  });

  it("stops at the first short page rather than spending another request", async () => {
    const fetcher = vi.fn(async () =>
      json([{ id: 1, body: "one", updated_at: "" }]),
    ) as unknown as Fetcher;

    await pullRequestComments(REPO, 7, fetcher);

    expect(fetcher).toHaveBeenCalledTimes(1);
  });

  it("reads at most a bounded number of pages, however long the thread is", async () => {
    const full = Array.from({ length: 100 }, (_, index) => ({
      id: index,
      body: "x",
      updated_at: "",
    }));
    const fetcher = vi.fn(async () => json(full)) as unknown as Fetcher;

    const outcome = await pullRequestComments(REPO, 7, fetcher);

    expect(fetcher).toHaveBeenCalledTimes(COMMENT_PAGE_LIMIT);
    expect(outcome.kind).toBe("ok");
  });
});

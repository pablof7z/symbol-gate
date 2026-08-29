/**
 * The link the reviewer followed.
 *
 * Every refusal names the one parameter that is wrong. A single "bad link"
 * would leave someone editing a URL by guesswork, on a page whose whole reason
 * to exist is that they have no checkout to fall back to.
 */

import { describe, expect, it } from "vitest";

import { NO_LINK_MESSAGE, readLocator, sameCommit } from "./locator";

const SHA = "8f14e45fceea167a5a36dedd4bea2543f7b3a8c1";
const LINK = `?repo=https%3A%2F%2Fgithub.com%2Facme%2Fwidgets&commit=${SHA}`;

describe("readLocator", () => {
  it("reads the link the workflow writes", () => {
    expect(readLocator(LINK)).toEqual({
      kind: "locator",
      locator: {
        repository: { owner: "acme", repo: "widgets" },
        commit: SHA,
        pullRequest: null,
        file: null,
      },
    });
  });

  it("takes a pull request number, which saves a request out of sixty", () => {
    const result = readLocator(`${LINK}&pr=12`);
    expect(result.kind === "locator" && result.locator.pullRequest).toBe(12);
  });

  it("lowercases the commit so it compares against the comment's", () => {
    const result = readLocator(`?repo=acme/widgets&commit=${SHA.toUpperCase()}`);
    expect(result.kind === "locator" && result.locator.commit).toBe(SHA);
  });

  it("says what to do when the page was opened with nothing", () => {
    expect(readLocator("")).toEqual({ kind: "invalid", message: NO_LINK_MESSAGE });
  });

  it("names the one parameter that is wrong", () => {
    const cases: [string, string][] = [
      [`?commit=${SHA}`, "no repository"],
      [`?repo=&commit=${SHA}`, "no repository"],
      [`?repo=https://gitlab.com/acme/widgets&commit=${SHA}`, "github.com repository"],
      ["?repo=acme/widgets", "no commit"],
      ["?repo=acme/widgets&commit=main", "Git object name"],
      [`${LINK}&pr=twelve`, "not a number"],
      [`${LINK}&pr=-3`, "not a number"],
    ];
    for (const [search, fragment] of cases) {
      const result = readLocator(search);
      expect(result.kind, search).toBe("invalid");
      if (result.kind !== "invalid") continue;
      expect(result.message, search).toContain(fragment);
    }
  });
});

describe("sameCommit", () => {
  it("matches an abbreviated name against a full one, either way round", () => {
    expect(sameCommit(SHA, "8f14e45")).toBe(true);
    expect(sameCommit("8f14e45", SHA)).toBe(true);
    expect(sameCommit(SHA, SHA)).toBe(true);
  });

  it("does not match two different commits, and never matches nothing", () => {
    expect(sameCommit(SHA, "0000000")).toBe(false);
    expect(sameCommit(SHA, "")).toBe(false);
  });
});

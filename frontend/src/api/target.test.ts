import { describe, expect, it } from "vitest";

import {
  INDEX_PATH,
  REVIEW_MAIN_PATH,
  isReviewRoute,
  reviewPullPath,
  targetFromSearch,
} from "./target";

describe("targetFromSearch", () => {
  it("reads a numeric pr as a pr-<n> target", () => {
    expect(targetFromSearch("?pr=7")).toBe("pr-7");
    expect(targetFromSearch("?pr=0")).toBe("pr-0");
  });

  it("reads an explicit target verbatim", () => {
    expect(targetFromSearch("?target=main")).toBe("main");
    expect(targetFromSearch("?target=pr-3")).toBe("pr-3");
  });

  it("prefers pr over target when both appear", () => {
    expect(targetFromSearch("?pr=4&target=main")).toBe("pr-4");
  });

  it("is the index (null) for a bare url", () => {
    expect(targetFromSearch("")).toBeNull();
    expect(targetFromSearch("?")).toBeNull();
    expect(targetFromSearch("?other=1")).toBeNull();
  });

  it("ignores a non-numeric pr rather than forwarding an impossible target", () => {
    expect(targetFromSearch("?pr=main")).toBeNull();
    expect(targetFromSearch("?pr=7x")).toBeNull();
    expect(targetFromSearch("?pr=")).toBeNull();
  });

  it("treats a blank target as no target", () => {
    expect(targetFromSearch("?target=")).toBeNull();
    expect(targetFromSearch("?target=%20")).toBeNull();
  });
});

describe("isReviewRoute", () => {
  it("is true only when a target is named", () => {
    expect(isReviewRoute("?pr=1")).toBe(true);
    expect(isReviewRoute("?target=main")).toBe(true);
    expect(isReviewRoute("")).toBe(false);
    expect(isReviewRoute("?pr=nope")).toBe(false);
  });
});

describe("link paths", () => {
  it("names the index, main, and a pull request", () => {
    expect(INDEX_PATH).toBe("/");
    expect(REVIEW_MAIN_PATH).toBe("/?target=main");
    expect(reviewPullPath(12)).toBe("/?pr=12");
  });
});

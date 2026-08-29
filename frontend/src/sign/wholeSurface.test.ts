/**
 * The whole-repository path: a payload read from a committed file.
 *
 * A pull request comment holds a change. A repository signing its surface for
 * the first time does not fit in one — fava's payload is 203 KB against a
 * comment's practical 60 KB — so the link names a file and the page reads it at
 * an exact commit.
 */

import { describe, expect, it } from "vitest";

import { loadUnsigned } from "./load";
import { readLocator } from "./locator";

const SHA = "9f1c0a2b3d4e5f60718293a4b5c6d7e8f9012345";
const FILE = ".symbol-gate/unsigned.json";

const PAYLOAD = {
  schema_version: 1,
  repository: "https://github.com/acme/widgets",
  commit: SHA,
  total: 2,
  complete: true,
  unsigned: [
    { symbol: "widgets::Gadget", declaration: "pub struct Gadget" },
    { symbol: "widgets::build", declaration: "pub fn build() -> Gadget" },
  ],
};

/** A contents-API answer carrying `body` as GitHub encodes it. */
function contentsResponse(body: string): Response {
  const bytes = new TextEncoder().encode(body);
  const binary = Array.from(bytes, (byte) => String.fromCharCode(byte)).join("");
  return new Response(JSON.stringify({ content: btoa(binary), encoding: "base64" }), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

function locatorFor(search: string) {
  const result = readLocator(search);
  if (result.kind !== "locator") throw new Error(`not a locator: ${result.message}`);
  return result.locator;
}

describe("a whole-surface link", () => {
  it("names the file to read and needs no pull request", () => {
    const locator = locatorFor(
      `?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`,
    );
    expect(locator.file).toBe(FILE);
    expect(locator.pullRequest).toBeNull();
  });

  it("refuses a file path that climbs out of the repository", () => {
    const result = readLocator(
      `?repo=https://github.com/acme/widgets&commit=${SHA}&file=../etc/passwd`,
    );
    expect(result.kind).toBe("invalid");
  });

  it("reads the declarations out of the committed file", async () => {
    const seen: string[] = [];
    const fetcher = (async (url: string | URL) => {
      seen.push(String(url));
      return contentsResponse(JSON.stringify(PAYLOAD));
    }) as unknown as typeof fetch;

    const result = await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
    );

    expect(result.kind).toBe("ready");
    if (result.kind !== "ready") return;
    expect(result.payload.declarations.map((entry) => entry.symbol)).toEqual([
      "widgets::Gadget",
      "widgets::build",
    ]);
    // One request, and pinned to the commit rather than a branch: the bytes a
    // reviewer signs must not move between rendering and signing.
    expect(seen).toHaveLength(1);
    expect(seen[0]).toContain(`ref=${SHA}`);
    expect(seen[0]).toContain("contents/.symbol-gate/unsigned.json");
  });

  it("never asks GitHub which pull requests the commit belongs to", async () => {
    const seen: string[] = [];
    const fetcher = (async (url: string | URL) => {
      seen.push(String(url));
      return contentsResponse(JSON.stringify(PAYLOAD));
    }) as unknown as typeof fetch;

    await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
    );
    expect(seen.some((url) => url.includes("/pulls"))).toBe(false);
  });

  it("sends no Authorization header without a token, so the read costs no preflight", async () => {
    let headers: Headers | undefined;
    const fetcher = (async (_url: string | URL, init?: RequestInit) => {
      headers = new Headers(init?.headers);
      return contentsResponse(JSON.stringify(PAYLOAD));
    }) as unknown as typeof fetch;

    await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
    );
    expect(headers?.has("authorization")).toBe(false);
  });

  it("sends the token when one is given, which is what a private repository needs", async () => {
    let headers: Headers | undefined;
    const fetcher = (async (_url: string | URL, init?: RequestInit) => {
      headers = new Headers(init?.headers);
      return contentsResponse(JSON.stringify(PAYLOAD));
    }) as unknown as typeof fetch;

    await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
      "ghp_example",
    );
    expect(headers?.get("authorization")).toBe("Bearer ghp_example");
  });

  it("decodes declarations outside ASCII rather than corrupting them", async () => {
    const payload = {
      ...PAYLOAD,
      total: 1,
      unsigned: [{ symbol: "widgets::naïve", declaration: "pub fn naïve() -> Ünit" }],
    };
    const fetcher = (async () =>
      contentsResponse(JSON.stringify(payload))) as unknown as typeof fetch;

    const result = await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
    );
    expect(result.kind).toBe("ready");
    if (result.kind !== "ready") return;
    expect(result.payload.declarations[0]?.declaration).toBe("pub fn naïve() -> Ünit");
  });

  it("says the file is missing rather than reporting nothing to sign", async () => {
    const fetcher = (async () =>
      new Response("{}", { status: 404 })) as unknown as typeof fetch;

    const result = await loadUnsigned(
      locatorFor(`?repo=https://github.com/acme/widgets&commit=${SHA}&file=${FILE}`),
      fetcher,
    );
    expect(result.kind).toBe("not_found");
  });
});

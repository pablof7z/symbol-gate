/**
 * The bare home page: a surface the deployment serves for itself.
 *
 * `sign.f7z.io` with no link loads `/surface.json` from its own origin — no
 * GitHub, no token — which is the only way a private repository reaches this
 * page. The payload names the repository and commit it describes, and the page
 * shows them the way it shows a link's.
 */

import { describe, expect, it } from "vitest";

import { loadServedSurface } from "./load";
import { readLocator } from "./locator";

const SHA = "9f1c0a2b3d4e5f60718293a4b5c6d7e8f9012345";

const PAYLOAD = {
  schema_version: 1,
  repository: "https://github.com/pablof7z/fava",
  commit: SHA,
  total: 2,
  complete: true,
  unsigned: [
    { symbol: "fava::Fava", declaration: "pub struct Fava" },
    { symbol: "fava::Fava::builder", declaration: "pub fn builder() -> FavaBuilder" },
  ],
};

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(typeof body === "string" ? body : JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

describe("the bare home page", () => {
  it("reads no query string as the served surface, not an error", () => {
    expect(readLocator("")).toEqual({ kind: "default" });
    expect(readLocator("?")).toEqual({ kind: "default" });
  });

  it("loads the declarations from the served payload", async () => {
    const seen: string[] = [];
    const fetcher = (async (url: string | URL) => {
      seen.push(String(url));
      return jsonResponse(PAYLOAD);
    }) as unknown as typeof fetch;

    const served = await loadServedSurface(fetcher);

    expect(served.result.kind).toBe("ready");
    if (served.result.kind !== "ready") return;
    expect(served.result.payload.declarations.map((entry) => entry.symbol)).toEqual([
      "fava::Fava",
      "fava::Fava::builder",
    ]);
    // Same origin, and no api.github.com in the request.
    expect(seen).toEqual(["/surface.json"]);
  });

  it("synthesizes the provenance from what the payload names", async () => {
    const fetcher = (async () => jsonResponse(PAYLOAD)) as unknown as typeof fetch;
    const served = await loadServedSurface(fetcher);

    expect(served.locator).not.toBeNull();
    expect(served.locator?.repository).toEqual({ owner: "pablof7z", repo: "fava" });
    expect(served.locator?.commit).toBe(SHA);
  });

  it("reports a missing surface as not-found, never as nothing to sign", async () => {
    const fetcher = (async () => jsonResponse("{}", 404)) as unknown as typeof fetch;
    const served = await loadServedSurface(fetcher);
    expect(served.result.kind).toBe("not_found");
    expect(served.locator).toBeNull();
  });

  it("refuses a payload that names no repository or commit", async () => {
    const fetcher = (async () =>
      jsonResponse({ ...PAYLOAD, repository: null, commit: null })) as unknown as typeof fetch;
    const served = await loadServedSurface(fetcher);
    expect(served.result.kind).toBe("unreadable");
    expect(served.locator).toBeNull();
  });

  it("never carries an authorization header, because the payload is same-origin", async () => {
    let init: RequestInit | undefined;
    const fetcher = (async (_url: string | URL, options?: RequestInit) => {
      init = options;
      return jsonResponse(PAYLOAD);
    }) as unknown as typeof fetch;

    await loadServedSurface(fetcher);
    const headers = new Headers(init?.headers);
    expect(headers.has("authorization")).toBe(false);
  });
});

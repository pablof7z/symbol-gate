/**
 * Signing in with a Nostr key.
 *
 * Each outcome asks the reviewer for a different next move, so each is asserted
 * on its own: no extension, a declined prompt, an untrusted key, a transport
 * failure, and the success that stores a token.
 */

import { afterEach, describe, expect, it } from "vitest";

import type { NostrProvider } from "./nostr";
import { buildAuthEvent, NIP98_KIND, signIn } from "./auth";
import { storedToken } from "./token";

const ORIGIN = "https://sign.example";

afterEach(() => {
  try {
    localStorage.clear();
  } catch {
    // Nothing to clear.
  }
});

/** A provider that signs whatever it is handed, echoing a fixed key. */
function signer(): NostrProvider {
  return {
    signEvent: async (event) => ({
      ...event,
      id: "a".repeat(64),
      pubkey: "b".repeat(64),
      sig: "c".repeat(128),
    }),
  };
}

function ok(body: unknown): typeof fetch {
  return (async () =>
    new Response(JSON.stringify(body), {
      status: 200,
      headers: { "content-type": "application/json" },
    })) as unknown as typeof fetch;
}

describe("buildAuthEvent", () => {
  it("is a NIP-98 event naming the auth URL and the POST it authorises", () => {
    const event = buildAuthEvent(ORIGIN, 1000);
    expect(event.kind).toBe(NIP98_KIND);
    expect(event.created_at).toBe(1000);
    expect(event.tags).toContainEqual(["u", `${ORIGIN}/api/v1/auth`]);
    expect(event.tags).toContainEqual(["method", "POST"]);
  });
});

describe("signIn", () => {
  it("reports no extension when there is nothing to sign with", async () => {
    const result = await signIn(undefined, ok({}), ORIGIN, 1000);
    expect(result.kind).toBe("no-extension");
  });

  it("reports a declined prompt as refused, not an error", async () => {
    const declining: NostrProvider = {
      signEvent: async () => {
        throw new Error("user rejected");
      },
    };
    const result = await signIn(declining, ok({}), ORIGIN, 1000);
    expect(result.kind).toBe("refused");
  });

  it("reads a 401 as an untrusted key", async () => {
    const forbidden = (async () => new Response("{}", { status: 401 })) as unknown as typeof fetch;
    const result = await signIn(signer(), forbidden, ORIGIN, 1000);
    expect(result.kind).toBe("untrusted");
  });

  it("stores the token and names the key on success", async () => {
    const result = await signIn(
      signer(),
      ok({ token: "tok-123", npub: "npub1abc", expires: 9999 }),
      ORIGIN,
      1000,
    );
    expect(result).toEqual({ kind: "signed-in", npub: "npub1abc" });
    expect(storedToken()).toBe("tok-123");
  });

  it("posts the signed event to the auth endpoint", async () => {
    const seen: { url: string; body: unknown }[] = [];
    const capture = (async (url: string | URL, init?: RequestInit) => {
      seen.push({ url: String(url), body: JSON.parse(String(init?.body)) });
      return new Response(JSON.stringify({ token: "t", npub: "n", expires: 1 }), { status: 200 });
    }) as unknown as typeof fetch;

    await signIn(signer(), capture, ORIGIN, 1000);
    expect(seen).toHaveLength(1);
    expect(seen[0]?.url).toBe("/api/v1/auth");
    expect((seen[0]?.body as { kind: number }).kind).toBe(NIP98_KIND);
    expect((seen[0]?.body as { sig: string }).sig).toBe("c".repeat(128));
  });

  it("does not store a token when the server omits one", async () => {
    const result = await signIn(signer(), ok({ npub: "n" }), ORIGIN, 1000);
    expect(result.kind).toBe("error");
    expect(storedToken()).toBeNull();
  });

  it("reports a transport failure without throwing", async () => {
    const dead = (async () => {
      throw new TypeError("network down");
    }) as unknown as typeof fetch;
    const result = await signIn(signer(), dead, ORIGIN, 1000);
    expect(result.kind).toBe("error");
  });
});

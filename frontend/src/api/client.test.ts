import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ApiError,
  IncompatibleVersionError,
  TransportError,
  classifyApiError,
} from "./errors";

import * as client from "./client";
import type { SignedEvent } from "./types";

interface FakeResponse {
  ok: boolean;
  status: number;
  text(): Promise<string>;
}

function jsonResponse(body: unknown, status = 200): FakeResponse {
  return {
    ok: status >= 200 && status < 300,
    status,
    text: () => Promise.resolve(JSON.stringify(body)),
  };
}

function errorResponse(status: number, code: string, message = "something happened"): FakeResponse {
  return jsonResponse(
    { schema_version: 1, api_version: 1, error: { code, message, details: [] } },
    status,
  );
}

/** A signed event with the right shape; nothing here checks a signature. */
function signedEvent(): SignedEvent {
  return {
    id: "a".repeat(64),
    pubkey: "b".repeat(64),
    kind: 29999,
    created_at: 1_735_689_600,
    tags: [["symbol", "nmp-nip29::relay::RelayUrl"]],
    content: "pub struct RelayUrl",
    sig: "c".repeat(128),
  };
}

const OK_SIGN = { schema_version: 1, api_version: 1, stored: 1 };
const OK_ASK = { schema_version: 1, api_version: 1, note: "Run symbol-gate ask." };

let fetchMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
  fetchMock = vi.fn().mockResolvedValue(jsonResponse({ schema_version: 1, api_version: 1 }));
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

function lastCall(): [string, RequestInit] {
  const call = fetchMock.mock.calls.at(-1);
  expect(call).toBeDefined();
  return call as [string, RequestInit];
}

function headerOf(init: RequestInit, name: string): string | undefined {
  return (init.headers as Record<string, string>)[name];
}

describe("the endpoint set", () => {
  it("is exactly the reads and writes the protocol defines", () => {
    // Every route the decision layer needed is gone, and none of them may come
    // back by accident: a client that could still reach one would be a client
    // that still had somewhere to record a decision. `getPulls` is a read, not a
    // decision — it lists what to review, and records nothing.
    expect(Object.keys(client.reviewApi).sort()).toEqual([
      "ask",
      "getPulls",
      "getSession",
      "rescan",
      "sign",
    ]);
  });
});

describe("review target", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("carries no ?target= for the default main", async () => {
    window.history.replaceState(null, "", "/?target=main");
    await client.getSession();
    expect(lastCall()[0]).toBe("/api/v1/session?target=main");
  });

  it("threads a pull request through as target=pr-<n> on every per-target route", async () => {
    window.history.replaceState(null, "", "/?pr=7");
    await client.getSession();
    expect(lastCall()[0]).toBe("/api/v1/session?target=pr-7");

    fetchMock.mockResolvedValueOnce(jsonResponse(OK_SIGN));
    await client.sign({ events: [signedEvent()] });
    expect(lastCall()[0]).toBe("/api/v1/sign?target=pr-7");

    expect(client.eventStreamPath()).toBe("/api/v1/events?target=pr-7");
  });

  it("sends no target on a bare url", async () => {
    await client.getSession();
    expect(lastCall()[0]).toBe("/api/v1/session");
  });

  it("never carries a target on the global /pulls route", async () => {
    window.history.replaceState(null, "", "/?pr=7");
    fetchMock.mockResolvedValueOnce(
      jsonResponse({ schema_version: 1, api_version: 1, pulls: [] }),
    );
    await client.getPulls();
    expect(lastCall()[0]).toBe("/api/v1/pulls");
  });
});

describe("request shape", () => {
  const invocations: Array<[string, () => Promise<unknown>]> = [
    ["getSession", () => client.getSession()],
    [
      "rescan",
      () => {
        fetchMock.mockResolvedValueOnce(
          jsonResponse({ schema_version: 1, api_version: 1, state: "blocked" }),
        );
        return client.rescan();
      },
    ],
    [
      "sign",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_SIGN));
        return client.sign({ events: [signedEvent()] });
      },
    ],
    [
      "ask",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_ASK));
        return client.ask({ symbol: "nmp-nip29::relay::RelayUrl", question: "why this name?" });
      },
    ],
  ];

  it.each(invocations)(
    "%s sends the API version header and no Authorization header",
    async (_name, run) => {
      await run();
      const [, init] = lastCall();

      expect(headerOf(init, "X-Symbol-Gate-Api")).toBe("1");
      expect(headerOf(init, "Authorization")).toBeUndefined();
    },
  );

  it.each(invocations)("%s uses a relative same-origin path", async (_name, run) => {
    await run();
    const [url, init] = lastCall();

    expect(url.startsWith("/api/v1/")).toBe(true);
    // An absolute URL is exactly how `connect-src 'self'` gets violated.
    expect(url).not.toMatch(/^https?:/);
    expect(url).not.toContain("//127.0.0.1");
    expect(init.mode).toBe("same-origin");
  });

  it.each(invocations)(
    "%s omits credentials, disables caching, and refuses redirects",
    async (_name, run) => {
      await run();
      const [, init] = lastCall();

      expect(init.credentials).toBe("omit");
      expect(init.cache).toBe("no-store");
      expect(init.redirect).toBe("error");
    },
  );

  it("passes an AbortSignal through on reads", async () => {
    const controller = new AbortController();
    await client.getSession({ signal: controller.signal });
    const [, init] = lastCall();

    expect(init.signal).toBe(controller.signal);
  });

  it("sends no body on a GET", async () => {
    await client.getSession();
    const [, init] = lastCall();

    expect(init.body).toBeUndefined();
    expect(headerOf(init, "Content-Type")).toBeUndefined();
  });

  it("sends the signed events verbatim, and nothing else", async () => {
    // The event id is the SHA-256 of the NIP-01 serialization of exactly these
    // values. Adding a field, reordering `tags`, or re-serializing `content`
    // would produce a body whose signature covers different bytes.
    const event = signedEvent();
    fetchMock.mockResolvedValueOnce(jsonResponse(OK_SIGN));
    await client.sign({ events: [event] });
    const [, init] = lastCall();

    expect(JSON.parse(init.body as string)).toEqual({ events: [event] });
  });

  it("carries no session revision, digest, or confirmation on a sign", async () => {
    // There is no session state to be stale against and nothing to confirm.
    // An event that matches no declaration is inert, so the server has nothing
    // to refuse and a refusal would establish nothing.
    fetchMock.mockResolvedValueOnce(jsonResponse(OK_SIGN));
    await client.sign({ events: [signedEvent()] });
    const [, init] = lastCall();

    const body = JSON.parse(init.body as string) as Record<string, unknown>;
    expect(Object.keys(body)).toEqual(["events"]);
  });

  it("sends the readable symbol path and the question on an ask", async () => {
    fetchMock.mockResolvedValueOnce(jsonResponse(OK_ASK));
    await client.ask({ symbol: "nmp-nip29::relay::RelayUrl", question: "why this name?" });
    const [, init] = lastCall();

    expect(JSON.parse(init.body as string)).toEqual({
      symbol: "nmp-nip29::relay::RelayUrl",
      question: "why this name?",
    });
  });
});

describe("error envelope parsing", () => {
  const cases: Array<[number, string, string]> = [
    // Neither code is one this server emits any more (the review server does
    // no request-level auth of any kind), but the parser must still turn an
    // unrecognised wire code into a usable, non-crashing generic error.
    [401, "unauthorized", "other"],
    [403, "origin_rejected", "other"],
    [400, "incompatible_version", "incompatible_version"],
    [404, "not_found", "other"],
    [413, "payload_too_large", "other"],
    [500, "internal", "other"],
  ];

  it.each(cases)("HTTP %i %s parses to a typed error", async (status, code, kind) => {
    fetchMock.mockResolvedValueOnce(errorResponse(status, code));

    const thrown = await client.getSession().catch((error: unknown) => error);

    expect(thrown).toBeInstanceOf(ApiError);
    const error = thrown as ApiError;
    expect(error.code).toBe(code);
    expect(error.status).toBe(status);
    expect(classifyApiError(error)).toBe(kind);
    // Never a raw Response and never a string.
    expect(typeof thrown).not.toBe("string");
  });

  it("has no stale class left to reach, because nothing can be stale", async () => {
    // There is no session, no revision and no decision, so a write carries no
    // expectation of what it is replacing. A 409 with no code of its own is a
    // plain refusal.
    fetchMock.mockResolvedValueOnce(errorResponse(409, "malformed"));
    const thrown = await client
      .sign({ events: [signedEvent()] })
      .catch((error: unknown) => error);
    expect(thrown).toBeInstanceOf(ApiError);
    expect(classifyApiError(thrown)).toBe("other");
  });

  it("gives incompatible_version its own class", async () => {
    fetchMock.mockResolvedValueOnce(errorResponse(400, "incompatible_version"));
    expect(await client.getSession().catch((e: unknown) => e)).toBeInstanceOf(
      IncompatibleVersionError,
    );
  });

  it("carries structured details through", async () => {
    fetchMock.mockResolvedValueOnce(
      jsonResponse(
        {
          schema_version: 1,
          api_version: 1,
          error: {
            code: "malformed",
            message: "That request body was not an event batch.",
            details: [{ kind: "symbol", value: "rust::pkg:a::Type" }],
          },
        },
        400,
      ),
    );

    const error = (await client.getSession().catch((e: unknown) => e)) as ApiError;
    expect(error.details).toEqual([{ kind: "symbol", value: "rust::pkg:a::Type" }]);
  });

  it("still produces a typed error when the failure body is not an envelope", async () => {
    fetchMock.mockResolvedValueOnce({
      ok: false,
      status: 500,
      text: () => Promise.resolve("<html>proxy error</html>"),
    });

    const error = (await client.getSession().catch((e: unknown) => e)) as ApiError;
    expect(error).toBeInstanceOf(ApiError);
    expect(error.code).toBe("internal");
  });

  it("rejects a 200 whose payload claims a different api_version", async () => {
    fetchMock.mockResolvedValueOnce(
      jsonResponse({ schema_version: 1, api_version: 2, state: "ready", session: {} }),
    );

    const error = await client.getSession().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(IncompatibleVersionError);
    // A hard failure, never a retry.
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe("retry policy", () => {
  it("never retries a sign on HTTP 500", async () => {
    // A retried sign would write the reviewer's events into the repository a
    // second time. They would be duplicates rather than forgeries, but the
    // store is append-only and nothing removes them.
    fetchMock.mockResolvedValue(errorResponse(500, "internal"));

    await client.sign({ events: [signedEvent()] }).catch(() => undefined);

    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("never retries a mutation on a transport failure", async () => {
    const mutations: Array<() => Promise<unknown>> = [
      () => client.sign({ events: [signedEvent()] }),
      () => client.ask({ symbol: "k", question: "why?" }),
      () => client.rescan(),
    ];

    for (const run of mutations) {
      fetchMock.mockClear();
      fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
      const error = await run().catch((e: unknown) => e);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      expect(error).toBeInstanceOf(TransportError);
    }
  });

  it("retries a read once on a transport failure, and no more", async () => {
    fetchMock
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockResolvedValueOnce(jsonResponse({ schema_version: 1, api_version: 1, state: "blocked" }));

    await client.getSession();
    expect(fetchMock).toHaveBeenCalledTimes(2);

    fetchMock.mockClear();
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    await client.getSession().catch(() => undefined);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("does not retry an aborted read", async () => {
    const abort = Object.assign(new Error("aborted"), { name: "AbortError" });
    fetchMock.mockRejectedValue(abort);

    const thrown = await client.getSession().catch((e: unknown) => e);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect((thrown as Error).name).toBe("AbortError");
  });
});

describe("query confinement", () => {
  it("strips the query from a path embedded in a transport error", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));

    const error = new TransportError("GET", "/api/v1/events?foo=bar", null);

    expect(error.message).toContain("/api/v1/events");
    expect(error.message).not.toContain("foo=bar");
    expect(error.message).not.toContain("?");
  });
});

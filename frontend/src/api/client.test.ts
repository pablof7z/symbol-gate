import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ApiError,
  IncompatibleVersionError,
  StaleWriteError,
  TransportError,
  UnauthorizedError,
  classifyApiError,
} from "./errors";

const TOKEN = "Tzt7k9QpX2mA-secret-session-token";

// The client's only dependency besides `fetch`. Stubbing it keeps these tests
// from depending on the URL jsdom happens to start with.
vi.mock("./token", () => ({
  getToken: () => TOKEN,
  hasToken: () => true,
  tokenState: () => "present",
  isFragmentStripped: () => true,
}));

import * as client from "./client";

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

const OK_MUTATION = {
  schema_version: 1,
  api_version: 1,
  revision: 8,
  item: null,
  session_replaced: true,
};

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

describe("request shape", () => {
  const invocations: Array<[string, () => Promise<unknown>]> = [
    ["getSession", () => client.getSession()],
    ["getSymbol", () => client.getSymbol("rust::pkg:a")],
    ["getNote", () => client.getNote("rust::pkg:a")],
    [
      "getPresets",
      () => {
        fetchMock.mockResolvedValueOnce(
          jsonResponse({ schema_version: 1, api_version: 1, presets: [] }),
        );
        return client.getPresets();
      },
    ],
    [
      "approveItem",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.approveItem({ item_id: "i1", item_digest: "d1", session_revision: 3 });
      },
    ],
    [
      "unapproveItem",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.unapproveItem({ item_id: "i1", item_digest: "d1", session_revision: 3 });
      },
    ],
    [
      "requestFeedback",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.requestFeedback(
          { item_id: "i1", item_digest: "d1", session_revision: 3 },
          "needs a better name",
        );
      },
    ],
    [
      "clearFeedback",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.clearFeedback({ item_id: "i1", item_digest: "d1", session_revision: 3 });
      },
    ],
    [
      "saveNote",
      () =>
        client.saveNote({ symbol_key: "rust::pkg:a", base_revision: null, body: "# note" }),
    ],
    [
      "setLabels",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.setLabels({ session_revision: 3, symbol_key: "rust::pkg:a", values: ["x"] });
      },
    ],
    [
      "savePresets",
      () => {
        fetchMock.mockResolvedValueOnce(
          jsonResponse({ schema_version: 1, api_version: 1, presets: [] }),
        );
        return client.savePresets([{ id: "p1", text: "Add examples." }]);
      },
    ],
    [
      "rescan",
      () => {
        fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
        return client.rescan();
      },
    ],
    [
      "sign",
      () => {
        fetchMock.mockResolvedValueOnce(
          jsonResponse({ state: "signer_failed", message: "the signer declined" }),
        );
        return client.sign({
          session_revision: 3,
          accept_baseline: false,
          accept_policy_change: false,
        });
      },
    ],
  ];

  it.each(invocations)("%s sends the bearer token and the API version header", async (_name, run) => {
    await run();
    const [, init] = lastCall();

    expect(headerOf(init, "Authorization")).toBe(`Bearer ${TOKEN}`);
    expect(headerOf(init, "X-Symbol-Gate-Api")).toBe("1");
  });

  it.each(invocations)("%s uses a relative same-origin path", async (_name, run) => {
    await run();
    const [url, init] = lastCall();

    expect(url.startsWith("/api/v1/")).toBe(true);
    // An absolute URL is exactly how `connect-src 'self'` gets violated.
    expect(url).not.toMatch(/^https?:/);
    expect(url).not.toContain("//127.0.0.1");
    expect(init.mode).toBe("same-origin");
  });

  it.each(invocations)("%s omits credentials, disables caching, and refuses redirects", async (
    _name,
    run,
  ) => {
    await run();
    const [, init] = lastCall();

    expect(init.credentials).toBe("omit");
    expect(init.cache).toBe("no-store");
    expect(init.redirect).toBe("error");
  });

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

  it("sends the exact item digest and session revision on an item mutation", async () => {
    fetchMock.mockResolvedValueOnce(jsonResponse(OK_MUTATION));
    await client.approveItem({ item_id: "i9", item_digest: "sha256:abc", session_revision: 12 });
    const [, init] = lastCall();

    expect(JSON.parse(init.body as string)).toEqual({
      item_id: "i9",
      item_digest: "sha256:abc",
      session_revision: 12,
    });
  });
});

describe("query encoding", () => {
  // Canonical keys contain every character that would otherwise truncate or
  // split a URL.
  const key = "rust::pkg:nmp/relay#RelayUrl%3Cinner%3E::mèthode";

  it("percent-encodes a canonical key round-trip on GET /symbol", async () => {
    await client.getSymbol(key);
    const [url] = lastCall();

    expect(url).toBe(`/api/v1/symbol?key=${encodeURIComponent(key)}`);
    // The path must not be split, the fragment must not begin, and the literal
    // must not survive.
    expect(url.slice("/api/v1/symbol?key=".length)).not.toContain("/");
    expect(url).not.toContain("#");
    expect(url.split("?")[0]).toBe("/api/v1/symbol");

    const parsed = new URL(url, "http://127.0.0.1:9999");
    expect(parsed.searchParams.get("key")).toBe(key);
  });

  it("percent-encodes a canonical key round-trip on GET /notes", async () => {
    await client.getNote(key);
    const [url] = lastCall();

    const parsed = new URL(url, "http://127.0.0.1:9999");
    expect(parsed.pathname).toBe("/api/v1/notes");
    expect(parsed.searchParams.get("key")).toBe(key);
  });
});

describe("error envelope parsing", () => {
  const cases: Array<[number, string, string]> = [
    [401, "unauthorized", "unauthorized"],
    [403, "origin_rejected", "other"],
    [400, "incompatible_version", "incompatible_version"],
    [409, "session_stale", "stale"],
    [409, "note_stale", "stale"],
    [404, "not_found", "other"],
    [422, "summary_missing", "other"],
    [502, "signer_failed", "other"],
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

  it("gives a stale write its own class for both codes", async () => {
    fetchMock.mockResolvedValueOnce(errorResponse(409, "session_stale"));
    const sessionStale = await client
      .approveItem({ item_id: "i1", item_digest: "d1", session_revision: 1 })
      .catch((error: unknown) => error);
    expect(sessionStale).toBeInstanceOf(StaleWriteError);

    fetchMock.mockResolvedValueOnce(errorResponse(409, "note_stale"));
    const noteStale = await client
      .saveNote({ symbol_key: "k", base_revision: "r", body: "b" })
      .catch((error: unknown) => error);
    expect(noteStale).toBeInstanceOf(StaleWriteError);
  });

  it("gives 401 and incompatible_version their own classes", async () => {
    fetchMock.mockResolvedValueOnce(errorResponse(401, "unauthorized"));
    expect(await client.getSession().catch((e: unknown) => e)).toBeInstanceOf(UnauthorizedError);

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
            code: "summary_missing",
            message: "That symbol has no summary.",
            details: [{ kind: "symbol", value: "rust::pkg:a::Type" }],
          },
        },
        422,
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
  it("never retries a mutation on HTTP 500", async () => {
    fetchMock.mockResolvedValue(errorResponse(500, "internal"));

    await client
      .approveItem({ item_id: "i1", item_digest: "d1", session_revision: 1 })
      .catch(() => undefined);

    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("never retries a mutation on a transport failure", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));

    const error = await client
      .approveItem({ item_id: "i1", item_digest: "d1", session_revision: 1 })
      .catch((e: unknown) => e);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(error).toBeInstanceOf(TransportError);
  });

  it("never retries any other mutation", async () => {
    const mutations: Array<() => Promise<unknown>> = [
      () => client.unapproveItem({ item_id: "i", item_digest: "d", session_revision: 1 }),
      () => client.clearFeedback({ item_id: "i", item_digest: "d", session_revision: 1 }),
      () => client.requestFeedback({ item_id: "i", item_digest: "d", session_revision: 1 }, "m"),
      () => client.saveNote({ symbol_key: "k", base_revision: null, body: "b" }),
      () => client.setLabels({ session_revision: 1, symbol_key: "k", values: [] }),
      () => client.savePresets([]),
      () => client.rescan(),
      () =>
        client.sign({ session_revision: 1, accept_baseline: true, accept_policy_change: false }),
    ];

    for (const run of mutations) {
      fetchMock.mockClear();
      fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
      await run().catch(() => undefined);
      expect(fetchMock).toHaveBeenCalledTimes(1);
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

describe("token confinement", () => {
  it("never puts the token in a thrown error's message", async () => {
    const failures: Array<() => Promise<unknown>> = [
      () => {
        fetchMock.mockRejectedValue(new TypeError(`Failed to fetch ${TOKEN}`));
        return client.getSession();
      },
      () => {
        fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
        return client.approveItem({ item_id: "i", item_digest: "d", session_revision: 1 });
      },
      () => {
        fetchMock.mockResolvedValue(errorResponse(401, "unauthorized"));
        return client.getSession();
      },
      () => {
        fetchMock.mockResolvedValue(errorResponse(409, "session_stale"));
        return client.rescan();
      },
      () => {
        fetchMock.mockResolvedValue({
          ok: true,
          status: 200,
          text: () => Promise.resolve("not json at all"),
        });
        return client.getSession();
      },
      () => {
        fetchMock.mockResolvedValue(
          jsonResponse({ schema_version: 1, api_version: 99, state: "ready" }),
        );
        return client.getSession();
      },
    ];

    for (const run of failures) {
      fetchMock.mockClear();
      const error = (await run().catch((e: unknown) => e)) as Error;
      expect(error).toBeInstanceOf(Error);
      expect(error.message).not.toContain(TOKEN);
      expect(String(error)).not.toContain(TOKEN);
      expect(error.stack ?? "").not.toContain(TOKEN);
    }
  });

  it("strips the query from a path embedded in a transport error", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));

    // The event stream is the one endpoint whose URL carries the token; an error
    // rendering its path must not carry the query along with it.
    const error = new TransportError("GET", `/api/v1/events?token=${TOKEN}`, null);

    expect(error.message).toContain("/api/v1/events");
    expect(error.message).not.toContain(TOKEN);
    expect(error.message).not.toContain("?");
  });
});

describe("presets envelope", () => {
  it("unwraps the presets array", async () => {
    fetchMock.mockResolvedValueOnce(
      jsonResponse({
        schema_version: 1,
        api_version: 1,
        presets: [{ id: "p1", text: "Add examples to illustrate this further." }],
      }),
    );

    await expect(client.getPresets()).resolves.toEqual([
      { id: "p1", text: "Add examples to illustrate this further." },
    ]);
  });
});

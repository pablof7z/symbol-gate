/**
 * The session store.
 *
 * What is asserted here is what the store is allowed to do, which is very
 * little: hold the last thing the local process said, and hand one declaration
 * at a time to the extension. Everything it must *not* do — derive approval,
 * patch a session from an event, keep a decision, accumulate a basket of rows,
 * or claim a stored event is a verified one — is asserted just as
 * deliberately.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ReviewApiClient } from "@/api/client";
import { ApiError, IncompatibleVersionError } from "@/api/errors";
import { storeToken, storedToken } from "@/api/token";
import type { ConnectionState, EventStreamHandlers, EventStreamSubscription } from "@/api/events";
import { APPROVAL_KIND, SYMBOL_TAG, type SignerOutcome, type UnsignedEvent } from "@/api/nostr";
import type {
  SessionResponse,
  SessionView,
  SignRequest,
  SignResult,
  TreeNode,
} from "@/api/types";
import {
  member,
  node,
  policy,
  readyResponse,
  reviewableNode,
  session as makeSession,
  signedEvent,
} from "@/testing/session";

import { createSessionStore, sessionIndexFor } from "./session";
import type { SessionStore } from "./session";

// ---------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------

function makeApi() {
  return {
    getSession: vi.fn<() => Promise<SessionResponse>>(),
    sign: vi.fn<(input: SignRequest) => Promise<SignResult>>(),
    ask: vi.fn(),
    rescan: vi.fn<() => Promise<SessionResponse>>(),
  };
}

function makeStream() {
  let handlers: EventStreamHandlers = {};
  let state: ConnectionState = "connecting";
  let closed = false;
  let opens = 0;

  const subscribe = (given: EventStreamHandlers): EventStreamSubscription => {
    handlers = given;
    opens += 1;
    closed = false;
    state = "connecting";
    return {
      get state() {
        return state;
      },
      close() {
        closed = true;
        state = "closed";
      },
    };
  };

  return {
    subscribe,
    get opens() {
      return opens;
    },
    get closed() {
      return closed;
    },
    open() {
      state = "open";
      handlers.onConnectionState?.("open");
    },
    drop() {
      state = "reconnecting";
      handlers.onConnectionState?.("reconnecting");
    },
    hello() {
      handlers.onHello?.({});
    },
    session() {
      handlers.onSession?.({ category: "signing" });
    },
  };
}

type Api = ReturnType<typeof makeApi>;
type Stream = ReturnType<typeof makeStream>;

let api: Api;
let stream: Stream;
let store: SessionStore;
/** Every batch the stand-in extension was handed, in call order. */
let handed: UnsignedEvent[][];
let signerOutcome: ((events: UnsignedEvent[]) => SignerOutcome) | null;

/**
 * A stand-in for the reviewer's NIP-07 extension.
 *
 * The page composes the events and someone with a key signs them. There is no
 * `window.nostr` under test, and there must not be a way to reach one from
 * here: the injection point takes events and returns signatures, never a key.
 */
function signer(events: UnsignedEvent[]): Promise<SignerOutcome> {
  handed.push(events);
  if (signerOutcome !== null) return Promise.resolve(signerOutcome(events));
  return Promise.resolve({
    kind: "signed",
    events: events.map((event, at) => signedEvent(event, at)),
  });
}

function build(): SessionStore {
  return createSessionStore({
    api: api as unknown as ReviewApiClient,
    subscribe: stream.subscribe,
    sign: signer,
  });
}

function signResult(stored: number): SignResult {
  return { schema_version: 1, api_version: 1, stored };
}

async function started(): Promise<void> {
  store.start();
  stream.open();
  await vi.waitFor(() => {
    expect(store.getState().loading).toBe(false);
    expect(api.getSession).toHaveBeenCalled();
  });
}

beforeEach(() => {
  api = makeApi();
  stream = makeStream();
  handed = [];
  signerOutcome = null;
  store = build();
});

/** Two signable declarations and the container they sit in. */
function surface(overrides: Partial<TreeNode> = {}): SessionView {
  return makeSession([
    node("rust::mod:relay", { kind: "module", has_children: true }),
    reviewableNode("rust::mod:relay/struct:RelayUrl", {
      parent_key: "rust::mod:relay",
      declaration: "pub struct RelayUrl(String)",
      ...overrides,
    }),
    reviewableNode("rust::mod:relay/fn:parse", {
      parent_key: "rust::mod:relay",
      declaration: "pub fn parse(text: &str) -> Result<RelayUrl>",
    }),
  ]);
}

// ---------------------------------------------------------------------------

describe("loading", () => {
  it("holds the ready session", async () => {
    const view = surface();
    api.getSession.mockResolvedValue(readyResponse(view));

    await started();

    expect(store.getState().phase).toEqual({ kind: "ready", session: view });
  });

  it("holds a blocked screen as an application state, not an error", async () => {
    api.getSession.mockResolvedValue({
      state: "blocked",
      schema_version: 1,
      api_version: 1,
      blocking: { code: "extraction_failed", message: "the extractor failed", remedy: null },
    });

    await started();

    const phase = store.getState().phase;
    expect(phase.kind).toBe("blocked");
    expect(store.getState().lastError).toBeNull();
  });

  it("treats incompatible_version as fatal, never as a retry", async () => {
    api.getSession.mockRejectedValue(
      new IncompatibleVersionError("this page is from another build", 400),
    );

    await started();

    expect(store.getState().phase.kind).toBe("fatal");
  });

  it("keeps the last good session when a later refresh fails", async () => {
    const view = surface();
    api.getSession.mockResolvedValue(readyResponse(view));
    await started();

    api.getSession.mockRejectedValue(new ApiError("io", "the disk went away", 500, []));
    await store.refresh();

    expect(store.getState().phase).toEqual({ kind: "ready", session: view });
    expect(store.getState().lastError?.code).toBe("io");
  });
});

describe("event stream", () => {
  beforeEach(() => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
  });

  it("refetches the complete session on a session event rather than patching", async () => {
    await started();
    const before = api.getSession.mock.calls.length;

    stream.session();
    await vi.waitFor(() => {
      expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
    });
  });

  it("refetches on every hello, including the one after a reconnect", async () => {
    await started();
    const before = api.getSession.mock.calls.length;

    stream.drop();
    stream.open();
    stream.hello();

    await vi.waitFor(() => {
      expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
    });
  });

  it("coalesces a burst of events into at most one extra fetch", async () => {
    await started();
    const before = api.getSession.mock.calls.length;

    stream.session();
    stream.session();
    stream.session();
    stream.session();

    await vi.waitFor(() => {
      expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
    });
    expect(api.getSession.mock.calls.length).toBeLessThanOrEqual(before + 2);
  });

  it("tracks connection state without blocking interaction", async () => {
    await started();
    expect(store.getState().connection).toBe("open");

    stream.drop();
    expect(store.getState().connection).toBe("reconnecting");
    // The session is still there to read.
    expect(store.getState().phase.kind).toBe("ready");
  });

  it("closes the stream on stop", async () => {
    await started();
    store.stop();
    expect(stream.closed).toBe(true);
  });
});

describe("the index", () => {
  it("returns the same index for the same session object", () => {
    const view = surface();
    expect(sessionIndexFor(view)).toBe(sessionIndexFor(view));
  });

  it("finds a row by key and by its readable symbol path", () => {
    const index = sessionIndexFor(surface());
    expect(index.byKey.get("rust::mod:relay/fn:parse")?.name).toBe("parse");
    expect(index.bySymbol.get("rust::mod:relay/fn:parse")?.name).toBe("parse");
  });

  it("finds a member by its own key, with the row that declares it", () => {
    // A parameter, a variant and a field have no row: a resolved type
    // reference still has to land somewhere, and this is where.
    const owner = reviewableNode("rust::fn:parse", {
      members: [member("rust::fn:parse/param:text", { name: "text" })],
    });
    const index = sessionIndexFor(makeSession([owner]));

    const found = index.memberByKey.get("rust::fn:parse/param:text");
    expect(found?.member.name).toBe("text");
    expect(found?.owner).toBe(owner);
    // And it is not a row.
    expect(index.byKey.has("rust::fn:parse/param:text")).toBe(false);
  });

  it("separates what can be signed from what has been", () => {
    const index = sessionIndexFor(surface({ signed: true }));
    expect(index.reviewable.map((n) => n.name)).toEqual(["RelayUrl", "parse"]);
    expect(index.unsigned.map((n) => n.name)).toEqual(["parse"]);
  });
});

describe("what the store does not hold", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();
  });

  it("keeps no set of rows waiting to be signed", () => {
    // A reviewer approves the declaration in front of them. There is no basket
    // to accumulate into, so there is no field here for one, and no way for a
    // choice made ten minutes ago to end up inside a prompt raised now.
    expect(Object.keys(store.getState())).not.toContain("selected");
    expect(store).not.toHaveProperty("toggleSelected");
    expect(store).not.toHaveProperty("setSelected");
    expect(store).not.toHaveProperty("clearSelected");
  });

  it("goes nowhere near storage across a signing round", async () => {
    // Nothing about a review survives a reload, because a signature is the only
    // durable record and it lives in the repository.
    api.sign.mockResolvedValue(signResult(1));
    await store.sign("rust::mod:relay/fn:parse");

    expect(Object.keys(localStorage)).toHaveLength(0);
  });
});

describe("signing", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    api.sign.mockResolvedValue(signResult(1));
    await started();
  });

  it("signs the declaration itself, verbatim, and not a digest of it", async () => {
    await store.sign("rust::mod:relay/struct:RelayUrl");

    expect(handed).toHaveLength(1);
    const [event] = handed[0]!;
    expect(event?.content).toBe("pub struct RelayUrl(String)");
    expect(event?.kind).toBe(APPROVAL_KIND);
    expect(event?.tags).toEqual([[SYMBOL_TAG, "rust::mod:relay/struct:RelayUrl"]]);
  });

  it("builds one event, for the symbol it was given and no other", async () => {
    // The whole point of signing per symbol: the prompt the reviewer answers
    // covers exactly the declaration they just read, and nothing they read at
    // some other moment.
    await store.sign("rust::mod:relay/struct:RelayUrl");

    expect(handed[0]).toHaveLength(1);
    expect(handed[0]![0]!.content).toBe("pub struct RelayUrl(String)");
  });

  it("reads the declaration from the session, not from anything a caller passed", async () => {
    // Only a key crosses the boundary. Text a component rendered before a
    // rescan cannot become the signed bytes.
    api.getSession.mockResolvedValue(
      readyResponse(surface({ declaration: "pub struct RelayUrl(Url)" })),
    );
    await store.refresh();

    await store.sign("rust::mod:relay/struct:RelayUrl");

    expect(handed[0]![0]!.content).toBe("pub struct RelayUrl(Url)");
  });

  it("posts exactly the event the extension returned", async () => {
    await store.sign("rust::mod:relay/fn:parse");

    const body = api.sign.mock.calls[0]![0];
    expect(body.events).toHaveLength(1);
    expect(Object.keys(body)).toEqual(["events"]);
  });

  it("never reaches a row that has nothing to sign", async () => {
    // A context row cannot produce an event: there is no symbol path to tag
    // and no declaration to be the content.
    const outcome = await store.sign("rust::mod:relay");

    expect(outcome).toMatchObject({ kind: "failed", reason: "nothing_to_sign" });
    expect(handed).toHaveLength(0);
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("says so, and stops before the network, when there is no extension", async () => {
    signerOutcome = () => ({ kind: "unavailable" });

    const outcome = await store.sign("rust::mod:relay/fn:parse");

    expect(outcome).toMatchObject({ kind: "failed", reason: "no_extension" });
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("distinguishes the reviewer declining from the write failing", async () => {
    // Two different things to tell them: nothing left the browser, versus a
    // real signature the repository would not take.
    signerOutcome = () => ({ kind: "refused", message: "user rejected" });
    const declined = await store.sign("rust::mod:relay/fn:parse");
    expect(declined).toEqual({
      kind: "failed",
      key: "rust::mod:relay/fn:parse",
      reason: "declined",
      message: "user rejected",
    });
    expect(api.sign).not.toHaveBeenCalled();

    signerOutcome = null;
    api.sign.mockRejectedValue(new ApiError("io", "the repository is read-only", 500, []));
    const notStored = await store.sign("rust::mod:relay/fn:parse");
    expect(notStored).toEqual({
      kind: "failed",
      key: "rust::mod:relay/fn:parse",
      reason: "write_failed",
      message: "the repository is read-only",
    });
  });

  it("reports what was stored and never that anything was approved", async () => {
    const outcome = await store.sign("rust::mod:relay/struct:RelayUrl");

    expect(outcome).toEqual({
      kind: "stored",
      key: "rust::mod:relay/struct:RelayUrl",
      stored: 1,
    });
    const status = store.getState().signing;
    expect(status.kind).toBe("stored");
    expect(JSON.stringify(status)).not.toContain("approved");
  });

  it("refetches after a stored signature rather than marking the row itself", async () => {
    // The row's `signed` flag comes from the next complete session. The store
    // never guesses that its own signature was the one written.
    const before = api.getSession.mock.calls.length;

    await store.sign("rust::mod:relay/fn:parse");

    expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
    expect(store.getState().phase).toEqual({ kind: "ready", session: expect.anything() });
  });

  it("never retries the write", async () => {
    api.sign.mockRejectedValue(new ApiError("io", "gone", 500, []));

    await store.sign("rust::mod:relay/fn:parse");

    expect(api.sign).toHaveBeenCalledTimes(1);
  });

  it("marks the round in progress against the symbol it is prompting for", async () => {
    let release: (() => void) | null = null;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.sign.mockImplementation(async () => {
      await gate;
      return signResult(1);
    });

    const pending = store.sign("rust::mod:relay/fn:parse");
    await vi.waitFor(() => {
      expect(store.getState().signing).toEqual({
        kind: "in_progress",
        key: "rust::mod:relay/fn:parse",
      });
    });
    release!();
    await pending;

    expect(store.getState().signing.kind).toBe("stored");
  });

  it("refuses a second round while one prompt is still open", async () => {
    // The extension takes one prompt at a time. A second would queue behind
    // the first for a declaration the reviewer has since moved away from.
    let release: (() => void) | null = null;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.sign.mockImplementation(async () => {
      await gate;
      return signResult(1);
    });

    const pending = store.sign("rust::mod:relay/fn:parse");
    await vi.waitFor(() => {
      expect(store.getState().signing.kind).toBe("in_progress");
    });

    const second = await store.sign("rust::mod:relay/struct:RelayUrl");

    expect(second).toEqual({ kind: "busy" });
    // The round that is running is still the true one, untouched.
    expect(store.getState().signing).toEqual({
      kind: "in_progress",
      key: "rust::mod:relay/fn:parse",
    });
    expect(handed).toHaveLength(1);

    release!();
    await pending;
  });
});

describe("asking a question", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();
  });

  it("sends the readable symbol path and the question", async () => {
    api.ask.mockResolvedValue({ schema_version: 1, api_version: 1, note: "run symbol-gate ask" });

    const outcome = await store.ask("rust::mod:relay/fn:parse", "why not `from_str`?");

    expect(outcome).toEqual({ kind: "asked" });
    expect(api.ask).toHaveBeenCalledWith({
      symbol: "rust::mod:relay/fn:parse",
      question: "why not `from_str`?",
    });
  });

  it("refetches, because the question is now a file in the repository", async () => {
    api.ask.mockResolvedValue({ schema_version: 1, api_version: 1, note: "run symbol-gate ask" });
    const before = api.getSession.mock.calls.length;

    await store.ask("rust::mod:relay/fn:parse", "why?");

    expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
  });

  it("changes nothing about what can be signed", async () => {
    api.ask.mockResolvedValue({ schema_version: 1, api_version: 1, note: "run symbol-gate ask" });

    await store.ask("rust::mod:relay/fn:parse", "why?");

    // A question is not a rejection: the declaration is untouched and still
    // signable, and no signing round was started or ended by asking it.
    expect(store.getState().signing.kind).toBe("idle");
    const node = sessionIndexFor(surface()).byKey.get("rust::mod:relay/fn:parse");
    expect(node?.declaration).toBe("pub fn parse(text: &str) -> Result<RelayUrl>");
  });

  it("surfaces a failure as a typed error", async () => {
    api.ask.mockRejectedValue(new ApiError("io", "the notes directory is read-only", 500, []));

    const outcome = await store.ask("rust::mod:relay/fn:parse", "why?");

    expect(outcome.kind).toBe("failed");
    if (outcome.kind !== "failed") return;
    expect(outcome.error.code).toBe("io");
  });
});

describe("rescan", () => {
  it("swaps in the surface the server returned, whole", async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();

    const rescanned = makeSession([reviewableNode("rust::fn:new_one")], {
      policy: policy({ signed: true }),
    });
    api.rescan.mockResolvedValue(readyResponse(rescanned));

    await store.rescan();

    expect(store.getState().phase).toEqual({ kind: "ready", session: rescanned });
  });

  it("leaves a key the rescan dropped unsignable, rather than remembering it", async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();

    api.rescan.mockResolvedValue(
      readyResponse(makeSession([reviewableNode("rust::mod:relay/fn:parse")])),
    );
    await store.rescan();

    const outcome = await store.sign("rust::mod:relay/struct:RelayUrl");
    expect(outcome).toMatchObject({ kind: "failed", reason: "nothing_to_sign" });
    expect(handed).toHaveLength(0);
  });
});


describe("a server that requires a login", () => {
  it("shows the sign-in phase and drops the stale token on 401", async () => {
    storeToken("stale-token");
    api.getSession.mockRejectedValue(new ApiError("unauthorized", "sign in", 401));

    await started();

    expect(store.getState().phase).toEqual({ kind: "unauthorized" });
    expect(storedToken()).toBeNull();
  });

  it("recovers to ready once a token is accepted and the session refetches", async () => {
    const view = surface();
    api.getSession.mockRejectedValueOnce(new ApiError("unauthorized", "sign in", 401));
    api.getSession.mockResolvedValue(readyResponse(view));

    await started();
    expect(store.getState().phase.kind).toBe("unauthorized");

    storeToken("good-token");
    await store.refresh();

    expect(store.getState().phase).toEqual({ kind: "ready", session: view });
  });
});

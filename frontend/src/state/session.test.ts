/**
 * The session store.
 *
 * What is asserted here is what the store is allowed to do, which is very
 * little: hold the last thing the local process said, hold the reviewer's
 * selection, and hand a batch of declarations to the extension. Everything it
 * must *not* do — derive approval, patch a session from an event, keep a
 * decision, or claim a stored event is a verified one — is asserted just as
 * deliberately.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ReviewApiClient } from "@/api/client";
import { ApiError, IncompatibleVersionError } from "@/api/errors";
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
  return {
    schema_version: 1,
    api_version: 1,
    stored,
    note: "Stored, not verified. Run symbol-gate verify against a trusted key.",
  };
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

describe("the selection", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();
  });

  it("starts empty", () => {
    expect(store.getState().selected.size).toBe(0);
  });

  it("ticks and unticks one row", () => {
    store.toggleSelected("rust::mod:relay/fn:parse");
    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);

    store.toggleSelected("rust::mod:relay/fn:parse");
    expect(store.getState().selected.size).toBe(0);
  });

  it("replaces the whole set, and clears it", () => {
    store.setSelected(["rust::mod:relay/fn:parse", "rust::mod:relay/struct:RelayUrl"]);
    expect(store.getState().selected.size).toBe(2);

    store.clearSelected();
    expect(store.getState().selected.size).toBe(0);
  });

  it("drops a key the new session no longer offers", async () => {
    store.setSelected(["rust::mod:relay/fn:parse", "gone::forever"]);

    await store.refresh();

    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);
  });

  it("drops a key the new session reports as already covered", async () => {
    // This is how a completed round empties the basket: the server says the
    // declaration is covered, so there is nothing left to sign for it. The
    // store never guesses which of its own signatures were written.
    store.setSelected(["rust::mod:relay/struct:RelayUrl", "rust::mod:relay/fn:parse"]);
    api.getSession.mockResolvedValue(readyResponse(surface({ signed: true })));

    await store.refresh();

    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);
  });

  it("goes nowhere near storage", () => {
    // A basket that survived a reload would be a decision the reviewer made in
    // a session they can no longer see.
    store.setSelected(["rust::mod:relay/fn:parse"]);
    expect(Object.keys(localStorage)).toHaveLength(0);
  });
});

describe("signing", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    api.sign.mockResolvedValue(signResult(2));
    await started();
  });

  it("signs the declaration itself, verbatim, and not a digest of it", async () => {
    store.setSelected(["rust::mod:relay/struct:RelayUrl"]);

    await store.sign();

    expect(handed).toHaveLength(1);
    const [event] = handed[0]!;
    expect(event?.content).toBe("pub struct RelayUrl(String)");
    expect(event?.kind).toBe(APPROVAL_KIND);
    expect(event?.tags).toEqual([[SYMBOL_TAG, "rust::mod:relay/struct:RelayUrl"]]);
  });

  it("builds one event per selected row and no more", async () => {
    store.setSelected(["rust::mod:relay/struct:RelayUrl", "rust::mod:relay/fn:parse"]);

    await store.sign();

    expect(handed[0]).toHaveLength(2);
    expect(handed[0]!.map((e) => e.content)).toEqual([
      "pub struct RelayUrl(String)",
      "pub fn parse(text: &str) -> Result<RelayUrl>",
    ]);
  });

  it("posts exactly the events the extension returned", async () => {
    store.setSelected(["rust::mod:relay/fn:parse"]);

    await store.sign();

    const body = api.sign.mock.calls[0]![0];
    expect(body.events).toHaveLength(1);
    expect(Object.keys(body)).toEqual(["events"]);
  });

  it("refuses before the network when nothing is selected", async () => {
    const outcome = await store.sign();

    expect(outcome).toEqual({ kind: "failed", message: "Nothing is selected to sign." });
    expect(handed).toHaveLength(0);
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("never reaches a row that has nothing to sign", async () => {
    // A context row cannot produce an event: there is no symbol path to tag
    // and no declaration to be the content.
    store.setSelected(["rust::mod:relay"]);

    const outcome = await store.sign();

    expect(outcome.kind).toBe("failed");
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("stops before the network when there is no signer", async () => {
    signerOutcome = () => ({ kind: "unavailable" });
    store.setSelected(["rust::mod:relay/fn:parse"]);

    const outcome = await store.sign();

    expect(outcome.kind).toBe("failed");
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("keeps every tick when the reviewer declines the first prompt", async () => {
    signerOutcome = () => ({ kind: "refused", message: "user rejected" });
    store.setSelected(["rust::mod:relay/fn:parse"]);

    const outcome = await store.sign();

    expect(outcome).toEqual({ kind: "failed", message: "user rejected" });
    // Nothing left the browser, so the reviewer can try again without
    // re-selecting everything.
    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);
    expect(api.sign).not.toHaveBeenCalled();
  });

  it("stores what the reviewer did sign when they decline partway", async () => {
    signerOutcome = (events) => ({
      kind: "partial",
      events: [signedEvent(events[0]!)],
      message: "user rejected",
    });
    api.sign.mockResolvedValue(signResult(1));
    store.setSelected(["rust::mod:relay/struct:RelayUrl", "rust::mod:relay/fn:parse"]);

    const outcome = await store.sign();

    expect(outcome).toEqual({
      kind: "partial",
      stored: 1,
      unsigned: 1,
      message: "user rejected",
    });
    expect(api.sign.mock.calls[0]![0].events).toHaveLength(1);
  });

  it("reports what was stored and never that anything was approved", async () => {
    store.setSelected(["rust::mod:relay/struct:RelayUrl", "rust::mod:relay/fn:parse"]);

    const outcome = await store.sign();

    expect(outcome).toEqual({ kind: "stored", stored: 2 });
    const status = store.getState().signing;
    expect(status.kind).toBe("stored");
    if (status.kind !== "stored") return;
    expect(status.note).toContain("verify");
    expect(JSON.stringify(status)).not.toContain("approved");
  });

  it("refetches after a round, whatever it produced", async () => {
    store.setSelected(["rust::mod:relay/fn:parse"]);
    const before = api.getSession.mock.calls.length;

    await store.sign();

    expect(api.getSession.mock.calls.length).toBeGreaterThan(before);
  });

  it("carries the server's own message when the write fails", async () => {
    api.sign.mockRejectedValue(new ApiError("io", "the repository is read-only", 500, []));
    store.setSelected(["rust::mod:relay/fn:parse"]);

    const outcome = await store.sign();

    expect(outcome).toEqual({ kind: "failed", message: "the repository is read-only" });
  });

  it("never retries the write", async () => {
    api.sign.mockRejectedValue(new ApiError("io", "gone", 500, []));
    store.setSelected(["rust::mod:relay/fn:parse"]);

    await store.sign();

    expect(api.sign).toHaveBeenCalledTimes(1);
  });

  it("marks the round in progress while the extension is prompting", async () => {
    let release: (() => void) | null = null;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    store.setSelected(["rust::mod:relay/fn:parse"]);
    api.sign.mockImplementation(async () => {
      await gate;
      return signResult(1);
    });

    const pending = store.sign();
    await vi.waitFor(() => {
      expect(store.getState().signing.kind).toBe("in_progress");
    });
    release!();
    await pending;

    expect(store.getState().signing.kind).toBe("stored");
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

  it("changes nothing about the selection or what is signed", async () => {
    api.ask.mockResolvedValue({ schema_version: 1, api_version: 1, note: "run symbol-gate ask" });
    store.setSelected(["rust::mod:relay/fn:parse"]);

    await store.ask("rust::mod:relay/fn:parse", "why?");

    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);
    expect(store.getState().signing.kind).toBe("idle");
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

  it("keeps a tick that survived the rescan and drops one that did not", async () => {
    api.getSession.mockResolvedValue(readyResponse(surface()));
    await started();
    store.setSelected(["rust::mod:relay/fn:parse", "rust::mod:relay/struct:RelayUrl"]);

    api.rescan.mockResolvedValue(
      readyResponse(makeSession([reviewableNode("rust::mod:relay/fn:parse")])),
    );
    await store.rescan();

    expect([...store.getState().selected]).toEqual(["rust::mod:relay/fn:parse"]);
  });
});

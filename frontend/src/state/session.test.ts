import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ReviewApiClient } from "@/api/client";
import { ApiError, IncompatibleVersionError, StaleWriteError } from "@/api/errors";
import type {
  ConnectionState,
  EventStreamHandlers,
  EventStreamSubscription,
} from "@/api/events";
import type {
  MutationResult,
  PolicyState,
  Readiness,
  ReviewItemView,
  SessionResponse,
  SessionView,
  Shape,
  SignedEvent,
  SignRequest,
  TreeNode,
  UnsignedEvent,
} from "@/api/types";

import {
  createSessionStore,
  isCarriedApproval,
  sessionIndexFor,
  type SessionStore,

} from "./session";

// ---------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------

const SHAPE: Shape = { form: "container", modifiers: [], bounds: [] };

const POLICY: PolicyState = {
  digest: "sha256:policy",
  changed_since_signed: false,
  changed_fields: [],
};

function node(overrides: Partial<TreeNode> & { key: string }): TreeNode {
  return {
    parent_key: null,
    name: overrides.key,
    kind: "module",
    visibility: "public",
    summary: "A summary.",
    shape: SHAPE,
    type_references: [],
    labels: [],
    generated: false,
    presence: "current",
    reviewable: false,
    item_id: null,
    has_children: false,
    extended_documentation: null,
    doc_links: [],
    ...overrides,
  };
}

function item(overrides: Partial<ReviewItemView> & { id: string }): ReviewItemView {
  return {
    digest: `sha256:${overrides.id}`,
    operation: "changed",
    symbol_key: overrides.id,
    decision: "pending",
    approvable: true,
    completeness: { state: "complete" },
    changes: [],
    feedback: null,
    carried_feedback: [],
    note_path: `.symbol-gate/notes/${overrides.id}.md`,
    ...overrides,
  };
}

function readiness(overrides: Partial<Readiness> = {}): Readiness {
  return {
    ready: false,
    pending: [],
    feedback_requested: [],
    incomplete: [],
    blocking_reason: "Some items are still pending.",
    ...overrides,
  };
}

function session(overrides: Partial<SessionView> = {}): SessionView {
  return {
    repository: { id: "repo-1", display_name: "nmp" },
    mode: "change",
    revision: 4,
    surface_digest: "sha256:surface",
    approval: { next_sequence: 2, previous_surface_digest: "sha256:previous" },
    policy: POLICY,
    readiness: readiness(),
    nodes: [],
    items: [],
    ...overrides,
  };
}

function ready(view: SessionView): SessionResponse {
  return { schema_version: 1, api_version: 1, state: "ready", session: view };
}

function mutation(overrides: Partial<MutationResult> = {}): MutationResult {
  return {
    schema_version: 1,
    api_version: 1,
    revision: 5,
    item: null,
    session_replaced: true,
    ...overrides,
  };
}

// ---------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------

function makeApi() {
  return {
    getSession: vi.fn<() => Promise<SessionResponse>>(),
    getSymbol: vi.fn(),
    getNote: vi.fn(),
    getPresets: vi.fn(),
    approveItem: vi.fn<() => Promise<MutationResult>>(),
    unapproveItem: vi.fn<() => Promise<MutationResult>>(),
    requestFeedback: vi.fn<() => Promise<MutationResult>>(),
    clearFeedback: vi.fn<() => Promise<MutationResult>>(),
    saveNote: vi.fn(),
    setLabels: vi.fn<() => Promise<MutationResult>>(),
    savePresets: vi.fn(),
    rescan: vi.fn<() => Promise<MutationResult>>(),
    sign: vi.fn(),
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
    hello(revision: number) {
      handlers.onHello?.({ revision });
    },
    session(revision: number, category: "approval" | "rescan" | "labels") {
      handlers.onSession?.({ revision, category });
    },
    note(symbol_key: string, revision: string | null) {
      handlers.onNote?.({ symbol_key, revision });
    },
    signing(state_: "started" | "succeeded" | "failed", message: string) {
      handlers.onSigning?.({ state: state_, message });
    },
  };
}

type Api = ReturnType<typeof makeApi>;
type Stream = ReturnType<typeof makeStream>;

let api: Api;
let stream: Stream;
let store: SessionStore;

/**
 * A stand-in for the reviewer's NIP-07 extension.
 *
 * The page composes the event and someone with a key signs it. There is no
 * `window.nostr` under test, and there must not be a way to reach one from
 * here: the injection point takes an event and returns a signature, never a
 * key.
 */
const signedEvent = (event: UnsignedEvent): SignedEvent => ({
  ...event,
  id: "a".repeat(64),
  pubkey: "b".repeat(64),
  sig: "c".repeat(128),
});

function build(): SessionStore {
  return createSessionStore({
    api: api as unknown as ReviewApiClient,
    subscribe: stream.subscribe,
    sign: (event) => Promise.resolve({ kind: "signed", event: signedEvent(event) }),
  });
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
  store = build();
});

// ---------------------------------------------------------------------------

describe("loading", () => {
  it("holds the ready session", async () => {
    const view = session({ revision: 9 });
    api.getSession.mockResolvedValue(ready(view));

    await started();

    expect(store.getState().phase).toEqual({ kind: "ready", session: view });
  });

  it("holds a blocked screen as an application state, not an error", async () => {
    api.getSession.mockResolvedValue({
      schema_version: 1,
      api_version: 1,
      state: "blocked",
      blocking: {
        code: "coverage_uncovered",
        message: "3 in-scope source files are claimed by no configured extractor.",
        remedy: "symbol-gate init",
      },
    });

    await started();

    const phase = store.getState().phase;
    expect(phase.kind).toBe("blocked");
    expect(phase.kind === "blocked" && phase.blocking.remedy).toBe("symbol-gate init");
    expect(store.getState().lastError).toBeNull();
  });

  it("treats incompatible_version as fatal, never as a retry", async () => {
    api.getSession.mockRejectedValue(new IncompatibleVersionError("Version 2, expected 1."));
    await started();
    expect(store.getState().phase).toMatchObject({
      kind: "fatal",
      reason: { kind: "incompatible_version" },
    });
  });

  it("keeps the last good session when a later refresh fails", async () => {
    const view = session({ revision: 3 });
    api.getSession.mockResolvedValueOnce(ready(view));
    await started();

    api.getSession.mockRejectedValueOnce(new Error("network gone"));
    await store.refresh();

    // A lost network must not blank a tree the reviewer is reading.
    expect(store.getState().phase).toEqual({ kind: "ready", session: view });
    expect(store.getState().lastError).not.toBeNull();
  });
});

describe("event stream", () => {
  it("refetches the complete session on a session event rather than patching", async () => {
    const first = session({ revision: 1 });
    const second = session({ revision: 2 });
    api.getSession.mockResolvedValueOnce(ready(first)).mockResolvedValueOnce(ready(second));

    await started();
    expect(api.getSession).toHaveBeenCalledTimes(1);

    stream.session(2, "approval");
    await vi.waitFor(() => {
      expect(store.getState().phase).toEqual({ kind: "ready", session: second });
    });

    // The event carried a revision and a category; the new state came entirely
    // from GET /session.
    expect(api.getSession).toHaveBeenCalledTimes(2);
  });

  it("refetches on every hello, including the one after a reconnect", async () => {
    api.getSession.mockResolvedValue(ready(session()));
    await started();
    const afterStart = api.getSession.mock.calls.length;

    stream.drop();
    stream.open();
    stream.hello(7);

    await vi.waitFor(() => {
      expect(api.getSession.mock.calls.length).toBeGreaterThan(afterStart);
    });
  });

  it("coalesces a burst of events into at most one extra fetch", async () => {
    let resolveFirst: ((value: SessionResponse) => void) | undefined;
    api.getSession
      .mockImplementationOnce(
        () =>
          new Promise<SessionResponse>((resolve) => {
            resolveFirst = resolve;
          }),
      )
      .mockResolvedValue(ready(session({ revision: 20 })));

    store.start();
    stream.open();
    stream.session(2, "rescan");
    stream.session(3, "rescan");
    stream.session(4, "rescan");

    resolveFirst?.(ready(session({ revision: 1 })));
    await vi.waitFor(() => {
      expect(store.getState().phase).toMatchObject({ kind: "ready" });
      expect(store.getState().loading).toBe(false);
    });

    expect(api.getSession.mock.calls.length).toBeLessThanOrEqual(2);
  });

  it("tracks connection state without blocking interaction", async () => {
    api.getSession.mockResolvedValue(ready(session()));
    await started();

    expect(store.getState().connection).toBe("open");
    stream.drop();
    expect(store.getState().connection).toBe("reconnecting");
    // The API still works with the stream down.
    expect(store.getState().phase.kind).toBe("ready");
  });

  it("fans note events out to subscribers", async () => {
    api.getSession.mockResolvedValue(ready(session()));
    await started();

    const listener = vi.fn();
    const unsubscribe = store.onNoteChanged(listener);
    stream.note("rust::pkg:a", "sha256:note");
    expect(listener).toHaveBeenCalledWith({ symbol_key: "rust::pkg:a", revision: "sha256:note" });

    unsubscribe();
    stream.note("rust::pkg:a", null);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("records signing events from the stream", async () => {
    api.getSession.mockResolvedValue(ready(session()));
    await started();

    stream.signing("started", "invoking the signer");
    expect(store.getState().signingEvent).toEqual({
      state: "started",
      message: "invoking the signer",
    });
  });

  it("closes the stream on stop", async () => {
    api.getSession.mockResolvedValue(ready(session()));
    await started();

    store.stop();

    expect(stream.closed).toBe(true);
  });
});

describe("applying a mutation result", () => {
  const nodes = [
    node({ key: "a", reviewable: true, item_id: "i-a" }),
    node({ key: "b", reviewable: true, item_id: "i-b" }),
    node({ key: "c", reviewable: true, item_id: "i-c" }),
  ];
  const items = [
    item({ id: "i-a", symbol_key: "a" }),
    item({ id: "i-b", symbol_key: "b" }),
    item({ id: "i-c", symbol_key: "c" }),
  ];

  beforeEach(async () => {
    api.getSession.mockResolvedValue(ready(session({ revision: 4, nodes, items })));
    await started();
  });

  it("updates exactly one item and leaves every other one byte-identical", async () => {
    const before = store.getState().phase;
    expect(before.kind).toBe("ready");
    const beforeItems = before.kind === "ready" ? before.session.items : [];

    const approved: ReviewItemView = { ...items[1]!, decision: "approved" };
    api.approveItem.mockResolvedValue(
      mutation({ revision: 5, item: approved, session_replaced: false }),
    );

    const outcome = await store.approveItem("i-b");
    expect(outcome).toEqual({ kind: "applied", item: approved, revision: 5 });

    const after = store.getState().phase;
    expect(after.kind).toBe("ready");
    const afterItems = after.kind === "ready" ? after.session.items : [];

    expect(afterItems[1]).toBe(approved);
    // Reference identity is a stronger claim than deep equality: nothing else
    // was rebuilt, so nothing else could have been silently altered.
    expect(afterItems[0]).toBe(beforeItems[0]);
    expect(afterItems[2]).toBe(beforeItems[2]);
    expect(after.kind === "ready" && after.session.revision).toBe(5);
    // The projection did not change, so no second GET was needed.
    expect(api.getSession).toHaveBeenCalledTimes(1);
  });

  it("preserves the nodes array so the tree does not re-render structurally", async () => {
    const approved: ReviewItemView = { ...items[0]!, decision: "approved" };
    api.approveItem.mockResolvedValue(
      mutation({ revision: 5, item: approved, session_replaced: false }),
    );

    await store.approveItem("i-a");

    const after = store.getState().phase;
    expect(after.kind === "ready" && after.session.nodes).toBe(nodes);
  });

  it("refetches the whole session when session_replaced is true", async () => {
    const replaced = session({ revision: 9, nodes, items });
    api.setLabels.mockResolvedValue(mutation({ revision: 9, session_replaced: true }));
    api.getSession.mockResolvedValue(ready(replaced));

    const outcome = await store.setLabels("a", ["core"]);

    expect(outcome).toEqual({ kind: "session_replaced" });
    expect(api.getSession).toHaveBeenCalledTimes(2);
    expect(store.getState().phase).toEqual({ kind: "ready", session: replaced });
  });

  it("refetches rather than guessing when the server returns no item", async () => {
    api.approveItem.mockResolvedValue(
      mutation({ revision: 6, item: null, session_replaced: false }),
    );
    api.getSession.mockResolvedValue(ready(session({ revision: 6, nodes, items })));

    const outcome = await store.approveItem("i-a");

    expect(outcome).toEqual({ kind: "session_replaced" });
    expect(api.getSession).toHaveBeenCalledTimes(2);
  });

  it("marks readiness unverified after a single-item update and keeps Sign closed", async () => {
    const allApprovedReadiness = readiness({ ready: true, blocking_reason: null });
    api.getSession.mockResolvedValue(
      ready(session({ revision: 4, nodes, items, readiness: allApprovedReadiness })),
    );
    await store.refresh();
    expect(sessionIndexFor(store.getState().phase.kind === "ready"
      ? (store.getState().phase as { session: SessionView }).session
      : session(), store.getState().readinessConfidence).canSign).toBe(true);

    const approved: ReviewItemView = { ...items[0]!, decision: "approved" };
    api.approveItem.mockResolvedValue(
      mutation({ revision: 5, item: approved, session_replaced: false }),
    );
    await store.approveItem("i-a");

    // A MutationResult carries no Readiness. Rather than reconstruct one, the
    // store refuses to enable Sign until the core supplies it.
    expect(store.getState().readinessConfidence).toBe("unverified");
    const state = store.getState();
    const view = state.phase.kind === "ready" ? state.phase.session : null;
    expect(view).not.toBeNull();
    expect(sessionIndexFor(view as SessionView, state.readinessConfidence).canSign).toBe(false);

    // The session event that follows every mutation restores it.
    api.getSession.mockResolvedValue(
      ready(session({ revision: 5, nodes, items, readiness: allApprovedReadiness })),
    );
    stream.session(5, "approval");
    await vi.waitFor(() => {
      expect(store.getState().readinessConfidence).toBe("current");
    });
  });

  it("never applies a decision optimistically", async () => {
    let resolveApprove: ((value: MutationResult) => void) | undefined;
    api.approveItem.mockImplementation(
      () =>
        new Promise<MutationResult>((resolve) => {
          resolveApprove = resolve;
        }),
    );

    const pendingCall = store.approveItem("i-a");

    // While the call is in flight the item is still exactly what the core said.
    const midFlight = store.getState().phase;
    expect(midFlight.kind === "ready" && midFlight.session.items[0]?.decision).toBe("pending");
    expect(store.getState().mutationsInFlight).toBe(1);

    resolveApprove?.(
      mutation({
        revision: 5,
        item: { ...items[0]!, decision: "approved" },
        session_replaced: false,
      }),
    );
    await pendingCall;

    const settled = store.getState().phase;
    expect(settled.kind === "ready" && settled.session.items[0]?.decision).toBe("approved");
    expect(store.getState().mutationsInFlight).toBe(0);
  });
});

describe("stale writes", () => {
  const nodes = [
    node({ key: "a", reviewable: true, item_id: "i-a" }),
    node({ key: "b", reviewable: true, item_id: "i-b" }),
  ];
  const originalItems = [
    item({ id: "i-a", symbol_key: "a", digest: "sha256:old-a" }),
    item({ id: "i-b", symbol_key: "b", digest: "sha256:b" }),
  ];

  it("refetches and shows no decision on the replacement digest", async () => {
    api.getSession.mockResolvedValue(
      ready(session({ revision: 4, nodes, items: originalItems })),
    );
    await started();

    // The source changed underneath: the item now has a different digest and,
    // being a different unit of work, no decision.
    const replacementItems = [
      item({ id: "i-a", symbol_key: "a", digest: "sha256:new-a", decision: "pending" }),
      originalItems[1]!,
    ];
    api.approveItem.mockRejectedValue(
      new StaleWriteError("session_stale", "The review session moved on."),
    );
    api.getSession.mockResolvedValue(
      ready(session({ revision: 5, nodes, items: replacementItems })),
    );

    const outcome = await store.approveItem("i-a");

    expect(outcome).toEqual({ kind: "stale", message: "The review session moved on." });

    const after = store.getState().phase;
    expect(after.kind).toBe("ready");
    const replaced = after.kind === "ready" ? after.session.items[0] : undefined;
    expect(replaced?.digest).toBe("sha256:new-a");
    // The decision the reviewer just tried to make is nowhere: not on the new
    // digest, not anywhere.
    expect(replaced?.decision).toBe("pending");
    expect(
      after.kind === "ready" && after.session.items.some((i) => i.decision === "approved"),
    ).toBe(false);
  });

  it("surfaces a dismissable notice", async () => {
    api.getSession.mockResolvedValue(
      ready(session({ revision: 4, nodes, items: originalItems })),
    );
    await started();

    api.approveItem.mockRejectedValue(
      new StaleWriteError("session_stale", "The review session moved on."),
    );
    await store.approveItem("i-a");

    expect(store.getState().staleNotice).toMatchObject({
      code: "session_stale",
      message: "The review session moved on.",
    });

    store.dismissStaleNotice();
    expect(store.getState().staleNotice).toBeNull();
  });

  it("does not record a stale approval in the sitting set", async () => {
    api.getSession.mockResolvedValue(
      ready(session({ revision: 4, nodes, items: originalItems })),
    );
    await started();

    api.approveItem.mockRejectedValue(new StaleWriteError("session_stale", "moved on"));
    await store.approveItem("i-a");

    expect(store.getState().approvedThisSitting.size).toBe(0);
  });
});

describe("mutations are never retried", () => {
  beforeEach(async () => {
    api.getSession.mockResolvedValue(
      ready(
        session({
          nodes: [node({ key: "a", reviewable: true, item_id: "i-a" })],
          items: [item({ id: "i-a", symbol_key: "a" })],
        }),
      ),
    );
    await started();
  });

  it("calls approve exactly once on a server failure", async () => {
    api.approveItem.mockRejectedValue(new Error("boom"));

    const outcome = await store.approveItem("i-a");

    expect(api.approveItem).toHaveBeenCalledTimes(1);
    expect(outcome.kind).toBe("failed");
  });

  it("sends the digest and revision the core is holding, not the caller's", async () => {
    api.approveItem.mockResolvedValue(mutation({ session_replaced: true }));
    api.getSession.mockResolvedValue(ready(session()));

    await store.approveItem("i-a");

    expect(api.approveItem).toHaveBeenCalledWith({
      item_id: "i-a",
      item_digest: "sha256:i-a",
      session_revision: 4,
    });
  });

  it("refuses an item that is not in the current session", async () => {
    const outcome = await store.approveItem("i-missing");

    expect(api.approveItem).not.toHaveBeenCalled();
    expect(outcome).toMatchObject({ kind: "failed" });
    expect(outcome.kind === "failed" && outcome.error.code).toBe("item_not_found");
  });
});

describe("carried approvals", () => {
  const nodes = [node({ key: "a", reviewable: true, item_id: "i-a" })];
  const items = [item({ id: "i-a", symbol_key: "a", digest: "sha256:a" })];

  it("distinguishes an approval made in this sitting from one carried in", async () => {
    api.getSession.mockResolvedValue(ready(session({ nodes, items })));
    await started();

    const approved: ReviewItemView = { ...items[0]!, decision: "approved" };

    // Before this sitting approved anything, an approved item is carried.
    expect(isCarriedApproval(approved, store.getState().approvedThisSitting)).toBe(true);

    api.approveItem.mockResolvedValue(
      mutation({ revision: 5, item: approved, session_replaced: false }),
    );
    await store.approveItem("i-a");

    expect(store.getState().approvedThisSitting.has("sha256:a")).toBe(true);
    expect(isCarriedApproval(approved, store.getState().approvedThisSitting)).toBe(false);
  });

  it("forgets a digest when the approval is withdrawn", async () => {
    api.getSession.mockResolvedValue(ready(session({ nodes, items })));
    await started();

    api.approveItem.mockResolvedValue(
      mutation({ item: { ...items[0]!, decision: "approved" }, session_replaced: false }),
    );
    await store.approveItem("i-a");

    api.unapproveItem.mockResolvedValue(
      mutation({ item: items[0]!, session_replaced: false }),
    );
    await store.unapproveItem("i-a");

    expect(store.getState().approvedThisSitting.size).toBe(0);
  });

  it("never treats a pending item as carried", () => {
    expect(isCarriedApproval(items[0]!, new Set())).toBe(false);
    expect(
      isCarriedApproval({ ...items[0]!, decision: "feedback_requested" }, new Set()),
    ).toBe(false);
  });

  it("keeps the set out of storage entirely", async () => {
    window.localStorage.clear();
    api.getSession.mockResolvedValue(ready(session({ nodes, items })));
    await started();

    api.approveItem.mockResolvedValue(
      mutation({ item: { ...items[0]!, decision: "approved" }, session_replaced: false }),
    );
    await store.approveItem("i-a");

    expect(window.localStorage.length).toBe(0);
    expect(window.sessionStorage.length).toBe(0);
  });
});

describe("signing", () => {
  const nodes = [node({ key: "a", reviewable: true, item_id: "i-a" })];
  const items = [item({ id: "i-a", symbol_key: "a", decision: "approved" })];

  beforeEach(async () => {
    api.getSession.mockResolvedValue(
      ready(
        session({
          revision: 11,
          nodes,
          items,
          readiness: readiness({ ready: true, blocking_reason: null }),
        }),
      ),
    );
    await started();
  });

  it("sends both confirmations explicitly and defaults them to false", async () => {
    api.sign.mockResolvedValue({
      state: "signature_invalid",
      message: "the event did not verify",
    });

    await store.sign();
    expect(api.sign).toHaveBeenCalledWith(
      expect.objectContaining({
        session_revision: 11,
        accept_baseline: false,
        accept_policy_change: false,
      }),
    );

    await store.sign({ acceptBaseline: true, acceptPolicyChange: true });
    expect(api.sign).toHaveBeenLastCalledWith(
      expect.objectContaining({
        session_revision: 11,
        accept_baseline: true,
        accept_policy_change: true,
      }),
    );
  });

  /**
   * The property the whole redesign turns on: what travels to the server is the
   * material the reviewer read, not a digest of it.
   */
  it("signs the reviewed material itself, not a digest of it", async () => {
    api.sign.mockResolvedValue({
      state: "signature_invalid",
      message: "the event did not verify",
    });

    await store.sign();

    const request = api.sign.mock.calls[0]?.[0] as SignRequest;
    expect(request.event.kind).toBe(29999);
    expect(request.event.tags).toContainEqual(["symbol-gate", "v1"]);

    const statement = JSON.parse(request.event.content) as {
      approved: { key: string; name: string; summary?: string }[];
      surface_sha256: string;
      sequence: number;
    };
    // The approved symbol is in the signed bytes by name and description.
    expect(statement.approved).toHaveLength(1);
    expect(statement.approved[0]?.key).toBe("a");
    expect(statement.approved[0]?.name).toBeTypeOf("string");
    expect(statement.sequence).toBe(2);
    expect(statement.surface_sha256).toBe("sha256:surface");
    // And it is legible: the content is indented, not one minified line.
    expect(request.event.content).toContain("\n  \"approved\": [");
  });

  /** No extension, no signature, and nothing sent. */
  it("stops before the network when there is no signer", async () => {
    api.sign.mockClear();
    const alone = createSessionStore({
      api: api as unknown as ReviewApiClient,
      subscribe: stream.subscribe,
      sign: () => Promise.resolve({ kind: "unavailable" }),
    });
    alone.start();
    await vi.waitFor(() => {
      expect(alone.getState().loading).toBe(false);
    });

    const outcome = await alone.sign();

    expect(outcome.kind).toBe("failed");
    expect(api.sign).not.toHaveBeenCalled();
    expect(alone.getState().signing).toMatchObject({ kind: "failed" });
    alone.stop();
  });

  it("records each outcome and refetches, because /sign always rescans", async () => {
    api.sign.mockResolvedValue({
      state: "signed",
      surface_digest: "sha256:signed",
      sequence: 3,
      signer_pubkey: "npub1example",
      revision: 12,
    });

    const outcome = await store.sign({ acceptBaseline: false });

    expect(outcome).toMatchObject({ kind: "result" });
    expect(store.getState().signing).toEqual({
      kind: "signed",
      surface_digest: "sha256:signed",
      sequence: 3,
      signer_pubkey: "npub1example",
      revision: 12,
    });
    expect(api.getSession).toHaveBeenCalledTimes(2);
  });

  it("keeps a blocked result's authoritative readiness", async () => {
    const blockedReadiness = readiness({ pending: ["i-a"], blocking_reason: "One item pending." });
    api.sign.mockResolvedValue({
      state: "blocked",
      readiness: blockedReadiness,
      message: "One item is still pending.",
    });

    await store.sign();

    expect(store.getState().signing).toEqual({
      kind: "blocked",
      readiness: blockedReadiness,
      message: "One item is still pending.",
    });
  });

  /**
   * The finding, kept as a finding.
   *
   * A signature that is genuine over material the repository does not contain
   * is what this application exists to catch, so the symbols responsible are
   * kept rather than collapsed into a generic failure.
   */
  it("keeps a mismatch and the symbols responsible", async () => {
    api.sign.mockResolvedValue({
      state: "mismatch",
      message: "what was signed is not what this repository contains",
      symbols: ["a"],
    });

    await store.sign();

    expect(store.getState().signing).toEqual({
      kind: "mismatch",
      message: "what was signed is not what this repository contains",
      symbols: ["a"],
    });
    const phase = store.getState().phase;
    expect(phase.kind === "ready" && phase.session.items[0]?.decision).toBe("approved");
  });

  it("refetches after a stale sign without touching decisions", async () => {
    api.sign.mockRejectedValue(
      new ApiError("session_stale", "The work changed during the final rescan."),
    );

    const outcome = await store.sign();

    expect(outcome.kind).toBe("failed");
    expect(store.getState().signing).toMatchObject({ kind: "failed" });
    // The page re-read, exactly as a stale approve makes it.
    expect(api.getSession).toHaveBeenCalledTimes(2);
    const phase = store.getState().phase;
    expect(phase.kind === "ready" && phase.session.items[0]?.decision).toBe("approved");
  });
});

describe("policy confirmation", () => {
  it("requires the policy confirmation when the policy moved", () => {
    const index = sessionIndexFor(
      session({
        policy: {
          digest: "sha256:new",
          changed_since_signed: true,
          changed_fields: ["extractors[0].command"],
        },
      }),
    );

    expect(index.requiresPolicyConfirmation).toBe(true);
    expect(index.policy.changed_fields).toEqual(["extractors[0].command"]);
  });

  it("requires the baseline confirmation only in baseline mode", () => {
    expect(sessionIndexFor(session({ mode: "baseline" })).requiresBaselineConfirmation).toBe(true);
    expect(sessionIndexFor(session({ mode: "change" })).requiresBaselineConfirmation).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------

describe("tree-order pending navigation", () => {
  // Index:  0 context, 1 pending, 2 context, 3 approved, 4 feedback,
  //         5 pending-but-incomplete, 6 context
  const nodes = [
    node({ key: "root", has_children: true }),
    node({ key: "a", parent_key: "root", reviewable: true, item_id: "i-a" }),
    node({ key: "ctx", parent_key: "root" }),
    node({ key: "b", parent_key: "root", reviewable: true, item_id: "i-b" }),
    node({ key: "c", parent_key: "root", reviewable: true, item_id: "i-c" }),
    node({ key: "d", parent_key: "root", reviewable: true, item_id: "i-d" }),
    node({ key: "tail", parent_key: "root" }),
  ];
  const items = [
    item({ id: "i-a", symbol_key: "a" }),
    item({ id: "i-b", symbol_key: "b", decision: "approved" }),
    item({ id: "i-c", symbol_key: "c", decision: "feedback_requested" }),
    item({
      id: "i-d",
      symbol_key: "d",
      approvable: false,
      completeness: { state: "missing_summary", symbol_key: "d" },
    }),
  ];
  const index = sessionIndexFor(session({ nodes, items }));

  it("indexes rows in the server's pre-order", () => {
    expect(index.pendingIndices).toEqual([1, 5]);
    expect(index.indexOfKey("d")).toBe(5);
    expect(index.indexOfItem("i-d")).toBe(5);
    expect(index.indexOfKey("nope")).toBeNull();
  });

  it("skips approved, feedback-requested, and context rows", () => {
    expect(index.nextPendingItemAfter(-1)?.node.key).toBe("a");
    expect(index.nextPendingItemAfter(1)?.node.key).toBe("d");
    expect(index.nextPendingItemAfter(2)?.node.key).toBe("d");
    expect(index.nextPendingItemAfter(4)?.node.key).toBe("d");
  });

  it("keeps a pending item that is not yet approvable", () => {
    // A missing summary blocks approval and blocks signing; skipping the row
    // would hide the only thing standing between the reviewer and Sign.
    const hit = index.nextPendingItemAfter(1);
    expect(hit?.item.approvable).toBe(false);
    expect(hit?.item.completeness).toEqual({ state: "missing_summary", symbol_key: "d" });
  });

  it("stops at the end rather than wrapping", () => {
    expect(index.nextPendingItemAfter(5)).toBeNull();
    expect(index.nextPendingItemAfter(6)).toBeNull();
    expect(index.nextPendingItemAfter(999)).toBeNull();
  });

  it("stops at the beginning rather than wrapping", () => {
    expect(index.previousPendingItemBefore(nodes.length)?.node.key).toBe("d");
    expect(index.previousPendingItemBefore(5)?.node.key).toBe("a");
    expect(index.previousPendingItemBefore(1)).toBeNull();
    expect(index.previousPendingItemBefore(0)).toBeNull();
    expect(index.previousPendingItemBefore(-5)).toBeNull();
  });

  it("handles exactly one pending item", () => {
    const one = sessionIndexFor(
      session({
        nodes: [node({ key: "x", reviewable: true, item_id: "i-x" }), node({ key: "ctx" })],
        items: [item({ id: "i-x", symbol_key: "x" })],
      }),
    );

    expect(one.firstPendingItem()?.node.key).toBe("x");
    expect(one.nextPendingItemAfter(0)).toBeNull();
    expect(one.previousPendingItemBefore(0)).toBeNull();
    expect(one.nextPendingItemAfter(-1)?.index).toBe(0);
    expect(one.previousPendingItemBefore(2)?.index).toBe(0);
  });

  it("handles no pending items at all", () => {
    const none = sessionIndexFor(
      session({
        nodes: [node({ key: "x", reviewable: true, item_id: "i-x" })],
        items: [item({ id: "i-x", symbol_key: "x", decision: "approved" })],
      }),
    );

    expect(none.pendingIndices).toEqual([]);
    expect(none.firstPendingItem()).toBeNull();
    expect(none.nextPendingItemAfter(-1)).toBeNull();
    expect(none.previousPendingItemBefore(99)).toBeNull();
  });

  it("handles an empty session", () => {
    const empty = sessionIndexFor(session());

    expect(empty.nodes).toEqual([]);
    expect(empty.firstPendingItem()).toBeNull();
    expect(empty.rootKeys).toEqual([]);
  });

  it("offers the item at the cursor when it is itself pending", () => {
    expect(index.pendingItemAtOrAfter(1)?.node.key).toBe("a");
    expect(index.pendingItemAtOrAfter(2)?.node.key).toBe("d");
    expect(index.pendingItemAtOrAfter(6)).toBeNull();
  });

  it("never treats a context row as reviewable work", () => {
    expect(index.itemByNodeKey.has("ctx")).toBe(false);
    expect(index.itemByNodeKey.has("tail")).toBe(false);
    expect(index.itemByNodeKey.get("a")?.id).toBe("i-a");
  });

  it("builds the hierarchy from parent_key without inventing rows", () => {
    expect(index.rootKeys).toEqual(["root"]);
    expect(index.childKeysByParent.get("root")).toEqual(["a", "ctx", "b", "c", "d", "tail"]);
    expect(index.nodeByKey.size).toBe(nodes.length);
  });
});

describe("index memoization", () => {
  it("returns the same index for the same session object", () => {
    const view = session({ nodes: [node({ key: "a" })] });
    expect(sessionIndexFor(view)).toBe(sessionIndexFor(view));
  });

  it("reuses the node structure when only an item changed", () => {
    const nodes = [node({ key: "a", reviewable: true, item_id: "i-a" })];
    const first = session({ nodes, items: [item({ id: "i-a", symbol_key: "a" })] });
    const second = {
      ...first,
      items: [item({ id: "i-a", symbol_key: "a", decision: "approved" })],
    };

    const firstIndex = sessionIndexFor(first);
    const secondIndex = sessionIndexFor(second);

    expect(secondIndex).not.toBe(firstIndex);
    expect(secondIndex.nodeByKey).toBe(firstIndex.nodeByKey);
    expect(secondIndex.childKeysByParent).toBe(firstIndex.childKeysByParent);
  });
});

// ---------------------------------------------------------------------------
// Real payloads
// ---------------------------------------------------------------------------

function loadFixture(name: string): SessionResponse {
  // Read from disk rather than importing: a templated `new URL(..., import.meta.url)`
  // is rewritten by Vite into a glob of the whole fixtures directory.
  const path = resolve(process.cwd(), "fixtures", `${name}.json`);
  const parsed = JSON.parse(readFileSync(path, "utf8")) as SessionResponse;
  if (parsed.state !== "ready") return parsed;
  // The checked-in fixtures still carry the superseded `policy_digest` field.
  // Reported to W-FIXTURES; normalising here keeps the assertions about tree
  // order honest in the meantime.
  return {
    ...parsed,
    session: { ...parsed.session, policy: parsed.session.policy ?? POLICY },
  };
}

describe("contract fixtures", () => {
  it.each(["rust-nip29", "edge-cases", "ready-to-sign"])(
    "indexes %s consistently with its projection",
    (name) => {
      const response = loadFixture(name);
      expect(response.state).toBe("ready");
      if (response.state !== "ready") return;

      const index = sessionIndexFor(response.session);
      const view = response.session;

      // `item_id !== null` iff `reviewable === true`.
      for (const treeNode of view.nodes) {
        expect(treeNode.reviewable).toBe(treeNode.item_id !== null);
      }
      // Every pending index really is a pending, reviewable row.
      for (const position of index.pendingIndices) {
        const row = view.nodes[position]!;
        expect(row.reviewable).toBe(true);
        expect(index.itemByNodeKey.get(row.key)?.decision).toBe("pending");
      }
      // Walking forward from the start visits every pending row exactly once,
      // in ascending tree order, and then stops.
      const walked: number[] = [];
      let cursor = index.nextPendingItemAfter(-1);
      while (cursor !== null) {
        walked.push(cursor.index);
        cursor = index.nextPendingItemAfter(cursor.index);
      }
      expect(walked).toEqual([...index.pendingIndices]);
      expect([...walked].sort((a, b) => a - b)).toEqual(walked);

      // Walking backwards visits the same rows in reverse.
      const back: number[] = [];
      let reverse = index.previousPendingItemBefore(view.nodes.length);
      while (reverse !== null) {
        back.push(reverse.index);
        reverse = index.previousPendingItemBefore(reverse.index);
      }
      expect(back).toEqual([...walked].reverse());
    },
  );

  it("finds nothing pending in the ready-to-sign fixture", () => {
    const response = loadFixture("ready-to-sign");
    if (response.state !== "ready") throw new Error("expected a ready fixture");

    const index = sessionIndexFor(response.session);
    expect(index.pendingIndices).toEqual([]);
    expect(index.firstPendingItem()).toBeNull();
  });

  it("carries a blocked fixture through as an application state", () => {
    const response = loadFixture("blocked-coverage");
    expect(response.state).toBe("blocked");
    if (response.state !== "blocked") return;
    expect(response.blocking.code).toBe("coverage_uncovered");
  });
});

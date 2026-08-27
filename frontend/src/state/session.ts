/**
 * The authoritative client-side view of the review session.
 *
 * The local Symbol Gate core is the authority for session, decision, feedback,
 * note, and signing state. This store's whole job is to hold the last thing the
 * core actually said and to make it queryable — never to compute review state of
 * its own.
 *
 * Three rules run through everything below:
 *
 * - **Atomic replacement.** A new session swaps in as one object. Nothing is
 *   merged field by field into a stale view.
 * - **No optimistic updates.** A decision appears only after the server returns
 *   it. An approval the server then rejects is exactly the "decision shown on an
 *   item that does not have it" failure the digest protocol exists to prevent.
 * - **Never reconstruct.** The store holds no decision, readiness, or item the
 *   server did not send, and derives none.
 *
 * Built on React 19's `useSyncExternalStore` over a plain store object. No state
 * management dependency: the dependency set is pinned, and this needs about
 * eighty lines of subscription bookkeeping.
 */

import { useCallback, useDebugValue, useEffect, useRef, useSyncExternalStore } from "react";

import { reviewApi, type ReviewApiClient } from "@/api/client";
import {
  ApiError,
  isIncompatibleVersionError,
  isStaleWriteError,
  toApiError,
} from "@/api/errors";
import {
  subscribeToEvents,
  type ConnectionState,
  type EventStreamSubscription,
  type SubscribeOptions,
  type EventStreamHandlers,
} from "@/api/events";
import {
  approvalEvent,
  signApproval,
  NO_EXTENSION_MESSAGE,
  type SignerOutcome,
} from "@/api/nostr";
import { statementJson } from "@/api/statement";
import type { UnsignedEvent } from "@/api/types";
import type {
  BlockingView,
  MutationResult,
  NoteEvent,
  PolicyState,
  Readiness,
  ReviewItemView,
  SessionMode,
  SessionView,
  SigningEvent,
  SignResult,
  TreeNode,
} from "@/api/types";

// ---------------------------------------------------------------------------
// State shape
// ---------------------------------------------------------------------------

/**
 * A condition the application cannot work its way out of.
 *
 * Means "this page no longer belongs to a live review process". The shell
 * renders it as a blocking screen telling the reviewer to reopen the URL
 * `symbol-gate review` printed. Never retried.
 */
export type FatalReason =
  /** The server and this bundle do not share an API version. */
  { kind: "incompatible_version"; message: string };

/**
 * What the application should be showing.
 *
 * `blocked` is the core's own blocking screen and arrives with HTTP 200 — an
 * application state, not a transport error. `unavailable` is this client's:
 * the session could not be loaded at all and a retry is meaningful.
 */
export type SessionPhase =
  | { kind: "loading" }
  | { kind: "ready"; session: SessionView }
  | { kind: "blocked"; blocking: BlockingView }
  | { kind: "fatal"; reason: FatalReason }
  | { kind: "unavailable"; error: ApiError };

/**
 * Whether `readiness` was measured against the session as it now stands.
 *
 * A `MutationResult` carries the changed item and the new revision but not a new
 * `Readiness`, so immediately after a single-item update the readiness the store
 * holds predates the reviewer's own last decision. Marking it `"unverified"`
 * rather than guessing at a replacement keeps `Sign` fail-closed until the core
 * says so; the `session` event that follows every mutation restores it, and a
 * compensating refetch covers a dropped stream.
 */
export type ReadinessConfidence = "current" | "unverified";

/**
 * The core rejected a write because the client's view had moved on.
 *
 * The session has already been refetched by the time this appears. It exists so
 * the shell can say "the session moved on" once, quietly.
 */
export interface StaleNotice {
  /** Monotonic within a store, so a toast can be keyed and dismissed. */
  id: number;
  code: "session_stale" | "note_stale";
  message: string;
}

/** The outcome of this client's own `POST /sign` call. */
export type SigningStatus =
  | { kind: "idle" }
  | { kind: "in_progress" }
  | {
      kind: "signed";
      surface_digest: string;
      sequence: number;
      signer_pubkey: string | null;
      revision: number;
    }
  | { kind: "blocked"; readiness: Readiness; message: string }
  | { kind: "mismatch"; message: string; symbols: string[] }
  | { kind: "failed"; message: string };

/** Everything a component can read. One immutable object per change. */
export interface SessionStoreState {
  /** What to render. */
  phase: SessionPhase;
  /** Whether `readiness` reflects the session as it now stands. */
  readinessConfidence: ReadinessConfidence;
  /** Event-stream connection state, for a quiet indicator. */
  connection: ConnectionState;
  /** Set after a rejected stale write; cleared by `dismissStaleNotice`. */
  staleNotice: StaleNotice | null;
  /** The outcome of this client's own signing attempt. */
  signing: SigningStatus;
  /** The most recent `signing` event from the stream, whoever caused it. */
  signingEvent: SigningEvent | null;
  /** A failure that did not change the phase, e.g. a refresh that lost the network. */
  lastError: ApiError | null;
  /** True while a `GET /session` is in flight. */
  loading: boolean;
  /** How many mutations are outstanding. Zero means the view is settled. */
  mutationsInFlight: number;
  /**
   * Digests this browser sitting approved itself.
   *
   * `docs/REVIEW-API.md` § Carried approvals must be visually distinct: an
   * approval the browser did not just make is not evidence that a human made it,
   * because extractors are repository-configured commands running as the user
   * and a session poisoned during one run is the legitimate prior session at the
   * next. An approved item whose digest is absent here is a *carried* approval
   * and is rendered distinctly.
   *
   * This is presentation and never authority. It is held in memory for this
   * sitting only — never persisted, never sent to the server, and it never
   * affects readiness. After a page reload every approval is carried, which is
   * the honest answer rather than a defect.
   */
  approvedThisSitting: ReadonlySet<string>;
}

/**
 * Whether an approval was carried in from before this browser sitting.
 *
 * True only for items the core reports as approved. A pending or
 * feedback-requested item is neither carried nor freshly approved.
 */
export function isCarriedApproval(
  item: ReviewItemView,
  approvedThisSitting: ReadonlySet<string>,
): boolean {
  return item.decision === "approved" && !approvedThisSitting.has(item.digest);
}

/** What a mutation did. Actions resolve rather than reject. */
export type MutationOutcome =
  /** The server returned one authoritative row; exactly that row was replaced. */
  | { kind: "applied"; item: ReviewItemView; revision: number }
  /** The projection changed wholesale; the session has been refetched. */
  | { kind: "session_replaced" }
  /** The write was rejected as stale; the session has been refetched. */
  | { kind: "stale"; message: string }
  /** Anything else. Never retried. */
  | { kind: "failed"; error: ApiError };

/** What a signing attempt did. */
export type SignOutcome =
  | { kind: "result"; result: SignResult }
  | { kind: "failed"; error: ApiError };

/**
 * The explicit confirmations `POST /sign` requires.
 *
 * Each corresponds to a thing a reviewer could otherwise sign without having
 * seen: a whole grandfathered baseline, and a policy edit that produced no
 * symbol change at all.
 */
export interface SignConfirmations {
  /** Required when `mode === "baseline"`. */
  acceptBaseline?: boolean;
  /** Required when `policy.changed_since_signed` is true. */
  acceptPolicyChange?: boolean;
}

// ---------------------------------------------------------------------------
// Derived index
// ---------------------------------------------------------------------------

/** A pending review item together with where it sits in tree order. */
export interface PendingItem {
  /** Index into `SessionView.nodes`, which is the canonical tree order. */
  index: number;
  node: TreeNode;
  item: ReviewItemView;
}

/**
 * Memoized lookups over one `SessionView`.
 *
 * Everything here is derived, never stored: the session object is the only
 * truth, and this is a cache of ways to ask it questions.
 */
export interface SessionIndex {
  readonly session: SessionView;
  /** Deterministic pre-order rows, exactly as the server sent them. */
  readonly nodes: readonly TreeNode[];
  readonly nodeByKey: ReadonlyMap<string, TreeNode>;
  /** Canonical key to its position in `nodes`. */
  readonly nodeIndexByKey: ReadonlyMap<string, number>;
  /** Parent key to its children's keys, in tree order. */
  readonly childKeysByParent: ReadonlyMap<string, readonly string[]>;
  /** Keys of rows whose `parent_key` is null or absent from `nodes`. */
  readonly rootKeys: readonly string[];
  readonly itemById: ReadonlyMap<string, ReviewItemView>;
  /** The item deciding a row, keyed by the row's canonical key. */
  readonly itemByNodeKey: ReadonlyMap<string, ReviewItemView>;
  /** Positions in `nodes` of every row awaiting a decision, ascending. */
  readonly pendingIndices: readonly number[];
  readonly readiness: Readiness;
  readonly mode: SessionMode;
  /** The policy in force, and whether it moved since the last signature. */
  readonly policy: PolicyState;
  /** Whether `/sign` needs `accept_baseline`. */
  readonly requiresBaselineConfirmation: boolean;
  /**
   * Whether `/sign` needs `accept_policy_change`.
   *
   * A policy edit can be consequential while producing no symbol change at all,
   * so this can be true against an entirely unremarkable tree.
   */
  readonly requiresPolicyConfirmation: boolean;
  /**
   * Whether `Sign` may be offered.
   *
   * `readiness.ready` and nothing else — plus the requirement that the readiness
   * be current rather than one mutation behind. `POST /sign` re-checks
   * everything server-side regardless; this only decides whether the control is
   * worth offering.
   */
  readonly canSign: boolean;
  /** Whether `readiness` predates the last applied mutation. */
  readonly readinessConfidence: ReadinessConfidence;

  /** Position of a canonical key in tree order, or `null` if it is not a row. */
  indexOfKey(key: string): number | null;
  /** Position of the row deciding an item, or `null`. */
  indexOfItem(itemId: string): number | null;
  /**
   * The next row awaiting a decision, strictly after `index`, in tree order.
   *
   * **Stops at the end; it does not wrap.** `J` and the post-approval advance
   * are directional: wrapping from the last item back to the top reads as losing
   * one's place in a large tree, and after the final approval there is no next
   * item — the reviewer's next move is `Sign`, not another lap. Pass `-1` for
   * "the first pending item".
   *
   * Skips approved rows, feedback-requested rows, and unchanged context rows.
   * Does *not* skip a pending row that cannot yet be approved for a missing
   * summary: it still needs the reviewer's attention and still blocks signing.
   */
  nextPendingItemAfter(index: number): PendingItem | null;
  /**
   * The previous row awaiting a decision, strictly before `index`.
   *
   * Stops at the beginning, for the same reason. Pass `nodes.length` for "the
   * last pending item".
   */
  previousPendingItemBefore(index: number): PendingItem | null;
  /** The first pending row in tree order, or `null` when none remain. */
  firstPendingItem(): PendingItem | null;
  /** The pending row at `index` if it is one, otherwise the next one after it. */
  pendingItemAtOrAfter(index: number): PendingItem | null;
}

interface NodeStructure {
  nodeByKey: Map<string, TreeNode>;
  nodeIndexByKey: Map<string, number>;
  childKeysByParent: Map<string, readonly string[]>;
  rootKeys: string[];
}

// Single-entry caches: there is exactly one session at a time, and both levels
// are keyed on object identity. A single-item mutation preserves the `nodes`
// array reference, so the structural half survives every decision change.
let structureCache: { nodes: readonly TreeNode[]; value: NodeStructure } | null = null;
let indexCache: {
  session: SessionView;
  confidence: ReadinessConfidence;
  value: SessionIndex;
} | null = null;

function buildStructure(nodes: readonly TreeNode[]): NodeStructure {
  if (structureCache !== null && structureCache.nodes === nodes) return structureCache.value;

  const nodeByKey = new Map<string, TreeNode>();
  const nodeIndexByKey = new Map<string, number>();
  const children = new Map<string, string[]>();
  const rootKeys: string[] = [];

  nodes.forEach((node, index) => {
    nodeByKey.set(node.key, node);
    nodeIndexByKey.set(node.key, index);
  });

  for (const node of nodes) {
    // A node whose parent is not itself in `nodes` is a root; the server
    // guarantees every non-root node's parent is present, and treating an absent
    // parent as a root is the fail-safe reading of a violation.
    if (node.parent_key === null || !nodeByKey.has(node.parent_key)) {
      rootKeys.push(node.key);
      continue;
    }
    const siblings = children.get(node.parent_key);
    if (siblings === undefined) {
      children.set(node.parent_key, [node.key]);
    } else {
      siblings.push(node.key);
    }
  }

  const value: NodeStructure = {
    nodeByKey,
    nodeIndexByKey,
    childKeysByParent: children as Map<string, readonly string[]>,
    rootKeys,
  };
  structureCache = { nodes, value };
  return value;
}

/**
 * The derived index for a session.
 *
 * Exported so non-React code — and tests — can use the same selectors the hooks
 * expose.
 */
export function sessionIndexFor(
  session: SessionView,
  readinessConfidence: ReadinessConfidence = "current",
): SessionIndex {
  if (
    indexCache !== null &&
    indexCache.session === session &&
    indexCache.confidence === readinessConfidence
  ) {
    return indexCache.value;
  }

  const nodes = session.nodes;
  const structure = buildStructure(nodes);

  // The contract makes `policy` mandatory. If a server ever omits it, the one
  // safe reading is that the policy may have moved and has not been confirmed:
  // a missing field must not become an unconfirmed signature over a policy edit
  // that produced no visible symbol change.
  const policy: PolicyState = (session.policy as PolicyState | undefined) ?? {
    digest: "",
    changed_since_signed: true,
    changed_fields: [],
  };

  const itemById = new Map<string, ReviewItemView>();
  for (const item of session.items) itemById.set(item.id, item);

  const itemByNodeKey = new Map<string, ReviewItemView>();
  const pendingIndices: number[] = [];

  nodes.forEach((node, index) => {
    // `item_id !== null` iff `reviewable === true`; both are checked rather than
    // trusting one, because a row that is not reviewable must never become a
    // navigation target or expose a decision control.
    if (!node.reviewable || node.item_id === null) return;
    const item = itemById.get(node.item_id);
    if (item === undefined) return;
    itemByNodeKey.set(node.key, item);
    if (item.decision === "pending") pendingIndices.push(index);
  });

  const pendingAt = (position: number): PendingItem | null => {
    const index = pendingIndices[position];
    if (index === undefined) return null;
    const node = nodes[index];
    if (node === undefined || node.item_id === null) return null;
    const item = itemById.get(node.item_id);
    if (item === undefined) return null;
    return { index, node, item };
  };

  const value: SessionIndex = {
    session,
    nodes,
    nodeByKey: structure.nodeByKey,
    nodeIndexByKey: structure.nodeIndexByKey,
    childKeysByParent: structure.childKeysByParent,
    rootKeys: structure.rootKeys,
    itemById,
    itemByNodeKey,
    pendingIndices,
    readiness: session.readiness,
    mode: session.mode,
    policy,
    requiresBaselineConfirmation: session.mode === "baseline",
    requiresPolicyConfirmation: policy.changed_since_signed,
    canSign: session.readiness.ready && readinessConfidence === "current",
    readinessConfidence,

    indexOfKey(key) {
      return structure.nodeIndexByKey.get(key) ?? null;
    },
    indexOfItem(itemId) {
      const item = itemById.get(itemId);
      if (item === undefined) return null;
      return structure.nodeIndexByKey.get(item.symbol_key) ?? null;
    },
    nextPendingItemAfter(index) {
      for (let position = 0; position < pendingIndices.length; position += 1) {
        const candidate = pendingIndices[position];
        if (candidate !== undefined && candidate > index) return pendingAt(position);
      }
      return null;
    },
    previousPendingItemBefore(index) {
      for (let position = pendingIndices.length - 1; position >= 0; position -= 1) {
        const candidate = pendingIndices[position];
        if (candidate !== undefined && candidate < index) return pendingAt(position);
      }
      return null;
    },
    firstPendingItem() {
      return pendingAt(0);
    },
    pendingItemAtOrAfter(index) {
      for (let position = 0; position < pendingIndices.length; position += 1) {
        const candidate = pendingIndices[position];
        if (candidate !== undefined && candidate >= index) return pendingAt(position);
      }
      return null;
    },
  };

  indexCache = { session, confidence: readinessConfidence, value };
  return value;
}

/** The derived index for the current state, or `null` when there is no session. */
export function selectSessionIndex(state: SessionStoreState): SessionIndex | null {
  if (state.phase.kind !== "ready") return null;
  return sessionIndexFor(state.phase.session, state.readinessConfidence);
}

/** The current `SessionView`, or `null`. */
export function selectSessionView(state: SessionStoreState): SessionView | null {
  return state.phase.kind === "ready" ? state.phase.session : null;
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/** Actions a component may invoke. Every one resolves; none rejects. */
export interface SessionActions {
  /** Refetch the complete session. The only way a session ever changes. */
  refresh(): Promise<void>;
  approveItem(itemId: string): Promise<MutationOutcome>;
  unapproveItem(itemId: string): Promise<MutationOutcome>;
  requestFeedback(itemId: string, message: string): Promise<MutationOutcome>;
  clearFeedback(itemId: string): Promise<MutationOutcome>;
  setLabels(symbolKey: string, values: string[]): Promise<MutationOutcome>;
  rescan(): Promise<MutationOutcome>;
  /**
   * Request signing.
   *
   * The two confirmations are the only ones in the flow and neither is implied:
   * `acceptBaseline` must be true when `mode === "baseline"`, and
   * `acceptPolicyChange` must be true when `policy.changed_since_signed` is
   * true. Both default to false so a caller that forgets one gets a `blocked`
   * result rather than an unconfirmed signature.
   */
  sign(confirmations?: SignConfirmations): Promise<SignOutcome>;
  /** Clear the "the session moved on" notice after it has been shown. */
  dismissStaleNotice(): void;
}

/** The store object the hooks read from. */
export interface SessionStore extends SessionActions {
  getState(): SessionStoreState;
  subscribe(listener: () => void): () => void;
  /** Load the session and open the event stream. Safe to call repeatedly. */
  start(): void;
  /** Close the event stream. Safe to call when never started. */
  stop(): void;
  /** Listen for `note` events, for the notes editor's external-edit detection. */
  onNoteChanged(listener: (event: NoteEvent) => void): () => void;
}

/** Injection points, for tests. Defaults are the real client and stream. */
export interface SessionStoreOptions {
  api?: ReviewApiClient;
  subscribe?: (handlers: EventStreamHandlers, options?: SubscribeOptions) => EventStreamSubscription;
  /**
   * How to obtain a signature over one approval event.
   *
   * Defaults to the reviewer's NIP-07 extension. Injected only by tests, and
   * deliberately shaped as "hand this event to someone who has a key" rather
   * than "give me a key": there is no path through this store by which a
   * private key could reach it.
   */
  sign?: (event: UnsignedEvent) => Promise<SignerOutcome>;
}

const INITIAL_STATE: SessionStoreState = {
  phase: { kind: "loading" },
  readinessConfidence: "current",
  connection: "connecting",
  staleNotice: null,
  signing: { kind: "idle" },
  signingEvent: null,
  lastError: null,
  loading: false,
  mutationsInFlight: 0,
  approvedThisSitting: new Set<string>(),
};

/** Build an independent store. The application uses {@link sessionStore}. */
export function createSessionStore(options: SessionStoreOptions = {}): SessionStore {
  const api = options.api ?? reviewApi;
  const openStream = options.subscribe ?? subscribeToEvents;
  const signer = options.sign ?? ((event: UnsignedEvent) => signApproval(event));

  let state: SessionStoreState = INITIAL_STATE;
  const listeners = new Set<() => void>();
  const noteListeners = new Set<(event: NoteEvent) => void>();

  let stream: EventStreamSubscription | null = null;
  let started = false;
  let refreshInFlight: Promise<void> | null = null;
  let refreshQueued = false;
  let staleNoticeId = 0;

  const emit = (): void => {
    for (const listener of listeners) listener();
  };

  const setState = (patch: Partial<SessionStoreState>): void => {
    state = { ...state, ...patch };
    emit();
  };

  const noteStale = (error: ApiError): StaleNotice => {
    staleNoticeId += 1;
    return {
      id: staleNoticeId,
      code: error.code === "note_stale" ? "note_stale" : "session_stale",
      message: error.message,
    };
  };

  /**
   * Route a failure to the right place.
   *
   * The fatal condition replaces the phase outright. Everything else is
   * recorded without discarding a session that is still the best thing the store
   * knows — a lost network should not blank a tree the reviewer is reading.
   */
  const recordFailure = (error: ApiError): void => {
    if (isIncompatibleVersionError(error)) {
      setState({
        phase: {
          kind: "fatal",
          reason: { kind: "incompatible_version", message: error.message },
        },
        loading: false,
      });
      return;
    }
    if (state.phase.kind === "loading") {
      setState({ phase: { kind: "unavailable", error }, loading: false, lastError: error });
      return;
    }
    setState({ lastError: error, loading: false });
  };

  const loadSession = async (): Promise<void> => {
    setState({ loading: true });
    try {
      const response = await api.getSession();
      // Atomic: the whole view swaps at once, and readiness is current again
      // because it arrived with the session it describes.
      if (response.state === "ready") {
        setState({
          phase: { kind: "ready", session: response.session },
          readinessConfidence: "current",
          lastError: null,
          loading: false,
        });
      } else {
        setState({
          phase: { kind: "blocked", blocking: response.blocking },
          readinessConfidence: "current",
          lastError: null,
          loading: false,
        });
      }
    } catch (cause) {
      recordFailure(toApiError(cause));
    }
  };

  /**
   * Refetch, coalescing a burst.
   *
   * A rescan or a label change can produce several `session` events in quick
   * succession; running one fetch and queueing at most one more keeps that from
   * becoming a fetch storm without ever ending on stale data.
   */
  const refresh = (): Promise<void> => {
    if (refreshInFlight !== null) {
      refreshQueued = true;
      return refreshInFlight;
    }
    const run = async (): Promise<void> => {
      try {
        await loadSession();
        while (refreshQueued) {
          refreshQueued = false;
          await loadSession();
        }
      } finally {
        refreshInFlight = null;
        refreshQueued = false;
      }
    };
    refreshInFlight = run();
    return refreshInFlight;
  };

  const currentSession = (): SessionView | null =>
    state.phase.kind === "ready" ? state.phase.session : null;

  /**
   * Replace exactly one item and the revision, leaving every other item's object
   * identity untouched.
   */
  const applySingleItem = (item: ReviewItemView, revision: number): boolean => {
    const session = currentSession();
    if (session === null) return false;

    let replaced = false;
    const items = session.items.map((existing) => {
      if (existing.id !== item.id) return existing;
      replaced = true;
      return item;
    });
    if (!replaced) return false;

    setState({
      phase: { kind: "ready", session: { ...session, items, revision } },
      // The server did not send a new `Readiness`, and this store does not
      // compute one. Sign stays closed until the core supplies it.
      readinessConfidence: "unverified",
      lastError: null,
    });
    return true;
  };

  const applyMutationResult = async (result: MutationResult): Promise<MutationOutcome> => {
    if (result.session_replaced || result.item === null) {
      // `item === null` alongside `session_replaced: false` is a contract
      // violation; refetching is the only honest response to it.
      await refresh();
      return { kind: "session_replaced" };
    }
    if (!applySingleItem(result.item, result.revision)) {
      await refresh();
      return { kind: "session_replaced" };
    }
    // Readiness is now one mutation behind. The `session` event that follows
    // every mutation brings it back; if the stream is not carrying events, close
    // the gap here rather than leaving `Sign` disabled indefinitely.
    if (stream === null || state.connection !== "open") {
      void refresh();
    }
    return { kind: "applied", item: result.item, revision: result.revision };
  };

  /**
   * Run one mutation.
   *
   * **Never retried, under any circumstance.** A repeated approval against a
   * session that changed between attempts is precisely what the digest and
   * revision protocol exists to prevent.
   */
  const runMutation = async (
    call: (session: SessionView) => Promise<MutationResult>,
  ): Promise<MutationOutcome> => {
    const session = currentSession();
    if (session === null) {
      return {
        kind: "failed",
        error: new ApiError("session_missing", "There is no current review session."),
      };
    }

    setState({ mutationsInFlight: state.mutationsInFlight + 1 });
    try {
      const result = await call(session);
      return await applyMutationResult(result);
    } catch (cause) {
      const error = toApiError(cause);
      if (isStaleWriteError(error)) {
        // Refetch and keep only what the core says is still valid. Because no
        // decision was ever applied optimistically, there is nothing to unwind:
        // the replacement session is simply shown as it arrived.
        setState({ staleNotice: noteStale(error) });
        await refresh();
        return { kind: "stale", message: error.message };
      }
      recordFailure(error);
      return { kind: "failed", error };
    } finally {
      setState({ mutationsInFlight: Math.max(0, state.mutationsInFlight - 1) });
    }
  };

  const itemMutation = (
    itemId: string,
    call: (
      target: { item_id: string; item_digest: string; session_revision: number },
      session: SessionView,
    ) => Promise<MutationResult>,
  ): Promise<MutationOutcome> =>
    runMutation((session) => {
      const item = session.items.find((candidate) => candidate.id === itemId);
      if (item === undefined) {
        return Promise.reject(
          new ApiError("item_not_found", "That item is not part of the current session.", null, [
            { kind: "item", value: itemId },
          ]),
        );
      }
      // The digest and revision come from the authoritative session rather than
      // from the caller, so a component holding a stale copy cannot send one.
      return call(
        {
          item_id: item.id,
          item_digest: item.digest,
          session_revision: session.revision,
        },
        session,
      );
    });

  const store: SessionStore = {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    start() {
      if (started) return;
      started = true;

      stream = openStream({
        // `hello` arrives on every connect, reconnects included. Refetching the
        // complete session here is what makes a dropped stream safe: nothing is
        // assumed about what was missed while it was down.
        onHello: () => {
          void refresh();
        },
        // Advisory. The payload is never applied as a patch.
        onSession: () => {
          void refresh();
        },
        onNote: (event) => {
          for (const listener of noteListeners) listener(event);
        },
        onSigning: (event) => {
          setState({ signingEvent: event });
        },
        onConnectionState: (connection) => {
          setState({ connection });
        },
      });

      // The stream's `hello` will also ask for a refetch; this covers the case
      // where the stream never opens at all, and the coalescing above collapses
      // the overlap into at most one extra request.
      void refresh();
    },

    stop() {
      started = false;
      // A leaked EventSource retries forever against a server that has exited.
      stream?.close();
      stream = null;
    },

    refresh,

    async approveItem(itemId) {
      // The digest is captured before the call so that it is recorded even when
      // the response replaces the whole projection and returns no item.
      const digest = state.phase.kind === "ready"
        ? (state.phase.session.items.find((item) => item.id === itemId)?.digest ?? null)
        : null;
      const outcome = await itemMutation(itemId, (target) => api.approveItem(target));
      if (digest !== null && (outcome.kind === "applied" || outcome.kind === "session_replaced")) {
        // Presentation only: never persisted, never sent, never part of
        // readiness. It is the sole thing that distinguishes an approval this
        // reviewer just made from one carried in from a previous run.
        const next = new Set(state.approvedThisSitting);
        next.add(digest);
        setState({ approvedThisSitting: next });
      }
      return outcome;
    },

    async unapproveItem(itemId) {
      const digest = state.phase.kind === "ready"
        ? (state.phase.session.items.find((item) => item.id === itemId)?.digest ?? null)
        : null;
      const outcome = await itemMutation(itemId, (target) => api.unapproveItem(target));
      if (digest !== null && (outcome.kind === "applied" || outcome.kind === "session_replaced")) {
        const next = new Set(state.approvedThisSitting);
        next.delete(digest);
        setState({ approvedThisSitting: next });
      }
      return outcome;
    },

    requestFeedback: (itemId, message) =>
      itemMutation(itemId, (target) => api.requestFeedback(target, message)),
    clearFeedback: (itemId) => itemMutation(itemId, (target) => api.clearFeedback(target)),

    setLabels: (symbolKey, values) =>
      runMutation((session) =>
        api.setLabels({
          session_revision: session.revision,
          symbol_key: symbolKey,
          values,
        }),
      ),

    rescan: () => runMutation(() => api.rescan()),

    async sign(confirmations = {}) {
      const session = currentSession();
      if (session === null) {
        return {
          kind: "failed",
          error: new ApiError("session_missing", "There is no current review session."),
        };
      }

      setState({ signing: { kind: "in_progress" } });

      // Compose what the reviewer signs from the session they are looking at.
      // Not from anything the server hands out for the purpose: a statement the
      // page passed through unread would put the reviewer back to committing a
      // key to bytes nobody can check.
      let unsigned: UnsignedEvent;
      try {
        unsigned = approvalEvent(session.repository.id, statementJson(session));
      } catch (cause) {
        // A session that cannot be turned into a statement is a broken session,
        // not a signing failure. Nothing has been signed and nothing was sent.
        const error = toApiError(cause);
        setState({ signing: { kind: "failed", message: error.message } });
        recordFailure(error);
        return { kind: "failed", error };
      }

      const outcome = await signer(unsigned);
      if (outcome.kind !== "signed") {
        const message =
          outcome.kind === "unavailable" ? NO_EXTENSION_MESSAGE : outcome.message;
        // Nothing left this browser. Every review decision is untouched, and no
        // approval evidence is claimed.
        setState({ signing: { kind: "failed", message } });
        return { kind: "failed", error: new ApiError("signature_invalid", message) };
      }

      let result: SignResult;
      try {
        result = await api.sign({
          session_revision: session.revision,
          event: outcome.event,
          accept_baseline: confirmations.acceptBaseline ?? false,
          accept_policy_change: confirmations.acceptPolicyChange ?? false,
        });
      } catch (cause) {
        const error = toApiError(cause);
        setState({ signing: { kind: "failed", message: error.message } });
        recordFailure(error);
        await refresh();
        return { kind: "failed", error };
      }

      switch (result.state) {
        case "signed":
          setState({
            signing: {
              kind: "signed",
              surface_digest: result.surface_digest,
              sequence: result.sequence,
              signer_pubkey: result.signer_pubkey,
              revision: result.revision,
            },
          });
          break;
        case "blocked":
          setState({
            signing: { kind: "blocked", readiness: result.readiness, message: result.message },
          });
          break;
        // Not a retry. The signature is genuine and the material is not this
        // repository's, which is the finding the whole design exists to
        // produce, so it is kept with the symbols that differ.
        case "mismatch":
          setState({
            signing: { kind: "mismatch", message: result.message, symbols: result.symbols },
          });
          break;
        // An untrusted key and an invalid signature are both failures to
        // store evidence, and both leave every decision intact.
        case "signer_untrusted":
        case "signature_invalid":
          setState({ signing: { kind: "failed", message: result.message } });
          break;
      }

      // `/sign` always rescans before it does anything else, so the session may
      // differ from the one this call was made against whatever the outcome.
      await refresh();
      return { kind: "result", result };
    },

    dismissStaleNotice() {
      if (state.staleNotice === null) return;
      setState({ staleNotice: null });
    },

    onNoteChanged(listener) {
      noteListeners.add(listener);
      return () => {
        noteListeners.delete(listener);
      };
    },
  };

  return store;
}

/** The application's store. Tests build their own with {@link createSessionStore}. */
export const sessionStore: SessionStore = createSessionStore();

// ---------------------------------------------------------------------------
// React bindings
// ---------------------------------------------------------------------------

/**
 * Read a slice of the store.
 *
 * **The selector must be pure and must not allocate.** `useSyncExternalStore`
 * calls it during render and compares the result with `Object.is`, so a selector
 * that builds a fresh object each call would loop. Every value reachable from the
 * store is already reference-stable for a given state: the state object itself,
 * its fields, and everything hanging off {@link sessionIndexFor}, which is
 * memoized on the session's identity. Derive anything else with `useMemo` in the
 * component. Pass a `useCallback`-stable selector so the subscription is not
 * rebuilt on every render.
 */
export function useSessionSelector<T>(
  selector: (state: SessionStoreState) => T,
  store: SessionStore = sessionStore,
): T {
  const getSelection = useCallback(() => selector(store.getState()), [selector, store]);
  const value = useSyncExternalStore(store.subscribe, getSelection, getSelection);
  useDebugValue(value);
  return value;
}

/** Identity selector, hoisted so its reference is stable across renders. */
const IDENTITY = (state: SessionStoreState): SessionStoreState => state;
const SELECT_PHASE = (state: SessionStoreState): SessionPhase => state.phase;
const SELECT_CONNECTION = (state: SessionStoreState): ConnectionState => state.connection;
const SELECT_STALE_NOTICE = (state: SessionStoreState): StaleNotice | null => state.staleNotice;
const SELECT_SIGNING = (state: SessionStoreState): SigningStatus => state.signing;
const SELECT_APPROVED_THIS_SITTING = (state: SessionStoreState): ReadonlySet<string> =>
  state.approvedThisSitting;
const SELECT_READINESS = (state: SessionStoreState): Readiness | null =>
  selectSessionView(state)?.readiness ?? null;
const SELECT_POLICY = (state: SessionStoreState): PolicyState | null =>
  selectSessionView(state)?.policy ?? null;
const SELECT_MODE = (state: SessionStoreState): SessionMode | null =>
  selectSessionView(state)?.mode ?? null;
const SELECT_CAN_SIGN = (state: SessionStoreState): boolean =>
  selectSessionIndex(state)?.canSign ?? false;
const SELECT_NODES = (state: SessionStoreState): readonly TreeNode[] =>
  selectSessionIndex(state)?.nodes ?? EMPTY_NODES;

/** The whole store state. Prefer a narrower hook in a component that renders often. */
export function useSessionState(store: SessionStore = sessionStore): SessionStoreState {
  return useSessionSelector(IDENTITY, store);
}

/** What the shell should render. */
export function useSessionPhase(store: SessionStore = sessionStore): SessionPhase {
  return useSessionSelector(SELECT_PHASE, store);
}

/** The current session, or `null` when the phase is not `ready`. */
export function useSessionView(store: SessionStore = sessionStore): SessionView | null {
  return useSessionSelector(selectSessionView, store);
}

/** The memoized lookups over the current session, or `null`. */
export function useSessionIndex(store: SessionStore = sessionStore): SessionIndex | null {
  return useSessionSelector(selectSessionIndex, store);
}

const EMPTY_NODES: readonly TreeNode[] = Object.freeze([]);

/** The deterministic tree rows, or an empty array before the session loads. */
export function useTreeNodes(store: SessionStore = sessionStore): readonly TreeNode[] {
  return useSessionSelector(SELECT_NODES, store);
}

/** One tree row by canonical key. */
export function useTreeNode(
  key: string | null,
  store: SessionStore = sessionStore,
): TreeNode | null {
  const selector = useCallback(
    (state: SessionStoreState) =>
      key === null ? null : (selectSessionIndex(state)?.nodeByKey.get(key) ?? null),
    [key],
  );
  return useSessionSelector(selector, store);
}

/** One review item by id. */
export function useReviewItem(
  itemId: string | null,
  store: SessionStore = sessionStore,
): ReviewItemView | null {
  const selector = useCallback(
    (state: SessionStoreState) =>
      itemId === null ? null : (selectSessionIndex(state)?.itemById.get(itemId) ?? null),
    [itemId],
  );
  return useSessionSelector(selector, store);
}

/** The review item deciding a tree row, by the row's key. */
export function useReviewItemForKey(
  key: string | null,
  store: SessionStore = sessionStore,
): ReviewItemView | null {
  const selector = useCallback(
    (state: SessionStoreState) =>
      key === null ? null : (selectSessionIndex(state)?.itemByNodeKey.get(key) ?? null),
    [key],
  );
  return useSessionSelector(selector, store);
}

/** Signing readiness as the core last reported it. */
export function useReadiness(store: SessionStore = sessionStore): Readiness | null {
  return useSessionSelector(SELECT_READINESS, store);
}

/** Whether the `Sign` control may be offered. */
export function useCanSign(store: SessionStore = sessionStore): boolean {
  return useSessionSelector(SELECT_CAN_SIGN, store);
}

/** The policy in force, and whether it moved since the last signature. */
export function usePolicyState(store: SessionStore = sessionStore): PolicyState | null {
  return useSessionSelector(SELECT_POLICY, store);
}

/**
 * Digests this browser sitting approved itself.
 *
 * Pair with {@link isCarriedApproval} to render a carried approval distinctly
 * from one the reviewer just made.
 */
export function useApprovedThisSitting(store: SessionStore = sessionStore): ReadonlySet<string> {
  return useSessionSelector(SELECT_APPROVED_THIS_SITTING, store);
}

/** Whether this item's approval was carried in from before this sitting. */
export function useIsCarriedApproval(
  item: ReviewItemView | null,
  store: SessionStore = sessionStore,
): boolean {
  const selector = useCallback(
    (state: SessionStoreState) =>
      item === null ? false : isCarriedApproval(item, state.approvedThisSitting),
    [item],
  );
  return useSessionSelector(selector, store);
}

/** `baseline` or `change`; decides the `Sign baseline` wording. */
export function useSessionMode(store: SessionStore = sessionStore): SessionMode | null {
  return useSessionSelector(SELECT_MODE, store);
}

/** The event stream's connection state. */
export function useConnectionState(store: SessionStore = sessionStore): ConnectionState {
  return useSessionSelector(SELECT_CONNECTION, store);
}

/** The pending "the session moved on" notice, if there is one. */
export function useStaleNotice(store: SessionStore = sessionStore): StaleNotice | null {
  return useSessionSelector(SELECT_STALE_NOTICE, store);
}

/** The outcome of this client's own signing attempt. */
export function useSigningStatus(store: SessionStore = sessionStore): SigningStatus {
  return useSessionSelector(SELECT_SIGNING, store);
}

/** The store's actions. The object identity is stable for the store's lifetime. */
export function useSessionActions(store: SessionStore = sessionStore): SessionActions {
  return store;
}

/**
 * Start the session and the event stream for as long as this component is
 * mounted. Mount it once, in the application shell.
 */
export function useSessionLifecycle(store: SessionStore = sessionStore): void {
  useEffect(() => {
    store.start();
    return () => {
      store.stop();
    };
  }, [store]);
}

/**
 * Subscribe to `note` events.
 *
 * The note editor uses this to notice that an external agent rewrote the note it
 * is holding.
 */
export function useNoteChanges(
  listener: (event: NoteEvent) => void,
  store: SessionStore = sessionStore,
): void {
  const listenerRef = useRef(listener);
  // Synced in an effect rather than during render, so the subscription below
  // does not have to tear down and rebuild whenever the caller passes a new
  // inline closure.
  useEffect(() => {
    listenerRef.current = listener;
  }, [listener]);
  useEffect(
    () =>
      store.onNoteChanged((event) => {
        listenerRef.current(event);
      }),
    [store],
  );
}

/**
 * The authoritative client-side view of the review surface.
 *
 * The local Symbol Gate process is the authority for what the symbols are and
 * what is signed. This store's whole job is to hold the last thing it actually
 * said and to make it queryable — never to compute review state of its own.
 *
 * Three rules run through everything below:
 *
 * - **Atomic replacement.** A new session swaps in as one object. Nothing is
 *   merged field by field into a stale view.
 * - **No optimistic updates.** A symbol shows as signed only after the server
 *   says so.
 * - **Never reconstruct.** The store holds no symbol, declaration or signed
 *   flag the server did not send, and derives none.
 *
 * # What the store no longer holds
 *
 * No decisions, no readiness, no revision, no item digests, no staleness. A
 * symbol is approved when a trusted key has signed exactly its current
 * declaration, and that is decided by `symbol-gate verify` against a key from
 * outside the repository — not here, and not by the server either.
 *
 * The one piece of genuinely client-side state is **the selection**: which rows
 * the reviewer has ticked to sign next. It is a shopping basket, not a
 * decision. It lives in memory for this sitting, is never sent anywhere except
 * as the input to one signing round, and is cleared when that round completes.
 *
 * Built on React 19's `useSyncExternalStore` over a plain store object.
 */

import { useCallback, useDebugValue, useEffect, useSyncExternalStore } from "react";

import { reviewApi, type ReviewApiClient } from "@/api/client";
import { isIncompatibleVersionError, toApiError } from "@/api/errors";
import type { ApiError } from "@/api/errors";
import {
  subscribeToEvents,
  type ConnectionState,
  type EventStreamHandlers,
  type EventStreamSubscription,
  type SubscribeOptions,
} from "@/api/events";
import {
  approvalEvent,
  signApprovals,
  NO_EXTENSION_MESSAGE,
  type SignerOutcome,
  type UnsignedEvent,
} from "@/api/nostr";
import type {
  BlockingView,
  MemberView,
  PolicyState,
  SessionView,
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
 * `symbol-gate serve` printed. Never retried.
 */
export type FatalReason = { kind: "incompatible_version"; message: string };

/**
 * What the application should be showing.
 *
 * `blocked` is the server's own blocking screen and arrives with HTTP 200 — an
 * application state, not a transport error. `unavailable` is this client's: the
 * session could not be loaded at all and a retry is meaningful.
 */
export type SessionPhase =
  | { kind: "loading" }
  | { kind: "ready"; session: SessionView }
  | { kind: "blocked"; blocking: BlockingView }
  | { kind: "fatal"; reason: FatalReason }
  | { kind: "unavailable"; error: ApiError };

/**
 * The outcome of this client's own signing round.
 *
 * `stored` deliberately does not say "approved". Storing an event is not
 * verifying it: nothing in the round consulted a trusted key, and the server
 * says as much in its own response.
 */
export type SigningStatus =
  | { kind: "idle" }
  | { kind: "in_progress" }
  | { kind: "stored"; stored: number; note: string }
  | { kind: "partial"; stored: number; unsigned: number; message: string }
  | { kind: "failed"; message: string };

/** Everything a component can read. One immutable object per change. */
export interface SessionStoreState {
  /** What to render. */
  phase: SessionPhase;
  /** Event-stream connection state, for a quiet indicator. */
  connection: ConnectionState;
  /** The outcome of this client's own signing round. */
  signing: SigningStatus;
  /** A failure that did not change the phase, e.g. a refresh that lost the network. */
  lastError: ApiError | null;
  /** True while a `GET /session` is in flight. */
  loading: boolean;
  /**
   * Canonical keys the reviewer has ticked to sign next.
   *
   * A basket, never a decision: held in memory for this sitting, sent nowhere
   * but into one signing round, and cleared when that round completes. A
   * symbol's approval comes from a signature over its declaration, and nothing
   * here is that.
   */
  selected: ReadonlySet<string>;
}

/** What one signing round did. */
export type SignOutcome =
  | { kind: "stored"; stored: number }
  | { kind: "partial"; stored: number; unsigned: number; message: string }
  | { kind: "failed"; message: string };

/** What asking a question did. */
export type AskOutcome = { kind: "asked" } | { kind: "failed"; error: ApiError };

// ---------------------------------------------------------------------------
// Derived views
// ---------------------------------------------------------------------------

/**
 * The session, plus the lookups a component would otherwise rebuild per render.
 *
 * Memoized on the session's identity, so a selector returning it is
 * reference-stable and `useSyncExternalStore` will not loop.
 */
export interface SessionIndex {
  /** The session this index describes. */
  session: SessionView;
  /** Every row, in pre-order. */
  nodes: readonly TreeNode[];
  /** Rows by canonical key. */
  byKey: ReadonlyMap<string, TreeNode>;
  /** Rows by readable symbol path, for the ones that have one. */
  bySymbol: ReadonlyMap<string, TreeNode>;
  /**
   * Members by their own canonical key, with the row that declares them.
   *
   * A parameter, a variant and a field have no row: they are rendered inside
   * the declaration that owns them. A resolved type reference can still land on
   * one, and this is how it is found — locally, from the session already in
   * hand, rather than through a lookup route that would answer nothing new.
   */
  memberByKey: ReadonlyMap<string, { member: MemberView; owner: TreeNode }>;
  /** Every row a human approves on its own. */
  reviewable: readonly TreeNode[];
  /** Reviewable rows no stored event covers. */
  unsigned: readonly TreeNode[];
  /** The policy in force. */
  policy: PolicyState;
}

const INDEX_CACHE = new WeakMap<SessionView, SessionIndex>();

/** Build the index for one session, memoized on its identity. */
export function sessionIndexFor(session: SessionView): SessionIndex {
  const cached = INDEX_CACHE.get(session);
  if (cached !== undefined) return cached;

  const byKey = new Map<string, TreeNode>();
  const bySymbol = new Map<string, TreeNode>();
  const memberByKey = new Map<string, { member: MemberView; owner: TreeNode }>();
  const reviewable: TreeNode[] = [];
  const unsigned: TreeNode[] = [];
  for (const node of session.nodes) {
    byKey.set(node.key, node);
    if (node.symbol !== null) bySymbol.set(node.symbol, node);
    for (const member of node.members) {
      memberByKey.set(member.key, { member, owner: node });
    }
    if (node.reviewable) {
      reviewable.push(node);
      if (!node.signed) unsigned.push(node);
    }
  }

  const index: SessionIndex = {
    session,
    nodes: session.nodes,
    byKey,
    bySymbol,
    memberByKey,
    reviewable,
    unsigned,
    policy: session.policy,
  };
  INDEX_CACHE.set(session, index);
  return index;
}

/** The index for the current state, or `null` when there is no session. */
export function selectSessionIndex(state: SessionStoreState): SessionIndex | null {
  return state.phase.kind === "ready" ? sessionIndexFor(state.phase.session) : null;
}

/** The current session, or `null`. */
export function selectSessionView(state: SessionStoreState): SessionView | null {
  return state.phase.kind === "ready" ? state.phase.session : null;
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

/** Everything a component can do. */
export interface SessionActions {
  /** Refetch the complete session. */
  refresh(): Promise<void>;
  /** Ask the server to read the source again. */
  rescan(): Promise<void>;
  /** Tick or untick one row. */
  toggleSelected(key: string): void;
  /** Tick exactly this set of rows. */
  setSelected(keys: Iterable<string>): void;
  /** Untick everything. */
  clearSelected(): void;
  /**
   * Sign every selected declaration and store the events.
   *
   * Signing *is* approval: there is nothing to decide first. What is signed is
   * each row's `declaration`, verbatim and unmodified.
   */
  sign(): Promise<SignOutcome>;
  /** Record a question about one symbol. */
  ask(symbol: string, question: string): Promise<AskOutcome>;
}

/** The store itself. */
export interface SessionStore extends SessionActions {
  getState(): SessionStoreState;
  subscribe(listener: () => void): () => void;
  /** Load the session and open the event stream. */
  start(): void;
  /** Close the stream. */
  stop(): void;
}

/** Injection points, for tests. Defaults are the real client and stream. */
export interface SessionStoreOptions {
  api?: ReviewApiClient;
  subscribe?: (handlers: EventStreamHandlers, options?: SubscribeOptions) => EventStreamSubscription;
  /**
   * How to obtain signatures over a batch of approval events.
   *
   * Defaults to the reviewer's NIP-07 extension. Injected only by tests, and
   * deliberately shaped as "hand these events to someone who has a key" rather
   * than "give me a key": there is no path through this store by which a
   * private key could reach it.
   */
  sign?: (events: UnsignedEvent[]) => Promise<SignerOutcome>;
}

const INITIAL_STATE: SessionStoreState = {
  phase: { kind: "loading" },
  connection: "connecting",
  signing: { kind: "idle" },
  lastError: null,
  loading: false,
  selected: new Set<string>(),
};

/** Build an independent store. The application uses {@link sessionStore}. */
export function createSessionStore(options: SessionStoreOptions = {}): SessionStore {
  const api = options.api ?? reviewApi;
  const openStream = options.subscribe ?? subscribeToEvents;
  const signer = options.sign ?? ((events: UnsignedEvent[]) => signApprovals(events));

  let state: SessionStoreState = INITIAL_STATE;
  const listeners = new Set<() => void>();

  let stream: EventStreamSubscription | null = null;
  let started = false;
  let refreshInFlight: Promise<void> | null = null;
  let refreshQueued = false;

  const emit = (): void => {
    for (const listener of listeners) listener();
  };

  const setState = (patch: Partial<SessionStoreState>): void => {
    state = { ...state, ...patch };
    emit();
  };

  /**
   * Route a failure to the right place.
   *
   * The fatal condition replaces the phase outright. Everything else is
   * recorded without discarding a session that is still the best thing the
   * store knows — a lost network should not blank a tree the reviewer is
   * reading.
   */
  const recordFailure = (error: ApiError): void => {
    if (isIncompatibleVersionError(error)) {
      setState({
        phase: { kind: "fatal", reason: { kind: "incompatible_version", message: error.message } },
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

  /** Swap in whatever `GET /session` or `POST /rescan` returned. */
  const applySession = (
    response: Awaited<ReturnType<ReviewApiClient["getSession"]>>,
  ): void => {
    const phase: SessionPhase =
      response.state === "ready"
        ? { kind: "ready", session: response.session }
        : { kind: "blocked", blocking: response.blocking };
    // Prune the basket down to what is still worth signing. A key the new
    // session does not offer cannot be signed at all, and one it now reports as
    // covered by a stored event has been dealt with — which is how a completed
    // round empties the basket without this store guessing which of its
    // signatures the server actually wrote.
    const offered =
      response.state === "ready"
        ? new Set(
            response.session.nodes
              .filter((n) => n.reviewable && !n.signed)
              .map((n) => n.key),
          )
        : new Set<string>();
    const selected = new Set<string>();
    for (const key of state.selected) {
      if (offered.has(key)) selected.add(key);
    }
    setState({ phase, selected, lastError: null, loading: false });
  };

  const loadSession = async (): Promise<void> => {
    setState({ loading: true });
    try {
      applySession(await api.getSession());
    } catch (cause) {
      recordFailure(toApiError(cause));
    }
  };

  /**
   * Refetch, coalescing a burst.
   *
   * A rescan can produce several `session` events in quick succession; running
   * one fetch and queueing at most one more keeps that from becoming a queue of
   * scans.
   */
  const refresh = (): Promise<void> => {
    if (refreshInFlight !== null) {
      refreshQueued = true;
      return refreshInFlight;
    }
    const run = async (): Promise<void> => {
      await loadSession();
      while (refreshQueued) {
        refreshQueued = false;
        await loadSession();
      }
    };
    refreshInFlight = run().finally(() => {
      refreshInFlight = null;
    });
    return refreshInFlight;
  };

  return {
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
      void refresh();
      stream = openStream({
        // Every connect, including every reconnect: refetch rather than assume
        // nothing was missed while the socket was down.
        onHello: () => {
          void refresh();
        },
        onSession: () => {
          void refresh();
        },
        onConnectionState: (connection) => {
          setState({ connection });
        },
      });
    },

    stop() {
      stream?.close();
      stream = null;
      started = false;
    },

    refresh,

    async rescan() {
      setState({ loading: true });
      try {
        applySession(await api.rescan());
      } catch (cause) {
        recordFailure(toApiError(cause));
      }
    },

    toggleSelected(key) {
      const selected = new Set(state.selected);
      if (!selected.delete(key)) selected.add(key);
      setState({ selected });
    },

    setSelected(keys) {
      setState({ selected: new Set(keys) });
    },

    clearSelected() {
      if (state.selected.size === 0) return;
      setState({ selected: new Set<string>() });
    },

    async sign() {
      const index = selectSessionIndex(state);
      if (index === null) {
        const message = "There is no current review session.";
        setState({ signing: { kind: "failed", message } });
        return { kind: "failed", message };
      }

      // Build one event per selected row, from the row's own declaration. The
      // text is passed through untouched: a signature covers bytes, and one
      // changed space is a different declaration.
      const rows = [...state.selected]
        .map((key) => index.byKey.get(key))
        .filter((node): node is TreeNode => node?.symbol != null && node.declaration != null);
      if (rows.length === 0) {
        const message = "Nothing is selected to sign.";
        setState({ signing: { kind: "failed", message } });
        return { kind: "failed", message };
      }

      setState({ signing: { kind: "in_progress" } });
      const events = rows.map((node) =>
        approvalEvent(node.symbol as string, node.declaration as string),
      );
      const outcome = await signer(events);

      if (outcome.kind === "unavailable") {
        setState({ signing: { kind: "failed", message: NO_EXTENSION_MESSAGE } });
        return { kind: "failed", message: NO_EXTENSION_MESSAGE };
      }
      if (outcome.kind === "refused") {
        // Nothing left the browser. Every tick survives, so the reviewer can
        // try again without re-selecting.
        setState({ signing: { kind: "failed", message: outcome.message } });
        return { kind: "failed", message: outcome.message };
      }

      const signed = outcome.events;
      try {
        const result = await api.sign({ events: signed });
        const unsigned = events.length - signed.length;
        if (outcome.kind === "partial") {
          setState({
            signing: {
              kind: "partial",
              stored: result.stored,
              unsigned,
              message: outcome.message,
            },
          });
          await refresh();
          return { kind: "partial", stored: result.stored, unsigned, message: outcome.message };
        }
        setState({ signing: { kind: "stored", stored: result.stored, note: result.note } });
        await refresh();
        return { kind: "stored", stored: result.stored };
      } catch (cause) {
        const error = toApiError(cause);
        setState({ signing: { kind: "failed", message: error.message } });
        recordFailure(error);
        return { kind: "failed", message: error.message };
      }
    },

    async ask(symbol, question) {
      try {
        await api.ask({ symbol, question });
        await refresh();
        return { kind: "asked" };
      } catch (cause) {
        const error = toApiError(cause);
        recordFailure(error);
        return { kind: "failed", error };
      }
    },
  };
}

/** The application's store. */
export const sessionStore: SessionStore = createSessionStore();

// ---------------------------------------------------------------------------
// React bindings
// ---------------------------------------------------------------------------

/**
 * Read a slice of the store.
 *
 * **The selector must be pure and must not allocate.** `useSyncExternalStore`
 * calls it during render and compares the result with `Object.is`, so a
 * selector that builds a fresh object each call would loop. Every value
 * reachable from the store is already reference-stable for a given state,
 * including {@link sessionIndexFor}, which is memoized on the session's
 * identity. Derive anything else with `useMemo` in the component.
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

const SELECT_PHASE = (state: SessionStoreState): SessionPhase => state.phase;
const SELECT_CONNECTION = (state: SessionStoreState): ConnectionState => state.connection;
const SELECT_SIGNING = (state: SessionStoreState): SigningStatus => state.signing;
const SELECT_SELECTED = (state: SessionStoreState): ReadonlySet<string> => state.selected;

/** The whole state. */
export function useSessionState(store: SessionStore = sessionStore): SessionStoreState {
  return useSessionSelector((state) => state, store);
}

/** What to render. */
export function useSessionPhase(store: SessionStore = sessionStore): SessionPhase {
  return useSessionSelector(SELECT_PHASE, store);
}

/** The current session, or `null`. */
export function useSessionView(store: SessionStore = sessionStore): SessionView | null {
  return useSessionSelector(selectSessionView, store);
}

/** The session and its lookups, or `null`. */
export function useSessionIndex(store: SessionStore = sessionStore): SessionIndex | null {
  return useSessionSelector(selectSessionIndex, store);
}

/** Every row, in pre-order. */
export function useTreeNodes(store: SessionStore = sessionStore): readonly TreeNode[] {
  return useSessionSelector(
    useCallback((state: SessionStoreState) => selectSessionIndex(state)?.nodes ?? EMPTY, []),
    store,
  );
}

const EMPTY: readonly TreeNode[] = Object.freeze([]);

/** One row by canonical key. */
export function useTreeNode(key: string | null, store: SessionStore = sessionStore): TreeNode | null {
  return useSessionSelector(
    useCallback(
      (state: SessionStoreState) =>
        key === null ? null : (selectSessionIndex(state)?.byKey.get(key) ?? null),
      [key],
    ),
    store,
  );
}

/** The policy in force, or `null`. */
export function usePolicyState(store: SessionStore = sessionStore): PolicyState | null {
  return useSessionSelector(
    useCallback((state: SessionStoreState) => selectSessionIndex(state)?.policy ?? null, []),
    store,
  );
}

/** Event-stream connection state. */
export function useConnectionState(store: SessionStore = sessionStore): ConnectionState {
  return useSessionSelector(SELECT_CONNECTION, store);
}

/** The outcome of this client's own signing round. */
export function useSigningStatus(store: SessionStore = sessionStore): SigningStatus {
  return useSessionSelector(SELECT_SIGNING, store);
}

/** The canonical keys ticked to sign next. */
export function useSelected(store: SessionStore = sessionStore): ReadonlySet<string> {
  return useSessionSelector(SELECT_SELECTED, store);
}

/** Everything a component can do. */
export function useSessionActions(store: SessionStore = sessionStore): SessionActions {
  return store;
}

/** Start the store on mount and stop it on unmount. */
export function useSessionLifecycle(store: SessionStore = sessionStore): void {
  useEffect(() => {
    store.start();
    return () => {
      store.stop();
    };
  }, [store]);
}

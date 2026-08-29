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
 * There is no client-side review state at all — no basket of rows waiting to be
 * signed. A reviewer approves one declaration at a time, so signing takes the
 * key of the symbol in front of them and produces one event for it. The only
 * thing the store holds about signing is what the round it is running right now
 * is doing, keyed by that symbol.
 *
 * Built on React 19's `useSyncExternalStore` over a plain store object.
 */

import { useCallback, useDebugValue, useEffect, useSyncExternalStore } from "react";

import { reviewApi, type ReviewApiClient } from "@/api/client";
import { isIncompatibleVersionError, toApiError } from "@/api/errors";
import type { ApiError } from "@/api/errors";
import { clearToken } from "@/api/token";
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
  /**
   * The server requires a session token this browser does not have. The reviewer
   * signs in with a trusted key; nothing here is wrong that a login does not fix.
   */
  | { kind: "unauthorized" }
  | { kind: "unavailable"; error: ApiError };

/**
 * Why one signing round produced no stored event.
 *
 * Four genuinely different things, and a control that treated them alike would
 * be telling the reviewer the wrong story about which one happened:
 *
 * - `no_extension` — there is no NIP-07 provider at all. Nothing was asked of
 *   anyone; the reviewer has to install one before any of this works.
 * - `declined` — the extension was asked and did not return a signature. The
 *   reviewer said no, or their key was unreachable. Nothing left the browser.
 * - `write_failed` — a real signature exists and `POST /sign` refused it. The
 *   approval was genuinely given and the repository does not have it, which is
 *   the one case worth retrying on its own.
 * - `nothing_to_sign` — the key names no declaration this session offers. A
 *   stale cursor or a bug, never something the reviewer did.
 */
export type SignFailure = "no_extension" | "declined" | "write_failed" | "nothing_to_sign";

/**
 * What this client's signing round is doing, and which symbol it is doing it to.
 *
 * Keyed by canonical key throughout. The extension can hold a prompt open for
 * as long as a hardware key takes to touch, and the reviewer is free to keep
 * reading in the meantime — so a status that did not name its symbol would
 * paint "Signing…" onto whatever declaration they moved to next.
 *
 * `stored` deliberately does not say "approved". Storing an event is not
 * verifying it: nothing in the round consulted a trusted key. `SignButton`
 * says so in its own toast; this status carries no note of its own to repeat it.
 */
export type SigningStatus =
  | { kind: "idle" }
  | { kind: "in_progress"; key: string }
  | { kind: "stored"; key: string; stored: number }
  | { kind: "failed"; key: string; reason: SignFailure; message: string };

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
}

/**
 * What one signing round did, returned to whoever asked for it.
 *
 * `busy` is the one outcome that leaves the store untouched: a round is already
 * in flight and the extension has a prompt open. Starting a second would queue
 * a prompt behind it for a declaration the reviewer has since moved away from,
 * which is exactly what a per-symbol control exists to prevent.
 */
export type SignOutcome =
  | { kind: "stored"; key: string; stored: number }
  | { kind: "busy" }
  | { kind: "failed"; key: string; reason: SignFailure; message: string };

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
  /**
   * Sign one declaration and store the event.
   *
   * Signing *is* approval: there is nothing to decide first, and nothing to
   * accumulate. What is signed is that row's own `declaration` as the store
   * holds it at this moment — looked up from `key` here rather than passed in
   * by a caller, so text a component rendered some time ago cannot become the
   * signed bytes.
   */
  sign(key: string): Promise<SignOutcome>;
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
   * How to obtain a signature over one approval event.
   *
   * Defaults to the reviewer's NIP-07 extension. Injected only by tests, and
   * deliberately shaped as "hand this event to someone who has a key" rather
   * than "give me a key": there is no path through this store by which a
   * private key could reach it.
   *
   * The array is always exactly one event long, because one round approves one
   * declaration. `signApprovals` is written for any number of them; a partial
   * result therefore cannot occur here, and the store treats one if it ever saw
   * one the same way it treats a refusal.
   */
  sign?: (events: UnsignedEvent[]) => Promise<SignerOutcome>;
}

const INITIAL_STATE: SessionStoreState = {
  phase: { kind: "loading" },
  connection: "connecting",
  signing: { kind: "idle" },
  lastError: null,
  loading: false,
};

/**
 * What a key naming no signable declaration is reported as.
 *
 * Not a reviewer-facing sentence about what they should do differently, because
 * there is nothing they did: the cursor was on something the current session no
 * longer offers.
 */
const NOTHING_TO_SIGN = "This declaration is not in the current session.";

/** The extension returned without an error and without a signature either. */
const NO_SIGNATURE = "The extension did not return a signature.";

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
    // A token the server will not accept — absent, expired, or revoked — is not
    // a failure to report but a login to ask for. Drop the stale token so the
    // next request does not resend it.
    if (error.code === "unauthorized" || error.status === 401) {
      clearToken();
      setState({ phase: { kind: "unauthorized" }, loading: false, lastError: null });
      return;
    }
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
    setState({ phase, lastError: null, loading: false });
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

    async sign(key) {
      const fail = (reason: SignFailure, message: string): SignOutcome => {
        setState({ signing: { kind: "failed", key, reason, message } });
        return { kind: "failed", key, reason, message };
      };

      // One prompt at a time. `S` is a single unmodified letter and the
      // extension can sit on a prompt for a minute; without this, a reviewer
      // moving on and pressing it again would stack a second prompt behind the
      // first for a declaration they are no longer looking at. Deliberately
      // leaves the in-flight status alone — the round that is running is still
      // the true one.
      if (state.signing.kind === "in_progress") return { kind: "busy" };

      // The declaration is read here, from the session the store holds now,
      // and passed through untouched: a signature covers bytes, and one changed
      // space is a different declaration.
      const node = selectSessionIndex(state)?.byKey.get(key) ?? null;
      if (node === null || !node.reviewable || node.symbol === null || node.declaration === null) {
        return fail("nothing_to_sign", NOTHING_TO_SIGN);
      }

      setState({ signing: { kind: "in_progress", key } });
      const outcome = await signer([approvalEvent(node.symbol, node.declaration)]);

      if (outcome.kind === "unavailable") return fail("no_extension", NO_EXTENSION_MESSAGE);
      // `partial` cannot arise from a single event, and if it somehow did it
      // would mean the same thing a refusal does: no signature for this symbol.
      if (outcome.kind === "refused" || outcome.kind === "partial") {
        return fail("declined", outcome.message);
      }
      const event = outcome.events[0];
      if (event === undefined) return fail("declined", NO_SIGNATURE);

      try {
        const result = await api.sign({ events: [event] });
        setState({ signing: { kind: "stored", key, stored: result.stored } });
        // The row's own `signed` flag comes from the next complete session and
        // from nowhere else. The store never marks its own work as landed: it
        // asks, and reports what the server says on the way back.
        await refresh();
        return { kind: "stored", key, stored: result.stored };
      } catch (cause) {
        const error = toApiError(cause);
        recordFailure(error);
        return fail("write_failed", error.message);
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

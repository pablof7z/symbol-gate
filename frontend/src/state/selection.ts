/**
 * The selected symbol, and browser-style history for type navigation.
 *
 * Two kinds of selection change happen in this application and they must not be
 * conflated:
 *
 * - **Ordinary selection** — an arrow key, a click on a row, `J`/`K`, the
 *   post-approval advance, choosing a search result. This replaces the current
 *   selection and records no history. Making these history entries would fill
 *   the back stack with every keystroke and leave `Escape` meaning nothing in
 *   particular.
 * - **Type navigation** — activating a resolved `TypeReference`, for instance
 *   following `RelayUrl` and then another type from there. This pushes, so going
 *   back restores the symbol the reviewer came from. `Escape` returns from type
 *   navigation.
 *
 * Going back must also restore the tree's scroll position and expansion state.
 * The tree owns its scroll container, so this module does not touch it: the tree
 * registers a viewport provider, this store snapshots the viewport at the moment
 * a navigation leaves a symbol, and hands it back on return for the tree to
 * apply. That keeps ownership where it belongs while still making the guarantee.
 *
 * Ordinary selection never disturbs expansion or scroll at all — it changes one
 * key and nothing else.
 */

import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";

/**
 * What is selected.
 *
 * `projected` is a row in the current tree: tree selection moves to it.
 * `external` is a symbol outside the projection, reached by following a type
 * reference to a part of a declaration, which has no row; the inspector shows it
 * read-only and the tree selection does not move.
 */
export type SelectionTarget =
  | { kind: "projected"; key: string }
  | { kind: "external"; key: string };

/** The part of the tree's presentation that a history entry restores. */
export interface TreeViewport {
  /** Scroll offset of the tree's scroll container, in pixels. */
  scrollTop: number;
  /** Canonical keys of the branches that were expanded. */
  expandedKeys: readonly string[];
}

/** One position in the navigation history. */
export interface SelectionEntry {
  target: SelectionTarget;
  /**
   * Whether this entry was reached by following a type reference.
   *
   * `Escape` returns from type navigation, and only from type navigation.
   */
  viaTypeNavigation: boolean;
  /** The tree's presentation when this entry was left, if it was captured. */
  viewport: TreeViewport | null;
}

/** Everything a component can read. One immutable object per change. */
export interface SelectionState {
  /** Where the reviewer is now, or `null` before anything is selected. */
  current: SelectionEntry | null;
  canGoBack: boolean;
  canGoForward: boolean;
  /**
   * A viewport a back or forward step asked the tree to restore.
   *
   * The tree applies it and calls `consumeViewportRestore`. It is a one-shot
   * request rather than durable state so that a later ordinary selection does
   * not re-apply a stale scroll offset.
   */
  pendingViewportRestore: TreeViewport | null;
}

/**
 * How deep the back stack goes.
 *
 * Type navigation chains are short in practice; the cap only stops an unbounded
 * accumulation over a long session.
 */
const HISTORY_LIMIT = 50;

const INITIAL_STATE: SelectionState = {
  current: null,
  canGoBack: false,
  canGoForward: false,
  pendingViewportRestore: null,
};

/** The selection store. */
export interface SelectionStore {
  getState(): SelectionState;
  subscribe(listener: () => void): () => void;

  /**
   * Select a symbol without recording history.
   *
   * For tree navigation, `J`/`K`, the post-approval advance, and search results.
   * Selecting what is already selected is a no-op, so a redundant call cannot
   * disturb the tree.
   */
  select(target: SelectionTarget): void;

  /**
   * Follow a resolved type reference, pushing a history entry.
   *
   * The current entry's viewport is captured first, so going back restores the
   * tree exactly as the reviewer left it.
   */
  navigateToType(target: SelectionTarget): void;

  /** Step back. Returns false when there is nowhere to go. */
  goBack(): boolean;

  /** Step forward after a back. Returns false when there is nowhere to go. */
  goForward(): boolean;

  /**
   * `Escape`'s behaviour: return from type navigation.
   *
   * Returns false when the current position was not reached by following a type
   * reference, so the caller can let `Escape` do whatever else it does.
   */
  escapeTypeNavigation(): boolean;

  /**
   * Register the tree's viewport getter.
   *
   * Returns an unregister function. Called by the tree; nothing else should.
   */
  setViewportProvider(provider: () => TreeViewport | null): () => void;

  /** Acknowledge a restore request after applying it. */
  consumeViewportRestore(): void;

  /** Forget everything. Used when the session is replaced wholesale. */
  reset(): void;
}

/** Build an independent store. The application uses {@link selectionStore}. */
export function createSelectionStore(): SelectionStore {
  let state: SelectionState = INITIAL_STATE;
  const listeners = new Set<() => void>();

  let back: SelectionEntry[] = [];
  let forward: SelectionEntry[] = [];
  let viewportProvider: (() => TreeViewport | null) | null = null;

  const emit = (): void => {
    for (const listener of listeners) listener();
  };

  const publish = (patch: Partial<SelectionState>): void => {
    state = {
      ...state,
      ...patch,
      canGoBack: back.length > 0,
      canGoForward: forward.length > 0,
    };
    emit();
  };

  const captureViewport = (): TreeViewport | null => {
    try {
      return viewportProvider?.() ?? null;
    } catch {
      // A tree mid-unmount must not break navigation; losing a scroll offset is
      // the smaller failure.
      return null;
    }
  };

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    select(target) {
      const current = state.current;
      if (
        current !== null &&
        current.target.kind === target.kind &&
        current.target.key === target.key
      ) {
        return;
      }
      publish({
        current: { target, viaTypeNavigation: false, viewport: null },
        pendingViewportRestore: null,
      });
    },

    navigateToType(target) {
      const current = state.current;
      if (
        current !== null &&
        current.target.kind === target.kind &&
        current.target.key === target.key
      ) {
        return;
      }

      if (current !== null) {
        back.push({ ...current, viewport: captureViewport() });
        if (back.length > HISTORY_LIMIT) back = back.slice(back.length - HISTORY_LIMIT);
      }
      // A new navigation invalidates anything that was ahead, exactly as a
      // browser does.
      forward = [];

      publish({
        current: { target, viaTypeNavigation: true, viewport: null },
        pendingViewportRestore: null,
      });
    },

    goBack() {
      const previous = back.pop();
      if (previous === undefined) return false;

      const current = state.current;
      if (current !== null) {
        forward.push({ ...current, viewport: captureViewport() });
      }

      publish({
        current: { ...previous, viewport: null },
        pendingViewportRestore: previous.viewport,
      });
      return true;
    },

    goForward() {
      const next = forward.pop();
      if (next === undefined) return false;

      const current = state.current;
      if (current !== null) {
        back.push({ ...current, viewport: captureViewport() });
      }

      publish({
        current: { ...next, viewport: null },
        pendingViewportRestore: next.viewport,
      });
      return true;
    },

    escapeTypeNavigation() {
      if (state.current?.viaTypeNavigation !== true) return false;
      return this.goBack();
    },

    setViewportProvider(provider) {
      viewportProvider = provider;
      return () => {
        if (viewportProvider === provider) viewportProvider = null;
      };
    },

    consumeViewportRestore() {
      if (state.pendingViewportRestore === null) return;
      publish({ pendingViewportRestore: null });
    },

    reset() {
      back = [];
      forward = [];
      publish({ current: null, pendingViewportRestore: null });
    },
  };
}

/** The application's selection store. */
export const selectionStore: SelectionStore = createSelectionStore();

// ---------------------------------------------------------------------------
// React bindings
// ---------------------------------------------------------------------------

/**
 * Read a slice of the selection store.
 *
 * Every selector below is a module-level constant returning either a primitive
 * or a reference held by the state object, so `useSyncExternalStore`'s snapshot
 * comparison is stable without any caching layer.
 */
function useSelectionSelector<T>(
  selector: (state: SelectionState) => T,
  store: SelectionStore,
): T {
  const getSelection = useCallback(() => selector(store.getState()), [selector, store]);
  return useSyncExternalStore(store.subscribe, getSelection, getSelection);
}

const SELECT_ALL = (state: SelectionState): SelectionState => state;
const SELECT_CURRENT = (state: SelectionState): SelectionEntry | null => state.current;
const SELECT_KEY = (state: SelectionState): string | null => state.current?.target.key ?? null;
const SELECT_PROJECTED_KEY = (state: SelectionState): string | null =>
  state.current?.target.kind === "projected" ? state.current.target.key : null;
const SELECT_CAN_GO_BACK = (state: SelectionState): boolean => state.canGoBack;
const SELECT_CAN_GO_FORWARD = (state: SelectionState): boolean => state.canGoForward;
const SELECT_VIEWPORT_RESTORE = (state: SelectionState): TreeViewport | null =>
  state.pendingViewportRestore;

/** The whole selection state. */
export function useSelectionState(store: SelectionStore = selectionStore): SelectionState {
  return useSelectionSelector(SELECT_ALL, store);
}

/** Where the reviewer is now. */
export function useSelection(store: SelectionStore = selectionStore): SelectionEntry | null {
  return useSelectionSelector(SELECT_CURRENT, store);
}

/** The selected canonical key, whether projected or external. */
export function useSelectedKey(store: SelectionStore = selectionStore): string | null {
  return useSelectionSelector(SELECT_KEY, store);
}

/**
 * The selected key when it is a row in the tree, otherwise `null`.
 *
 * The tree highlights this; an external symbol leaves the tree selection alone.
 */
export function useSelectedProjectedKey(store: SelectionStore = selectionStore): string | null {
  return useSelectionSelector(SELECT_PROJECTED_KEY, store);
}

/** Whether back and forward are available. */
export function useSelectionHistory(store: SelectionStore = selectionStore): {
  canGoBack: boolean;
  canGoForward: boolean;
} {
  const canGoBack = useSelectionSelector(SELECT_CAN_GO_BACK, store);
  const canGoForward = useSelectionSelector(SELECT_CAN_GO_FORWARD, store);
  return { canGoBack, canGoForward };
}

/** The selection actions. Identity is stable for the store's lifetime. */
export function useSelectionActions(store: SelectionStore = selectionStore): SelectionStore {
  return store;
}

/**
 * Register the tree's viewport getter for as long as the tree is mounted.
 *
 * Called by the tree component with a function that reads its scroll container
 * and its expanded keys.
 */
export function useViewportProvider(
  provider: () => TreeViewport | null,
  store: SelectionStore = selectionStore,
): void {
  const providerRef = useRef(provider);
  // Synced in an effect rather than during render, so the registration below
  // survives the tree passing a new inline closure on every render.
  useEffect(() => {
    providerRef.current = provider;
  }, [provider]);
  useEffect(() => store.setViewportProvider(() => providerRef.current()), [store]);
}

/**
 * A viewport the tree should restore, or `null`.
 *
 * Apply it, then call `consumeViewportRestore` from
 * {@link useSelectionActions}.
 */
export function useViewportRestore(store: SelectionStore = selectionStore): TreeViewport | null {
  return useSelectionSelector(SELECT_VIEWPORT_RESTORE, store);
}

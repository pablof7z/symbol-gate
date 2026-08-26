/**
 * Following a resolved type reference.
 *
 * The history *stack* is not here. `src/state/selection.ts` owns it, along with
 * the viewport snapshot the tree restores on the way back, and there must only
 * ever be one — two stacks would mean `Escape` popped one of them and left the
 * other holding a position the reviewer can no longer see. What this module
 * owns is the decision that sits in front of that stack:
 *
 * - a target that is a row of the projection becomes ordinary tree selection,
 *   and the tree reveals and scrolls to it;
 * - a target that is not becomes a **read-only** inspector subject fetched with
 *   `GET /symbol`, and no tree row is invented for it;
 * - a target the repository does not own becomes one concrete sentence, and
 *   nothing else — no placeholder symbol, no empty panel pretending to be one.
 *
 * Nothing here can decide anything. It has no item id, no digest, and no
 * session revision, so no amount of navigating changes which items are pending
 * or whether the session may be signed.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { getSymbol } from "@/api/client";
import { isApiError } from "@/api/errors";
import type { SymbolView, TreeNode } from "@/api/types";
import { selectionStore, useSelectionState } from "@/state/selection";
import type { SelectionEntry, SelectionStore } from "@/state/selection";

/** Why a navigation could not complete. Never rendered as a symbol. */
export interface NavigationError {
  /** The canonical key the reviewer tried to follow. */
  readonly symbolKey: string;
  /** A concrete sentence. Never a placeholder, never a guess. */
  readonly message: string;
  /** `true` when neither surface owns a symbol with that key. */
  readonly notFound: boolean;
}

/** What one navigation call did. */
export type NavigationOutcome =
  /** The target is a projected row: tree selection moved to it. */
  | { kind: "revealed"; symbolKey: string }
  /** The target is known but not projected: opened read-only. */
  | { kind: "read_only"; symbolKey: string }
  /** No symbol has that key. Nothing opened, nothing selected. */
  | { kind: "unknown"; symbolKey: string; message: string }
  /** The lookup failed some other way. Same: nothing opened. */
  | { kind: "failed"; symbolKey: string; message: string }
  /** A newer navigation superseded this one before it resolved. */
  | { kind: "superseded"; symbolKey: string };

/** How to build the controller. */
export interface TypeNavigationOptions {
  /**
   * The projected rows, by canonical key.
   *
   * Membership of this map *is* the projected/not-projected decision: it is the
   * projection the client is actually rendering, so it cannot disagree with
   * what the reviewer sees the way a server-side flag can.
   */
  nodeByKey: ReadonlyMap<string, TreeNode>;
  /** `GET /symbol`. Injectable so the history logic is testable offline. */
  loadSymbol?: (symbolKey: string, signal?: AbortSignal) => Promise<SymbolView>;
  /** The selection and history store. Defaults to the application's. */
  store?: SelectionStore;
}

/** Navigation as the rest of the application uses it. */
export interface TypeNavigationController {
  /** Where the reviewer is now. */
  readonly current: SelectionEntry | null;
  /** Whether {@link back} would do anything. */
  readonly canGoBack: boolean;
  /** Whether {@link forward} would do anything. */
  readonly canGoForward: boolean;
  /** Whether a `GET /symbol` is in flight. */
  readonly pending: boolean;
  /** The last failure, until it is dismissed or superseded. */
  readonly error: NavigationError | null;
  /**
   * The read-only symbol for the current selection, when it is outside the
   * projection. `null` whenever the selection is a tree row.
   *
   * Feed it to the inspector as `{ kind: "symbol", symbol }`.
   */
  readonly externalSymbol: SymbolView | null;
  /**
   * Follow a type reference, recording history.
   *
   * Use this for a type reference activated in a tree row or the inspector.
   */
  navigate(symbolKey: string): Promise<NavigationOutcome>;
  /**
   * Go to a symbol *without* recording history.
   *
   * Use this for a chosen search result. A search result is where the reviewer
   * asked to be, not a detour they will want to back out of, and pushing one
   * would make `Escape` mean "undo my search" instead of "return from the type
   * I followed".
   */
  reveal(symbolKey: string): Promise<NavigationOutcome>;
  /** Step back, restoring the previous symbol, scroll offset and expansion. */
  back(): boolean;
  /** Step forward after a {@link back}. */
  forward(): boolean;
  /**
   * `Escape`'s behaviour: return from type navigation, and only from that.
   *
   * Returns `false` when the current position was not reached by following a
   * type reference, so the caller can let `Escape` do whatever else it does.
   */
  escape(): boolean;
  /** Clear {@link error} without navigating. */
  dismissError(): void;
}

/** The message shown when `GET /symbol` reports the key is unknown. */
export function unknownSymbolMessage(symbolKey: string): string {
  return `No symbol with key ${symbolKey} exists in the current or approved surface.`;
}

/**
 * The chain of ancestor keys of `symbolKey` present in the projection,
 * outermost first.
 *
 * Walks `parent_key`, which `docs/REVIEW-API.md` guarantees is present for
 * every non-root projected node, rather than parsing the canonical key — a name
 * containing an escaped separator must not be able to forge a chain. The
 * visited set means a malformed cyclic projection yields a short chain instead
 * of hanging the browser.
 */
export function ancestorChain(
  symbolKey: string,
  nodeByKey: ReadonlyMap<string, TreeNode>,
): string[] {
  const chain: string[] = [];
  const seen = new Set<string>([symbolKey]);
  let cursor = nodeByKey.get(symbolKey)?.parent_key ?? null;
  while (cursor !== null && !seen.has(cursor)) {
    seen.add(cursor);
    chain.push(cursor);
    cursor = nodeByKey.get(cursor)?.parent_key ?? null;
  }
  return chain.reverse();
}

/** Drive type navigation over the selection store. */
export function useTypeNavigation(options: TypeNavigationOptions): TypeNavigationController {
  const { nodeByKey } = options;
  const store = options.store ?? selectionStore;
  const loadSymbol = options.loadSymbol ?? defaultLoadSymbol;

  const selection = useSelectionState(store);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<NavigationError | null>(null);

  // Symbols fetched for read-only viewing, kept for the session. Going back to
  // an external entry must not refetch, and must never briefly render an empty
  // panel where a symbol was.
  const [loaded, setLoaded] = useState<ReadonlyMap<string, SymbolView>>(new Map());

  // Monotonic request id: a slow lookup that resolves after the reviewer has
  // followed something else must not open the symbol they moved on from.
  const requestRef = useRef(0);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const go = useCallback(
    async (symbolKey: string, record: boolean): Promise<NavigationOutcome> => {
      const request = (requestRef.current += 1);
      setError(null);

      const place = (kind: "projected" | "external", key: string): void => {
        if (record) store.navigateToType({ kind, key });
        else store.select({ kind, key });
      };

      if (nodeByKey.has(symbolKey)) {
        // Projected. The tree reveals collapsed ancestors and scrolls to the
        // row itself when its selected key changes, and that reveal is additive
        // — nothing the reviewer had already expanded closes.
        place("projected", symbolKey);
        return { kind: "revealed", symbolKey };
      }

      setPending(true);
      try {
        const view = await loadSymbol(symbolKey);
        if (requestRef.current !== request) return { kind: "superseded", symbolKey };

        if (nodeByKey.has(view.key)) {
          place("projected", view.key);
          return { kind: "revealed", symbolKey: view.key };
        }

        // Known, but not a row of this projection: read-only in the inspector.
        // The tree is untouched. No row is invented for it, now or ever.
        setLoaded((previous) => new Map(previous).set(view.key, view));
        place("external", view.key);
        return { kind: "read_only", symbolKey: view.key };
      } catch (cause) {
        if (requestRef.current !== request) return { kind: "superseded", symbolKey };
        const notFound = isApiError(cause) && cause.code === "not_found";
        const message = notFound ? unknownSymbolMessage(symbolKey) : failureMessage(cause, symbolKey);
        if (mountedRef.current) setError({ symbolKey, message, notFound });
        return notFound
          ? { kind: "unknown", symbolKey, message }
          : { kind: "failed", symbolKey, message };
      } finally {
        if (requestRef.current === request && mountedRef.current) setPending(false);
      }
    },
    [loadSymbol, nodeByKey, store],
  );

  const navigate = useCallback((symbolKey: string) => go(symbolKey, true), [go]);
  const reveal = useCallback((symbolKey: string) => go(symbolKey, false), [go]);

  const back = useCallback(() => {
    requestRef.current += 1;
    setError(null);
    return store.goBack();
  }, [store]);

  const forward = useCallback(() => {
    requestRef.current += 1;
    setError(null);
    return store.goForward();
  }, [store]);

  const escape = useCallback(() => {
    requestRef.current += 1;
    setError(null);
    return store.escapeTypeNavigation();
  }, [store]);

  const dismissError = useCallback(() => setError(null), []);

  const target = selection.current?.target ?? null;
  const externalSymbol =
    target !== null && target.kind === "external" ? (loaded.get(target.key) ?? null) : null;

  return useMemo(
    () => ({
      current: selection.current,
      canGoBack: selection.canGoBack,
      canGoForward: selection.canGoForward,
      pending,
      error,
      externalSymbol,
      navigate,
      reveal,
      back,
      forward,
      escape,
      dismissError,
    }),
    [
      selection.current,
      selection.canGoBack,
      selection.canGoForward,
      pending,
      error,
      externalSymbol,
      navigate,
      reveal,
      back,
      forward,
      escape,
      dismissError,
    ],
  );
}

/** The default lookup: the one API client that knows the session token. */
function defaultLoadSymbol(symbolKey: string, signal?: AbortSignal): Promise<SymbolView> {
  return signal === undefined ? getSymbol(symbolKey) : getSymbol(symbolKey, { signal });
}

/** A non-404 failure, said plainly and without a path or raw transport text. */
function failureMessage(cause: unknown, symbolKey: string): string {
  if (cause instanceof Error && cause.message.trim() !== "") return cause.message;
  return `Could not open ${symbolKey}.`;
}

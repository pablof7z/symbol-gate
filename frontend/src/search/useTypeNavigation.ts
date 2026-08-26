/**
 * Browser-style history for following resolved type references.
 *
 * Activating `RelayUrl` on a parameter row, then another type from there, then
 * going back must land the reviewer exactly where they were — same symbol, same
 * tree expansion, same scroll offset. That is the whole point of this module:
 * type navigation is a detour, and a detour that loses the reviewer's place
 * costs more than it saves.
 *
 * Nothing here decides anything. It moves selection, expands ancestors, and
 * opens read-only views. It never touches an item digest, a decision, feedback,
 * or readiness, and it has no way to: the host interface exposes none of them.
 *
 * The hook takes its integrations as a {@link NavigationHost} rather than
 * importing the tree and session stores directly, so the history logic is
 * testable on its own and so this module owns no file outside `src/search/`.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { isApiError } from "@/api/errors";
import type { SymbolView, TreeNode } from "@/api/types";

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

/**
 * The tree's scroll position, which only the virtualizer can report.
 *
 * A row that is scrolled out of view is not mounted, so `scrollIntoView` on a
 * DOM node cannot work here; revealing and restoring both have to go through
 * the component that owns the virtual window.
 */
export interface TreeViewport {
  /** Current vertical scroll offset of the tree, in pixels. */
  getScrollOffset(): number;
  /** Restore a previously captured scroll offset. */
  setScrollOffset(offset: number): void;
  /** Bring the row for `key` into view, mounting it if necessary. */
  scrollKeyIntoView(key: string): void;
}

/**
 * Everything type navigation needs from the rest of the application.
 *
 * Deliberately narrow. Approving, feedback, notes, labels, and signing are all
 * absent, because navigation must not be able to reach them.
 */
export interface NavigationHost {
  /** Every projected row, by canonical key. */
  nodeByKey: ReadonlyMap<string, TreeNode>;
  /** The row the reviewer currently has selected, if any. */
  selectedKey: string | null;
  /** Move tree selection to one projected row. */
  selectKey(key: string): void;
  /** The keys whose children are currently hidden. */
  getCollapsed(): ReadonlySet<string>;
  /**
   * Expand these keys **without collapsing anything else**.
   *
   * Revealing a search result or a navigation target is additive: the set of
   * expanded branches after the call is a superset of the set before it. A
   * reveal that closed the reviewer's other branches would silently discard
   * work they had done to orient themselves.
   */
  expandKeys(keys: readonly string[]): void;
  /** Restore an exact collapsed set. Only `back()` uses this. */
  setCollapsed(collapsed: ReadonlySet<string>): void;
  /** The tree's scroll window, when one is mounted. */
  viewport?: TreeViewport | null | undefined;
  /** Show a symbol read-only in the inspector. Never adds a tree row. */
  openReadOnly(view: SymbolView): void;
  /** Return the inspector to the selected tree row. */
  closeReadOnly(): void;
  /** `GET /symbol`. Rejects with `not_found` for a key nothing owns. */
  loadSymbol(key: string): Promise<SymbolView>;
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

/** How a history entry was being viewed. */
export type NavigationMode = "tree" | "read_only";

/**
 * One restorable viewpoint.
 *
 * `collapsed` and `scrollOffset` are re-captured from the live tree at the
 * moment the reviewer navigates *away* from an entry, not when they arrive, so
 * expansion they performed while sitting on an entry comes back with it.
 */
export interface NavigationEntry {
  /** The symbol in view; `null` when nothing was selected. */
  readonly symbolKey: string | null;
  /** Whether the symbol was a tree row or a read-only reference. */
  readonly mode: NavigationMode;
  /** The read-only payload, present exactly when `mode === "read_only"`. */
  readonly view: SymbolView | null;
  /** The tree's collapsed set at this viewpoint. */
  readonly collapsed: ReadonlySet<string>;
  /** The tree's scroll offset at this viewpoint. */
  readonly scrollOffset: number;
}

/** Why a navigation could not complete. Never rendered as a symbol. */
export interface NavigationError {
  /** The key the reviewer tried to follow. */
  readonly symbolKey: string;
  /** A concrete sentence. Never a placeholder symbol, never a guess. */
  readonly message: string;
  /** `true` when the repository owns no such symbol. */
  readonly notFound: boolean;
}

/** What one {@link TypeNavigationController.navigate} call did. */
export type NavigationOutcome =
  /** The target was projected: revealed and selected in the tree. */
  | { kind: "revealed"; symbolKey: string }
  /** The target was known but not projected: opened read-only. */
  | { kind: "read_only"; symbolKey: string }
  /** No symbol has that key. Nothing was opened, nothing was selected. */
  | { kind: "unknown"; symbolKey: string; message: string }
  /** The lookup failed for some other reason. Same: nothing was opened. */
  | { kind: "failed"; symbolKey: string; message: string }
  /** A newer navigation superseded this one before it resolved. */
  | { kind: "superseded"; symbolKey: string };

/** The navigation history and the operations over it. */
export interface TypeNavigationController {
  /** The viewpoint currently in view; `null` before any navigation. */
  readonly current: NavigationEntry | null;
  /** Whether {@link back} would do anything. */
  readonly canGoBack: boolean;
  /** How many entries the stack holds. */
  readonly depth: number;
  /** Whether a `GET /symbol` is in flight. */
  readonly pending: boolean;
  /** The last failure, until it is dismissed or superseded. */
  readonly error: NavigationError | null;
  /** Follow a resolved type reference. */
  navigate(symbolKey: string): Promise<NavigationOutcome>;
  /** Return to the previous viewpoint, restoring expansion and scroll. */
  back(): void;
  /** Drop the whole stack. Called when the session is replaced. */
  reset(): void;
  /** Clear {@link error} without navigating. */
  dismissError(): void;
}

/**
 * The chain of ancestor keys of `key` that are present in the projection,
 * outermost first.
 *
 * Derived by walking `parent_key`, which `docs/REVIEW-API.md` guarantees is
 * present for every non-root projected node — not by parsing the canonical key,
 * so a name containing an escaped separator cannot forge a chain. The visited
 * set means a malformed cyclic projection produces a short chain rather than
 * hanging the browser.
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

/** The message shown when `GET /symbol` reports the key is unknown. */
export function unknownSymbolMessage(symbolKey: string): string {
  return `No symbol with key ${symbolKey} exists in the current or approved surface.`;
}

/**
 * Drive browser-style type navigation over a {@link NavigationHost}.
 *
 * The stack lives in a ref and is mirrored into state for rendering, because
 * `navigate` and `back` both have to read the current stack and perform host
 * side effects in the same tick; deriving that from a state value would read a
 * render-old stack whenever two navigations land in one batch.
 */
export function useTypeNavigation(
  host: NavigationHost,
): TypeNavigationController {
  const stackRef = useRef<NavigationEntry[]>([]);
  const [stack, setStack] = useState<readonly NavigationEntry[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<NavigationError | null>(null);

  // Monotonic request id. A slow `GET /symbol` that resolves after the reviewer
  // has followed something else must not open the symbol they moved on from.
  const requestRef = useRef(0);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const captureLive = useCallback((): NavigationEntry => {
    const top = stackRef.current[stackRef.current.length - 1];
    const collapsed = new Set(host.getCollapsed());
    const scrollOffset = host.viewport?.getScrollOffset() ?? 0;
    if (top === undefined) {
      return {
        symbolKey: host.selectedKey,
        mode: "tree",
        view: null,
        collapsed,
        scrollOffset,
      };
    }
    return {
      // A tree entry tracks live selection: the reviewer may have moved with
      // the keyboard since arriving, and that is where `back()` should return.
      symbolKey: top.mode === "tree" ? host.selectedKey : top.symbolKey,
      mode: top.mode,
      view: top.view,
      collapsed,
      scrollOffset,
    };
  }, [host]);

  const push = useCallback(
    (departing: NavigationEntry, arriving: NavigationEntry) => {
      const previous = stackRef.current;
      const base =
        previous.length === 0
          ? [departing]
          : [...previous.slice(0, -1), departing];
      const next = [...base, arriving];
      stackRef.current = next;
      setStack(next);
    },
    [],
  );

  const navigate = useCallback(
    async (symbolKey: string): Promise<NavigationOutcome> => {
      const request = (requestRef.current += 1);
      setError(null);

      const departing = captureLive();
      const node = host.nodeByKey.get(symbolKey);

      if (node !== undefined) {
        // Projected: reveal it where it actually lives. Expansion is additive,
        // so nothing the reviewer had opened closes.
        host.expandKeys(ancestorChain(symbolKey, host.nodeByKey));
        host.closeReadOnly();
        host.selectKey(symbolKey);
        host.viewport?.scrollKeyIntoView(symbolKey);
        push(departing, {
          symbolKey,
          mode: "tree",
          view: null,
          collapsed: new Set(host.getCollapsed()),
          scrollOffset: host.viewport?.getScrollOffset() ?? 0,
        });
        return { kind: "revealed", symbolKey };
      }

      setPending(true);
      try {
        const view = await host.loadSymbol(symbolKey);
        if (requestRef.current !== request)
          return { kind: "superseded", symbolKey };

        // `in_projection` is the server's word, but the row has to actually be
        // in the projection this client holds before selection can move to it.
        const projected = view.in_projection && host.nodeByKey.has(view.key);
        if (projected) {
          host.expandKeys(ancestorChain(view.key, host.nodeByKey));
          host.closeReadOnly();
          host.selectKey(view.key);
          host.viewport?.scrollKeyIntoView(view.key);
          push(departing, {
            symbolKey: view.key,
            mode: "tree",
            view: null,
            collapsed: new Set(host.getCollapsed()),
            scrollOffset: host.viewport?.getScrollOffset() ?? 0,
          });
          return { kind: "revealed", symbolKey: view.key };
        }

        // Not projected: read-only in the inspector. The tree is untouched —
        // no row is invented for a symbol the projection does not contain.
        host.openReadOnly(view);
        push(departing, {
          symbolKey: view.key,
          mode: "read_only",
          view,
          collapsed: departing.collapsed,
          scrollOffset: departing.scrollOffset,
        });
        return { kind: "read_only", symbolKey: view.key };
      } catch (cause) {
        if (requestRef.current !== request)
          return { kind: "superseded", symbolKey };
        const notFound = isApiError(cause) && cause.code === "not_found";
        const message = notFound
          ? unknownSymbolMessage(symbolKey)
          : cause instanceof Error && cause.message !== ""
            ? cause.message
            : `Could not open ${symbolKey}.`;
        if (mountedRef.current) setError({ symbolKey, message, notFound });
        return notFound
          ? { kind: "unknown", symbolKey, message }
          : { kind: "failed", symbolKey, message };
      } finally {
        if (requestRef.current === request && mountedRef.current)
          setPending(false);
      }
    },
    [captureLive, host, push],
  );

  const back = useCallback(() => {
    const previous = stackRef.current;
    if (previous.length < 2) return;
    const target = previous[previous.length - 2];
    if (target === undefined) return;

    const next = previous.slice(0, -1);
    stackRef.current = next;
    setStack(next);
    setError(null);
    requestRef.current += 1;

    // Expansion before scroll: restoring the collapsed set changes how tall the
    // tree is, so a scroll offset applied first would be re-clamped by it.
    host.setCollapsed(target.collapsed);
    if (target.mode === "read_only" && target.view !== null) {
      host.openReadOnly(target.view);
    } else {
      host.closeReadOnly();
      if (target.symbolKey !== null) host.selectKey(target.symbolKey);
    }
    host.viewport?.setScrollOffset(target.scrollOffset);
  }, [host]);

  const reset = useCallback(() => {
    stackRef.current = [];
    setStack([]);
    setError(null);
    requestRef.current += 1;
  }, []);

  const dismissError = useCallback(() => setError(null), []);

  return useMemo(
    () => ({
      current: stack.length === 0 ? null : (stack[stack.length - 1] ?? null),
      canGoBack: stack.length > 1,
      depth: stack.length,
      pending,
      error,
      navigate,
      back,
      reset,
      dismissError,
    }),
    [stack, pending, error, navigate, back, reset, dismissError],
  );
}

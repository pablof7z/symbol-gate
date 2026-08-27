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
 * - a target that is a **member** — a parameter, a variant, a field — has no row
 *   of its own, so it becomes a read-only inspector subject on the row that
 *   declares it, and no row is invented for it;
 * - a target neither of those becomes one concrete sentence, and nothing else —
 *   no placeholder symbol, no empty panel pretending to be one.
 *
 * # It resolves locally
 *
 * Every non-member node has a row, and a member carries its own key on its
 * owner's row, so both cases are answerable from the session already in hand.
 * There is no request to make, which means no pending state, no failure that is
 * not simply "no such key", and no response that can arrive after the reviewer
 * has followed something else.
 *
 * Nothing here can decide anything. Following a type reference changes what is
 * on screen and nothing about what is signed.
 */

import { useCallback, useMemo, useState } from "react";

import type { MemberView, TreeNode } from "@/api/types";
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
  /** The target is a member: opened read-only on the row that declares it. */
  | { kind: "read_only"; symbolKey: string }
  /** No symbol has that key. Nothing opened, nothing selected. */
  | { kind: "unknown"; symbolKey: string; message: string };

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
  /**
   * Members by their own canonical key, with the row that declares them.
   *
   * A parameter, a variant and a field have no row of their own, and a resolved
   * type reference can land on one.
   */
  memberByKey?: ReadonlyMap<string, { member: MemberView; owner: TreeNode }>;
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
  /** The last failure, until it is dismissed or superseded. */
  readonly error: NavigationError | null;
  /**
   * The member the current selection names, when it is one, with the row that
   * declares it. `null` whenever the selection is a tree row.
   */
  readonly externalMember: { member: MemberView; owner: TreeNode } | null;
  /**
   * Follow a type reference, recording history.
   *
   * Use this for a type reference activated in a tree row or the inspector.
   */
  navigate(symbolKey: string): NavigationOutcome;
  /**
   * Go to a symbol *without* recording history.
   *
   * Use this for a chosen search result. A search result is where the reviewer
   * asked to be, not a detour they will want to back out of, and pushing one
   * would make `Escape` mean "undo my search" instead of "return from the type
   * I followed".
   */
  reveal(symbolKey: string): NavigationOutcome;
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

/** The message shown when no symbol in the session has that key. */
export function unknownSymbolMessage(symbolKey: string): string {
  return `No symbol with key ${symbolKey} exists in this repository's surface.`;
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
  const memberByKey = options.memberByKey ?? EMPTY_MEMBERS;
  const store = options.store ?? selectionStore;

  const selection = useSelectionState(store);
  const [error, setError] = useState<NavigationError | null>(null);

  const go = useCallback(
    (symbolKey: string, record: boolean): NavigationOutcome => {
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

      if (memberByKey.has(symbolKey)) {
        // A member: part of the declaration that owns it, so it has no row.
        // Read-only in the inspector, and the tree is untouched. No row is
        // invented for it, now or ever.
        place("external", symbolKey);
        return { kind: "read_only", symbolKey };
      }

      const message = unknownSymbolMessage(symbolKey);
      setError({ symbolKey, message, notFound: true });
      return { kind: "unknown", symbolKey, message };
    },
    [memberByKey, nodeByKey, store],
  );

  const navigate = useCallback((symbolKey: string) => go(symbolKey, true), [go]);
  const reveal = useCallback((symbolKey: string) => go(symbolKey, false), [go]);

  const back = useCallback(() => {
    setError(null);
    return store.goBack();
  }, [store]);

  const forward = useCallback(() => {
    setError(null);
    return store.goForward();
  }, [store]);

  const escape = useCallback(() => {
    setError(null);
    return store.escapeTypeNavigation();
  }, [store]);

  const dismissError = useCallback(() => setError(null), []);

  const target = selection.current?.target ?? null;
  const externalMember =
    target !== null && target.kind === "external" ? (memberByKey.get(target.key) ?? null) : null;

  const { current, canGoBack, canGoForward } = selection;

  return useMemo(
    () => ({
      current,
      canGoBack,
      canGoForward,
      error,
      externalMember,
      navigate,
      reveal,
      back,
      forward,
      escape,
      dismissError,
    }),
    [
      current,
      canGoBack,
      canGoForward,
      error,
      externalMember,
      navigate,
      reveal,
      back,
      forward,
      escape,
      dismissError,
    ],
  );
}

const EMPTY_MEMBERS: ReadonlyMap<string, { member: MemberView; owner: TreeNode }> = new Map();

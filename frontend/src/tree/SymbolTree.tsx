/**
 * The symbol tree: a WAI-ARIA tree over the server's deterministic projection.
 *
 * The component is prop-driven rather than store-driven. Every row it renders
 * comes from the `nodes` array it was given, in the order it was given, so the
 * one invariant that matters — the client never invents, reorders, groups,
 * ranks, or hides a symbol — is visible in one file and testable without a
 * store.
 *
 * Two things a row can be, and they are independent. The **cursor** is where
 * the reviewer is: one row, `aria-selected`, driving the inspector. The
 * **selection** is the set of declarations they intend to sign next: many rows,
 * each a checkbox, unaffected by moving the cursor. Only the second one ends up
 * in a signature.
 */

import type {
  FocusEvent as ReactFocusEvent,
  KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";

import { cn } from "@/lib/utils";

import { elideHiddenRows } from "./rowVisibility";
import { HIDDEN_WORK_GLYPH } from "./rowFormat";
import {
  ancestorsOf,
  buildIndex,
  descendantsOf,
  flattenVisible,
  reconcileCollapsed,
  rowIndexByKey,
  unsignedSubtrees,
} from "./rowModel";
import type { TreeIndex, TreeRow } from "./rowModel";
import { SymbolRow } from "./SymbolRow";
import type { ReviewPolicyState, SymbolKind, TreeNode } from "./types";
import { ROW_HEIGHT, useVirtualRows } from "./useVirtualRows";

export interface SymbolTreeProps {
  /** The server projection, in deterministic pre-order. Never re-sorted. */
  nodes: readonly TreeNode[];
  /**
   * The keys of the declarations the reviewer intends to sign next.
   *
   * Owned by the caller — the session store holds it, because it outlives this
   * component and is what `POST /sign` is built from.
   */
  selected?: ReadonlySet<string>;
  /** Called with the key whose membership of {@link selected} was toggled. */
  onToggleSelected?: ((key: string) => void) | undefined;
  /**
   * The cursor's symbol key. Omit to let the tree own the cursor; pass `string
   * | null` to control it. A controlled key outside the visible rows reveals
   * its ancestors; a key outside the projection entirely is left to the
   * inspector.
   */
  cursorKey?: string | null;
  /** Called whenever the cursor moves, including when it follows focus. */
  onCursorKey?: ((key: string) => void) | undefined;
  /** Collapsed keys. Omit to let the tree own expansion. */
  collapsed?: ReadonlySet<string>;
  /** Called with the key whose expansion the reviewer toggled. */
  onToggleCollapsed?: ((key: string) => void) | undefined;
  /** Called with the resolved key behind an activated type reference. */
  onNavigateToType?: ((symbolKey: string) => void) | undefined;
  /**
   * Kinds to show. `null` or omitted shows every kind — the default. An
   * unchecked kind's rows are elided and their children lifted to the nearest
   * visible ancestor (`rowVisibility.ts`); it never turns a kind into a
   * grouping node, and never hides the cursor's row or its ancestors (see the
   * `exempt` computation below).
   */
  kindFilter?: ReadonlySet<SymbolKind> | null;
  /**
   * The review policy in force, from `session.policy.review`.
   *
   * A symbol this policy excludes has no declaration to sign, so a row for it
   * is a line the reviewer can only skip past. Its children lift to the nearest
   * ancestor that still has a row, exactly as an unchecked kind's do. It stays
   * in `nodes`, so search and type navigation still reach it and the inspector
   * still describes it in full.
   *
   * `null` or omitted means the session did not state the policy, and then no
   * row is elided for it. Deliberately not defaulted to the core's own
   * defaults: guessing the rule would hide rows a repository still reviews.
   */
  reviewPolicy?: ReviewPolicyState | null;
  /** Accessible name of the tree. */
  label?: string;
  className?: string;
  rowHeight?: number;
  overscan?: number;
}

/** One shared empty set, so "nothing is exempt" is stable for `useMemo`. */
const NO_KEYS: ReadonlySet<string> = new Set<string>();

interface ExpansionState {
  collapsed: ReadonlySet<string>;
  /** The index the set was reconciled against; identity is the change signal. */
  forIndex: TreeIndex | null;
}

/** Nearest preceding row at a shallower level, or -1 for a root. */
function parentRowIndex(rows: readonly TreeRow[], at: number): number {
  const row = rows[at];
  if (!row) return -1;
  for (let i = at - 1; i >= 0; i -= 1) {
    const candidate = rows[i];
    if (candidate && candidate.level < row.level) return i;
  }
  return -1;
}

export function SymbolTree({
  nodes,
  selected: selectedProp,
  onToggleSelected,
  cursorKey,
  onCursorKey,
  collapsed: collapsedProp,
  onToggleCollapsed,
  onNavigateToType,
  kindFilter,
  reviewPolicy,
  label = "Symbol review surface",
  className,
  rowHeight = ROW_HEIGHT,
  overscan = 6,
}: SymbolTreeProps) {
  const treeId = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const shouldFocusRef = useRef(false);

  const index = useMemo(() => buildIndex(nodes), [nodes]);
  const selected = selectedProp ?? NO_KEYS;

  // --- expansion ---------------------------------------------------------

  const controlledExpansion = collapsedProp !== undefined;
  const [expansion, setExpansion] = useState<ExpansionState>({
    collapsed: new Set<string>(),
    forIndex: null,
  });

  // Reconciling during render rather than in an effect keeps a new projection
  // from flashing fully expanded before defaults apply. React re-runs this
  // render immediately; the guard is on `index` identity, so selecting a
  // declaration never re-derives expansion.
  let ownCollapsed = expansion.collapsed;
  if (!controlledExpansion && expansion.forIndex !== index) {
    const known = new Set(
      expansion.forIndex ? expansion.forIndex.byKey.keys() : [],
    );
    ownCollapsed = reconcileCollapsed(expansion.collapsed, known, index);
    setExpansion({ collapsed: ownCollapsed, forIndex: index });
  }
  const collapsed = collapsedProp ?? ownCollapsed;

  const toggle = useCallback(
    (key: string) => {
      if (controlledExpansion) {
        onToggleCollapsed?.(key);
        return;
      }
      setExpansion((prev) => {
        const next = new Set(prev.collapsed);
        if (next.has(key)) next.delete(key);
        else next.add(key);
        return { collapsed: next, forIndex: prev.forIndex };
      });
    },
    [controlledExpansion, onToggleCollapsed],
  );

  /**
   * Expand a node and every collapsed descendant beneath it, in one action —
   * the recursive "expand all beneath this node" granularity, scoped to
   * exactly this subtree and never touching a branch outside it.
   *
   * In controlled mode this preserves the existing single-key
   * `onToggleCollapsed?: (key: string) => void` contract exactly rather than
   * extending it: `onToggleCollapsed` is a toggle (mirrored by the
   * uncontrolled branch of {@link toggle} above), so calling it once for every
   * key in `[key, ...descendants]` that is *currently* collapsed flips each of
   * those, and only those, from collapsed to expanded — the same outcome the
   * uncontrolled branch below computes directly. Nothing outside the
   * documented contract is required of a caller that already implements
   * single-key toggling.
   */
  const expandAllBeneath = useCallback(
    (key: string) => {
      const subtree = [key, ...descendantsOf(index, key)];
      if (controlledExpansion) {
        for (const k of subtree) {
          if (collapsed.has(k)) onToggleCollapsed?.(k);
        }
        return;
      }
      setExpansion((prev) => {
        const next = new Set(prev.collapsed);
        for (const k of subtree) next.delete(k);
        return { collapsed: next, forIndex: prev.forIndex };
      });
    },
    [controlledExpansion, collapsed, index, onToggleCollapsed],
  );

  // --- the cursor ----------------------------------------------------------

  // Resolved before `rows` because the kind filter below must never hide the
  // cursor's row: a cursor placed via search, J/K, or type-navigation is exempt
  // from the filter.
  const controlledCursor = cursorKey !== undefined;
  const [ownCursor, setOwnCursor] = useState<string | null>(null);
  const cursor = controlledCursor ? cursorKey : ownCursor;

  // --- rows --------------------------------------------------------------

  // The cursor's row is exempt from the kind filter, and its ancestors come
  // with it so it keeps its real place. Nothing is exempt while the cursor
  // already passes the filter — which is also what keeps the elision below
  // from rebuilding on every arrow key.
  const exempt = useMemo(() => {
    if (kindFilter === undefined || kindFilter === null) return NO_KEYS;
    if (cursor === null || cursor === undefined) return NO_KEYS;
    const node = index.byKey.get(cursor);
    if (node === undefined || kindFilter.has(node.kind)) return NO_KEYS;
    return new Set([cursor, ...ancestorsOf(index, cursor)]);
  }, [index, kindFilter, cursor]);

  // The hierarchy the reviewer perceives: the rows an unchecked kind or the
  // review policy took away are gone, and their children hang off the nearest
  // ancestor that still renders. Every row fact below — depth, position,
  // sibling count, expandability — is read from this tree, so what ARIA says
  // and what the eye sees are the same hierarchy. When neither rule removes
  // anything it is `index` itself, by reference.
  const rules = useMemo(
    () => ({ kinds: kindFilter ?? null, review: reviewPolicy ?? null, exempt }),
    [kindFilter, reviewPolicy, exempt],
  );
  const view = useMemo(() => elideHiddenRows(index, rules), [index, rules]);
  const rows = useMemo(
    () => flattenVisible(view.index, collapsed),
    [view, collapsed],
  );
  const rowIndex = useMemo(() => rowIndexByKey(rows), [rows]);
  // The keys that actually render, so `hiddenWork` below can tell a child that
  // is merely collapsed from one that is on screen.
  const renderedKeys = useMemo(
    () => new Set(rows.map((row) => row.node.key)),
    [rows],
  );
  const carries = useMemo(() => unsignedSubtrees(index), [index]);
  // Unsigned declarations on rows the rules took away. A row that is not there
  // cannot be acted on, so the nearest ancestor that still renders says so
  // with the same marker a collapsed branch uses. `unhosted` is the residue:
  // work that lifted past every visible ancestor, leaving no row able to carry
  // the marker — the tree reports that itself, below. Only the kind filter can
  // put anything here: a reviewable row keeps its row whatever the policy rule
  // concludes, so a policy-elided one never has work to report.
  const elidedWork = useMemo(() => {
    const hosts = new Set<string>();
    let unhosted = false;
    for (const [key, host] of view.hostOf) {
      const node = index.byKey.get(key);
      if (node === undefined || !node.reviewable || node.signed) continue;
      if (host === null) unhosted = true;
      else hosts.add(host);
    }
    return { hosts, unhosted };
  }, [view, index]);

  // --- focus ---------------------------------------------------------------

  // Focus follows the cursor by derivation rather than by an effect that copies
  // one into the other. A cursor placed anywhere — a click, an arrow key,
  // search, J/K, an activated type link — lands the tree on that row, and
  // `ownFocusIndex` only matters while the cursor's symbol is not a visible row.
  const [ownFocusIndex, setFocusIndex] = useState(0);
  const cursorRowIndex = cursor === null ? undefined : rowIndex.get(cursor);
  const focusIndex =
    rows.length === 0
      ? 0
      : Math.max(0, Math.min(cursorRowIndex ?? ownFocusIndex, rows.length - 1));

  const virtual = useVirtualRows({
    count: rows.length,
    containerRef,
    focusIndex,
    overscan,
    rowHeight,
  });

  // A symbol the cursor was moved to elsewhere may sit inside a branch the
  // reviewer closed. Revealing it is presentation only: it signs nothing and
  // selects nothing.
  const [revealedFor, setRevealedFor] = useState<string | null>(null);
  if (
    cursor !== null &&
    cursor !== undefined &&
    cursor !== revealedFor &&
    cursorRowIndex === undefined &&
    index.byKey.has(cursor)
  ) {
    setRevealedFor(cursor);
    if (!controlledExpansion) {
      const hidden = ancestorsOf(index, cursor).filter((k) => collapsed.has(k));
      if (hidden.length > 0) {
        setExpansion((prev) => {
          const next = new Set(prev.collapsed);
          for (const k of hidden) next.delete(k);
          return { collapsed: next, forIndex: prev.forIndex };
        });
      }
    }
  }
  // With expansion controlled, revealing is the owner's decision to make; the
  // tree asks for it rather than diverging from the set it was handed.
  useEffect(() => {
    if (!controlledExpansion || cursor === null || cursor === undefined) return;
    if (rowIndex.has(cursor) || !index.byKey.has(cursor)) return;
    for (const key of ancestorsOf(index, cursor)) {
      if (collapsed.has(key)) onToggleCollapsed?.(key);
    }
  }, [controlledExpansion, cursor, rowIndex, index, collapsed, onToggleCollapsed]);

  const placeCursor = useCallback(
    (key: string) => {
      if (!controlledCursor) setOwnCursor(key);
      onCursorKey?.(key);
    },
    [controlledCursor, onCursorKey],
  );

  /**
   * Move tree focus, and with it the cursor.
   *
   * `cursor: false` is for returning focus to a row the reviewer never left,
   * such as pressing Escape inside a type link.
   */
  const moveFocusTo = useCallback(
    (next: number, options?: { cursor?: boolean }) => {
      if (rows.length === 0) return;
      const clamped = Math.max(0, Math.min(next, rows.length - 1));
      const row = rows[clamped];
      if (!row) return;
      shouldFocusRef.current = true;
      setFocusIndex(clamped);
      if (options?.cursor !== false) placeCursor(row.node.key);
    },
    [rows, placeCursor],
  );

  // Runs after every commit so a focus move that needed the window to shift
  // lands once the target row is actually mounted.
  useEffect(() => {
    if (!shouldFocusRef.current) return;
    const element = containerRef.current?.querySelector<HTMLElement>(
      `[data-index="${focusIndex}"]`,
    );
    if (element) {
      shouldFocusRef.current = false;
      element.focus();
    }
  });

  const handleCursorRow = useCallback(
    (at: number) => moveFocusTo(at),
    [moveFocusTo],
  );

  const handleToggleSelected = useCallback(
    (key: string) => {
      onToggleSelected?.(key);
    },
    [onToggleSelected],
  );

  const handleNavigateToType = useCallback(
    (symbolKey: string) => {
      // Focus is inside a link that may unmount when the target row replaces
      // it; asking for the row to take focus keeps the reviewer on the tree.
      shouldFocusRef.current = true;
      const at = rowIndex.get(symbolKey);
      // A projected target moves the tree. One that is projected but hidden
      // takes the cursor here and is revealed by derivation. One outside the
      // projection entirely is the inspector's read-only view, never an
      // invented row.
      if (at !== undefined) moveFocusTo(at);
      else if (index.byKey.has(symbolKey)) placeCursor(symbolKey);
      onNavigateToType?.(symbolKey);
    },
    [rowIndex, index, moveFocusTo, placeCursor, onNavigateToType],
  );

  const handleEscapeFromLink = useCallback(
    (at: number) => {
      // The row is mounted — the link that raised this is inside it — and it is
      // usually already the focused row, so there may be no re-render to hang a
      // focus effect on. Hand focus back directly.
      containerRef.current
        ?.querySelector<HTMLElement>(`[data-index="${at}"]`)
        ?.focus();
      moveFocusTo(at, { cursor: false });
    },
    [moveFocusTo],
  );

  const onKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLDivElement>) => {
      const target = event.target as HTMLElement | null;
      // Only the row itself drives tree navigation. A type link inside the row
      // keeps its own arrow keys, so ArrowLeft never collapses a branch out
      // from under a reviewer who is tabbing through types.
      if (!target || target.getAttribute("role") !== "treeitem") return;
      const row = rows[focusIndex];
      if (!row) return;

      switch (event.key) {
        case "ArrowDown":
          event.preventDefault();
          moveFocusTo(focusIndex + 1);
          return;
        case "ArrowUp":
          event.preventDefault();
          moveFocusTo(focusIndex - 1);
          return;
        case "Home":
          event.preventDefault();
          moveFocusTo(0);
          return;
        case "End":
          event.preventDefault();
          moveFocusTo(rows.length - 1);
          return;
        case "ArrowRight":
          event.preventDefault();
          if (row.expandable && !row.expanded) toggle(row.node.key);
          else if (row.expandable) moveFocusTo(focusIndex + 1);
          return;
        case "ArrowLeft": {
          event.preventDefault();
          if (row.expandable && row.expanded) {
            toggle(row.node.key);
            return;
          }
          const parent = parentRowIndex(rows, focusIndex);
          if (parent >= 0) moveFocusTo(parent);
          return;
        }
        case "Enter":
          event.preventDefault();
          if (row.expandable) toggle(row.node.key);
          else placeCursor(row.node.key);
          return;
        case " ":
          // The checkbox key, on the row's own checkbox. A reviewable row is
          // always selectable this way, expandable or not — choosing what to
          // sign is the action the tree exists for, and it must not be
          // shadowed by expansion.
          event.preventDefault();
          if (row.node.reviewable) onToggleSelected?.(row.node.key);
          else if (row.expandable) toggle(row.node.key);
          return;
        case "*":
          // The conventional tree-view "expand all beneath this row" key
          // (VS Code, Finder use the equivalent Option/Alt-click). Scoped to
          // the focused row's own subtree, same as the Alt-click on its
          // disclosure triangle.
          event.preventDefault();
          if (row.expandable) expandAllBeneath(row.node.key);
          return;
        default:
          return;
      }
    },
    [
      rows,
      focusIndex,
      moveFocusTo,
      toggle,
      placeCursor,
      onToggleSelected,
      expandAllBeneath,
    ],
  );

  // Tab or a click can land on a row the tree does not think is focused.
  const onFocusCapture = useCallback(
    (event: ReactFocusEvent<HTMLDivElement>) => {
      const target = event.target as HTMLElement | null;
      if (!target || target.getAttribute("role") !== "treeitem") return;
      const at = Number(target.dataset.index);
      if (Number.isInteger(at)) setFocusIndex(at);
    },
    [],
  );

  const slice = rows.slice(virtual.startIndex, virtual.endIndex);

  return (
    <div className={cn("flex h-full flex-col", className)}>
      {/* An unsigned declaration the filter lifted past every visible ancestor
          has no row left to carry the `hiddenWork` marker, and a review surface
          may not let work disappear because of a presentation choice. It is
          stated here, above the rows and outside the `tree` role, rather than
          as an invented row or a persistent count — it exists only while a
          filter is actually hiding work, and says nothing about how much. */}
      {elidedWork.unhosted ? (
        <p
          role="status"
          className="flex flex-none items-center gap-1.5 border-b border-border px-2 py-1 text-sg-secondary"
        >
          <span aria-hidden="true" className="sg-marker text-sg-muted">
            {HIDDEN_WORK_GLYPH}
          </span>
          The kind filter is hiding unsigned declarations.
        </p>
      ) : null}
      <div
        ref={containerRef}
        className="min-h-0 flex-1 overflow-auto"
        onKeyDown={onKeyDown}
        onFocusCapture={onFocusCapture}
      >
        {/* The spacer carries the height of every row so the scrollbar
            describes the whole set; the tree element holds only treeitems, so
            nothing unexpected sits inside the `tree` role. */}
        <div style={{ height: virtual.totalHeight }} className="relative">
          <div
            role="tree"
            aria-label={label}
            className="absolute inset-x-0 top-0"
            style={{ transform: `translateY(${virtual.offsetY}px)` }}
          >
            {slice.map((row, at) => {
              const position = virtual.startIndex + at;
              const children = view.index.childrenOf.get(row.node.key);
              // Only a *hidden* descendant needs announcing; a node's own
              // state is already on its own row. "Hidden" covers both ways work
              // can fail to reach a row: the branch beneath this one is
              // collapsed, or the kind filter elided an unsigned row and this is
              // the nearest row left to say so.
              const hiddenWork =
                elidedWork.hosts.has(row.node.key) ||
                (children?.some(
                  (child) => !renderedKeys.has(child.key) && carries.has(child.key),
                ) ??
                  false);
              return (
                <SymbolRow
                  key={row.node.key}
                  row={row}
                  index={position}
                  rowId={`${treeId}-r${position}`}
                  cursor={cursor === row.node.key}
                  selected={selected.has(row.node.key)}
                  tabbable={position === focusIndex}
                  hiddenWork={hiddenWork}
                  rowHeight={rowHeight}
                  onCursor={handleCursorRow}
                  onToggleSelected={handleToggleSelected}
                  onToggle={toggle}
                  onExpandAll={expandAllBeneath}
                  onNavigateToType={handleNavigateToType}
                  onEscapeFromLink={handleEscapeFromLink}
                />
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}

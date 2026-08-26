/**
 * The symbol tree: a WAI-ARIA tree over the server's deterministic projection.
 *
 * The component is prop-driven rather than store-driven. Every row it renders
 * comes from the `nodes` array it was given, in the order it was given, so the
 * one invariant that matters — the client never invents, reorders, groups,
 * ranks, or hides a symbol — is visible in one file and testable without a
 * store.
 */

import type {
  FocusEvent as ReactFocusEvent,
  KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";

import { cn } from "@/lib/utils";

import { formatRow } from "./rowFormat";
import type { RowContent } from "./rowFormat";
import {
  ancestorsOf,
  buildIndex,
  flattenVisible,
  indexItems,
  reconcileCollapsed,
  rowIndexByKey,
  unresolvedSubtrees,
} from "./rowModel";
import type { TreeIndex, TreeRow } from "./rowModel";
import { SymbolRow } from "./SymbolRow";
import type { ReviewItemView, TreeNode } from "./types";
import { ROW_HEIGHT, useVirtualRows } from "./useVirtualRows";

export interface SymbolTreeProps {
  /** The server projection, in deterministic pre-order. Never re-sorted. */
  nodes: readonly TreeNode[];
  /** Every current review item. The join is `TreeNode.item_id`. */
  items: readonly ReviewItemView[];
  /**
   * Selected symbol key. Omit to let the tree own selection; pass `string |
   * null` to control it. A controlled key outside the visible rows reveals its
   * ancestors; a key outside the projection entirely is left to the inspector.
   */
  selectedKey?: string | null;
  /** Called whenever selection moves, including selection following focus. */
  onSelectKey?: ((key: string) => void) | undefined;
  /** Collapsed keys. Omit to let the tree own expansion. */
  collapsed?: ReadonlySet<string>;
  /** Called with the key whose expansion the reviewer toggled. */
  onToggleCollapsed?: ((key: string) => void) | undefined;
  /** Called with the resolved key behind an activated type reference. */
  onNavigateToType?: ((symbolKey: string) => void) | undefined;
  /** Accessible name of the tree. */
  label?: string;
  className?: string;
  rowHeight?: number;
  overscan?: number;
}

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
  items,
  selectedKey,
  onSelectKey,
  collapsed: collapsedProp,
  onToggleCollapsed,
  onNavigateToType,
  label = "Symbol review surface",
  className,
  rowHeight = ROW_HEIGHT,
  overscan = 6,
}: SymbolTreeProps) {
  const treeId = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const shouldFocusRef = useRef(false);

  const index = useMemo(() => buildIndex(nodes), [nodes]);
  const itemsById = useMemo(() => indexItems(items), [items]);

  // --- expansion ---------------------------------------------------------

  const controlledExpansion = collapsedProp !== undefined;
  const [expansion, setExpansion] = useState<ExpansionState>({
    collapsed: new Set<string>(),
    forIndex: null,
  });

  // Reconciling during render rather than in an effect keeps a new projection
  // from flashing fully expanded before defaults apply. React re-runs this
  // render immediately; the guard is on `index` identity, so a decision change
  // never re-derives expansion.
  let ownCollapsed = expansion.collapsed;
  if (!controlledExpansion && expansion.forIndex !== index) {
    const known = new Set(
      expansion.forIndex ? expansion.forIndex.byKey.keys() : [],
    );
    ownCollapsed = reconcileCollapsed(expansion.collapsed, known, index, itemsById);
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

  const reveal = useCallback(
    (key: string) => {
      const hidden = ancestorsOf(index, key).filter((k) => collapsed.has(k));
      if (hidden.length === 0) return;
      if (controlledExpansion) {
        for (const k of hidden) onToggleCollapsed?.(k);
        return;
      }
      setExpansion((prev) => {
        const next = new Set(prev.collapsed);
        for (const k of hidden) next.delete(k);
        return { collapsed: next, forIndex: prev.forIndex };
      });
    },
    [index, collapsed, controlledExpansion, onToggleCollapsed],
  );

  // --- rows --------------------------------------------------------------

  const rows = useMemo(
    () => flattenVisible(index, collapsed),
    [index, collapsed],
  );
  const rowIndex = useMemo(() => rowIndexByKey(rows), [rows]);
  const carries = useMemo(
    () => unresolvedSubtrees(index, itemsById),
    [index, itemsById],
  );

  // Per-node content cache. Approving one item changes one item object, so
  // exactly one row's content is rebuilt and exactly one memoized row repaints.
  const contentCache = useRef(
    new Map<
      string,
      { node: TreeNode; item: ReviewItemView | undefined; content: RowContent }
    >(),
  );
  const contentOf = useCallback(
    (node: TreeNode): RowContent => {
      const item = node.item_id !== null ? itemsById.get(node.item_id) : undefined;
      const hit = contentCache.current.get(node.key);
      if (hit && hit.node === node && hit.item === item) return hit.content;
      const content = formatRow(node, item);
      contentCache.current.set(node.key, { node, item, content });
      return content;
    },
    [itemsById],
  );
  useEffect(() => {
    for (const key of contentCache.current.keys()) {
      if (!index.byKey.has(key)) contentCache.current.delete(key);
    }
  }, [index]);

  // --- selection and focus -----------------------------------------------

  const controlledSelection = selectedKey !== undefined;
  const [ownSelected, setOwnSelected] = useState<string | null>(null);
  const selected = controlledSelection ? selectedKey : ownSelected;

  const [rawFocusIndex, setFocusIndex] = useState(0);
  const focusIndex =
    rows.length === 0 ? 0 : Math.max(0, Math.min(rawFocusIndex, rows.length - 1));

  const virtual = useVirtualRows({
    count: rows.length,
    containerRef,
    overscan,
    rowHeight,
  });
  const { scrollToIndex } = virtual;

  const select = useCallback(
    (key: string) => {
      if (!controlledSelection) setOwnSelected(key);
      onSelectKey?.(key);
    },
    [controlledSelection, onSelectKey],
  );

  /**
   * Move tree focus.
   *
   * Scrolling happens in the same update as the focus change on purpose: the
   * rendered window is derived from scroll position, so a focus move that did
   * not also move the scroll position would target a row that is not mounted.
   */
  const moveFocusTo = useCallback(
    (next: number, options?: { select?: boolean }) => {
      if (rows.length === 0) return;
      const clamped = Math.max(0, Math.min(next, rows.length - 1));
      const row = rows[clamped];
      if (!row) return;
      shouldFocusRef.current = true;
      setFocusIndex(clamped);
      scrollToIndex(clamped);
      if (options?.select !== false) select(row.node.key);
    },
    [rows, scrollToIndex, select],
  );

  // A selection made elsewhere — search, J/K, type navigation — moves the tree
  // to that symbol, revealing it if a collapsed ancestor is in the way.
  useEffect(() => {
    if (selected === null || selected === undefined) return;
    const at = rowIndex.get(selected);
    if (at === undefined) {
      // Not visible. Reveal it if it is in the projection at all; a symbol
      // outside the projection is the inspector's read-only view, not a row.
      if (index.byKey.has(selected)) reveal(selected);
      return;
    }
    setFocusIndex((current) => {
      if (current === at) return current;
      scrollToIndex(at);
      return at;
    });
  }, [selected, rowIndex, index, reveal, scrollToIndex]);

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

  const handleSelectRow = useCallback(
    (at: number) => moveFocusTo(at),
    [moveFocusTo],
  );

  const handleNavigateToType = useCallback(
    (symbolKey: string) => {
      // Focus is inside a link that may unmount when the target row replaces
      // it; asking for the row to take focus keeps the reviewer on the tree.
      shouldFocusRef.current = true;
      const at = rowIndex.get(symbolKey);
      if (at !== undefined) moveFocusTo(at);
      else if (index.byKey.has(symbolKey)) reveal(symbolKey);
      onNavigateToType?.(symbolKey);
    },
    [rowIndex, index, moveFocusTo, reveal, onNavigateToType],
  );

  const handleEscapeFromLink = useCallback(
    (at: number) => moveFocusTo(at, { select: false }),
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
        case " ":
          event.preventDefault();
          if (row.expandable) toggle(row.node.key);
          else select(row.node.key);
          return;
        default:
          return;
      }
    },
    [rows, focusIndex, moveFocusTo, toggle, select],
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
    <div
      ref={containerRef}
      className={cn("h-full overflow-auto", className)}
      onKeyDown={onKeyDown}
      onFocusCapture={onFocusCapture}
    >
      {/* The spacer carries the height of every row so the scrollbar describes
          the whole set; the tree element holds only treeitems, so nothing
          unexpected sits inside the `tree` role. */}
      <div style={{ height: virtual.totalHeight }} className="relative">
        <div
          role="tree"
          aria-label={label}
          className="absolute inset-x-0 top-0"
          style={{ transform: `translateY(${virtual.offsetY}px)` }}
        >
          {slice.map((row, at) => {
            const position = virtual.startIndex + at;
            const children = index.childrenOf.get(row.node.key);
            const hiddenWork =
              row.expandable &&
              !row.expanded &&
              (children?.some((child) => carries.has(child.key)) ?? false);
            return (
              <SymbolRow
                key={row.node.key}
                row={row}
                content={contentOf(row.node)}
                index={position}
                rowId={`${treeId}-r${position}`}
                selected={selected === row.node.key}
                tabbable={position === focusIndex}
                hiddenWork={hiddenWork}
                rowHeight={rowHeight}
                onSelect={handleSelectRow}
                onToggle={toggle}
                onNavigateToType={handleNavigateToType}
                onEscapeFromLink={handleEscapeFromLink}
              />
            );
          })}
        </div>
      </div>
    </div>
  );
}

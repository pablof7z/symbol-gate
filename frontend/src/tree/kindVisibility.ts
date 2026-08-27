/**
 * Kind-based visibility filter over the tree's existing hierarchy.
 *
 * Unchecking a kind is a statement about what the reviewer wants to *look at*,
 * not about what exists. So a hidden kind's rows are **elided**, not pruned:
 * the row itself disappears and its children are lifted to the nearest ancestor
 * that is still visible. Hiding `module` in
 *
 *     A / A.b / A.b.1 / A.b.2 / A.c.1 / A.c.2
 *
 * leaves `A` with four children — `1, 2, 1, 2` — in document order, not merged,
 * not sorted, not deduplicated. A node whose whole ancestor chain is hidden
 * lifts to the top level and becomes a root.
 *
 * This never invents a grouping or section node: every key in the elided tree
 * is a real key the server sent, and a kind's checkbox exists only when the
 * session actually contains a row of that kind ({@link kindsPresent}).
 *
 * `null` is the default filter and means "no filter, show everything." It is
 * also the cheap path: {@link elideByKindFilter} hands back the very index it
 * was given, without walking the tree.
 */

import { SYMBOL_KINDS } from "@/api/types";
import type { SymbolKind } from "@/api/types";

import type { TreeIndex } from "./rowModel";
import type { TreeNode } from "./types";

/** Shared empties, so the no-filter path allocates nothing and stays memoizable. */
const NO_KEYS: ReadonlySet<string> = new Set<string>();
const NO_HOSTS: ReadonlyMap<string, string | null> = new Map<string, string | null>();

/**
 * Distinct kinds actually present in `nodes`, in {@link SYMBOL_KINDS}
 * declaration order.
 *
 * Used to build the checkbox list: a kind with zero rows in the current
 * session gets no checkbox.
 */
export function kindsPresent(nodes: readonly TreeNode[]): SymbolKind[] {
  const present = new Set<SymbolKind>();
  for (const node of nodes) present.add(node.kind);
  return SYMBOL_KINDS.filter((kind) => present.has(kind));
}

/**
 * The node keys that still have a row of their own under `filter`.
 *
 * A node keeps its row when its own kind is selected — being the ancestor of a
 * match is no longer enough, because the ancestor path survives as *structure*
 * through elision rather than as extra rows. `exempt` keys keep their row
 * whatever their kind; `SymbolTree` uses that for the selected symbol, which is
 * never hidden out from under a reviewer who arrived at it from search, J/K, or
 * a type reference.
 *
 * `filter === null` is the default: every key in `index.byKey` is returned,
 * unchanged, without walking `index.nodes`.
 */
export function visibleByKindFilter(
  index: TreeIndex,
  filter: ReadonlySet<SymbolKind> | null,
  exempt: ReadonlySet<string> = NO_KEYS,
): ReadonlySet<string> {
  if (filter === null) return new Set(index.byKey.keys());

  const visible = new Set<string>();
  for (const node of index.nodes) {
    if (filter.has(node.kind) || exempt.has(node.key)) visible.add(node.key);
  }
  return visible;
}

/** The hierarchy a kind filter leaves behind, and where the removed rows went. */
export interface ElidedTree {
  /**
   * The tree as the reviewer perceives it. Depth, sibling order and sibling
   * count all come from here, so `aria-level`, `aria-posinset` and
   * `aria-setsize` describe the elided hierarchy and not the real one.
   *
   * Identical by reference to the input index when there is no filter.
   */
  index: TreeIndex;
  /**
   * For each key the filter removed: the nearest ancestor that still has a
   * row, or `null` when the row lifted past every ancestor to the top level.
   *
   * A removed row can carry review work the reviewer must still be told about;
   * this is who has to tell them.
   */
  hostOf: ReadonlyMap<string, string | null>;
}

/**
 * Elide every row whose kind is unchecked, reparenting its children.
 *
 * One pre-order walk: each node learns its nearest visible ancestor from its
 * parent's answer, so nothing walks an ancestor chain per row and the whole
 * elision stays O(nodes) — it runs over the 40k-node projection on every
 * filter change.
 *
 * The walk starts from `index.roots`, which `buildIndex` guarantees
 * reaches every node, and carries the same cycle guard, so a malformed
 * hierarchy costs rows their position but never drops them.
 */
export function elideByKindFilter(
  index: TreeIndex,
  filter: ReadonlySet<SymbolKind> | null,
  exempt: ReadonlySet<string> = NO_KEYS,
): ElidedTree {
  if (filter === null) return { index, hostOf: NO_HOSTS };

  const visible = visibleByKindFilter(index, filter, exempt);

  const byKey = new Map<string, TreeNode>();
  const childrenOf = new Map<string, TreeNode[]>();
  const roots: TreeNode[] = [];
  const nodes: TreeNode[] = [];
  const hostOf = new Map<string, string | null>();

  const seen = new Set<string>();
  // Reversed pushes make the stack yield siblings left to right, so `nodes` is
  // the elided tree's pre-order and every child list is in document order.
  const stack: { node: TreeNode; host: string | null }[] = [];
  for (let at = index.roots.length - 1; at >= 0; at -= 1) {
    stack.push({ node: index.roots[at]!, host: null });
  }

  while (stack.length > 0) {
    const { node, host } = stack.pop()!;
    if (seen.has(node.key)) continue;
    seen.add(node.key);

    const shows = visible.has(node.key);
    if (shows) {
      byKey.set(node.key, node);
      nodes.push(node);
      if (host === null) {
        roots.push(node);
      } else {
        const siblings = childrenOf.get(host);
        if (siblings) siblings.push(node);
        else childrenOf.set(host, [node]);
      }
    } else {
      hostOf.set(node.key, host);
    }

    const children = index.childrenOf.get(node.key);
    if (children === undefined || children.length === 0) continue;
    const childHost = shows ? node.key : host;
    for (let at = children.length - 1; at >= 0; at -= 1) {
      stack.push({ node: children[at]!, host: childHost });
    }
  }

  return { index: { byKey, childrenOf, roots, nodes }, hostOf };
}

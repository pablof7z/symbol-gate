/**
 * Kind-based visibility filter over the tree's existing hierarchy.
 *
 * This narrows *which real rows render*; it never invents a grouping or
 * section node. A kind's checkbox exists only when the current session
 * actually contains a row of that kind ({@link kindsPresent}), and a filtered
 * node's real ancestors stay visible for context — they are never replaced by
 * a synthetic "function" or "struct" heading.
 *
 * `null` is the default filter and means "no filter, show everything." It is
 * also the cheap path: {@link visibleByKindFilter} returns every key in the
 * index unchanged rather than walking the tree.
 */

import { SYMBOL_KINDS } from "@/api/types";
import type { SymbolKind } from "@/api/types";

import { ancestorsOf } from "./rowModel";
import type { TreeIndex } from "./rowModel";
import type { TreeNode } from "./types";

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
 * The node keys that should render under `filter`.
 *
 * A node renders when its own kind is selected, or it is a real ancestor —
 * via `parent_key`, through {@link ancestorsOf} — of some node that renders.
 * This keeps the real hierarchy path around a filtered-in row visible for
 * context, without ever inventing a node the server did not send.
 *
 * `filter === null` is the default: every key in `index.byKey` is returned,
 * unchanged, without walking `index.nodes`.
 */
export function visibleByKindFilter(
  index: TreeIndex,
  filter: ReadonlySet<SymbolKind> | null,
): ReadonlySet<string> {
  if (filter === null) return new Set(index.byKey.keys());

  const visible = new Set<string>();
  for (const node of index.nodes) {
    if (!filter.has(node.kind)) continue;
    visible.add(node.key);
    for (const ancestor of ancestorsOf(index, node.key)) visible.add(ancestor);
  }
  return visible;
}

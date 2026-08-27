/**
 * The tree model: hierarchy, expansion, and the visible-row projection.
 *
 * The hierarchy is given, never computed. `nodes` arrives from the server in
 * deterministic pre-order and every parent-child edge is `parent_key`. A key is
 * an opaque identity: the server reattaches a child to its nearest surviving
 * ancestor when an intermediate symbol is filtered out, so a child's key is not
 * always a prefix of its parent's and must never be parsed.
 */

import type { ReviewItemView, TreeNode } from "./types";

const NO_CHILDREN: readonly TreeNode[] = [];

/** The hierarchy derived from one `nodes` array. */
export interface TreeIndex {
  /** Every node by key, in the order the server sent them. */
  byKey: ReadonlyMap<string, TreeNode>;
  /** Direct children per key, each list in server order. */
  childrenOf: ReadonlyMap<string, readonly TreeNode[]>;
  /** Nodes with no parent present in `nodes`, in server order. */
  roots: readonly TreeNode[];
  /** Every node, in server pre-order. */
  nodes: readonly TreeNode[];
}

/** One visible row, carrying the ARIA facts that describe its place. */
export interface TreeRow {
  node: TreeNode;
  /** 1-based `aria-level`. */
  level: number;
  /** 1-based `aria-posinset` among the node's full sibling set. */
  posInSet: number;
  /** `aria-setsize`: the full sibling count, never the rendered count. */
  setSize: number;
  /** Whether the node has at least one child in this projection. */
  expandable: boolean;
  /** Whether those children are currently shown. */
  expanded: boolean;
}

/**
 * Build the hierarchy from `parent_key`.
 *
 * A node whose `parent_key` is null, or names a key not present in `nodes`, is a
 * root. Any node not reachable from a root — only possible if the server sent a
 * cycle — is appended as a root rather than dropped, because a row the server
 * sent must never disappear from the reviewer's tree.
 */
export function buildIndex(nodes: readonly TreeNode[]): TreeIndex {
  const byKey = new Map<string, TreeNode>();
  for (const node of nodes) byKey.set(node.key, node);

  const childrenOf = new Map<string, TreeNode[]>();
  const roots: TreeNode[] = [];
  for (const node of nodes) {
    const parentKey = node.parent_key;
    if (parentKey !== null && parentKey !== node.key && byKey.has(parentKey)) {
      const siblings = childrenOf.get(parentKey);
      if (siblings) siblings.push(node);
      else childrenOf.set(parentKey, [node]);
    } else {
      roots.push(node);
    }
  }

  const index: TreeIndex = { byKey, childrenOf, roots, nodes };
  const orphans = unreachable(index);
  if (orphans.length === 0) return index;
  return { byKey, childrenOf, roots: [...roots, ...orphans], nodes };
}

/** Nodes a full walk from the roots never reaches. Empty for well-formed input. */
function unreachable(index: TreeIndex): TreeNode[] {
  const seen = new Set<string>();
  walk(index, index.roots, (node) => {
    seen.add(node.key);
    return true;
  });
  return index.nodes.filter((node) => !seen.has(node.key));
}

/**
 * Iterative pre-order walk. `descend` decides whether to enter a node's
 * children; it is the one place expansion and full traversal differ.
 */
function walk(
  index: TreeIndex,
  roots: readonly TreeNode[],
  visit: (node: TreeNode, level: number, posInSet: number, setSize: number) => boolean,
): void {
  const guard = new Set<string>();
  const stack: { siblings: readonly TreeNode[]; at: number; level: number }[] = [
    { siblings: roots, at: 0, level: 1 },
  ];
  while (stack.length > 0) {
    const frame = stack[stack.length - 1]!;
    if (frame.at >= frame.siblings.length) {
      stack.pop();
      continue;
    }
    const node = frame.siblings[frame.at]!;
    frame.at += 1;
    if (guard.has(node.key)) continue;
    guard.add(node.key);
    const descend = visit(node, frame.level, frame.at, frame.siblings.length);
    if (descend) {
      const children = index.childrenOf.get(node.key) ?? NO_CHILDREN;
      if (children.length > 0) {
        stack.push({ siblings: children, at: 0, level: frame.level + 1 });
      }
    }
  }
}

/**
 * The visible rows, in tree order.
 *
 * `collapsed` holds keys whose children are hidden. Hiding is presentation
 * only: every node stays in `index`, and every review item stays in the
 * session's required-decision set.
 */
export function flattenVisible(
  index: TreeIndex,
  collapsed: ReadonlySet<string>,
): TreeRow[] {
  const rows: TreeRow[] = [];
  walk(index, index.roots, (node, level, posInSet, setSize) => {
    const children = index.childrenOf.get(node.key) ?? NO_CHILDREN;
    const expandable = children.length > 0;
    const expanded = expandable && !collapsed.has(node.key);
    rows.push({ node, level, posInSet, setSize, expandable, expanded });
    return expanded;
  });
  return rows;
}

/** Every node as a row, ignoring expansion. Used to prove nothing is dropped. */
export function flattenAll(index: TreeIndex): TreeRow[] {
  return flattenVisible(index, new Set<string>());
}

/** Row position by key, for moving focus to a symbol chosen elsewhere. */
export function rowIndexByKey(rows: readonly TreeRow[]): Map<string, number> {
  const map = new Map<string, number>();
  rows.forEach((row, at) => map.set(row.node.key, at));
  return map;
}

/** A node's ancestors, nearest parent first. */
export function ancestorsOf(index: TreeIndex, key: string): string[] {
  const chain: string[] = [];
  const seen = new Set<string>([key]);
  let current = index.byKey.get(key)?.parent_key ?? null;
  while (current !== null && !seen.has(current)) {
    seen.add(current);
    chain.push(current);
    current = index.byKey.get(current)?.parent_key ?? null;
  }
  return chain;
}

/**
 * Every descendant of a node, key only, in pre-order. Symmetric with {@link
 * ancestorsOf}: that walks up through `parent_key`, this walks down through
 * `childrenOf`. `key` itself is never included. Used to compute the full set
 * of keys a recursive "expand all beneath this node" action must reveal.
 */
export function descendantsOf(index: TreeIndex, key: string): string[] {
  const start = index.childrenOf.get(key) ?? NO_CHILDREN;
  if (start.length === 0) return [];
  const out: string[] = [];
  walk(index, start, (node) => {
    out.push(node.key);
    return true;
  });
  return out;
}

/** Whether an item still demands a decision. Approved work is resolved. */
function isUnresolved(item: ReviewItemView | undefined): boolean {
  return item !== undefined && item.decision !== "approved";
}

/**
 * Keys whose subtree — the node included — still contains unresolved work.
 *
 * Drives two things: which paths start expanded, and which collapsed ancestor
 * must say that work is hidden beneath it. It never replaces a child's own
 * decision and never changes what the session requires.
 */
export function unresolvedSubtrees(
  index: TreeIndex,
  itemsById: ReadonlyMap<string, ReviewItemView>,
): Set<string> {
  const carries = new Set<string>();
  // Bottom-up over `parent_key`: a node's own state, then propagate to
  // ancestors. Server pre-order means a parent precedes its children, so one
  // reverse pass over `nodes` is enough without building a post-order.
  for (let at = index.nodes.length - 1; at >= 0; at -= 1) {
    const node = index.nodes[at]!;
    const own = node.item_id !== null && isUnresolved(itemsById.get(node.item_id));
    if (!own && !carries.has(node.key)) continue;
    carries.add(node.key);
    for (const ancestor of ancestorsOf(index, node.key)) carries.add(ancestor);
  }
  return carries;
}

/**
 * The default collapse set: every node with at least one child, unconditionally.
 *
 * There is no exception for a branch that carries unresolved review work.
 * {@link unresolvedSubtrees} still computes exactly which branches those are —
 * `SymbolTree`/`SymbolRow` use it to show the `hiddenWork` glyph on a collapsed
 * ancestor — so a freshly loaded, fully collapsed tree never hides a pending
 * decision silently: it is flagged, not expanded, by default.
 */
export function defaultCollapsed(index: TreeIndex): Set<string> {
  const collapsed = new Set<string>();
  for (const node of index.nodes) {
    const children = index.childrenOf.get(node.key) ?? NO_CHILDREN;
    if (children.length > 0) collapsed.add(node.key);
  }
  return collapsed;
}

/**
 * Carry user collapse state across a session update.
 *
 * A key the reviewer has already seen keeps whatever they did with it, so a
 * rescan or a single approval never re-expands the branch they closed. Only
 * keys that are new in this projection take the default, which is now always
 * collapsed.
 */
export function reconcileCollapsed(
  previousCollapsed: ReadonlySet<string>,
  previousKeys: ReadonlySet<string>,
  index: TreeIndex,
): Set<string> {
  const defaults = defaultCollapsed(index);
  const next = new Set<string>();
  for (const node of index.nodes) {
    const children = index.childrenOf.get(node.key) ?? NO_CHILDREN;
    if (children.length === 0) continue;
    const known = previousKeys.has(node.key);
    if (known ? previousCollapsed.has(node.key) : defaults.has(node.key)) {
      next.add(node.key);
    }
  }
  return next;
}

/** Index review items by id, the join `TreeNode.item_id` uses. */
export function indexItems(
  items: readonly ReviewItemView[],
): Map<string, ReviewItemView> {
  const map = new Map<string, ReviewItemView>();
  for (const item of items) map.set(item.id, item);
  return map;
}

/**
 * The ids of every item still awaiting a decision.
 *
 * Deliberately derived from `items`, never from the visible rows: collapsing,
 * scrolling, or virtualizing cannot change it.
 */
export function unresolvedItemIds(
  items: readonly ReviewItemView[],
): Set<string> {
  const ids = new Set<string>();
  for (const item of items) if (item.decision !== "approved") ids.add(item.id);
  return ids;
}

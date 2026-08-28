/**
 * Which nodes get a row, and where the rest of the tree goes without them.
 *
 * Three independent rules decide it, and all of them **elide** rather than
 * prune: the row itself disappears and its children lift to the nearest
 * ancestor that still has one. Hiding `b` in
 *
 *     A / A.b / A.b.1 / A.b.2 / A.c.1 / A.c.2
 *
 * leaves `A` with four children — `1, 2, 1, 2` — in document order, not merged,
 * not sorted, not deduplicated. A node whose whole ancestor chain is hidden
 * lifts to the top level and becomes a root.
 *
 * The three rules:
 *
 * - **The kind filter.** Unchecking a kind is a statement about what the
 *   reviewer wants to *look at*, not about what exists. `null` is the default
 *   and means "no filter".
 * - **The review policy.** A symbol the signed policy excludes from review has
 *   no declaration to sign, so a row for it is a line nobody can ever act on.
 *   It stays in `nodes` and in search, and it is still selectable and fully
 *   inspectable. It just gets no row. `null` review means the session did not
 *   state the rule, and a client that was not told the rule applies none of it.
 * - **Hide signed.** A reviewer working through a large tree wants the rows a
 *   stored signature already covers out of the way. Unlike the other two rules
 *   this one can never hide unsigned work, so it never needs the
 *   `elidedWork`/`hiddenWork` accounting `SymbolTree` does for the other two —
 *   a row it removes has nothing left to act on.
 *
 * They compose by intersection over one pre-order walk, so a row whose parent
 * another rule removed is never counted twice and never re-parented twice.
 *
 * This never invents a grouping or section node: every key in the elided tree
 * is a real key the server sent, and a kind's checkbox exists only when the
 * session actually contains a row of that kind ({@link kindsPresent}).
 *
 * When no rule removes anything, {@link elideHiddenRows} hands back the very
 * index it was given, by reference, so the common case allocates nothing and
 * stays memoizable.
 */

import { SYMBOL_KINDS } from "@/api/types";
import type { ReviewPolicyState, SymbolKind } from "@/api/types";

import type { TreeIndex } from "./rowModel";
import type { TreeNode } from "./types";

/** Shared empties, so the no-rule path allocates nothing and stays memoizable. */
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

/** Shared empty, so a filter with nothing hidden allocates nothing. */
const NO_HIDDEN: readonly string[] = [];

/**
 * Convert `KindFilter`'s value (the *shown* set) to the *hidden* kinds, for
 * persistence.
 *
 * Only kinds actually present are ever recorded: a kind that has since left
 * the session has nothing to hide, and recording it anyway would let a stale
 * exclusion outlive the thing it excluded for no reason.
 *
 * `null` (no filter) becomes `[]`, matching {@link filterFromHiddenKinds}'s
 * reverse direction so the round trip is exact.
 */
export function hiddenKindsFor(
  kinds: readonly SymbolKind[],
  shown: ReadonlySet<SymbolKind> | null,
): string[] {
  if (shown === null) return [];
  return kinds.filter((kind) => !shown.has(kind));
}

/**
 * Convert stored *hidden* kinds back to `KindFilter`'s value (the *shown*
 * set), against the kinds actually present in the current session.
 *
 * Storing the hidden kinds rather than the shown ones is what makes a kind
 * that appears for the first time after a rescan visible by default: it was
 * never named in the stored exclusion list, so it is not excluded by it. The
 * alternative — storing what was shown — would silently hide any kind that
 * did not exist yet when the filter was last saved, which is review work
 * going unseen rather than a stale value sitting inert.
 *
 * Returns `null` (no filter) rather than an equivalent full set whenever
 * nothing present is actually hidden, so an unfiltered session costs no
 * allocation and reads the same as a filter that was never touched.
 */
export function filterFromHiddenKinds(
  kinds: readonly SymbolKind[],
  hidden: readonly string[] = NO_HIDDEN,
): ReadonlySet<SymbolKind> | null {
  if (hidden.length === 0) return null;
  const excluded = new Set(hidden);
  if (!kinds.some((kind) => excluded.has(kind))) return null;
  return new Set(kinds.filter((kind) => !excluded.has(kind)));
}

/**
 * Whether the signed policy makes this symbol separately approvable at all.
 *
 * Mirrors `symbol_gate_core::policy::ReviewablePolicy::includes`, which is the
 * source of truth; the rule travels on the wire as
 * {@link ReviewPolicyState} rather than being assumed here, because
 * `excluded_kinds` and `exclude_non_public` are per-repository policy and a
 * client that guessed them would hide rows a repository still reviews.
 *
 * Visibility is judged on the symbol's **own** declaration and never inherited:
 * a private module can re-export genuinely public API, so an ancestor walk
 * would hide real API behind a private container. Only `"private"` counts —
 * a symbol whose visibility an extractor does not report stays reviewable,
 * because scip-typescript reports none for anything and treating absence as
 * private would silently stop reviewing an entire language.
 *
 * A `null` or absent policy is "not stated", never "nothing is excluded by it":
 * the caller applies no policy elision at all in that case.
 */
export function isPolicyReviewable(
  node: TreeNode,
  policy: ReviewPolicyState,
): boolean {
  if (policy.excluded_kinds.includes(node.kind)) return false;
  if (policy.exclude_non_public && node.visibility === "private") return false;
  return true;
}

/** What decides whether a node keeps a row of its own. */
export interface RowRules {
  /**
   * Kinds to show. `null` or absent is the default: every kind shows.
   */
  kinds?: ReadonlySet<SymbolKind> | null;
  /**
   * The review policy in force, from `session.policy.review`. `null` or absent
   * means the session did not state it, and no policy elision is applied.
   */
  review?: ReviewPolicyState | null;
  /**
   * Elide every row a stored signature already covers. `false` or absent is
   * the default: every signed row still shows.
   */
  hideSigned?: boolean;
  /**
   * Keys that keep a row whatever the rules say.
   *
   * `SymbolTree` uses it for a symbol the reviewer deliberately un-checked the
   * kind of and then navigated to; it is not used to exempt a policy-excluded
   * symbol, which has an inspector and needs no row.
   */
  exempt?: ReadonlySet<string>;
}

/**
 * The node keys that still have a row of their own under `rules`.
 *
 * A node keeps its row when its own kind is selected — being the ancestor of a
 * match is no longer enough, because the ancestor path survives as *structure*
 * through elision rather than as extra rows — and when the review policy makes
 * it separately approvable.
 *
 * A node the server marked `reviewable` always keeps its row, whatever this
 * client concludes from the policy. The two can disagree — the server holds the
 * policy the core actually applied — and a signable declaration with no row is
 * work nobody can reach. The kind filter is the reviewer's own choice and does
 * still hide such a row, which is why it is applied after.
 */
export function visibleRowKeys(
  index: TreeIndex,
  rules: RowRules,
): ReadonlySet<string> {
  const kinds = rules.kinds ?? null;
  const review = rules.review ?? null;
  const hideSigned = rules.hideSigned ?? false;
  const exempt = rules.exempt ?? NO_KEYS;

  const visible = new Set<string>();
  for (const node of index.nodes) {
    if (exempt.has(node.key)) {
      visible.add(node.key);
      continue;
    }
    if (
      review !== null &&
      !node.reviewable &&
      !isPolicyReviewable(node, review)
    ) {
      continue;
    }
    if (kinds !== null && !kinds.has(node.kind)) continue;
    if (hideSigned && node.signed) continue;
    visible.add(node.key);
  }
  return visible;
}

/** The hierarchy the rules leave behind, and where the removed rows went. */
export interface ElidedTree {
  /**
   * The tree as the reviewer perceives it. Depth, sibling order and sibling
   * count all come from here, so `aria-level`, `aria-posinset` and
   * `aria-setsize` describe the elided hierarchy and not the real one.
   *
   * Identical by reference to the input index when nothing was removed.
   */
  index: TreeIndex;
  /**
   * For each key the rules removed: the nearest ancestor that still has a
   * row, or `null` when the row lifted past every ancestor to the top level.
   *
   * A removed row can hold an unsigned declaration the reviewer must still be
   * told about; this is who has to tell them. A policy-excluded row never can —
   * it is not reviewable by construction — so in practice only the kind filter
   * populates this with anything the caller acts on.
   */
  hostOf: ReadonlyMap<string, string | null>;
}

/**
 * Elide every row the rules remove, reparenting its children.
 *
 * One pre-order walk over the combined rule set: each node learns its nearest
 * visible ancestor from its parent's answer, so nothing walks an ancestor chain
 * per row and the whole elision stays O(nodes) — it runs over the 40k-node
 * projection on every filter change. Because both rules are resolved into one
 * visible set before the walk, they cannot double-count a row or hand a node a
 * host the other rule has already removed.
 *
 * The walk starts from `index.roots`, which `buildIndex` guarantees
 * reaches every node, and carries the same cycle guard, so a malformed
 * hierarchy costs rows their position but never drops them.
 */
export function elideHiddenRows(index: TreeIndex, rules: RowRules): ElidedTree {
  const noRules =
    (rules.kinds ?? null) === null &&
    (rules.review ?? null) === null &&
    (rules.hideSigned ?? false) === false;
  if (noRules) return { index, hostOf: NO_HOSTS };

  const visible = visibleRowKeys(index, rules);
  // Rules that remove nothing leave the hierarchy the server sent, so hand back
  // that exact object: a rebuilt copy would be equal but not identical, and
  // every `useMemo` downstream keys off identity.
  if (visible.size === index.nodes.length) return { index, hostOf: NO_HOSTS };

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

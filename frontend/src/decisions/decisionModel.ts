/**
 * The pure decision logic: what may be approved, and what comes next.
 *
 * Nothing in this module renders, fetches, or holds state. It exists so that
 * the one rule the whole product rests on can be stated once, in code that is
 * trivially testable:
 *
 * > **Approving approves exactly one item digest.** No parent, child, sibling,
 * > label peer, or referenced type inherits it.
 *
 * {@link mutationTarget} is the only function in `src/decisions/**` that builds
 * an item-mutation request body, and it takes a single {@link ReviewItemView}.
 * There is no overload taking an array, no `item_ids` field to populate, and no
 * bulk endpoint on the other end. A caller that wanted to approve two items
 * would have to call it twice, deliberately.
 *
 * `docs/REVIEW-API.md` § `TreeNode`: `nodes` arrives in deterministic pre-order,
 * and an index into that array *is* the canonical tree order. Every ordering
 * function here works on that index and never re-derives a hierarchy of its own.
 */

import type { ItemMutation, ReviewItemView, TreeNode } from "@/api/types";
import type { MutationResult } from "@/api/types";

// ---------------------------------------------------------------------------
// The API surface these components need
// ---------------------------------------------------------------------------

/**
 * The four item mutations, as a port.
 *
 * Declared structurally rather than imported from `@/api/client` so that a test
 * substitutes a plain object and never touches `fetch`, and so that a rename on
 * the client's own interface cannot break this module. `reviewApi` satisfies it.
 */
export interface DecisionsApi {
  approveItem(target: ItemMutation): Promise<MutationResult>;
  unapproveItem(target: ItemMutation): Promise<MutationResult>;
  requestFeedback(target: ItemMutation, message: string): Promise<MutationResult>;
  clearFeedback(target: ItemMutation): Promise<MutationResult>;
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/** Index `items` by id for the constant-time lookups every row needs. */
export function indexItems(items: readonly ReviewItemView[]): ReadonlyMap<string, ReviewItemView> {
  const byId = new Map<string, ReviewItemView>();
  for (const item of items) byId.set(item.id, item);
  return byId;
}

/**
 * Whether this row is one unit of review work.
 *
 * `docs/REVIEW-API.md`: `item_id !== null` iff `reviewable === true`. Both are
 * checked because a row that satisfies only one of them is a malformed session,
 * and the fail-closed reading is "not approvable".
 */
export function isReviewItemNode(node: TreeNode | null | undefined): boolean {
  return node != null && node.reviewable && node.item_id !== null;
}

/** The item a row decides, or `null` for unchanged context. */
export function itemForNode(
  node: TreeNode | null | undefined,
  itemsById: ReadonlyMap<string, ReviewItemView>,
): ReviewItemView | null {
  if (!isReviewItemNode(node) || node?.item_id == null) return null;
  return itemsById.get(node.item_id) ?? null;
}

// ---------------------------------------------------------------------------
// What the approve control should be
// ---------------------------------------------------------------------------

/**
 * What the inspector should offer for the selected row.
 *
 * A discriminated union rather than a pile of booleans so that "context symbol"
 * and "blocked on a missing summary" can never be confused for each other: the
 * first must render no control at all, the second must render an unavailable
 * one alongside the concrete requirement.
 */
export type ApprovalAffordance =
  /** Render nothing. Unchanged context, or a symbol outside the projection. */
  | { kind: "none"; reason: "context" | "out_of_projection" }
  /** A pending, complete item: the primary `Approve` button. */
  | { kind: "approve" }
  /** Pending but not approvable. `requirement` names what source must supply. */
  | { kind: "blocked"; requirement: string }
  /** Already approved in this session: offer to undo before signing. */
  | { kind: "undo" }
  /** Feedback is attached; approval waits until it is cleared. */
  | { kind: "awaiting_feedback" };

/**
 * Decide the approval affordance for a selected row.
 *
 * `node` may be `null` when the inspector is showing a symbol reached by type
 * navigation that has no row in the projection; that case is `out_of_projection`
 * and shows no approval control, exactly like unchanged context.
 */
export function approvalAffordance(
  node: TreeNode | null | undefined,
  item: ReviewItemView | null | undefined,
): ApprovalAffordance {
  if (node != null && !isReviewItemNode(node)) {
    return { kind: "none", reason: "context" };
  }
  if (item == null) {
    return { kind: "none", reason: node == null ? "out_of_projection" : "context" };
  }
  if (item.decision === "approved") return { kind: "undo" };
  if (item.decision === "feedback_requested") return { kind: "awaiting_feedback" };
  if (!item.approvable) return { kind: "blocked", requirement: approvalRequirement(item) };
  return { kind: "approve" };
}

/**
 * The concrete thing source must supply before this item can be approved.
 *
 * Deliberately not generic invalid-state prose: it names the one missing input
 * and where it comes from. The reviewer fixes this in source and rescans; the
 * application never writes a summary, because summaries are source-owned.
 */
export function approvalRequirement(item: ReviewItemView): string {
  if (item.completeness.state === "missing_summary") {
    return `This symbol has no source-owned one-line summary. Add a documentation comment to ${item.completeness.symbol_key} in source, then rescan.`;
  }
  // Unreachable while `approvable` mirrors `Completeness::is_approvable()`;
  // naming the state is still more use than "invalid state" would be.
  return `The core reports this item is not approvable while its completeness is "${item.completeness.state}".`;
}

/** The missing-summary requirement, or `null` when nothing is missing. */
export function missingSummaryRequirement(item: ReviewItemView | null | undefined): string | null {
  if (item == null || item.completeness.state !== "missing_summary") return null;
  return approvalRequirement(item);
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/**
 * Build the body of an item mutation: **one** id, **one** digest, one revision.
 *
 * This is the single place in `src/decisions/**` where a mutation body is
 * constructed. It takes one item because the protocol takes one item. There is
 * nowhere in this signature for a parent key, a subtree, a label, or a list to
 * hide, which is what makes "no inherited approval" a property of the code
 * rather than a promise about it.
 *
 * Both fields are stale-guards: `docs/REVIEW-API.md` checks the digest and the
 * revision on every item mutation and writes nothing if either has moved.
 */
export function mutationTarget(item: ReviewItemView, sessionRevision: number): ItemMutation {
  return {
    item_id: item.id,
    item_digest: item.digest,
    session_revision: sessionRevision,
  };
}

// ---------------------------------------------------------------------------
// Ordering
// ---------------------------------------------------------------------------

/**
 * A resolved position in the projection.
 *
 * Structurally identical to `SessionIndex.PendingItem` in `@/state/session` on
 * purpose: F-CLIENT's store and this module must answer "where next?" with the
 * same shape, or the two will drift into two different tree orders.
 */
export interface TreeCursor {
  /** Index into `nodes`, which is the canonical tree order. */
  index: number;
  /** The row at that index. */
  node: TreeNode;
  /** The item that row decides. */
  item: ReviewItemView;
}

type CursorPredicate = (node: TreeNode, item: ReviewItemView) => boolean;

function cursorAt(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  index: number,
  predicate: CursorPredicate,
): TreeCursor | null {
  const node = nodes[index];
  if (node === undefined || !isReviewItemNode(node) || node.item_id == null) return null;
  const item = itemsById.get(node.item_id);
  // A reviewable row whose item is absent is a malformed session. Skipping it
  // is the fail-closed reading: never offer a decision we cannot address.
  if (item === undefined) return null;
  return predicate(node, item) ? { index, node, item } : null;
}

/**
 * Sweep the projection in one direction from `from`, stopping at the ends.
 *
 * Nothing here wraps. See {@link nextPendingItemAfter} for why.
 */
function sweep(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  from: number,
  step: 1 | -1,
  predicate: CursorPredicate,
): TreeCursor | null {
  for (let index = from; index >= 0 && index < nodes.length; index += step) {
    const found = cursorAt(nodes, itemsById, index, predicate);
    if (found !== null) return found;
  }
  return null;
}

const IS_PENDING: CursorPredicate = (_node, item) => item.decision === "pending";
const IS_REVIEW_ITEM: CursorPredicate = () => true;

/**
 * The next pending review item in tree order, strictly after `afterIndex`.
 *
 * This is where selection goes after an approval or a feedback submission.
 *
 * **It stops at the end; it does not wrap.** After the final decision there is
 * no next item — the reviewer's next move is `Sign`, not another lap — and
 * wrapping in a large tree reads as losing one's place. Pass `-1` for "the
 * first pending item".
 *
 * Skips approved rows, feedback-requested rows, and unchanged context rows. It
 * does **not** skip a pending row that is blocked on a missing summary: that row
 * still needs the reviewer's attention and still blocks signing, so hiding it
 * would be exactly the "hidden work" the product forbids.
 *
 * Returns `null` when nothing pending remains after `afterIndex`, in which case
 * selection should stay where it is.
 *
 * These semantics match `SessionIndex.nextPendingItemAfter` in
 * `@/state/session` deliberately. There is one tree order, not two.
 */
export function nextPendingItemAfter(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  afterIndex: number,
): TreeCursor | null {
  return sweep(nodes, itemsById, afterIndex + 1, 1, IS_PENDING);
}

/**
 * The previous pending review item, strictly before `beforeIndex`.
 *
 * Stops at the beginning. Pass `nodes.length` for "the last pending item".
 */
export function previousPendingItemBefore(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  beforeIndex: number,
): TreeCursor | null {
  return sweep(nodes, itemsById, beforeIndex - 1, -1, IS_PENDING);
}

/**
 * The next review item in tree order — the `J` shortcut.
 *
 * Rows with `reviewable === false` are unchanged context and are skipped
 * entirely, which is the whole point of `J`/`K` existing alongside the arrow
 * keys. Unlike {@link nextPendingItemAfter} this visits items that already have
 * a decision: `J` is navigation, and a reviewer must be able to walk back over
 * work they already approved.
 */
export function nextReviewItemAfter(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  afterIndex: number,
): TreeCursor | null {
  return sweep(nodes, itemsById, afterIndex + 1, 1, IS_REVIEW_ITEM);
}

/** The previous review item in tree order — the `K` shortcut. Stops at the top. */
export function previousReviewItemBefore(
  nodes: readonly TreeNode[],
  itemsById: ReadonlyMap<string, ReviewItemView>,
  beforeIndex: number,
): TreeCursor | null {
  return sweep(nodes, itemsById, beforeIndex - 1, -1, IS_REVIEW_ITEM);
}

/** Index of the row that decides `itemId`, or `-1`. */
export function indexOfItem(nodes: readonly TreeNode[], itemId: string): number {
  return nodes.findIndex((node) => node.item_id === itemId);
}

// ---------------------------------------------------------------------------
// Feedback text
// ---------------------------------------------------------------------------

/**
 * Whether this draft may be submitted.
 *
 * Whitespace-only feedback is not feedback: it would move an item into
 * `feedback_requested` and block signing while telling the author nothing.
 */
export function canSubmitFeedback(draft: string): boolean {
  return draft.trim().length > 0;
}

/** The exact text to send. Ends are trimmed; the reviewer's own line breaks are not. */
export function normalizeFeedbackMessage(draft: string): string {
  return draft.trim();
}

/**
 * A stable id for a saved preset, derived from its own text (FNV-1a, 32-bit).
 *
 * Content-derived rather than random so that saving the same sentence twice
 * produces the same id and is recognisable as a duplicate, and so that the
 * user-local file this ends up in is byte-stable for identical input.
 */
export function presetId(text: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return `p${hash.toString(16).padStart(8, "0")}`;
}

/** The composer's starting text for an item: its current feedback, or empty. */
export function feedbackDraftFor(item: ReviewItemView | null | undefined): string {
  return item?.feedback?.message ?? "";
}

/**
 * The identity a composer's draft is bound to.
 *
 * Used to decide when a re-render must reset the draft. It deliberately
 * includes the digest: a rescan that replaces an item with a different digest is
 * a different item, and carrying the previous draft — or the previous decision —
 * onto it is precisely what the digest protocol exists to prevent.
 */
export function itemIdentity(item: ReviewItemView | null | undefined): string {
  if (item == null) return "";
  return `${item.id} ${item.digest} ${item.feedback?.message ?? ""}`;
}

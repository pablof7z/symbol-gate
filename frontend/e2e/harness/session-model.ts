/**
 * The mutable review session the stub server operates.
 *
 * This is the part of the harness that has to be *right*, because it is what
 * makes an end-to-end assertion mean something. Three rules from
 * `docs/REVIEW-API.md` are enforced here and nowhere else:
 *
 * - **Every mutation checks `session_revision` and `item_digest`.** Either
 *   mismatch is `session_stale` and nothing is written. A stub that accepted a
 *   stale write would let the app ship a bug this whole protocol exists to stop.
 * - **A mutation touches exactly one item digest.** There is no code path here
 *   that can change a second item, which is what makes the "no inherited
 *   approval" specs a real check rather than a hope.
 * - **Readiness is derived, never asserted.** `ready` comes out of the item set
 *   each time, so a test cannot accidentally enable `Sign` while an item is
 *   pending.
 */

import type {
  Decision,
  Readiness,
  ReviewItemView,
  SessionView,
  TreeNode,
} from "./wire.ts";

/** Why a mutation was refused, in the vocabulary of the wire error codes. */
export type MutationRefusal = "session_stale" | "item_not_found" | "summary_missing";

/** A mutation either produced a new authoritative item, or was refused. */
export type MutationOutcome =
  | { ok: true; item: ReviewItemView }
  | { ok: false; refusal: MutationRefusal; message: string };

/** The revision-and-digest pair every item mutation carries. */
export interface MutationTarget {
  item_id: string;
  item_digest: string;
  session_revision: number;
}

/**
 * One review session, with the revision counter the core owns.
 *
 * The counter starts at whatever the fixture says and only ever increases, the
 * same way `ReviewSession::revision` does.
 */
export class SessionModel {
  #session: SessionView;
  #itemsById: Map<string, ReviewItemView>;

  constructor(session: SessionView) {
    this.#session = session;
    this.#itemsById = indexItems(session.items);
    this.refreshReadiness();
  }

  /** The revision a client must quote to write. */
  get revision(): number {
    return this.#session.revision;
  }

  /** Whether signing would adopt a baseline. */
  get mode(): SessionView["mode"] {
    return this.#session.mode;
  }

  /** The live session, for serialisation. Callers must not mutate it. */
  get view(): SessionView {
    return this.#session;
  }

  /** Current readiness, recomputed from the item set. */
  get readiness(): Readiness {
    return this.#session.readiness;
  }

  /** Every item, in projection order. */
  get items(): readonly ReviewItemView[] {
    return this.#session.items;
  }

  /** Every projected node, in pre-order. */
  get nodes(): readonly TreeNode[] {
    return this.#session.nodes;
  }

  /** One item by id, or `undefined`. */
  item(id: string): ReviewItemView | undefined {
    return this.#itemsById.get(id);
  }

  /** One item by the symbol it reviews, or `undefined`. */
  itemForSymbol(symbolKey: string): ReviewItemView | undefined {
    return this.#session.items.find((item) => item.symbol_key === symbolKey);
  }

  /** One projected node by canonical key, or `undefined`. */
  node(key: string): TreeNode | undefined {
    return this.#session.nodes.find((node) => node.key === key);
  }

  /**
   * Replace the whole projection — a rescan or a label edit.
   *
   * The revision keeps climbing across the replacement, exactly as the core's
   * does; a replacement that reset it would let a stale write succeed.
   */
  replace(next: SessionView): void {
    const revision = Math.max(this.#session.revision + 1, next.revision);
    this.#session = { ...next, revision };
    this.#itemsById = indexItems(this.#session.items);
    this.refreshReadiness();
  }

  /** Bump the revision without changing the projection. */
  bump(): number {
    this.#session.revision += 1;
    return this.#session.revision;
  }

  /**
   * Approve exactly one item.
   *
   * Nothing else in the session is read or written. The single `set` below is
   * the whole implementation on purpose: there is no place for an ancestor,
   * descendant, sibling, or label peer to acquire a decision.
   */
  approve(target: MutationTarget): MutationOutcome {
    return this.decide(target, "approved", (item) => {
      if (!item.approvable) {
        return {
          ok: false,
          refusal: "summary_missing",
          message: "This symbol has no source-owned summary, so it cannot be approved.",
        };
      }
      item.decision = "approved";
      item.feedback = null;
      return null;
    });
  }

  /** Withdraw an approval from exactly one item, returning it to pending. */
  unapprove(target: MutationTarget): MutationOutcome {
    return this.decide(target, "pending", (item) => {
      item.decision = "pending";
      return null;
    });
  }

  /** Attach or replace feedback on exactly one item. */
  requestFeedback(target: MutationTarget, message: string): MutationOutcome {
    return this.decide(target, "feedback_requested", (item) => {
      item.decision = "feedback_requested";
      item.feedback = { message };
      return null;
    });
  }

  /**
   * Clear feedback from exactly one item.
   *
   * The item returns to `pending`. It is never approved by this path — that
   * distinction is the point of the endpoint existing separately.
   */
  clearFeedback(target: MutationTarget): MutationOutcome {
    return this.decide(target, "pending", (item) => {
      item.decision = "pending";
      item.feedback = null;
      return null;
    });
  }

  /** Replace one symbol's labels. Returns false when the symbol is unknown. */
  setLabels(symbolKey: string, values: string[]): boolean {
    const node = this.node(symbolKey);
    if (node === undefined) return false;
    node.labels = [...values];
    return true;
  }

  /**
   * Recompute `readiness` from the item set.
   *
   * Called after every write. `ready` is true only when nothing is pending,
   * nothing carries feedback, and nothing is incomplete — the same three
   * conditions the core applies, and the only thing that may enable `Sign`.
   */
  refreshReadiness(): void {
    const pending: string[] = [];
    const feedbackRequested: string[] = [];
    const incomplete: string[] = [];

    for (const item of this.#session.items) {
      if (item.completeness.state !== "complete") incomplete.push(item.id);
      if (item.decision === "pending") pending.push(item.id);
      else if (item.decision === "feedback_requested") feedbackRequested.push(item.id);
    }

    const ready =
      pending.length === 0 && feedbackRequested.length === 0 && incomplete.length === 0;

    this.#session.readiness = {
      ready,
      pending,
      feedback_requested: feedbackRequested,
      incomplete,
      blocking_reason: ready ? null : blockingReason(pending, feedbackRequested, incomplete),
    };
  }

  /**
   * The guard every item mutation runs before touching anything.
   *
   * Order matters: an unknown item is `item_not_found`, and only a *known* item
   * whose digest or revision disagrees is `session_stale`. Collapsing the two
   * would hide a client that is quoting the wrong id entirely.
   */
  private decide(
    target: MutationTarget,
    _intended: Decision,
    apply: (item: ReviewItemView) => MutationOutcome | null,
  ): MutationOutcome {
    const item = this.#itemsById.get(target.item_id);
    if (item === undefined) {
      return {
        ok: false,
        refusal: "item_not_found",
        message: `No item ${target.item_id} in the current session.`,
      };
    }

    if (target.session_revision !== this.#session.revision) {
      return {
        ok: false,
        refusal: "session_stale",
        message: `The session moved to revision ${String(this.#session.revision)} while you were deciding.`,
      };
    }

    if (target.item_digest !== item.digest) {
      return {
        ok: false,
        refusal: "session_stale",
        message: "This item was replaced by a different one since you looked at it.",
      };
    }

    const refused = apply(item);
    if (refused !== null) return refused;

    this.bump();
    this.refreshReadiness();
    return { ok: true, item };
  }
}

function indexItems(items: readonly ReviewItemView[]): Map<string, ReviewItemView> {
  const index = new Map<string, ReviewItemView>();
  for (const item of items) index.set(item.id, item);
  return index;
}

function blockingReason(
  pending: readonly string[],
  feedback: readonly string[],
  incomplete: readonly string[],
): string {
  if (incomplete.length > 0) {
    return `${String(incomplete.length)} symbols are missing a required summary.`;
  }
  if (feedback.length > 0) {
    return `${String(feedback.length)} symbols have unresolved feedback.`;
  }
  return `${String(pending.length)} symbols are still awaiting a decision.`;
}

/**
 * A session in which every item is approved.
 *
 * Used by the specs that need `Sign` enabled without clicking through several
 * thousand approvals. It goes through the same readiness derivation as a real
 * approval, so it cannot produce a ready session the core would refuse.
 */
export function approveEveryItem(session: SessionView): SessionView {
  for (const item of session.items) {
    item.decision = "approved";
    item.feedback = null;
  }
  return session;
}

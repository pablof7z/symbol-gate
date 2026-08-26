/**
 * The pure decision logic, against the real generated sessions.
 *
 * These are the tests that pin the ordering rules and the approvability rules
 * without a DOM in the way. The rendering-level consequences are tested in
 * `ApproveButton.test.tsx` and `FeedbackComposer.test.tsx`.
 */

import { describe, expect, it } from "vitest";

import type { ReviewItemView, TreeNode } from "@/api/types";

import {
  approvalAffordance,
  approvalRequirement,
  canSubmitFeedback,
  feedbackDraftFor,
  indexItems,
  indexOfItem,
  isReviewItemNode,
  itemForNode,
  itemIdentity,
  missingSummaryRequirement,
  mutationTarget,
  nextPendingItemAfter,
  nextReviewItemAfter,
  normalizeFeedbackMessage,
  previousPendingItemBefore,
  previousReviewItemBefore,
} from "./decisionModel";
import { itemAtKey, loadSessionFixture } from "./testFixtures";

const session = loadSessionFixture("rust-nip29");
const byId = indexItems(session.items);
const nodes = session.nodes;

function nodeAt(index: number): TreeNode {
  const node = nodes[index];
  if (node === undefined) throw new Error(`no node at ${index}`);
  return node;
}

describe("mutationTarget", () => {
  it("names exactly one item, one digest and one revision", () => {
    const item = itemAtKey(session, "rust::pkg:nmp-nip29/mod:group/enum:Membership");

    const target = mutationTarget(item, 41);

    // The whole "no inherited approval" invariant is visible in this one
    // assertion: the request body has room for one item and nothing else.
    expect(target).toEqual({
      item_id: item.id,
      item_digest: item.digest,
      session_revision: 41,
    });
    expect(Object.keys(target).sort()).toEqual(["item_digest", "item_id", "session_revision"]);
  });
});

describe("isReviewItemNode / itemForNode", () => {
  it("treats unchanged context rows as not reviewable", () => {
    const context = nodes.find((node) => !node.reviewable);
    expect(context).toBeDefined();
    expect(context?.item_id).toBeNull();
    expect(isReviewItemNode(context)).toBe(false);
    expect(itemForNode(context, byId)).toBeNull();
  });

  it("resolves the item behind a reviewable row", () => {
    const reviewable = nodes.find((node) => node.reviewable);
    expect(reviewable).toBeDefined();
    expect(itemForNode(reviewable, byId)?.id).toBe(reviewable?.item_id);
  });

  it("refuses a row that claims to be reviewable with no item id", () => {
    const broken = { ...nodeAt(0), reviewable: true, item_id: null } satisfies TreeNode;
    expect(isReviewItemNode(broken)).toBe(false);
  });
});

describe("approvalAffordance", () => {
  it("offers no control for unchanged context", () => {
    const context = nodes.find((node) => !node.reviewable);
    expect(approvalAffordance(context, null)).toEqual({ kind: "none", reason: "context" });
  });

  it("offers no control for a symbol outside the projection", () => {
    expect(approvalAffordance(null, null)).toEqual({ kind: "none", reason: "out_of_projection" });
  });

  it("offers Approve for a pending, complete item", () => {
    const item = session.items.find((c) => c.decision === "pending" && c.approvable);
    expect(item).toBeDefined();
    expect(approvalAffordance(null, item)).toEqual({ kind: "approve" });
  });

  it("blocks approval and names the missing summary", () => {
    const item = session.items.find((c) => c.completeness.state === "missing_summary");
    expect(item).toBeDefined();
    expect(item?.approvable).toBe(false);

    const affordance = approvalAffordance(null, item);
    expect(affordance.kind).toBe("blocked");
    if (affordance.kind !== "blocked") throw new Error("unreachable");
    expect(affordance.requirement).toContain("source-owned one-line summary");
    expect(affordance.requirement).not.toMatch(/invalid state/i);
  });

  it("offers Undo for an approved item", () => {
    const item = session.items.find((c) => c.decision === "approved");
    expect(approvalAffordance(null, item)).toEqual({ kind: "undo" });
  });

  it("offers no approval while feedback is attached", () => {
    const item = session.items.find((c) => c.decision === "feedback_requested");
    expect(item).toBeDefined();
    expect(approvalAffordance(null, item)).toEqual({ kind: "awaiting_feedback" });
  });

  it("never offers approval on a context row, even if an item is passed too", () => {
    const context = nodes.find((node) => !node.reviewable);
    const pending = session.items.find((c) => c.decision === "pending");
    expect(approvalAffordance(context, pending)).toEqual({ kind: "none", reason: "context" });
  });
});

describe("approvalRequirement", () => {
  it("names the symbol whose summary is missing", () => {
    const item = session.items.find((c) => c.completeness.state === "missing_summary");
    if (item === undefined || item.completeness.state !== "missing_summary") {
      throw new Error("fixture has no missing_summary item");
    }
    const requirement = approvalRequirement(item);
    expect(requirement).toContain(item.completeness.symbol_key);
    expect(missingSummaryRequirement(item)).toBe(requirement);
  });

  it("reports nothing missing for a complete item", () => {
    const item = session.items.find((c) => c.completeness.state === "complete");
    expect(missingSummaryRequirement(item)).toBeNull();
    expect(missingSummaryRequirement(null)).toBeNull();
  });
});

describe("nextPendingItemAfter", () => {
  it("returns the first pending item for -1", () => {
    const first = nextPendingItemAfter(nodes, byId, -1);
    expect(first).not.toBeNull();
    const expected = nodes.findIndex((node) => byId.get(node.item_id ?? "")?.decision === "pending");
    expect(first?.index).toBe(expected);
  });

  it("skips approved, feedback-requested and unchanged context rows", () => {
    let cursor = nextPendingItemAfter(nodes, byId, -1);
    let visited = 0;
    while (cursor !== null) {
      expect(cursor.node.reviewable).toBe(true);
      expect(cursor.item.decision).toBe("pending");
      visited += 1;
      cursor = nextPendingItemAfter(nodes, byId, cursor.index);
    }
    // Every pending item is reachable by repeated advance, and nothing else is.
    expect(visited).toBe(session.items.filter((item) => item.decision === "pending").length);
  });

  it("does not skip a pending item that is blocked on a missing summary", () => {
    const blocked = session.items.find(
      (item) => item.decision === "pending" && !item.approvable,
    );
    expect(blocked).toBeDefined();

    const reached: string[] = [];
    let cursor = nextPendingItemAfter(nodes, byId, -1);
    while (cursor !== null) {
      reached.push(cursor.item.id);
      cursor = nextPendingItemAfter(nodes, byId, cursor.index);
    }
    // Hiding it would be hidden work: it still blocks signing.
    expect(reached).toContain(blocked?.id);
  });

  it("stops at the end rather than wrapping", () => {
    const lastPending = [...nodes]
      .map((node, index) => ({ node, index }))
      .reverse()
      .find(({ node }) => byId.get(node.item_id ?? "")?.decision === "pending");
    expect(lastPending).toBeDefined();
    expect(nextPendingItemAfter(nodes, byId, lastPending?.index ?? 0)).toBeNull();
  });

  it("returns null when nothing is pending", () => {
    const signed = loadSessionFixture("ready-to-sign");
    const signedIds = indexItems(signed.items);
    expect(signed.items.every((item) => item.decision === "approved")).toBe(true);
    expect(nextPendingItemAfter(signed.nodes, signedIds, -1)).toBeNull();
  });

  it("returns null on an empty projection", () => {
    expect(nextPendingItemAfter([], new Map(), -1)).toBeNull();
    expect(previousPendingItemBefore([], new Map(), 0)).toBeNull();
  });

  it("finds the sole pending item, then nothing", () => {
    // One pending item, everything else already approved.
    const onlyPendingId = session.items.find((item) => item.decision === "pending")?.id;
    expect(onlyPendingId).toBeDefined();
    const trimmed = new Map<string, ReviewItemView>(
      session.items.map((item) => [
        item.id,
        item.id === onlyPendingId ? item : { ...item, decision: "approved" as const },
      ]),
    );

    const first = nextPendingItemAfter(nodes, trimmed, -1);
    expect(first?.item.id).toBe(onlyPendingId);
    expect(nextPendingItemAfter(nodes, trimmed, first?.index ?? 0)).toBeNull();
  });
});

describe("previousPendingItemBefore", () => {
  it("walks back over exactly the same set", () => {
    const forwards: number[] = [];
    for (
      let cursor = nextPendingItemAfter(nodes, byId, -1);
      cursor !== null;
      cursor = nextPendingItemAfter(nodes, byId, cursor.index)
    ) {
      forwards.push(cursor.index);
    }

    const backwards: number[] = [];
    for (
      let cursor = previousPendingItemBefore(nodes, byId, nodes.length);
      cursor !== null;
      cursor = previousPendingItemBefore(nodes, byId, cursor.index)
    ) {
      backwards.push(cursor.index);
    }

    expect(backwards.reverse()).toEqual(forwards);
  });

  it("stops at the beginning rather than wrapping", () => {
    const first = nextPendingItemAfter(nodes, byId, -1);
    expect(previousPendingItemBefore(nodes, byId, first?.index ?? 0)).toBeNull();
  });
});

describe("J and K", () => {
  it("visit every review item and no unchanged context row", () => {
    const visited: number[] = [];
    for (
      let cursor = nextReviewItemAfter(nodes, byId, -1);
      cursor !== null;
      cursor = nextReviewItemAfter(nodes, byId, cursor.index)
    ) {
      expect(cursor.node.reviewable).toBe(true);
      visited.push(cursor.index);
    }

    const reviewableIndices = nodes
      .map((node, index) => ({ node, index }))
      .filter(({ node }) => node.reviewable)
      .map(({ index }) => index);
    expect(visited).toEqual(reviewableIndices);
  });

  it("skips over a run of context rows in one step", () => {
    // Find a review item immediately followed by at least one context row.
    const start = nodes.findIndex(
      (node, index) => node.reviewable && nodes[index + 1]?.reviewable === false,
    );
    expect(start).toBeGreaterThan(-1);

    const next = nextReviewItemAfter(nodes, byId, start);
    expect(next).not.toBeNull();
    expect(next?.index).toBeGreaterThan(start + 1);
    for (let index = start + 1; index < (next?.index ?? 0); index += 1) {
      expect(nodeAt(index).reviewable).toBe(false);
    }
  });

  it("includes items that already have a decision, unlike advance", () => {
    const approved = session.items.find((item) => item.decision === "approved");
    const approvedIndex = indexOfItem(nodes, approved?.id ?? "");
    expect(approvedIndex).toBeGreaterThan(-1);

    const before = previousReviewItemBefore(nodes, byId, approvedIndex + 1);
    expect(before?.index).toBe(approvedIndex);
  });

  it("stops at both ends", () => {
    const first = nextReviewItemAfter(nodes, byId, -1);
    expect(previousReviewItemBefore(nodes, byId, first?.index ?? 0)).toBeNull();

    const lastIndex = nodes.reduce(
      (best, node, index) => (node.reviewable ? index : best),
      -1,
    );
    expect(nextReviewItemAfter(nodes, byId, lastIndex)).toBeNull();
  });
});

describe("feedback text", () => {
  it("rejects empty and whitespace-only drafts", () => {
    for (const draft of ["", " ", "\t", "\n", "  \n\t  "]) {
      expect(canSubmitFeedback(draft)).toBe(false);
    }
  });

  it("accepts any draft with a non-whitespace character", () => {
    expect(canSubmitFeedback("  x  ")).toBe(true);
    expect(normalizeFeedbackMessage("  x  ")).toBe("x");
  });

  it("keeps the reviewer's own line breaks", () => {
    expect(normalizeFeedbackMessage("  one\n\ntwo  ")).toBe("one\n\ntwo");
  });

  it("starts the composer from the item's current feedback", () => {
    const withFeedback = session.items.find((item) => item.feedback !== null);
    expect(feedbackDraftFor(withFeedback)).toBe(withFeedback?.feedback?.message);
    expect(feedbackDraftFor(null)).toBe("");
  });
});

describe("itemIdentity", () => {
  it("changes when the digest changes, so nothing survives a rescan", () => {
    const item = session.items[0];
    if (item === undefined) throw new Error("fixture has no items");
    const replacement = { ...item, digest: `${item.digest}-rescanned` };
    expect(itemIdentity(replacement)).not.toBe(itemIdentity(item));
  });

  it("changes when the feedback text changes", () => {
    const item = session.items[0];
    if (item === undefined) throw new Error("fixture has no items");
    expect(itemIdentity({ ...item, feedback: { message: "x" } })).not.toBe(itemIdentity(item));
  });
});

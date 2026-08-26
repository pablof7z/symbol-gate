/**
 * Approval, against the real generated `rust-nip29` session.
 *
 * The first suite in this file is the product's headline regression test. If
 * one test in this repository must never be deleted or weakened, it is
 * "approving one item leaves every other item byte-identical".
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { axe } from "vitest-axe";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { StaleWriteError } from "@/api/errors";
import type { MutationResult, ReviewItemView, SessionView } from "@/api/types";

import { ApproveButton } from "./ApproveButton";
import { indexItems, itemForNode, nextPendingItemAfter } from "./decisionModel";
import type { RelationKind } from "./testFixtures";
import {
  createFakeDecisionsApi,
  indexOfKey,
  itemAtKey,
  itemSnapshot,
  loadSessionFixture,
  relatedKeys,
} from "./testFixtures";

const fixture = loadSessionFixture("rust-nip29");

// ---------------------------------------------------------------------------
// A host that behaves the way the inspector will
// ---------------------------------------------------------------------------

interface HarnessProps {
  session: SessionView;
  api: ReturnType<typeof createFakeDecisionsApi>;
  startAt: number;
  /** Replaces the whole item list when a stale write is reported. */
  onStaleReplaceWith?: ReviewItemView[];
}

function ReviewHarness({ session, api, startAt, onStaleReplaceWith }: HarnessProps) {
  const [items, setItems] = useState<ReviewItemView[]>(session.items);
  const [revision, setRevision] = useState(session.revision);
  const [index, setIndex] = useState(startAt);

  // Refreshed after render: `onAdvance` reads it from inside a state updater,
  // where the props of this render are not available.
  const itemsRef = useRef(items);
  useEffect(() => {
    itemsRef.current = items;
  });

  const byId = useMemo(() => indexItems(items), [items]);
  const node = session.nodes[index] ?? null;
  const item = itemForNode(node, byId);

  const onMutated = useCallback((result: MutationResult) => {
    setRevision(result.revision);
    const changed = result.item;
    if (changed === null) return;
    // Exactly one row is replaced, mirroring `MutationResult`'s contract.
    setItems((previous) =>
      previous.map((candidate) => (candidate.id === changed.id ? changed : candidate)),
    );
  }, []);

  const onAdvance = useCallback(() => {
    setIndex((current) => {
      const next = nextPendingItemAfter(session.nodes, indexItems(itemsRef.current), current);
      return next === null ? current : next.index;
    });
  }, [session.nodes]);

  const onStale = useCallback(() => {
    if (onStaleReplaceWith === undefined) return;
    setItems(onStaleReplaceWith);
  }, [onStaleReplaceWith]);

  return (
    <div>
      <p data-testid="selected-key">{node?.key ?? "(none)"}</p>
      <p data-testid="selected-decision">{item?.decision ?? "(no item)"}</p>
      <ApproveButton
        item={item}
        node={node}
        revision={revision}
        api={api}
        onMutated={onMutated}
        onAdvance={onAdvance}
        onStale={onStale}
      />
    </div>
  );
}

function renderAt(key: string, api: ReturnType<typeof createFakeDecisionsApi>) {
  return render(<ReviewHarness session={fixture} api={api} startAt={indexOfKey(fixture, key)} />);
}

// ---------------------------------------------------------------------------
// 1. NO INHERITED APPROVAL
// ---------------------------------------------------------------------------

/**
 * Subjects chosen so that each named relationship has at least one *pending*
 * member in the fixture. A relative that was already approved could not prove
 * anything: it would look unchanged either way.
 */
const INHERITANCE_CASES: { kind: RelationKind; subjectKey: string }[] = [
  { kind: "parent", subjectKey: "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor" },
  { kind: "child", subjectKey: "rust::pkg:nmp-nip29/mod:group/enum:Membership" },
  { kind: "sibling", subjectKey: "rust::pkg:nmp-nip29/mod:identity/struct:PublicKey" },
  { kind: "label peer", subjectKey: "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup" },
  {
    kind: "type reference",
    subjectKey: "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Invited",
  },
];

describe("NO INHERITED APPROVAL", () => {
  it.each(INHERITANCE_CASES)(
    "approving one item does not approve its $kind",
    async ({ kind, subjectKey }) => {
      const subject = itemAtKey(fixture, subjectKey);
      expect(subject.decision).toBe("pending");

      // Precondition: the relationship exists in this fixture and at least one
      // of its members is still pending, so "unchanged" is a real claim.
      const relatives = relatedKeys(fixture, subjectKey, kind);
      expect(relatives.length).toBeGreaterThan(0);
      const relativeItems = relatives
        .map((key) => fixture.nodes.find((node) => node.key === key))
        .filter((node) => node?.item_id != null)
        .map((node) => fixture.items.find((item) => item.id === node?.item_id))
        .filter((item): item is ReviewItemView => item !== undefined);
      expect(relativeItems.some((item) => item.decision === "pending")).toBe(true);

      const before = itemSnapshot(fixture.items);
      const api = createFakeDecisionsApi(fixture);
      renderAt(subjectKey, api);

      await userEvent.click(screen.getByRole("button", { name: "Approve" }));
      await waitFor(() => {
        expect(api.calls).toHaveLength(1);
      });

      // (a) Exactly one request, naming exactly this one item digest.
      expect(api.calls).toEqual([
        {
          endpoint: "approve",
          body: {
            item_id: subject.id,
            item_digest: subject.digest,
            session_revision: fixture.revision,
          },
        },
      ]);

      // (b) Every other item in the session is byte-identical afterwards.
      const after = itemSnapshot(api.items());
      expect(after.size).toBe(before.size);
      for (const [id, serialized] of before) {
        if (id === subject.id) continue;
        expect(after.get(id)).toBe(serialized);
      }

      // (c) And, said the other way round for the relationship under test:
      // not one of these neighbours became approved.
      for (const relative of relativeItems) {
        if (relative.decision === "approved") continue;
        const now = api.items().find((item) => item.id === relative.id);
        expect(now?.decision).toBe(relative.decision);
        expect(now?.decision).not.toBe("approved");
      }

      // (d) The subject, and only the subject, moved.
      expect(api.items().find((item) => item.id === subject.id)?.decision).toBe("approved");
    },
  );

  it("approves one item per click and never in bulk", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt("rust::pkg:nmp-nip29/mod:cursor/struct:Cursor", api);

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    await waitFor(() => {
      expect(api.calls).toHaveLength(1);
    });

    const approvedCount = api.items().filter((item) => item.decision === "approved").length;
    const originallyApproved = fixture.items.filter((i) => i.decision === "approved").length;
    expect(approvedCount).toBe(originallyApproved + 1);
  });
});

// ---------------------------------------------------------------------------
// 2. Advance
// ---------------------------------------------------------------------------

describe("advance after approval", () => {
  it("moves to the next pending item in tree order", async () => {
    const api = createFakeDecisionsApi(fixture);
    const startKey = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";
    const startIndex = indexOfKey(fixture, startKey);
    const expected = nextPendingItemAfter(fixture.nodes, indexItems(fixture.items), startIndex);
    expect(expected).not.toBeNull();

    renderAt(startKey, api);
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-key")).toHaveTextContent(expected?.node.key ?? "");
    });
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
  });

  it("skips approved, feedback-requested and unchanged context rows", async () => {
    const api = createFakeDecisionsApi(fixture);
    const startKey = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";
    renderAt(startKey, api);

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });
    const landedKey = screen.getByTestId("selected-key").textContent ?? "";
    const landed = fixture.nodes.find((node) => node.key === landedKey);
    expect(landed?.reviewable).toBe(true);
  });

  it("stays put when it was the last pending item", async () => {
    // Everything approved except one item near the end of tree order.
    const lastPendingIndex = fixture.nodes.reduce((best, node, index) => {
      const item = fixture.items.find((candidate) => candidate.id === node.item_id);
      return item?.decision === "pending" ? index : best;
    }, -1);
    const lastPendingKey = fixture.nodes[lastPendingIndex]?.key ?? "";
    const subject = itemAtKey(fixture, lastPendingKey);

    const api = createFakeDecisionsApi(fixture);
    render(
      <ReviewHarness session={fixture} api={api} startAt={lastPendingIndex} />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("approved");
    });
    // Selection did not move, and nothing else was touched.
    expect(screen.getByTestId("selected-key")).toHaveTextContent(lastPendingKey);
    expect(api.calls.map((call) => call.body.item_id)).toEqual([subject.id]);
  });

  it("has nothing to advance to when no item is pending", () => {
    const signed = loadSessionFixture("ready-to-sign");
    expect(nextPendingItemAfter(signed.nodes, indexItems(signed.items), -1)).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// 3. Undo
// ---------------------------------------------------------------------------

describe("undo before signing", () => {
  it("returns exactly that item to pending and touches nothing else", async () => {
    const approved = fixture.items.find((item) => item.decision === "approved");
    expect(approved).toBeDefined();
    const key = fixture.nodes.find((node) => node.item_id === approved?.id)?.key ?? "";

    const before = itemSnapshot(fixture.items);
    const api = createFakeDecisionsApi(fixture);
    renderAt(key, api);

    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Undo approval" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });

    expect(api.calls).toEqual([
      {
        endpoint: "unapprove",
        body: {
          item_id: approved?.id,
          item_digest: approved?.digest,
          session_revision: fixture.revision,
        },
      },
    ]);

    const after = itemSnapshot(api.items());
    for (const [id, serialized] of before) {
      if (id === approved?.id) continue;
      expect(after.get(id)).toBe(serialized);
    }
  });

  it("does not advance selection", async () => {
    const approved = fixture.items.find((item) => item.decision === "approved");
    const key = fixture.nodes.find((node) => node.item_id === approved?.id)?.key ?? "";

    const api = createFakeDecisionsApi(fixture);
    renderAt(key, api);
    await userEvent.click(screen.getByRole("button", { name: "Undo approval" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });
    expect(screen.getByTestId("selected-key")).toHaveTextContent(key);
  });
});

// ---------------------------------------------------------------------------
// 4. Not approvable
// ---------------------------------------------------------------------------

describe("an item that is not approvable", () => {
  const blocked = fixture.items.find((item) => item.completeness.state === "missing_summary");
  const blockedKey = fixture.nodes.find((node) => node.item_id === blocked?.id)?.key ?? "";

  it("offers no enabled approve control", () => {
    expect(blocked?.approvable).toBe(false);
    const api = createFakeDecisionsApi(fixture);
    renderAt(blockedKey, api);

    expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
  });

  it("states the concrete missing requirement, not generic invalid-state prose", () => {
    if (blocked === undefined || blocked.completeness.state !== "missing_summary") {
      throw new Error("fixture has no missing_summary item");
    }
    const api = createFakeDecisionsApi(fixture);
    renderAt(blockedKey, api);

    const requirement = screen.getByText(/source-owned one-line summary/i);
    expect(requirement).toHaveTextContent(blocked.completeness.symbol_key);
    expect(requirement.textContent ?? "").not.toMatch(/invalid|error|something went wrong/i);
    // The requirement describes the fix in source; the app never writes one.
    expect(requirement).toHaveTextContent(/in source/i);
  });

  it("sends nothing when the disabled control is clicked", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(blockedKey, api);

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(api.calls).toHaveLength(0);
  });
});

// ---------------------------------------------------------------------------
// 5. No control at all where none belongs
// ---------------------------------------------------------------------------

describe("rows that expose no approval control", () => {
  it("renders nothing for an unchanged context symbol", () => {
    const context = fixture.nodes.find((node) => !node.reviewable);
    expect(context).toBeDefined();
    const api = createFakeDecisionsApi(fixture);
    renderAt(context?.key ?? "", api);

    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("(no item)");
  });

  it("renders nothing for a symbol outside the projection", () => {
    // Type navigation can land on a symbol the projection has no row for: the
    // inspector shows it read-only, with no item and no node.
    const { container } = render(
      <ApproveButton item={null} node={null} revision={fixture.revision} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("renders nothing while feedback is attached", () => {
    const withFeedback = fixture.items.find((item) => item.decision === "feedback_requested");
    const key = fixture.nodes.find((node) => node.item_id === withFeedback?.id)?.key ?? "";
    const api = createFakeDecisionsApi(fixture);
    renderAt(key, api);

    expect(screen.queryByRole("button", { name: /approve/i })).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// 6. Never optimistic
// ---------------------------------------------------------------------------

describe("the core is the authority", () => {
  const subjectKey = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";

  it("does not show the item as approved until the server has answered", async () => {
    const subject = itemAtKey(fixture, subjectKey);
    const api = createFakeDecisionsApi(fixture);
    api.hold();
    renderAt(subjectKey, api);

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    // In flight: the control reports work, never a decision.
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Approving…" })).toBeDisabled();
    });
    expect(screen.getByTestId("selected-key")).toHaveTextContent(subjectKey);
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    expect(screen.queryByText(/approved in this review session/i)).toBeNull();
    expect(api.items().find((item) => item.id === subject.id)?.decision).toBe("pending");

    api.release();
    await waitFor(() => {
      expect(api.items().find((item) => item.id === subject.id)?.decision).toBe("approved");
    });
    // The decision landed and selection moved on to the next pending item.
    await waitFor(() => {
      expect(screen.getByTestId("selected-key")).not.toHaveTextContent(subjectKey);
    });
  });

  it("reverts cleanly when the mutation fails", async () => {
    const subject = itemAtKey(fixture, subjectKey);
    const api = createFakeDecisionsApi(fixture);
    api.failNext({
      endpoint: "approve",
      error: new StaleWriteError("session_stale", "The review session has moved on."),
    });

    renderAt(subjectKey, api);
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
    });
    // Selection did not move, the row is still pending, and nothing was written.
    expect(screen.getByTestId("selected-key")).toHaveTextContent(subjectKey);
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    expect(api.items().find((item) => item.id === subject.id)?.decision).toBe("pending");
  });
});

// ---------------------------------------------------------------------------
// 7. Stale writes
// ---------------------------------------------------------------------------

describe("a 409 session_stale on approve", () => {
  const subjectKey = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";

  it("says the session moved on, inline, without a modal", async () => {
    const api = createFakeDecisionsApi(fixture);
    api.failNext({
      endpoint: "approve",
      error: new StaleWriteError("session_stale", "The review session has moved on."),
    });

    renderAt(subjectKey, api);
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent(/session moved on/i);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    // Never retried: a retried approval against a changed session is the exact
    // bug the digest protocol exists to prevent.
    expect(api.calls).toHaveLength(1);
  });

  it("never shows the stale approval on the replacement digest", async () => {
    const subject = itemAtKey(fixture, subjectKey);

    // What a rescan produced: the same symbol, a different digest, still pending.
    const replacement: ReviewItemView[] = fixture.items.map((item) =>
      item.id === subject.id
        ? { ...item, digest: `${subject.digest}-after-rescan`, decision: "pending" as const }
        : item,
    );

    const api = createFakeDecisionsApi(fixture);
    api.failNext({
      endpoint: "approve",
      error: new StaleWriteError("session_stale", "The review session has moved on."),
    });

    render(
      <ReviewHarness
        session={fixture}
        api={api}
        startAt={indexOfKey(fixture, subjectKey)}
        onStaleReplaceWith={replacement}
      />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });
    // The replacement carries a different digest, and nothing about the refused
    // approval survives onto it — not the decision, and not the failure line,
    // which spoke about a digest that no longer exists.
    expect(screen.queryByText(/approved in this review session/i)).toBeNull();
    expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
    expect(screen.queryByRole("status")).toBeNull();
    expect(api.calls).toHaveLength(1);
  });

  it("drops a second click while a mutation is in flight", async () => {
    const subject = itemAtKey(fixture, subjectKey);
    const api = createFakeDecisionsApi(fixture);
    api.hold();
    renderAt(subjectKey, api);

    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    await userEvent.click(screen.getByRole("button", { name: "Approving…" }));

    api.release();
    await waitFor(() => {
      expect(api.items().find((item) => item.id === subject.id)?.decision).toBe("approved");
    });
    expect(api.calls).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// 8. Accessibility
// ---------------------------------------------------------------------------

describe("accessibility", () => {
  beforeEach(() => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("has no axe violations for the approve control", async () => {
    const api = createFakeDecisionsApi(fixture);
    const { container } = renderAt("rust::pkg:nmp-nip29/mod:cursor/struct:Cursor", api);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no axe violations for the blocked control and its requirement", async () => {
    const blocked = fixture.items.find((item) => item.completeness.state === "missing_summary");
    const key = fixture.nodes.find((node) => node.item_id === blocked?.id)?.key ?? "";
    const api = createFakeDecisionsApi(fixture);
    const { container } = renderAt(key, api);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("does not rely on colour alone to report an approved decision", () => {
    const approved = fixture.items.find((item) => item.decision === "approved");
    const key = fixture.nodes.find((node) => node.item_id === approved?.id)?.key ?? "";
    const api = createFakeDecisionsApi(fixture);
    renderAt(key, api);

    expect(screen.getByText(/^approved\.$/i)).toBeInTheDocument();
  });
});

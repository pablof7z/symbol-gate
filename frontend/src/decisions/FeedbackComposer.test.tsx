/**
 * Feedback, presets, and the rule that is easiest to get wrong:
 * **clearing feedback returns an item to pending, never to approved.**
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { axe } from "vitest-axe";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { MutationResult, Preset, ReviewItemView, SessionView } from "@/api/types";

import { FeedbackComposer } from "./FeedbackComposer";
import type { FeedbackComposerHandle } from "./FeedbackComposer";
import { indexItems, itemForNode, nextPendingItemAfter } from "./decisionModel";
import {
  createFakeDecisionsApi,
  indexOfKey,
  itemAtKey,
  itemSnapshot,
  loadSessionFixture,
} from "./testFixtures";

const fixture = loadSessionFixture("rust-nip29");

const PENDING_KEY = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";
const FEEDBACK_KEY =
  fixture.nodes.find(
    (node) =>
      fixture.items.find((item) => item.id === node.item_id)?.decision === "feedback_requested",
  )?.key ?? "";

/** The presets a reviewer already saved, as `GET /presets` would answer. */
const SAVED_PRESETS: Preset[] = [
  { id: "p1", text: "Add examples to illustrate this further." },
  { id: "p2", text: "Explain why this needs to exist instead of using an existing concept." },
  { id: "p3", text: "Find a name that makes the role obvious without this extra terminology." },
];

// Radix and cmdk reach for browser APIs that jsdom does not implement. These
// are the minimum stubs that let a Popover open and a Command list render.
beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.hasPointerCapture = vi.fn(() => false);
  Element.prototype.setPointerCapture = vi.fn();
  Element.prototype.releasePointerCapture = vi.fn();
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

interface HarnessProps {
  session: SessionView;
  api: ReturnType<typeof createFakeDecisionsApi>;
  startAt: number;
  composerRef?: React.Ref<FeedbackComposerHandle>;
}

function ReviewHarness({ session, api, startAt, composerRef }: HarnessProps) {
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

  return (
    <div>
      <p data-testid="selected-key">{node?.key ?? "(none)"}</p>
      <p data-testid="selected-decision">{item?.decision ?? "(no item)"}</p>
      <FeedbackComposer
        ref={composerRef}
        item={item}
        revision={revision}
        api={api}
        onMutated={onMutated}
        onAdvance={onAdvance}
      />
    </div>
  );
}

function renderAt(key: string, api: ReturnType<typeof createFakeDecisionsApi>) {
  return render(<ReviewHarness session={fixture} api={api} startAt={indexOfKey(fixture, key)} />);
}

/**
 * The composer's editor, opening it first when it is collapsed.
 *
 * Approving is the common case by a wide margin, so the composer is a button
 * until it is asked for. Every test below is about what happens once a reviewer
 * has asked, so opening it is setup rather than the behaviour under test — the
 * collapsed state has its own tests.
 */
function composer(): HTMLTextAreaElement {
  const existing = screen.queryByLabelText("Feedback");
  if (existing !== null) return existing as HTMLTextAreaElement;
  fireEvent.click(screen.getByRole("button", { name: "Request changes…" }));
  return screen.getByLabelText("Feedback") as HTMLTextAreaElement;
}

// ---------------------------------------------------------------------------
// Submitting
// ---------------------------------------------------------------------------

describe("submitting feedback", () => {
  it("attaches it to that exact item and advances", async () => {
    const subject = itemAtKey(fixture, PENDING_KEY);
    const before = itemSnapshot(fixture.items);
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "Name this after what it returns.");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(api.calls).toHaveLength(1);
    });

    // One item, one digest, one revision — the same guard approval carries.
    expect(api.calls[0]).toEqual({
      endpoint: "feedback",
      body: {
        item_id: subject.id,
        item_digest: subject.digest,
        session_revision: fixture.revision,
        message: "Name this after what it returns.",
      },
    });

    const after = itemSnapshot(api.items());
    for (const [id, serialized] of before) {
      if (id === subject.id) continue;
      expect(after.get(id)).toBe(serialized);
    }
    expect(api.items().find((item) => item.id === subject.id)?.decision).toBe(
      "feedback_requested",
    );

    // Selection advanced to the next pending item in tree order.
    await waitFor(() => {
      expect(screen.getByTestId("selected-key")).not.toHaveTextContent(PENDING_KEY);
    });
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
  });

  it("trims the ends and keeps the reviewer's own line breaks", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "  one{Enter}{Enter}two  ");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(api.calls).toHaveLength(1);
    });
    expect(api.calls[0]?.body.message).toBe("one\n\ntwo");
  });

  it("refuses an empty draft", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    composer();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(api.calls).toHaveLength(0);
  });

  it("refuses a whitespace-only draft", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "   {Enter}  \t ");
    expect(composer().value.trim()).toBe("");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(api.calls).toHaveLength(0);
  });

  it("re-enables submission as soon as one real character is typed", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "  ");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await userEvent.type(composer(), "x");
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  });
});

// ---------------------------------------------------------------------------
// Existing feedback
// ---------------------------------------------------------------------------

describe("existing feedback", () => {
  it("is shown and editable", async () => {
    const existing = itemAtKey(fixture, FEEDBACK_KEY);
    expect(existing.feedback).not.toBeNull();

    const api = createFakeDecisionsApi(fixture);
    renderAt(FEEDBACK_KEY, api);

    expect(composer()).toHaveValue(existing.feedback?.message ?? "");
    expect(screen.getByRole("button", { name: "Update feedback" })).toBeEnabled();

    await userEvent.clear(composer());
    await userEvent.type(composer(), "Sharper this time.");
    await userEvent.click(screen.getByRole("button", { name: "Update feedback" }));

    await waitFor(() => {
      expect(api.calls).toHaveLength(1);
    });
    expect(api.calls[0]?.body.message).toBe("Sharper this time.");
    expect(api.items().find((item) => item.id === existing.id)?.feedback?.message).toBe(
      "Sharper this time.",
    );
  });

  it("says plainly that the item is not approved while feedback stands", () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(FEEDBACK_KEY, api);
    expect(screen.getByText(/changes requested/i)).toBeInTheDocument();
  });
});

// ---------------------------------------------------------------------------
// Clearing — the one that must never approve
// ---------------------------------------------------------------------------

describe("clearing feedback", () => {
  it("returns the item to PENDING and never to approved", async () => {
    const existing = itemAtKey(fixture, FEEDBACK_KEY);
    const before = itemSnapshot(fixture.items);
    const api = createFakeDecisionsApi(fixture);
    renderAt(FEEDBACK_KEY, api);

    await userEvent.click(screen.getByRole("button", { name: "Clear feedback" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });

    const now = api.items().find((item) => item.id === existing.id);
    expect(now?.decision).toBe("pending");
    expect(now?.decision).not.toBe("approved");
    expect(now?.feedback).toBeNull();

    expect(api.calls).toEqual([
      {
        endpoint: "clear_feedback",
        body: {
          item_id: existing.id,
          item_digest: existing.digest,
          session_revision: fixture.revision,
        },
      },
    ]);

    // Nothing else moved either.
    const after = itemSnapshot(api.items());
    for (const [id, serialized] of before) {
      if (id === existing.id) continue;
      expect(after.get(id)).toBe(serialized);
    }
  });

  it("leaves selection where it is", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(FEEDBACK_KEY, api);

    await userEvent.click(screen.getByRole("button", { name: "Clear feedback" }));
    await waitFor(() => {
      expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
    });
    expect(screen.getByTestId("selected-key")).toHaveTextContent(FEEDBACK_KEY);
  });

  it("is not offered when there is no feedback to clear", () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);
    expect(screen.queryByRole("button", { name: "Clear feedback" })).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

describe("feedback presets", () => {
  async function openPresets() {
    await userEvent.click(screen.getByRole("button", { name: "Feedback presets" }));
    return screen.findByRole("dialog", { name: "Feedback presets" });
  }

  it("inserts the chosen text into the composer and submits nothing", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    const popover = await openPresets();
    const chosen = SAVED_PRESETS[0];
    if (chosen === undefined) throw new Error("no preset");
    await userEvent.click(await within(popover).findByText(chosen.text));

    await waitFor(() => {
      expect(composer()).toHaveValue(chosen.text);
    });

    // The whole point: it is a starting sentence, not a decision.
    expect(api.calls).toHaveLength(0);
    expect(api.requestFeedback).not.toHaveBeenCalled();
    expect(api.items()).toEqual(fixture.items);
  });

  it("leaves the inserted text editable before submission", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    const popover = await openPresets();
    const chosen = SAVED_PRESETS[0];
    if (chosen === undefined) throw new Error("no preset");
    await userEvent.click(await within(popover).findByText(chosen.text));
    await waitFor(() => {
      expect(composer()).toHaveValue(chosen.text);
    });

    await userEvent.type(composer(), " Two of them.");
    expect(composer()).toHaveValue(`${chosen.text} Two of them.`);
    expect(api.calls).toHaveLength(0);
  });

  it("filters the list as the reviewer searches", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    const popover = await openPresets();
    await within(popover).findByText(SAVED_PRESETS[0]?.text ?? "");
    await userEvent.type(
      within(popover).getByPlaceholderText("Search feedback presets"),
      "terminology",
    );

    await waitFor(() => {
      expect(within(popover).queryByText(SAVED_PRESETS[0]?.text ?? "")).toBeNull();
    });
    expect(within(popover).getByText(SAVED_PRESETS[2]?.text ?? "")).toBeInTheDocument();
  });

  it("saves the current text as a preset without touching review state", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "Say what happens when this is empty.");
    const popover = await openPresets();
    await userEvent.click(
      within(popover).getByRole("button", { name: /save current text as a preset/i }),
    );

    await waitFor(() => {
      expect(api.savePresets).toHaveBeenCalledTimes(1);
    });
    expect(api.presets().map((preset) => preset.text)).toEqual([
      ...SAVED_PRESETS.map((preset) => preset.text),
      "Say what happens when this is empty.",
    ]);

    // Not one review mutation, and not one item changed.
    expect(api.calls).toHaveLength(0);
    expect(api.items()).toEqual(fixture.items);
    expect(screen.getByTestId("selected-decision")).toHaveTextContent("pending");
  });

  it("does not offer to save an empty draft", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    const popover = await openPresets();
    expect(
      within(popover).getByRole("button", { name: /save current text as a preset/i }),
    ).toBeDisabled();
  });

  it("does not save the same sentence twice", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), SAVED_PRESETS[0]?.text ?? "");
    const popover = await openPresets();

    await waitFor(() => {
      expect(within(popover).getByRole("button", { name: /already saved/i })).toBeDisabled();
    });
    expect(api.savePresets).not.toHaveBeenCalled();
  });

  it("asks the server for the list rather than hard-coding defaults", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: [] });
    renderAt(PENDING_KEY, api);

    expect(api.getPresets).not.toHaveBeenCalled();
    const popover = await openPresets();
    await waitFor(() => {
      expect(api.getPresets).toHaveBeenCalledTimes(1);
    });
    expect(within(popover).getByText(/no saved preset matches/i)).toBeInTheDocument();
  });
});

// ---------------------------------------------------------------------------
// Focus and selection changes
// ---------------------------------------------------------------------------

describe("focus and selection", () => {
  it("focuses the textarea when the F shortcut asks it to", async () => {
    const api = createFakeDecisionsApi(fixture);
    const handle: { current: FeedbackComposerHandle | null } = { current: null };
    render(
      <ReviewHarness
        session={fixture}
        api={api}
        startAt={indexOfKey(fixture, PENDING_KEY)}
        composerRef={handle}
      />,
    );

    expect(composer()).not.toHaveFocus();
    handle.current?.focus();
    await waitFor(() => {
      expect(composer()).toHaveFocus();
    });
  });

  it("never carries a draft from one item onto another", async () => {
    const api = createFakeDecisionsApi(fixture);
    renderAt(PENDING_KEY, api);

    await userEvent.type(composer(), "meant for this symbol only");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(screen.getByTestId("selected-key")).not.toHaveTextContent(PENDING_KEY);
    });
    expect(composer()).toHaveValue("");
  });

  it("renders nothing when the selection is not a review item", () => {
    const { container } = render(
      <FeedbackComposer item={null} revision={fixture.revision} />,
    );
    expect(container).toBeEmptyDOMElement();
  });
});

// ---------------------------------------------------------------------------
// Accessibility
// ---------------------------------------------------------------------------

describe("accessibility", () => {
  beforeEach(() => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("has no axe violations for the composer", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    const { container } = renderAt(PENDING_KEY, api);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no axe violations for the composer with existing feedback", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    const { container } = renderAt(FEEDBACK_KEY, api);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no axe violations for the preset popover", async () => {
    const api = createFakeDecisionsApi(fixture, { presets: SAVED_PRESETS });
    renderAt(PENDING_KEY, api);

    await userEvent.click(screen.getByRole("button", { name: "Feedback presets" }));
    const popover = await screen.findByRole("dialog", { name: "Feedback presets" });
    await within(popover).findByText(SAVED_PRESETS[0]?.text ?? "");

    expect(await axe(popover)).toHaveNoViolations();
  });
});

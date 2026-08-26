/**
 * The review keyboard, and — mostly — the guards around it.
 *
 * The single most important assertion in this file is that a reviewer typing
 * the word "approve" into the feedback composer approves nothing.
 */

import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { indexItems, nextReviewItemAfter, previousReviewItemBefore } from "./decisionModel";
import { loadSessionFixture } from "./testFixtures";
import { isEditableTarget, shouldIgnoreShortcut, useShortcuts } from "./useShortcuts";
import type { ShortcutHandlers } from "./useShortcuts";

const fixture = loadSessionFixture("rust-nip29");

function makeHandlers() {
  return {
    onApprove: vi.fn(),
    onFeedback: vi.fn(),
    onNextItem: vi.fn(),
    onPreviousItem: vi.fn(),
    onSearch: vi.fn(),
    onNotes: vi.fn(),
    onEscape: vi.fn(),
  } satisfies Required<ShortcutHandlers>;
}

type Handlers = ReturnType<typeof makeHandlers>;

function totalCalls(handlers: Handlers): number {
  return Object.values(handlers).reduce((sum, fn) => sum + fn.mock.calls.length, 0);
}

/** The application, in miniature: a keyboard, a textarea, an input, a palette. */
function Harness({ handlers, enabled = true }: { handlers: Handlers; enabled?: boolean }) {
  useShortcuts({ ...handlers, enabled });
  return (
    <div>
      <button type="button">a plain button</button>
      <textarea aria-label="Feedback" defaultValue="" />
      <input aria-label="Label name" />
      <div aria-label="Note body" contentEditable role="textbox" tabIndex={0} suppressContentEditableWarning />
      {/* What F-SEARCH's `Command` palette renders: cmdk stamps `cmdk-root`. */}
      <div cmdk-root="" role="dialog" aria-label="Search">
        <input aria-label="Search symbols" />
        <div tabIndex={0} aria-label="A result row" role="option" aria-selected="false" />
      </div>
      {/* Any other worker's opt-out. */}
      <div data-shortcuts="off">
        <button type="button">inside an opted-out region</button>
      </div>
    </div>
  );
}

const LETTER_KEYS = ["a", "f", "j", "k", "n", "/"] as const;

describe("the shortcuts themselves", () => {
  it("fires each action from the document body", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    await userEvent.keyboard("a");
    expect(handlers.onApprove).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("f");
    expect(handlers.onFeedback).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("j");
    expect(handlers.onNextItem).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("k");
    expect(handlers.onPreviousItem).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("n");
    expect(handlers.onNotes).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("/");
    expect(handlers.onSearch).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("{Escape}");
    expect(handlers.onEscape).toHaveBeenCalledTimes(1);
  });

  it("accepts the shifted capitals a keyboard actually produces", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    await userEvent.keyboard("{Shift>}a{/Shift}");
    expect(handlers.onApprove).toHaveBeenCalledTimes(1);
  });

  it("fires from a focused non-editable control", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    screen.getByRole("button", { name: "a plain button" }).focus();
    await userEvent.keyboard("a");
    expect(handlers.onApprove).toHaveBeenCalledTimes(1);
  });

  it("claims the key so the browser does not also act on it", () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    // `/` opens quick-find in Firefox and swallows every keystroke after it.
    const event = new KeyboardEvent("keydown", { key: "/", bubbles: true, cancelable: true });
    document.body.dispatchEvent(event);
    expect(handlers.onSearch).toHaveBeenCalledTimes(1);
    expect(event.defaultPrevented).toBe(true);
  });

  it("does nothing at all when disabled", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} enabled={false} />);

    await userEvent.keyboard("afjkn/{Escape}");
    expect(totalCalls(handlers)).toBe(0);
  });

  it("unbinds on unmount", async () => {
    const handlers = makeHandlers();
    const { unmount } = render(<Harness handlers={handlers} />);
    unmount();

    await userEvent.keyboard("a");
    expect(totalCalls(handlers)).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// The guards
// ---------------------------------------------------------------------------

describe("shortcuts never fire while the reviewer is typing", () => {
  it.each(LETTER_KEYS)("ignores %s typed into a textarea", async (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    const textarea = screen.getByLabelText("Feedback");
    textarea.focus();
    await userEvent.keyboard(key);

    expect(totalCalls(handlers)).toBe(0);
    expect(textarea).toHaveValue(key);
  });

  it("lets a reviewer type the word 'approve' into feedback without approving", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    const textarea = screen.getByLabelText("Feedback");
    textarea.focus();
    await userEvent.keyboard("approve/reject a name for this, then find a joke about k");

    expect(totalCalls(handlers)).toBe(0);
    expect(textarea).toHaveValue("approve/reject a name for this, then find a joke about k");
  });

  it.each(LETTER_KEYS)("ignores %s typed into a text input", async (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    screen.getByLabelText("Label name").focus();
    await userEvent.keyboard(key);
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores %s typed into a contenteditable region", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    fireEvent.keyDown(screen.getByLabelText("Note body"), { key });
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores %s typed into the search palette's input", async (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    screen.getByLabelText("Search symbols").focus();
    await userEvent.keyboard(key);
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores %s pressed on a search palette result row", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    // Not an input, but still inside the palette: `cmdk-root` covers the subtree.
    fireEvent.keyDown(screen.getByLabelText("A result row"), { key });
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores %s inside a region marked data-shortcuts=off", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    fireEvent.keyDown(screen.getByRole("button", { name: "inside an opted-out region" }), { key });
    expect(totalCalls(handlers)).toBe(0);
  });
});

describe("shortcuts never fire with a modifier held", () => {
  it.each(LETTER_KEYS)("ignores Cmd+%s", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);
    fireEvent.keyDown(document.body, { key, metaKey: true });
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores Ctrl+%s", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);
    fireEvent.keyDown(document.body, { key, ctrlKey: true });
    expect(totalCalls(handlers)).toBe(0);
  });

  it.each(LETTER_KEYS)("ignores Alt+%s", (key) => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);
    fireEvent.keyDown(document.body, { key, altKey: true });
    expect(totalCalls(handlers)).toBe(0);
  });

  it("leaves Cmd+F for the browser's own find", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);
    await userEvent.keyboard("{Meta>}f{/Meta}");
    expect(handlers.onFeedback).not.toHaveBeenCalled();
  });

  it("ignores Escape with a modifier held", () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);
    fireEvent.keyDown(document.body, { key: "Escape", metaKey: true });
    expect(handlers.onEscape).not.toHaveBeenCalled();
  });
});

describe("other guards", () => {
  it("ignores an auto-repeating held key, so a held A cannot approve a run", () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    fireEvent.keyDown(document.body, { key: "a" });
    fireEvent.keyDown(document.body, { key: "a", repeat: true });
    fireEvent.keyDown(document.body, { key: "a", repeat: true });

    expect(handlers.onApprove).toHaveBeenCalledTimes(1);
  });

  it("ignores an event something downstream already handled", () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    const event = new KeyboardEvent("keydown", { key: "a", bubbles: true, cancelable: true });
    event.preventDefault();
    document.body.dispatchEvent(event);
    expect(handlers.onApprove).not.toHaveBeenCalled();
  });

  it("still delivers Escape while the reviewer is typing", async () => {
    const handlers = makeHandlers();
    render(<Harness handlers={handlers} />);

    // Escape is not a typed character; closing the thing you are typing in is
    // exactly what it is for.
    screen.getByLabelText("Feedback").focus();
    await userEvent.keyboard("{Escape}");
    expect(handlers.onEscape).toHaveBeenCalledTimes(1);
    expect(handlers.onApprove).not.toHaveBeenCalled();
  });

  it("does nothing for a key with no handler bound", async () => {
    render(<HarnessWithOnlyApprove />);
    await userEvent.keyboard("f");
    // No assertion needed beyond not throwing; the absence of `onFeedback` must
    // not be a crash.
    expect(screen.getByTestId("approvals")).toHaveTextContent("0");
  });
});

function HarnessWithOnlyApprove() {
  const [count, setCount] = useState(0);
  useShortcuts({
    onApprove: () => {
      setCount((c) => c + 1);
    },
  });
  return <p data-testid="approvals">{count}</p>;
}

// ---------------------------------------------------------------------------
// The predicates, directly
// ---------------------------------------------------------------------------

describe("isEditableTarget / shouldIgnoreShortcut", () => {
  it("recognises the editable elements and nothing else", () => {
    render(<Harness handlers={makeHandlers()} />);

    expect(isEditableTarget(screen.getByLabelText("Feedback"))).toBe(true);
    expect(isEditableTarget(screen.getByLabelText("Label name"))).toBe(true);
    expect(isEditableTarget(screen.getByLabelText("Note body"))).toBe(true);
    expect(isEditableTarget(screen.getByLabelText("Search symbols"))).toBe(true);
    expect(isEditableTarget(screen.getByRole("button", { name: "a plain button" }))).toBe(false);
    expect(isEditableTarget(null)).toBe(false);
  });

  it("does not blanket-block every dialog, so the narrow-screen Sheet still works", () => {
    const { container } = render(
      <div role="dialog" aria-label="Selected symbol">
        <button type="button">Approve</button>
      </div>,
    );
    const button = container.querySelector("button");
    expect(button).not.toBeNull();
    expect(isEditableTarget(button)).toBe(false);
  });

  it("reports every reason to ignore an event", () => {
    const base = { bubbles: true, cancelable: true };
    expect(shouldIgnoreShortcut(new KeyboardEvent("keydown", { ...base, key: "a" }))).toBe(false);
    expect(
      shouldIgnoreShortcut(new KeyboardEvent("keydown", { ...base, key: "a", metaKey: true })),
    ).toBe(true);
    expect(
      shouldIgnoreShortcut(new KeyboardEvent("keydown", { ...base, key: "a", repeat: true })),
    ).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// J and K over the real projection
// ---------------------------------------------------------------------------

describe("J and K over the real projection", () => {
  function TreeKeyboard() {
    const byId = indexItems(fixture.items);
    const [index, setIndex] = useState(-1);
    useShortcuts({
      onNextItem: () => {
        setIndex((current) => nextReviewItemAfter(fixture.nodes, byId, current)?.index ?? current);
      },
      onPreviousItem: () => {
        setIndex(
          (current) => previousReviewItemBefore(fixture.nodes, byId, current)?.index ?? current,
        );
      },
    });
    return (
      <p data-testid="index">
        {index === -1 ? "(none)" : (fixture.nodes[index]?.key ?? "(none)")}
      </p>
    );
  }

  it("never lands on an unchanged context row", async () => {
    render(<TreeKeyboard />);
    const reviewableKeys = fixture.nodes.filter((node) => node.reviewable).map((node) => node.key);

    const visited: string[] = [];
    for (let press = 0; press < reviewableKeys.length + 3; press += 1) {
      await userEvent.keyboard("j");
      const shown = screen.getByTestId("index").textContent ?? "";
      if (visited[visited.length - 1] !== shown) visited.push(shown);
    }

    expect(visited).toEqual(reviewableKeys);
    for (const key of visited) {
      expect(fixture.nodes.find((node) => node.key === key)?.reviewable).toBe(true);
    }
  });

  it("walks back over the same rows and stops at the top", async () => {
    render(<TreeKeyboard />);
    const reviewableKeys = fixture.nodes.filter((node) => node.reviewable).map((node) => node.key);

    await userEvent.keyboard("jjjj");
    await waitFor(() => {
      expect(screen.getByTestId("index")).toHaveTextContent(reviewableKeys[3] ?? "");
    });

    await userEvent.keyboard("kkk");
    expect(screen.getByTestId("index")).toHaveTextContent(reviewableKeys[0] ?? "");

    // At the top, `K` stops rather than wrapping to the bottom.
    await userEvent.keyboard("kk");
    expect(screen.getByTestId("index")).toHaveTextContent(reviewableKeys[0] ?? "");
  });
});

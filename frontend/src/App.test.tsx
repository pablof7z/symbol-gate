/**
 * The shell's own wiring, and only that.
 *
 * Every region here has its own test file; what cannot be tested anywhere else
 * is whether this file connects them. The narrow-viewport inspector is exactly
 * that kind of bug: `SplitLayout` had the Sheet, `useInspectorSheet` has the
 * rule, and a reviewer on a phone still saw nothing because the shell passed
 * neither to the other.
 */

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ReviewApiClient } from "@/api/client";
import type {
  EventStreamHandlers,
  EventStreamSubscription,
} from "@/api/events";
import type { SessionResponse } from "@/api/types";
import { installViewport } from "@/inspector/testSupport";
import { selectionStore } from "@/state/selection";
import { createSessionStore, type SessionStore } from "@/state/session";

import { App } from "./App";
import edgeCasesJson from "../fixtures/edge-cases.json";

const EDGE_CASES = edgeCasesJson as unknown as SessionResponse;

/** The stream the shell opens on mount. It never delivers an event here. */
function makeStream(): (handlers: EventStreamHandlers) => EventStreamSubscription {
  return () => ({
    get state() {
      return "open" as const;
    },
    close() {},
  });
}

function makeStore(): SessionStore {
  const api = {
    getSession: vi.fn(async () => EDGE_CASES),
    getSymbol: vi.fn(),
    getNote: vi.fn(),
    getPresets: vi.fn(),
    approveItem: vi.fn(),
    unapproveItem: vi.fn(),
    requestFeedback: vi.fn(),
    clearFeedback: vi.fn(),
    saveNote: vi.fn(),
    setLabels: vi.fn(),
    savePresets: vi.fn(),
    rescan: vi.fn(),
    sign: vi.fn(),
  };
  return createSessionStore({
    api: api as unknown as ReviewApiClient,
    subscribe: makeStream(),
  });
}

let restoreViewport: () => void = () => {};

/** Render the shell at a viewport width and wait for the tree. */
async function renderShell(narrow: boolean) {
  restoreViewport = installViewport(narrow);
  const store = makeStore();
  const view = render(<App store={store} />);
  await waitFor(() => {
    expect(screen.getAllByRole("treeitem").length).toBeGreaterThan(0);
  });
  return view;
}

function rows(): HTMLElement[] {
  return screen.getAllByRole("treeitem");
}

/** The Sheet, or `null`. It renders through a portal, outside the container. */
function sheet(): HTMLElement | null {
  return screen.queryByTestId("inspector-sheet");
}

/** The symbol the panel is describing, wherever the panel currently is. */
function inspectedKey(): string | null {
  return screen.getByTestId("inspector").getAttribute("data-symbol-key");
}

beforeEach(() => {
  selectionStore.reset();
  window.localStorage.clear();
});

afterEach(() => {
  restoreViewport();
  restoreViewport = () => {};
});

describe("the shell on a narrow viewport", () => {
  it("opens the inspector Sheet on the symbol a tapped row selects", async () => {
    await renderShell(true);
    expect(sheet()).toBeNull();

    const row = rows()[0];
    if (row === undefined) throw new Error("the tree rendered no rows");
    const key = row.dataset.key;
    await userEvent.click(row);

    const opened = sheet();
    expect(opened).not.toBeNull();
    expect(within(opened as HTMLElement).getByTestId("inspector")).toHaveAttribute(
      "data-symbol-key",
      key,
    );
  });

  it("keeps the selection when the Sheet is dismissed", async () => {
    await renderShell(true);
    const row = rows()[0];
    if (row === undefined) throw new Error("the tree rendered no rows");
    const key = row.dataset.key;
    await userEvent.click(row);

    await userEvent.click(screen.getByRole("button", { name: "Close" }));

    await waitFor(() => {
      expect(sheet()).toBeNull();
    });
    // The narrow layout renders the panel only inside the Sheet, so dismissing
    // it unmounts the panel — and leaves the selection exactly where it was.
    expect(screen.queryByTestId("inspector")).toBeNull();
    const stillSelected = rows().find(
      (row) => row.getAttribute("aria-selected") === "true",
    );
    expect(stillSelected?.dataset.key).toBe(key);
  });

  it("shows the inspector again when the dismissed row is tapped again", async () => {
    await renderShell(true);
    const row = rows()[0];
    if (row === undefined) throw new Error("the tree rendered no rows");
    await userEvent.click(row);
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(sheet()).toBeNull();
    });

    // Selecting what is already selected changes no key, so only the act of
    // tapping can reopen this.
    await userEvent.click(rows()[0] as HTMLElement);

    expect(sheet()).not.toBeNull();
  });

  it("moves the Sheet to the next symbol rather than closing it", async () => {
    await renderShell(true);
    // `J` is the review-item advance, and it is the same call the shell makes
    // after a decision lands.
    await userEvent.keyboard("j");
    const first = inspectedKey();
    expect(sheet()).not.toBeNull();
    expect(first).not.toBeNull();

    await userEvent.keyboard("j");

    expect(sheet()).not.toBeNull();
    expect(inspectedKey()).not.toBe(first);
  });

  it("puts the decision controls inside the Sheet", async () => {
    await renderShell(true);
    await userEvent.keyboard("j");

    const opened = sheet();
    expect(opened).not.toBeNull();
    const panel = within(opened as HTMLElement);
    expect(panel.getByRole("button", { name: /approve/i })).toBeEnabled();

    // The composer opens inside the Sheet's focus trap, which is the part that
    // could plausibly have broken there.
    await userEvent.click(panel.getByRole("button", { name: "Request changes…" }));
    expect(panel.getByRole("textbox", { name: "Feedback" })).toBeInTheDocument();
  });
});

describe("the shell on a wide viewport", () => {
  it("selects into the split pane and opens no Sheet", async () => {
    await renderShell(false);
    const row = rows()[0];
    if (row === undefined) throw new Error("the tree rendered no rows");
    const key = row.dataset.key;
    await userEvent.click(row);

    expect(sheet()).toBeNull();
    expect(document.querySelectorAll("[data-panel]")).toHaveLength(2);
    expect(inspectedKey()).toBe(key);
  });
});

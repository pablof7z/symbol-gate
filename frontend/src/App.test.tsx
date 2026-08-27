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
import { resetPreferenceCacheForTests } from "@/state/preferences";
import { selectionStore } from "@/state/selection";
import { createSessionStore, type SessionStore } from "@/state/session";
import { fixtureNodes, readyResponse, session } from "@/testing/session";

import { App } from "./App";
import edgeCasesJson from "../fixtures/edge-cases.json";
import typescriptAppJson from "../fixtures/typescript-app.json";

const EDGE_CASES_REPO_ID = "sg-edge-cases";

/**
 * The two repositories these tests switch between.
 *
 * `repository.id` is what the kind filter is keyed by, so the two ids have to
 * differ and have to be stable across mounts — everything else comes from the
 * fixtures' real hierarchies.
 */
const EDGE_CASES = readyResponse(
  session(fixtureNodes(edgeCasesJson), {
    repository: { id: EDGE_CASES_REPO_ID, display_name: "edge-cases" },
  }),
);
const TYPESCRIPT_APP = readyResponse(
  session(fixtureNodes(typescriptAppJson), {
    repository: { id: "sg-typescript-app", display_name: "typescript-app" },
  }),
);

const PREFERENCES_STORAGE_KEY = "symbol-gate.preferences";

/** The stream the shell opens on mount. It never delivers an event here. */
function makeStream(): (handlers: EventStreamHandlers) => EventStreamSubscription {
  return () => ({
    get state() {
      return "open" as const;
    },
    close() {},
  });
}

function makeStore(response: SessionResponse = EDGE_CASES): SessionStore {
  const api = {
    getSession: vi.fn(async () => response),
    sign: vi.fn(),
    ask: vi.fn(),
    rescan: vi.fn(async () => response),
  };
  return createSessionStore({
    api: api as unknown as ReviewApiClient,
    subscribe: makeStream(),
  });
}

let restoreViewport: () => void = () => {};

/** Render the shell at a viewport width and wait for the tree. */
async function renderShell(narrow: boolean, response: SessionResponse = EDGE_CASES) {
  restoreViewport = installViewport(narrow);
  const store = makeStore(response);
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
  resetPreferenceCacheForTests();
});

afterEach(() => {
  vi.unstubAllGlobals();
  restoreViewport();
  restoreViewport = () => {};
  window.localStorage.clear();
  resetPreferenceCacheForTests();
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
    // `J` walks to the next declaration no stored event covers.
    await userEvent.keyboard("j");
    const first = inspectedKey();
    expect(sheet()).not.toBeNull();
    expect(first).not.toBeNull();

    await userEvent.keyboard("j");

    expect(sheet()).not.toBeNull();
    expect(inspectedKey()).not.toBe(first);
  });

  it("puts the declaration and the question form inside the Sheet", async () => {
    await renderShell(true);
    await userEvent.keyboard("j");

    const opened = sheet();
    expect(opened).not.toBeNull();
    const panel = within(opened as HTMLElement);

    // The exact text a signature would cover, and the one control that puts it
    // in the set to sign.
    expect(panel.getByTestId("declaration-text")).toBeInTheDocument();
    expect(panel.getByTestId("declaration-select")).toBeInTheDocument();
    // The question box lives inside the Sheet's focus trap, which is the part
    // that could plausibly have broken there.
    expect(panel.getByRole("textbox", { name: /ask about/i })).toBeInTheDocument();
  });

  it("chooses the declaration under the cursor from the keyboard", async () => {
    await renderShell(true);
    await userEvent.keyboard("j");
    expect(inspectedKey()).not.toBeNull();

    // `S` on the row under the cursor. Nothing here signs — the footer control
    // does that, and only on a deliberate click. The Sheet is modal, so the
    // footer is `aria-hidden` while it is open; what this asserts is that the
    // keystroke reached the store and came back into the panel.
    await userEvent.keyboard("s");

    expect(within(sheet() as HTMLElement).getByTestId("declaration-select")).toBeChecked();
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

describe("kind filter persistence", () => {
  // Near the top of the pre-order tree, so it stays inside the tree's
  // virtualized window (small by default under jsdom, which reports no real
  // viewport height) whether or not the kind filter is active.
  const STRUCT_KEY = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";

  function structRow(): HTMLElement | null {
    return document.querySelector(`[data-key="${STRUCT_KEY}"]`);
  }

  /**
   * The tree starts fully collapsed on every fresh mount (collapse state is
   * not what this test is about), and `*` on a focused row expands everything
   * beneath it — the keyboard equivalent of Alt-clicking its disclosure.
   */
  async function expandTree(): Promise<void> {
    const before = rows().length;
    await userEvent.click(rows()[0] as HTMLElement);
    await userEvent.keyboard("*");
    // Expanding always reveals more than the root alone; waiting for that lets
    // the state updates it causes settle before the next interaction.
    await waitFor(() => {
      expect(rows().length).toBeGreaterThan(before);
    });
  }

  async function hideStructKind(): Promise<void> {
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Filter by kind" }));
    await user.click(screen.getByRole("checkbox", { name: "struct" }));
    await waitFor(() => {
      expect(structRow()).toBeNull();
    });
  }

  it("applies a kind filter set in one session on the next mount", async () => {
    const first = await renderShell(false);
    await expandTree();
    expect(structRow()).not.toBeNull();

    await hideStructKind();
    first.unmount();

    await renderShell(false);
    await expandTree();

    expect(structRow()).toBeNull();
    expect(screen.getByRole("button", { name: /filter active/i })).toBeInTheDocument();
  });

  it("scopes the filter to the repository: a different repository is unaffected", async () => {
    const first = await renderShell(false);
    await expandTree();
    await hideStructKind();
    first.unmount();

    // A repository with no "struct" kind at all: if the stored filter had
    // leaked, this session would still render fine (it has no struct rows to
    // hide), so the real assertion is the trigger's own active/inactive state.
    await renderShell(false, TYPESCRIPT_APP);
    expect(screen.getByRole("button", { name: "Filter by kind" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /filter active/i })).toBeNull();
  });

  it("keeps each repository's filter independent in the one stored map", async () => {
    const edge = await renderShell(false);
    await expandTree();
    await hideStructKind();
    edge.unmount();

    const ts = await renderShell(false, TYPESCRIPT_APP);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Filter by kind" }));
    await user.click(screen.getByRole("checkbox", { name: "interface" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /filter active/i })).toBeInTheDocument();
    });
    ts.unmount();

    // Writing the second repository's filter must merge into the stored map,
    // not replace it: the first repository's own entry has to have survived.
    await renderShell(false);
    await expandTree();
    expect(structRow()).toBeNull();
  });

  it("does not break rendering when a stored filter names a kind absent from the session", async () => {
    // "trait" is not a kind this fixture has ever produced.
    window.localStorage.setItem(
      PREFERENCES_STORAGE_KEY,
      JSON.stringify({ kindFilters: { [EDGE_CASES_REPO_ID]: ["trait", "struct"] } }),
    );

    await renderShell(false);
    await expandTree();

    expect(structRow()).toBeNull();
    expect(screen.getByRole("button", { name: /filter active/i })).toBeInTheDocument();
  });

  it("shows a kind the stored filter never named, as if it were newly present", async () => {
    // Only "struct" was ever hidden. Every other kind this session has —
    // "field", "enum", and so on — was never named in the stored exclusion
    // list, which is exactly the state a kind newly added by a rescan would be
    // in: shown, not hidden by a selection made before it existed.
    window.localStorage.setItem(
      PREFERENCES_STORAGE_KEY,
      JSON.stringify({ kindFilters: { [EDGE_CASES_REPO_ID]: ["struct"] } }),
    );

    await renderShell(false);
    await expandTree();
    expect(structRow()).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: /filter active/i }));
    const group = screen.getByRole("group", { name: "Symbol kinds" });
    expect(within(group).getByRole("checkbox", { name: "struct" })).not.toBeChecked();
    expect(within(group).getByRole("checkbox", { name: "field" })).toBeChecked();
    expect(within(group).getByRole("checkbox", { name: "enum" })).toBeChecked();
  });

  it("renders with no filter, rather than breaking, when localStorage throws", async () => {
    vi.stubGlobal("localStorage", {
      get length(): number {
        throw new Error("The operation is insecure.");
      },
      getItem: () => {
        throw new Error("The operation is insecure.");
      },
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
      removeItem: () => {
        throw new Error("The operation is insecure.");
      },
      key: () => {
        throw new Error("The operation is insecure.");
      },
      clear: () => {
        throw new Error("The operation is insecure.");
      },
    });
    resetPreferenceCacheForTests();

    await renderShell(false);
    await expandTree();

    expect(structRow()).not.toBeNull();
    expect(screen.queryByRole("button", { name: /filter active/i })).toBeNull();

    // The filter is still usable in the current session; only the memory
    // across reloads is unavailable.
    await hideStructKind();
  });

  it("changes nothing about what is selected or what is signed", async () => {
    await renderShell(false);
    await expandTree();
    const signState = () =>
      document.querySelector("[data-sign-state]")?.getAttribute("data-sign-state");
    const selectedCount = () =>
      document.querySelectorAll('[role="checkbox"][aria-checked="true"]').length;

    const signBefore = signState();
    const selectedBefore = selectedCount();

    await hideStructKind();

    expect(signState()).toBe(signBefore);
    expect(selectedCount()).toBe(selectedBefore);
  });

  it("keeps a selected declaration selected when its kind is hidden", async () => {
    // The filter is a lens over rows. Ticking a declaration and then hiding
    // its kind must not un-tick it: the reviewer chose it, and a presentation
    // choice may not undo that.
    await renderShell(false);
    await expandTree();

    const row = document.querySelector<HTMLElement>(`[data-key="${STRUCT_KEY}"]`);
    expect(row).not.toBeNull();
    const box = within(row as HTMLElement).queryByRole("checkbox");
    if (box === null) return; // this fixture row is not separately approvable
    await userEvent.click(box);
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /^Sign/ })).toHaveAttribute(
        "aria-disabled",
        "false",
      );
    });

    await hideStructKind();

    expect(screen.getByRole("button", { name: /^Sign/ })).toHaveAttribute(
      "aria-disabled",
      "false",
    );
  });
});

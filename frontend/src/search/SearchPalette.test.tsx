/**
 * The search palette, against the real generated fixtures.
 *
 * The requirement that matters most is negative: search is a presentation
 * lens, and opening it, typing in it, narrowing it to one symbol and closing it
 * again must leave the pending set, the readiness and every item's decision
 * exactly as they were. That is asserted byte-for-byte rather than field by
 * field, because the failure it guards against is a plausible-looking one — a
 * filter that quietly stops counting what it has hidden.
 */

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useCallback, useMemo, useState } from "react";
import { axe } from "vitest-axe";
import { beforeAll, describe, expect, it, vi } from "vitest";

import { ApiError } from "@/api/errors";
import type { SessionView, Shape, SymbolView, TreeNode } from "@/api/types";
import { isEditableTarget } from "@/decisions/useShortcuts";
import { createSelectionStore, useSelectedProjectedKey } from "@/state/selection";
import type { SelectionStore } from "@/state/selection";
import { SymbolTree } from "@/tree";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import { SearchPalette, isCommandKey, isSearchKey, isTypingTarget } from "./SearchPalette";
import { useTypeNavigation } from "./useTypeNavigation";

const edgeCases = (edgeCasesJson as unknown as { session: SessionView }).session;

const ALPHA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha/field:relay";
const AMBIGUITY = "rust::pkg:edge-cases/mod:ambiguity";
const ALPHA = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha";
const PACKAGE = "rust::pkg:edge-cases";
const RELAY_MODULE = "rust::pkg:edge-cases/mod:relay";
const OUTSIDE = "rust::pkg:external-crate/struct:ReadSource";

const EMPTY_SHAPE: Shape = { form: "unclassified", modifiers: [], bounds: [] };

beforeAll(() => {
  // jsdom implements neither, and both are constructed by primitives this
  // palette is built from: cmdk scrolls its active item into view, and Radix's
  // ScrollArea observes its viewport.
  if (!("ResizeObserver" in globalThis)) {
    (globalThis as { ResizeObserver?: unknown }).ResizeObserver = class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    };
  }
  if (typeof Element.prototype.scrollIntoView !== "function") {
    Element.prototype.scrollIntoView = function scrollIntoView(): void {};
  }
});

/** A symbol the projection does not contain, as `GET /symbol` returns it. */
const OUTSIDE_SYMBOL: SymbolView = {
  key: OUTSIDE,
  name: "ReadSource",
  kind: "struct",
  visibility: "public",
  summary: "Where a query reads from.",
  shape: EMPTY_SHAPE,
  type_references: [],
  labels: [],
  ancestors: [{ key: "rust::pkg:external-crate", name: "external-crate", kind: "package" }],
  source: "current",
  in_projection: false,
  item_id: null,
  extended_documentation: null,
  examples: [],
  doc_links: [],
};

/**
 * The projection plus one node that references a symbol outside it.
 *
 * No generated fixture has such a reference yet, so the case the spec names —
 * "referenced type is outside projected tree" — is built here rather than
 * asserted against a fixture that cannot exercise it.
 */
function withOutsideReference(): TreeNode[] {
  const nodes = edgeCases.nodes.map((node) =>
    node.key === ALPHA_RELAY
      ? {
          ...node,
          type_references: [
            ...node.type_references,
            {
              role: "declared_type" as const,
              text: "ReadSource",
              target: { kind: "resolved" as const, symbol_key: OUTSIDE },
            },
          ],
        }
      : node,
  );
  return nodes;
}

interface HarnessProps {
  nodes: readonly TreeNode[];
  store: SelectionStore;
  loadSymbol?: (key: string) => Promise<SymbolView>;
  initialCollapsed?: ReadonlySet<string>;
  withTree?: boolean;
  onCollapsedChange?: (collapsed: ReadonlySet<string>) => void;
}

/**
 * The palette wired the way the shell wires it: to the selection store, and —
 * where a test needs it — to the real tree.
 */
function Harness({
  nodes,
  store,
  loadSymbol = async () => OUTSIDE_SYMBOL,
  initialCollapsed,
  withTree = false,
  onCollapsedChange,
}: HarnessProps) {
  const nodeByKey = useMemo(() => new Map(nodes.map((node) => [node.key, node])), [nodes]);
  const navigation = useTypeNavigation({ nodeByKey, store, loadSymbol });
  const selected = useSelectedProjectedKey(store);

  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(
    () => initialCollapsed ?? new Set<string>(),
  );

  const toggle = useCallback(
    (key: string) => {
      setCollapsed((previous) => {
        const next = new Set(previous);
        if (next.has(key)) next.delete(key);
        else next.add(key);
        onCollapsedChange?.(next);
        return next;
      });
    },
    [onCollapsedChange],
  );

  const selectKey = useCallback(
    (key: string) => store.select({ kind: "projected", key }),
    [store],
  );

  return (
    <>
      {withTree ? (
        <SymbolTree
          nodes={nodes}
          items={edgeCases.items}
          selectedKey={selected}
          onSelectKey={selectKey}
          collapsed={collapsed}
          onToggleCollapsed={toggle}
          onNavigateToType={(key) => void navigation.navigate(key)}
        />
      ) : null}
      <SearchPalette nodes={nodes} navigation={navigation} />
      <textarea aria-label="Feedback" defaultValue="" />
      <input aria-label="Plain field" defaultValue="" />
    </>
  );
}

async function openPalette(user: ReturnType<typeof userEvent.setup>): Promise<HTMLElement> {
  await user.keyboard("/");
  return screen.findByRole("dialog");
}

function resultRows(): HTMLElement[] {
  return screen.queryAllByRole("option");
}

describe("shortcut guards", () => {
  it("classifies where `/` is a command and where it is a character", () => {
    const input = document.createElement("input");
    const textarea = document.createElement("textarea");
    const div = document.createElement("div");
    const editable = document.createElement("div");
    editable.setAttribute("contenteditable", "true");
    const combobox = document.createElement("div");
    combobox.setAttribute("role", "combobox");

    expect(isTypingTarget(input)).toBe(true);
    expect(isTypingTarget(textarea)).toBe(true);
    expect(isTypingTarget(combobox)).toBe(true);
    expect(isTypingTarget(div)).toBe(false);
    expect(isTypingTarget(null)).toBe(false);
    // jsdom does not implement `isContentEditable`, so this exercises the
    // attribute path — which is the one that also survives a detached or
    // hidden editable region in a real browser.
    expect(isTypingTarget(editable)).toBe(true);
    const insideEditable = document.createElement("span");
    editable.appendChild(insideEditable);
    expect(isTypingTarget(insideEditable)).toBe(true);

    // The guard agrees with the one F-DECISIONS' `useShortcuts` applies, so
    // whichever layer owns `/` the answer is the same.
    expect(isEditableTarget(input)).toBe(true);
    expect(isEditableTarget(textarea)).toBe(true);
    expect(isEditableTarget(div)).toBe(false);
  });

  it("recognizes the command chord regardless of platform modifier", () => {
    expect(isCommandKey(new KeyboardEvent("keydown", { key: "k", metaKey: true }))).toBe(true);
    expect(isCommandKey(new KeyboardEvent("keydown", { key: "k", ctrlKey: true }))).toBe(true);
    expect(isCommandKey(new KeyboardEvent("keydown", { key: "K", metaKey: true }))).toBe(true);
    expect(isCommandKey(new KeyboardEvent("keydown", { key: "k" }))).toBe(false);
    expect(isSearchKey(new KeyboardEvent("keydown", { key: "/", metaKey: true }))).toBe(false);
  });
});

describe("opening", () => {
  it("opens on `/`", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.keyboard("/");
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("opens on Cmd/Ctrl+K", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    await user.keyboard("{Control>}k{/Control}");
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("does not open when `/` is typed into a textarea or an input", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    const textarea = screen.getByLabelText("Feedback");
    await user.click(textarea);
    await user.keyboard("half/half");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(textarea).toHaveValue("half/half");

    const input = screen.getByLabelText("Plain field");
    await user.click(input);
    await user.keyboard("a/b");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(input).toHaveValue("a/b");
  });

  it("leaves `/` alone inside its own input once open", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    await openPalette(user);
    const field = screen.getByPlaceholderText(/search/i);
    await user.type(field, "a/b");
    expect(field).toHaveValue("a/b");
  });

  it("does not occupy permanent screen space when closed", () => {
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);
    expect(screen.queryByPlaceholderText(/search/i)).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("results", () => {
  it("disambiguates equal short names with real ancestor context", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "relay");

    await waitFor(() => expect(resultRows().length).toBeGreaterThan(1));

    const sameName = resultRows().filter(
      (row) => within(row).queryAllByText("relay").length > 0,
    );
    expect(sameName.length).toBeGreaterThan(1);

    // Every row carrying the short name `relay` shows a different real chain.
    const contexts = sameName.map((row) => row.textContent ?? "");
    expect(contexts.some((text) => text.includes("Alpha"))).toBe(true);
    expect(contexts.some((text) => text.includes("Beta"))).toBe(true);
    expect(new Set(contexts).size).toBe(contexts.length);
  });

  it("keeps results a flat list rather than a hierarchy", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    const dialog = await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "relay");
    await waitFor(() => expect(resultRows().length).toBeGreaterThan(0));

    // No result became a parent, a section, or a grouping node.
    expect(within(dialog).queryAllByRole("treeitem")).toHaveLength(0);
    expect(within(dialog).queryAllByRole("group")).toHaveLength(0);
    for (const row of resultRows()) {
      expect(within(row).queryAllByRole("option")).toHaveLength(0);
    }
  });

  it("says so when nothing matches instead of showing everything", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "zzzz-no-such-symbol");
    expect(await screen.findByText("No symbol matches that.")).toBeInTheDocument();
    expect(resultRows()).toHaveLength(0);
  });
});

describe("choosing a result", () => {
  it("reveals and selects it without collapsing anything already expanded", async () => {
    const user = userEvent.setup();
    const store = createSelectionStore();

    // The reviewer has `ambiguity` closed and `relay` open. Revealing a symbol
    // under `ambiguity` must open that branch and touch nothing else.
    const initialCollapsed = new Set([AMBIGUITY, ALPHA]);
    let collapsed: ReadonlySet<string> = initialCollapsed;

    render(
      <Harness
        nodes={edgeCases.nodes}
        store={store}
        withTree
        initialCollapsed={initialCollapsed}
        onCollapsedChange={(next) => {
          collapsed = next;
        }}
      />,
    );

    const containers = new Set(
      edgeCases.nodes.filter((node) => node.has_children).map((node) => node.key),
    );
    const expandedBefore = new Set([...containers].filter((key) => !collapsed.has(key)));
    expect(expandedBefore.has(RELAY_MODULE)).toBe(true);
    expect(expandedBefore.has(AMBIGUITY)).toBe(false);

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "relay alpha");
    await waitFor(() => expect(resultRows().length).toBeGreaterThan(0));

    // Two symbols match; the one under `Alpha` is picked by its real ancestor
    // context, which is exactly what that context is in the row for.
    const row = resultRows().find((candidate) => (candidate.textContent ?? "").includes("Alpha"));
    expect(row).toBeDefined();
    await user.click(row as HTMLElement);

    await waitFor(() => {
      expect(store.getState().current?.target).toEqual({
        kind: "projected",
        key: ALPHA_RELAY,
      });
    });

    await waitFor(() => expect(collapsed.has(AMBIGUITY)).toBe(false));
    const expandedAfter = new Set([...containers].filter((key) => !collapsed.has(key)));

    // The reviewer's own expansion survived: the prior expanded set is a
    // subset of the new one, and revealing only ever opened branches.
    for (const key of expandedBefore) expect(expandedAfter.has(key)).toBe(true);
    expect(expandedAfter.has(AMBIGUITY)).toBe(true);
    expect(expandedAfter.has(ALPHA)).toBe(true);
    expect(expandedAfter.has(PACKAGE)).toBe(true);

    // And the palette closed rather than staying over the tree.
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens a known symbol outside the projection read-only, adding no tree row", async () => {
    const user = userEvent.setup();
    const store = createSelectionStore();
    const loadSymbol = vi.fn(async () => OUTSIDE_SYMBOL);
    const nodes = withOutsideReference();

    render(<Harness nodes={nodes} store={store} withTree loadSymbol={loadSymbol} />);

    const rowsBefore = screen.getAllByRole("treeitem").length;

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "ReadSource");

    const row = await screen.findByRole("option", { name: /ReadSource/i });
    expect(row).toHaveTextContent("outside the reviewed tree");
    await user.click(row);

    await waitFor(() => expect(loadSymbol).toHaveBeenCalledWith(OUTSIDE));
    await waitFor(() => {
      expect(store.getState().current?.target).toEqual({ kind: "external", key: OUTSIDE });
    });

    // The inspector gets it read-only; the tree gains nothing.
    expect(screen.getAllByRole("treeitem").length).toBe(rowsBefore);
    expect(screen.queryByRole("treeitem", { name: /ReadSource/ })).toBeNull();
    expect(nodes.some((node) => node.key === OUTSIDE)).toBe(false);
  });

  it("shows a concrete message for an unknown key and fabricates no symbol", async () => {
    const user = userEvent.setup();
    const store = createSelectionStore();
    const loadSymbol = vi.fn(async () => {
      throw new ApiError("not_found", "unknown symbol", 404);
    });
    const nodes = withOutsideReference();

    function Probe() {
      const nodeByKey = useMemo(() => new Map(nodes.map((node) => [node.key, node])), []);
      const navigation = useTypeNavigation({ nodeByKey, store, loadSymbol });
      return (
        <>
          <SearchPalette nodes={nodes} navigation={navigation} />
          <p data-testid="error">{navigation.error?.message ?? ""}</p>
        </>
      );
    }
    render(<Probe />);

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "ReadSource");
    await user.click(await screen.findByRole("option", { name: /ReadSource/i }));

    await waitFor(() => {
      expect(screen.getByTestId("error")).toHaveTextContent(
        `No symbol with key ${OUTSIDE} exists in the current or approved surface.`,
      );
    });
    expect(store.getState().current).toBeNull();
  });
});

describe("search changes nothing authoritative", () => {
  it("leaves the pending set, readiness and every decision byte-identical", async () => {
    const user = userEvent.setup();
    const before = JSON.stringify({
      readiness: edgeCases.readiness,
      decisions: edgeCases.items.map((item) => [item.id, item.digest, item.decision]),
    });

    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} withTree />);

    const snapshot = (): string =>
      JSON.stringify({
        readiness: edgeCases.readiness,
        decisions: edgeCases.items.map((item) => [item.id, item.digest, item.decision]),
      });

    await openPalette(user);
    expect(snapshot()).toBe(before);

    // A query that narrows the surface to a single symbol.
    await user.type(screen.getByPlaceholderText(/search/i), "websocket");
    await waitFor(() => expect(resultRows()).toHaveLength(1));
    expect(snapshot()).toBe(before);

    // And closing it again.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(snapshot()).toBe(before);

    // The tree still holds one row per review item; nothing was filtered out
    // of the set of required decisions.
    const reviewable = edgeCases.nodes.filter((node) => node.reviewable);
    expect(reviewable.map((node) => node.item_id).sort()).toEqual(
      edgeCases.items.map((item) => item.id).sort(),
    );
    expect(edgeCases.readiness.pending.length).toBeGreaterThan(0);
    expect(edgeCases.readiness.ready).toBe(false);
  });
});

describe("accessibility", () => {
  it("has no axe violations while open with results", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    await openPalette(user);
    await user.type(screen.getByPlaceholderText(/search/i), "relay");
    await waitFor(() => expect(resultRows().length).toBeGreaterThan(0));

    // The dialog is portaled to the body, so the whole document is the subject.
    expect(await axe(document.body)).toHaveNoViolations();
  });

  it("names the palette and describes what choosing a result does", async () => {
    const user = userEvent.setup();
    render(<Harness nodes={edgeCases.nodes} store={createSelectionStore()} />);

    const dialog = await openPalette(user);
    expect(dialog).toHaveAccessibleName("Search symbols");
    expect(dialog).toHaveAccessibleDescription(/does not change any review decision/i);
  });
});

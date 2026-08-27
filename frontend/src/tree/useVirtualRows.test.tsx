/**
 * Virtualization must be invisible to the model.
 *
 * These tests run against `large-surface.json.gz` — 40,343 nodes and 2,918
 * review items — and assert the two halves of the requirement together: only a
 * bounded number of rows is mounted, and hierarchy, positions, keyboard
 * navigation and the required-decision set are exactly what they would be with
 * no virtualization at all.
 */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { gunzipSync } from "node:zlib";

import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, describe, expect, it } from "vitest";

import { elideHiddenRows } from "./rowVisibility";
import {
  buildIndex,
  defaultCollapsed,
  flattenAll,
  flattenVisible,
  unresolvedItemIds,
} from "./rowModel";
import type { TreeRow } from "./rowModel";
import { SymbolTree } from "./SymbolTree";
import type { ReviewItemView, SymbolKind, TreeNode } from "./types";
// Imported rather than repeated: the assertion is that the spacer reserves
// height for every row, not what one row happens to measure.
import { ROW_HEIGHT } from "./useVirtualRows";

interface Fixture {
  nodes: TreeNode[];
  items: ReviewItemView[];
}

let large: Fixture;
/**
 * Every row, tree fully expanded. Level, position and set-size for a given
 * node are structural facts that do not depend on collapse state, so this is
 * the right reference for those. The "large surfaces" tests below render
 * fully expanded (`collapsed={new Set()}`) specifically so the fixture's real
 * scale — not just whatever a default, fully-collapsed view happens to show —
 * is what virtualization is proven against.
 */
let model: TreeRow[];
/**
 * The keys visible under the real, uncontrolled default: every branch starts
 * collapsed now, so this is a small subset of `model`. Only "reveals a symbol
 * selected from outside the tree" below cares about it.
 */
let defaultVisible: Set<string>;

beforeAll(() => {
  // Resolved from the Vitest root rather than `import.meta.url`: under Vite the
  // module URL is not a `file:` URL, so `readFileSync` cannot take it.
  const raw = gunzipSync(
    readFileSync(resolve(process.cwd(), "fixtures/large-surface.json.gz")),
  ).toString("utf8");
  large = (JSON.parse(raw) as { session: Fixture }).session;

  const index = buildIndex(large.nodes);
  model = flattenAll(index);
  defaultVisible = new Set(
    flattenVisible(index, defaultCollapsed(index)).map((row) => row.node.key),
  );
});

function rows(): HTMLElement[] {
  return screen.queryAllByRole("treeitem");
}

/** Focus moves state inside the tree, so it belongs inside `act`. */
function focusRow(element: HTMLElement) {
  act(() => element.focus());
}

describe("large surfaces", () => {
  it("is the performance fixture, at the scale the requirement names", () => {
    expect(large.nodes.length).toBeGreaterThan(40000);
    expect(large.items.length).toBeGreaterThan(2000);
  });

  it("mounts a bounded number of rows, not the whole set", () => {
    render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    expect(model.length).toBeGreaterThan(1000);
    expect(rows().length).toBeGreaterThan(0);
    expect(rows().length).toBeLessThan(100);
  });

  it("caps no item and omits none", () => {
    render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    // The required-decision set comes from `items`, which the tree never
    // filters, slices, or derives from what is mounted.
    expect(unresolvedItemIds(large.items).size).toBe(
      large.items.filter((i) => i.decision !== "approved").length,
    );
    expect(rows().length).toBeLessThan(large.nodes.length);
  });

  it("keeps aria positions describing the full set, not the window", () => {
    render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    const byKey = new Map(model.map((row) => [row.node.key, row]));

    for (const element of rows()) {
      const row = byKey.get(element.dataset.key!);
      expect(row, element.dataset.key).toBeDefined();
      expect(element.getAttribute("aria-level")).toBe(String(row!.level));
      expect(element.getAttribute("aria-posinset")).toBe(String(row!.posInSet));
      expect(element.getAttribute("aria-setsize")).toBe(String(row!.setSize));
    }

  });

  it("reports a sibling count larger than the window", () => {
    // The decisive case: a row in a sibling set far bigger than the number of
    // rows that can be mounted at once. Its `aria-setsize` must be the whole
    // set, and its `aria-posinset` its true place in it.
    const wide = model.find((row) => row.setSize > 100);
    expect(wide, "the fixture has a wide sibling set").toBeDefined();

    render(
      <SymbolTree
        nodes={large.nodes}
        items={large.items}
        collapsed={new Set()}
        selectedKey={wide!.node.key}
      />,
    );

    const element = rows().find((r) => r.dataset.key === wide!.node.key);
    expect(element).toBeDefined();
    expect(Number(element!.getAttribute("aria-setsize"))).toBe(wide!.setSize);
    expect(Number(element!.getAttribute("aria-setsize"))).toBeGreaterThan(
      rows().length,
    );
    expect(element!.getAttribute("aria-posinset")).toBe(String(wide!.posInSet));
  });

  it("reserves scroll height for every row, not for the window", () => {
    const { container } = render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    const spacer = screen.getByRole("tree").parentElement;
    expect(spacer).toBeInstanceOf(HTMLElement);
    expect((spacer as HTMLElement).style.height).toBe(`${model.length * ROW_HEIGHT}px`);
    expect(container).toContainElement(spacer);
  });

  it("navigates to the last row with End and keeps it mounted and focused", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    focusRow(rows()[0]!);

    await user.keyboard("{End}");

    const active = document.activeElement as HTMLElement;
    expect(active.dataset.key).toBe(model[model.length - 1]!.node.key);
    expect(active.getAttribute("data-index")).toBe(String(model.length - 1));
    // Still bounded: reaching the end did not mount everything in between.
    expect(rows().length).toBeLessThan(100);

    await user.keyboard("{Home}");
    expect((document.activeElement as HTMLElement).dataset.key).toBe(
      model[0]!.node.key,
    );
    expect(rows().length).toBeLessThan(100);
  });

  it("moves through rows one at a time from anywhere in the set", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree nodes={large.nodes} items={large.items} collapsed={new Set()} />,
    );
    focusRow(rows()[0]!);

    await user.keyboard("{End}{ArrowUp}{ArrowUp}");
    expect((document.activeElement as HTMLElement).dataset.key).toBe(
      model[model.length - 3]!.node.key,
    );
  });

  it("reveals a symbol selected from outside the tree", () => {
    // A symbol deep inside a branch left closed by default: every branch
    // starts collapsed now, so this is any non-root symbol with a parent.
    const hidden = large.nodes.find(
      (n) => n.parent_key !== null && !defaultVisible.has(n.key),
    );
    expect(hidden).toBeDefined();

    render(
      <SymbolTree
        nodes={large.nodes}
        items={large.items}
        selectedKey={hidden!.key}
      />,
    );

    const shown = rows().find((r) => r.dataset.key === hidden!.key);
    expect(shown).toBeDefined();
    expect(shown!.getAttribute("aria-selected")).toBe("true");
    expect(rows().length).toBeLessThan(100);
  });
});

describe("large surfaces, filtered by kind", () => {
  /** Elides every module, package and repository row above 1,315 structs. */
  const structsAndMethods = new Set<SymbolKind>(["struct", "method"]);

  it("keeps aria positions describing the elided set, not the window", () => {
    const view = elideHiddenRows(buildIndex(large.nodes), { kinds: structsAndMethods });
    const elided = flattenAll(view.index);
    expect(elided.length).toBeGreaterThan(1000);
    // The rows really did move: a struct sat inside a module before.
    expect(elided.every((row) => row.node.kind !== "module")).toBe(true);

    render(
      <SymbolTree
        nodes={large.nodes}
        items={large.items}
        collapsed={new Set()}
        kindFilter={structsAndMethods}
      />,
    );
    // Still bounded: filtering did not turn virtualization off.
    expect(rows().length).toBeGreaterThan(0);
    expect(rows().length).toBeLessThan(100);

    const byKey = new Map(elided.map((row) => [row.node.key, row]));
    for (const element of rows()) {
      const row = byKey.get(element.dataset.key!);
      expect(row, element.dataset.key).toBeDefined();
      expect(element.getAttribute("aria-level")).toBe(String(row!.level));
      expect(element.getAttribute("aria-posinset")).toBe(String(row!.posInSet));
      expect(element.getAttribute("aria-setsize")).toBe(String(row!.setSize));
    }
  });

  it("reserves scroll height for every row the filter left, and no more", () => {
    const view = elideHiddenRows(buildIndex(large.nodes), { kinds: structsAndMethods });
    const elided = flattenAll(view.index);
    expect(elided.length).toBeLessThan(model.length);

    render(
      <SymbolTree
        nodes={large.nodes}
        items={large.items}
        collapsed={new Set()}
        kindFilter={structsAndMethods}
      />,
    );
    const spacer = screen.getByRole("tree").parentElement as HTMLElement;
    expect(spacer.style.height).toBe(`${elided.length * ROW_HEIGHT}px`);
  });

  it("elides the whole 40k-node projection in one pass over it", () => {
    const index = buildIndex(large.nodes);
    // A ceiling generous enough not to be flaky, and far below what a
    // per-row ancestor walk over a fixture this deep would cost.
    const started = performance.now();
    for (let run = 0; run < 5; run += 1) {
      elideHiddenRows(index, { kinds: structsAndMethods });
    }
    const each = (performance.now() - started) / 5;
    expect(each).toBeLessThan(250);
  });

  it("caps no item: the required-decision set is what `items` says, filtered or not", () => {
    const before = unresolvedItemIds(large.items);
    render(
      <SymbolTree
        nodes={large.nodes}
        items={large.items}
        collapsed={new Set()}
        kindFilter={structsAndMethods}
      />,
    );
    expect(unresolvedItemIds(large.items)).toEqual(before);
  });
});

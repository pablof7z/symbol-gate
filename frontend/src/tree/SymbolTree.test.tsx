import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import edgeCases from "../../fixtures/edge-cases.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  buildIndex,
  defaultCollapsed,
  flattenVisible,
  indexItems,
  unresolvedItemIds,
} from "./rowModel";
import { SymbolTree } from "./SymbolTree";
import type { ReviewItemView, TreeNode } from "./types";

interface Fixture {
  nodes: TreeNode[];
  items: ReviewItemView[];
}

const nip29 = rustNip29.session as unknown as Fixture;
const edge = edgeCases.session as unknown as Fixture;

/** Everything expanded, with a window wide enough to render every row. */
function renderWhole(fixture: Fixture, selectedKey: string | null = null) {
  return render(
    <SymbolTree
      nodes={fixture.nodes}
      items={fixture.items}
      collapsed={new Set<string>()}
      selectedKey={selectedKey}
      overscan={fixture.nodes.length}
    />,
  );
}

/** The rows the model says should be visible under default expansion. */
function defaultRows(fixture: Fixture) {
  const index = buildIndex(fixture.nodes);
  const items = indexItems(fixture.items);
  return flattenVisible(index, defaultCollapsed(index, items));
}

function rows(): HTMLElement[] {
  return screen.getAllByRole("treeitem");
}

/** The rendered row for one canonical key. Keys are opaque; quote them safely. */
function rowByKey(key: string): HTMLElement {
  const escaped = key.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  const element = document.querySelector<HTMLElement>(
    `[role="treeitem"][data-key="${escaped}"]`,
  );
  if (!element) throw new Error(`no rendered row for ${key}`);
  return element;
}

function activeKey(): string | undefined {
  return (document.activeElement as HTMLElement | null)?.dataset.key;
}

describe("nothing is invented and nothing is hidden", () => {
  it("renders exactly one row per node the server sent", () => {
    renderWhole(nip29);
    const rendered = rows();
    expect(rendered).toHaveLength(nip29.nodes.length);
    expect(rendered.map((r) => r.dataset.key)).toEqual(
      nip29.nodes.map((n) => n.key),
    );
  });

  it("renders no heading, group, or category row", () => {
    renderWhole(nip29);
    const tree = screen.getByRole("tree");
    expect(within(tree).queryAllByRole("group")).toHaveLength(0);
    expect(within(tree).queryAllByRole("heading")).toHaveLength(0);
    // Every child of the tree is a real symbol row.
    for (const child of Array.from(tree.children)) {
      expect(child.getAttribute("role")).toBe("treeitem");
    }
  });

  it("keeps every pending item when a branch is collapsed", async () => {
    const user = userEvent.setup();
    const before = unresolvedItemIds(nip29.items);
    expect(before.size).toBeGreaterThan(0);

    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const expandable = rows().find(
      (r) => r.getAttribute("aria-expanded") === "true",
    );
    expect(expandable).toBeDefined();
    const visibleBefore = rows().length;

    await user.click(
      expandable!.querySelector<HTMLElement>("[data-disclosure]")!,
    );

    expect(rows().length).toBeLessThan(visibleBefore);
    expect(expandable!.getAttribute("aria-expanded")).toBe("false");
    // The required-decision set is derived from items, never from rows.
    expect(unresolvedItemIds(nip29.items)).toEqual(before);
  });

  it("marks a collapsed ancestor that still hides unresolved work", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const root = rows()[0]!;
    expect(root.getAttribute("aria-label")).not.toContain(
      "contains unresolved review work",
    );

    await user.click(root.querySelector<HTMLElement>("[data-disclosure]")!);

    expect(rows()[0]!.getAttribute("aria-label")).toContain(
      "contains unresolved review work",
    );
    // The ancestor announces the branch; it does not take the child's decision.
    expect(rows()[0]!.getAttribute("aria-label")).not.toContain("approved");
  });
});

describe("row anatomy", () => {
  it("shows a parameter as name: Type beneath its callable", () => {
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
    );
    expect(row.textContent).toContain("relay: RelayUrl");
    expect(row.getAttribute("aria-level")).toBe("4");

    const callable = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
    );
    expect(callable.getAttribute("aria-level")).toBe("3");
  });

  it("shows a method name with its return shape", () => {
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish",
    );
    expect(row.textContent).toContain("publish -> PublishRequest");
  });

  it("shows an enum variant with its payload", () => {
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Invited",
    );
    expect(row.textContent).toContain("Invited(PublicKey, EventId)");
  });

  it("renders every parameter as its own row, not a folded signature", () => {
    renderWhole(nip29);
    const parameters = nip29.nodes.filter((n) => n.kind === "parameter");
    expect(parameters.length).toBeGreaterThan(0);
    for (const parameter of parameters) {
      const row = rowByKey(parameter.key);
      const parent = rowByKey(parameter.parent_key!);
      expect(Number(row.getAttribute("aria-level"))).toBe(
        Number(parent.getAttribute("aria-level")) + 1,
      );
      // The callable's own row shows its return shape, never its argument list.
      expect(parent.textContent).not.toContain(`${parameter.name}:`);
    }
  });

  it("shows no file path, line number, brace, or source declaration", () => {
    for (const fixture of [nip29, edge]) {
      const view = renderWhole(fixture);
      const text = screen.getByRole("tree").textContent ?? "";
      expect(text).not.toContain("{");
      expect(text).not.toMatch(/\.rs\b|\.ts\b|\.tsx\b/);
      expect(text).not.toMatch(/:\d+:\d+/);
      expect(text).not.toMatch(/\bline \d+/i);
      expect(text).not.toMatch(/(^|\s)(pub |fn |impl )/);
      view.unmount();
    }
  });

  it("shows a summary in the row for context-bearing symbols", () => {
    renderWhole(nip29);
    const pkg = rowByKey("rust::pkg:nmp-nip29");
    expect(pkg.textContent).toContain(
      "Relay addressing and NIP-29 group vocabulary.",
    );
    const module = rowByKey("rust::pkg:nmp-nip29/mod:cursor");
    expect(module.textContent).toContain(
      "Borrowed positions inside a page of results.",
    );
  });

  it("shows a missing required summary plainly, without hiding the symbol", () => {
    renderWhole(nip29);
    const item = nip29.items.find(
      (i) => i.completeness.state === "missing_summary",
    )!;
    const node = nip29.nodes.find((n) => n.item_id === item.id)!;
    const row = rowByKey(node.key);
    expect(row.textContent).toContain("summary missing");
    expect(row.textContent).toContain(node.name);
    expect(row.getAttribute("aria-label")).toContain("summary missing");
  });

  it("gives unchanged context no change marker and no approval control", () => {
    renderWhole(nip29);
    for (const node of nip29.nodes) {
      if (node.reviewable) continue;
      const label = rowByKey(node.key).getAttribute("aria-label")!;
      expect(label).not.toMatch(/^(added|removed|changed),/);
    }
    // The tree exposes no approval control for any row: approval lives in the
    // inspector, one item at a time. Every button here is a type link.
    for (const button of screen.getAllByRole("button")) {
      expect(button.dataset.typeLink).toBeDefined();
    }
  });
});

describe("type references", () => {
  it("is a real control only for a resolved target", () => {
    renderWhole(nip29);
    const resolvedRow = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
    );
    const link = within(resolvedRow).getByRole("button", {
      name: "Go to type RelayUrl",
    });
    expect(link).toBeInTheDocument();
    expect(link).toHaveAttribute("data-type-link");
  });

  it("leaves an unresolved reference as plain, non-focusable text", () => {
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/field:created_at",
    );
    expect(row.textContent).toContain("TimestampMillis");
    expect(within(row).queryAllByRole("button")).toHaveLength(0);
  });

  it("leaves an external reference as plain, non-focusable text", () => {
    renderWhole(nip29);
    const external = nip29.nodes.find((n) =>
      n.type_references.some((r) => r.target.kind === "external"),
    )!;
    const row = rowByKey(external.key);
    expect(within(row).queryAllByRole("button")).toHaveLength(0);
  });

  it("reports the resolved key and moves the tree to that symbol", async () => {
    const user = userEvent.setup();
    const navigated: string[] = [];
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        collapsed={new Set<string>()}
        overscan={nip29.nodes.length}
        onNavigateToType={(key) => navigated.push(key)}
      />,
    );
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
    );
    await user.click(
      within(row).getByRole("button", { name: "Go to type RelayUrl" }),
    );

    expect(navigated).toEqual([
      "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
    ]);
    expect(activeKey()).toBe("rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl");
    expect(
      rowByKey(
        "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
      ).getAttribute("aria-selected"),
    ).toBe("true");
  });

  it("keeps type links out of the tab sequence except on the focused row", async () => {
    const user = userEvent.setup();
    renderWhole(nip29);
    const focused = rows()[0]!;
    focused.focus();

    const offRow = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
    );
    expect(
      within(offRow).getByRole("button", { name: "Go to type RelayUrl" }),
    ).toHaveAttribute("tabindex", "-1");

    // Move focus onto that row; only then does its link become tabbable.
    await user.click(offRow);
    expect(
      within(rowByKey(offRow.dataset.key!)).getByRole("button", {
        name: "Go to type RelayUrl",
      }),
    ).toHaveAttribute("tabindex", "0");
  });

  it("does not let a link's arrow keys move tree focus", async () => {
    const user = userEvent.setup();
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
    );
    await user.click(row);
    const link = within(
      rowByKey(
        "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
      ),
    ).getByRole("button", { name: "Go to type RelayUrl" });
    link.focus();

    await user.keyboard("{ArrowDown}{ArrowLeft}");
    expect(document.activeElement).toBe(link);

    // Escape hands focus back to the row it belongs to.
    await user.keyboard("{Escape}");
    expect(activeKey()).toBe(
      "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
    );
  });
});

describe("ARIA", () => {
  it("describes level, position, set size, selection, and expansion", () => {
    renderWhole(nip29, "rust::pkg:nmp-nip29/mod:cursor");
    const index = buildIndex(nip29.nodes);
    const model = flattenVisible(index, new Set<string>());

    rows().forEach((element, at) => {
      const row = model[at]!;
      expect(element.getAttribute("aria-level")).toBe(String(row.level));
      expect(element.getAttribute("aria-posinset")).toBe(String(row.posInSet));
      expect(element.getAttribute("aria-setsize")).toBe(String(row.setSize));
      expect(element.getAttribute("aria-expanded")).toBe(
        row.expandable ? "true" : null,
      );
      expect(element.getAttribute("aria-selected")).toBe(
        row.node.key === "rust::pkg:nmp-nip29/mod:cursor" ? "true" : "false",
      );
    });
  });

  it("names the tree", () => {
    renderWhole(nip29);
    expect(screen.getByRole("tree")).toHaveAccessibleName(
      "Symbol review surface",
    );
  });

  it("has no axe violations on rust-nip29", async () => {
    const { container } = renderWhole(nip29);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no axe violations on edge-cases", async () => {
    const { container } = render(
      <SymbolTree nodes={edge.nodes} items={edge.items} />,
    );
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("state is never carried by colour alone", () => {
  it("puts every change type and decision in the accessible name and a glyph", () => {
    renderWhole(nip29);
    const byId = indexItems(nip29.items);
    let checkedChange = 0;
    let checkedDecision = 0;

    for (const node of nip29.nodes) {
      if (node.item_id === null) continue;
      const item = byId.get(node.item_id)!;
      const row = rowByKey(node.key);
      const label = row.getAttribute("aria-label")!;
      const text = row.textContent ?? "";

      const change = node.presence === "removed" ? "removed" : item.operation;
      expect(label.startsWith(`${change},`)).toBe(true);
      expect(text).toMatch(/[+−∼]/);
      checkedChange += 1;

      if (item.decision === "approved") {
        expect(label).toContain("approved");
        expect(text).toContain("✓");
        checkedDecision += 1;
      } else if (item.decision === "feedback_requested") {
        expect(label).toContain("feedback requested");
        expect(text).toContain("✎");
        checkedDecision += 1;
      } else {
        // Pending gets no badge and no status word.
        expect(label).not.toContain("pending");
      }
    }

    expect(checkedChange).toBeGreaterThan(0);
    expect(checkedDecision).toBeGreaterThan(0);
  });
});

describe("keyboard", () => {
  async function focusFirstRow() {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    rows()[0]!.focus();
    return { user, model: defaultRows(nip29) };
  }

  it("moves down and up through visible rows", async () => {
    const { user, model } = await focusFirstRow();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(activeKey()).toBe(model[2]!.node.key);
    await user.keyboard("{ArrowUp}");
    expect(activeKey()).toBe(model[1]!.node.key);
  });

  it("stops at the ends rather than wrapping", async () => {
    const { user, model } = await focusFirstRow();
    await user.keyboard("{ArrowUp}");
    expect(activeKey()).toBe(model[0]!.node.key);
    await user.keyboard("{End}");
    expect(activeKey()).toBe(model[model.length - 1]!.node.key);
    await user.keyboard("{ArrowDown}");
    expect(activeKey()).toBe(model[model.length - 1]!.node.key);
    await user.keyboard("{Home}");
    expect(activeKey()).toBe(model[0]!.node.key);
  });

  it("expands a collapsed parent with ArrowRight, then moves to its first child", async () => {
    const { user } = await focusFirstRow();
    const collapsedRow = rows().find(
      (r) => r.getAttribute("aria-expanded") === "false",
    )!;
    collapsedRow.focus();
    const key = collapsedRow.dataset.key!;

    await user.keyboard("{ArrowRight}");
    expect(rowByKey(key).getAttribute("aria-expanded")).toBe("true");
    expect(activeKey()).toBe(key);

    await user.keyboard("{ArrowRight}");
    expect(activeKey()).not.toBe(key);
    expect(
      Number(
        (document.activeElement as HTMLElement).getAttribute("aria-level"),
      ),
    ).toBe(Number(rowByKey(key).getAttribute("aria-level")) + 1);
  });

  it("collapses an expanded parent with ArrowLeft", async () => {
    const { user } = await focusFirstRow();
    await user.keyboard("{ArrowLeft}");
    expect(rows()[0]!.getAttribute("aria-expanded")).toBe("false");
    expect(activeKey()).toBe(nip29.nodes[0]!.key);
  });

  it("moves from a leaf to its parent with ArrowLeft", async () => {
    const { user, model } = await focusFirstRow();
    const leafAt = model.findIndex((r) => !r.expandable && r.level > 1);
    expect(leafAt).toBeGreaterThan(0);
    rowByKey(model[leafAt]!.node.key).focus();

    await user.keyboard("{ArrowLeft}");
    expect(activeKey()).toBe(model[leafAt]!.node.parent_key);
  });

  it("keeps exactly one row in the tab sequence", async () => {
    const { user } = await focusFirstRow();
    const tabbable = () =>
      rows().filter((r) => r.getAttribute("tabindex") === "0");
    expect(tabbable()).toHaveLength(1);
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(tabbable()).toHaveLength(1);
    expect(tabbable()[0]).toBe(document.activeElement);
  });

  it("reports every row selection focus lands on", async () => {
    const selected: string[] = [];
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
        onSelectKey={(key) => selected.push(key)}
      />,
    );
    rows()[0]!.focus();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    const model = defaultRows(nip29);
    expect(selected).toEqual([model[1]!.node.key, model[2]!.node.key]);
  });
});

describe("edge cases", () => {
  it("renders a 500-child container with correct positions", () => {
    renderWhole(edge);
    const parent = "rust::pkg:edge-cases/mod:wide/struct:WideRelayTable";
    const children = edge.nodes.filter((n) => n.parent_key === parent);
    expect(children).toHaveLength(500);

    const rendered = new Map(rows().map((r) => [r.dataset.key, r]));
    children.forEach((child, at) => {
      const row = rendered.get(child.key);
      expect(row, child.key).toBeDefined();
      expect(row!.getAttribute("aria-setsize")).toBe("500");
      expect(row!.getAttribute("aria-posinset")).toBe(String(at + 1));
    });
  });

  it("reaches a 20-level chain", () => {
    renderWhole(edge);
    const deepest = edge.nodes.find((n) => n.key.includes("mod:level_19"))!;
    expect(
      Math.max(...rows().map((r) => Number(r.getAttribute("aria-level")))),
    ).toBe(21);
    expect(rowByKey(deepest.key)).toBeInTheDocument();
  });

  it("renders very long names and summaries in full, truncating only visually", () => {
    renderWhole(edge);
    const longest = [...edge.nodes].sort(
      (a, b) => b.name.length - a.name.length,
    )[0]!;
    expect(longest.name.length).toBeGreaterThan(60);
    expect(rowByKey(longest.key).textContent).toContain(longest.name);

    const wordy = [...edge.nodes].sort(
      (a, b) => (b.summary?.length ?? 0) - (a.summary?.length ?? 0),
    )[0]!;
    expect(rowByKey(wordy.key).textContent).toContain(wordy.summary);
  });

  it("renders non-ASCII and RTL names literally", () => {
    renderWhole(edge);
    for (const name of ["Όμεγα", "שלום_עולם", "مرحبا_بالعالم"]) {
      const node = edge.nodes.find((n) => n.name === name)!;
      expect(rowByKey(node.key).textContent).toContain(name);
    }
  });

  it("keeps two keys that differ only by Unicode normalization distinct", () => {
    renderWhole(edge);
    const cafes = edge.nodes.filter((n) => n.name.normalize("NFC") === "CaféRelay");
    expect(cafes).toHaveLength(2);
    expect(cafes[0]!.key).not.toBe(cafes[1]!.key);
    for (const cafe of cafes) {
      expect(rowByKey(cafe.key)).toBeInTheDocument();
    }
  });

  it("does not treat a name that looks like a key as hierarchy", () => {
    renderWhole(edge);
    const forged = edge.nodes.find(
      (n) => n.name === "rust::pkg:forged/struct:Forged",
    )!;
    const row = rowByKey(forged.key);
    expect(row.textContent).toContain("rust::pkg:forged/struct:Forged");
    // It nests under its declared parent, not under anything its name names.
    const parent = rowByKey(forged.parent_key!);
    expect(Number(row.getAttribute("aria-level"))).toBe(
      Number(parent.getAttribute("aria-level")) + 1,
    );
  });

  it("keeps duplicate short names as separate rows", () => {
    renderWhole(edge);
    const duplicates = edge.nodes.filter((n) => n.name === "relay");
    expect(duplicates.length).toBeGreaterThan(1);
    const keys = duplicates.map((n) => rowByKey(n.key).dataset.key);
    expect(new Set(keys).size).toBe(duplicates.length);
  });
});

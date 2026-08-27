import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import edgeCases from "../../fixtures/edge-cases.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import { shapeFormColorClass } from "./rowFormat";
import {
  buildIndex,
  descendantsOf,
  flattenVisible,
  indexItems,
  unresolvedItemIds,
} from "./rowModel";
import { SymbolTree } from "./SymbolTree";
import type {
  ReviewItemView,
  ReviewPolicyState,
  ShapeForm,
  SymbolKind,
  TreeNode,
} from "./types";

interface Fixture {
  nodes: TreeNode[];
  items: ReviewItemView[];
}

const nip29 = rustNip29.session as unknown as Fixture;
const edge = edgeCases.session as unknown as Fixture;
/** The fixture's own readiness, for proving the filter never touches it. */
const nip29Readiness = (rustNip29.session as unknown as {
  readiness: { ready: boolean; pending: string[]; feedback_requested: string[] };
}).readiness;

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

/** Every row, tree fully expanded — for tests about navigation mechanics
 * rather than about the default-collapse policy itself. */
function fullRows(fixture: Fixture) {
  const index = buildIndex(fixture.nodes);
  return flattenVisible(index, new Set<string>());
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

/** The row's name span specifically, not any other text the row renders. */
function nameSpan(row: HTMLElement, name: string): HTMLElement {
  const span = Array.from(row.querySelectorAll<HTMLElement>("span")).find(
    (el) => el.textContent === name && el.children.length === 0,
  );
  if (!span) throw new Error(`no name span for "${name}" in this row`);
  return span;
}

/** Every expandable descendant key beneath `key`, real fixture nodes only. */
function expandableDescendants(nodes: readonly TreeNode[], key: string): string[] {
  const index = buildIndex(nodes);
  return descendantsOf(index, key).filter(
    (k) => (index.childrenOf.get(k)?.length ?? 0) > 0,
  );
}

/** A node's ancestor keys, nearest parent first, walked directly over the raw fixture. */
function ancestorKeys(nodes: readonly TreeNode[], key: string): string[] {
  const byKey = new Map(nodes.map((n) => [n.key, n]));
  const chain: string[] = [];
  const seen = new Set<string>([key]);
  let current = byKey.get(key)?.parent_key ?? null;
  while (current !== null && !seen.has(current)) {
    seen.add(current);
    chain.push(current);
    current = byKey.get(current)?.parent_key ?? null;
  }
  return chain;
}

/**
 * The unresolved item whose node sits deepest in the tree, and its ancestor
 * chain — the "several levels deep" case the hidden-work glyph has to cover.
 */
function deepestUnresolved(fixture: Fixture): { node: TreeNode; ancestors: string[] } {
  const candidates = fixture.items
    .filter((i) => i.decision !== "approved")
    .map((i) => {
      const node = fixture.nodes.find((n) => n.item_id === i.id)!;
      return { node, ancestors: ancestorKeys(fixture.nodes, node.key) };
    });
  candidates.sort((a, b) => b.ancestors.length - a.ancestors.length);
  return candidates[0]!;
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
    // Every branch starts collapsed; expand one before collapsing it again,
    // so the collapse this test is actually about hides something real.
    const collapsedRow = rows().find(
      (r) => r.getAttribute("aria-expanded") === "false",
    );
    expect(collapsedRow).toBeDefined();
    const disclosure = collapsedRow!.querySelector<HTMLElement>(
      "[data-disclosure]",
    )!;

    await user.click(disclosure);
    expect(collapsedRow!.getAttribute("aria-expanded")).toBe("true");
    const visibleExpanded = rows().length;

    await user.click(disclosure);

    expect(rows().length).toBeLessThan(visibleExpanded);
    expect(collapsedRow!.getAttribute("aria-expanded")).toBe("false");
    // The required-decision set is derived from items, never from rows.
    expect(unresolvedItemIds(nip29.items)).toEqual(before);
  });

  it("flags a freshly-loaded, fully-collapsed ancestor that hides unresolved work several levels deep", () => {
    const { ancestors } = deepestUnresolved(nip29);
    expect(ancestors.length).toBeGreaterThan(1);

    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );

    // The outermost ancestor is a root row, so it is rendered even though
    // everything is collapsed; every row between it and the item itself is
    // not rendered at all, only implied by this one flag.
    const outermost = ancestors[ancestors.length - 1]!;
    const row = rowByKey(outermost);
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect(row.getAttribute("aria-label")).toContain(
      "contains unresolved review work",
    );
    // The ancestor announces the branch; it does not take the child's decision.
    expect(row.getAttribute("aria-label")).not.toContain("approved");
  });

  it("clears an ancestor's hidden-work flag once its branch is expanded down to the item", async () => {
    const user = userEvent.setup();
    const { node: pendingNode, ancestors } = deepestUnresolved(nip29); // nearest-first

    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );

    // Walk from the outermost ancestor down to the item's direct parent,
    // expanding one level at a time.
    for (let i = ancestors.length - 1; i >= 0; i -= 1) {
      const row = rowByKey(ancestors[i]!);
      if (row.getAttribute("aria-expanded") === "false") {
        await user.click(row.querySelector<HTMLElement>("[data-disclosure]")!);
      }
    }

    expect(rowByKey(pendingNode.key)).toBeInTheDocument();
    for (const key of ancestors) {
      expect(rowByKey(key).getAttribute("aria-label")).not.toContain(
        "contains unresolved review work",
      );
    }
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

  it("colours the name by the node's declaration-role bucket, distinctly per bucket", () => {
    renderWhole(nip29);
    const cases: [string, string, ShapeForm][] = [
      ["rust::pkg:nmp-nip29", "nmp-nip29", "container"],
      [
        "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup",
        "SimpleGroup",
        "type_decl",
      ],
      [
        "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish",
        "publish",
        "callable",
      ],
      [
        "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
        "relay",
        "data_member",
      ],
    ];
    const seen = new Set<string>();
    for (const [key, name, form] of cases) {
      const node = nip29.nodes.find((n) => n.key === key)!;
      expect(node.shape.form).toBe(form);
      const span = nameSpan(rowByKey(key), name);
      expect(span.className).toContain(shapeFormColorClass(form));
      seen.add(shapeFormColorClass(form));
    }
    // Each of the four cases above uses a different bucket, so each gets a
    // different colour class.
    expect(seen.size).toBe(cases.length);
  });

  it("moves the kind label to the row's far end, away from the name and shape", () => {
    renderWhole(nip29);
    const row = rowByKey(
      "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
    );
    const nameEl = nameSpan(row, "relay");
    // The kind label ("parameter") is a sibling later in the row, in the
    // `ml-auto` group with the hidden-work glyph and the decision marker —
    // not immediately after the name/shape the way it rendered before.
    const kindLabelEl = Array.from(row.querySelectorAll("span")).find(
      (el) => el.textContent === "parameter",
    );
    expect(kindLabelEl).toBeDefined();
    expect(
      nameEl.compareDocumentPosition(kindLabelEl!) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // It sits in the trailing group alongside the decision marker.
    const markerGroup = row.querySelector(".ml-auto");
    expect(markerGroup).toContainElement(kindLabelEl!);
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
  /**
   * Every branch starts collapsed now, so the navigation tests below expand
   * the whole tree first, with the recursive `*` action under test elsewhere
   * in "expand actions" — real, live, uncontrolled expansion state, not a
   * frozen `collapsed` prop, so the row-to-row moves that follow are genuine.
   */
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
    await user.keyboard("*");
    return { user, model: fullRows(nip29) };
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
    // Independent of `focusFirstRow`, which now expands everything first:
    // this test is specifically about a row that starts collapsed, which
    // every branch does by default.
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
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
    await user.keyboard("*");
    expect(selected).toEqual([]); // expanding does not select
    await user.keyboard("{ArrowDown}{ArrowDown}");
    const model = fullRows(nip29);
    expect(selected).toEqual([model[1]!.node.key, model[2]!.node.key]);
  });
});

describe("expand actions", () => {
  const rootKey = "rust::pkg:nmp-nip29";

  it("selects a row and toggles its immediate children by one level when its name is clicked", async () => {
    const user = userEvent.setup();
    const selected: string[] = [];
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
        onSelectKey={(key) => selected.push(key)}
      />,
    );
    const row = rowByKey(rootKey);
    expect(row.getAttribute("aria-expanded")).toBe("false");

    await user.click(nameSpan(row, "nmp-nip29"));

    expect(row.getAttribute("aria-expanded")).toBe("true");
    expect(selected).toContain(rootKey);
  });

  it("also selects and toggles one level on a click anywhere else on the row", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const row = rowByKey(rootKey);
    expect(row.getAttribute("aria-expanded")).toBe("false");

    // Clicks the row itself, not the name span — blank space, the kind
    // label, or the summary all reach the row's own onClick the same way.
    await user.click(row);

    expect(row.getAttribute("aria-expanded")).toBe("true");
    expect(row.getAttribute("aria-selected")).toBe("true");
  });

  it("keeps the disclosure triangle's plain click toggle-only, without selecting", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const row = rowByKey(rootKey);

    await user.click(row.querySelector<HTMLElement>("[data-disclosure]")!);

    expect(row.getAttribute("aria-expanded")).toBe("true");
    expect(row.getAttribute("aria-selected")).toBe("false");
  });

  it("expands the whole collapsed subtree at once on an Alt-click of the disclosure triangle, without selecting", () => {
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const row = rowByKey(rootKey);
    const descendants = expandableDescendants(nip29.nodes, rootKey);
    expect(descendants.length).toBeGreaterThan(0);

    fireEvent.click(row.querySelector<HTMLElement>("[data-disclosure]")!, {
      altKey: true,
    });

    expect(rowByKey(rootKey).getAttribute("aria-expanded")).toBe("true");
    expect(rowByKey(rootKey).getAttribute("aria-selected")).toBe("false");
    for (const key of descendants) {
      expect(rowByKey(key).getAttribute("aria-expanded")).toBe("true");
    }
  });

  it("expands the whole subtree at once with * on a focused row", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    const descendants = expandableDescendants(nip29.nodes, rootKey);
    expect(descendants.length).toBeGreaterThan(0);
    rowByKey(rootKey).focus();

    await user.keyboard("*");

    expect(rowByKey(rootKey).getAttribute("aria-expanded")).toBe("true");
    for (const key of descendants) {
      expect(rowByKey(key).getAttribute("aria-expanded")).toBe("true");
    }
  });

  it("never expands a branch outside the node the recursive action was invoked on", async () => {
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
      />,
    );
    // Reveal the root's own two sibling module branches, both still collapsed.
    await user.click(
      rowByKey(rootKey).querySelector<HTMLElement>("[data-disclosure]")!,
    );
    const cursorKey = "rust::pkg:nmp-nip29/mod:cursor";
    const groupKey = "rust::pkg:nmp-nip29/mod:group";
    expect(rowByKey(cursorKey).getAttribute("aria-expanded")).toBe("false");
    expect(rowByKey(groupKey).getAttribute("aria-expanded")).toBe("false");
    const groupDescendants = expandableDescendants(nip29.nodes, groupKey);
    expect(groupDescendants.length).toBeGreaterThan(0);

    fireEvent.click(
      rowByKey(cursorKey).querySelector<HTMLElement>("[data-disclosure]")!,
      { altKey: true },
    );

    expect(rowByKey(cursorKey).getAttribute("aria-expanded")).toBe("true");
    // The sibling branch, and everything beneath it, is untouched.
    expect(rowByKey(groupKey).getAttribute("aria-expanded")).toBe("false");
    for (const key of groupDescendants) {
      expect(
        document.querySelector(`[role="treeitem"][data-key="${key}"]`),
      ).not.toBeInTheDocument();
    }
  });
});

describe("review policy", () => {
  /** `ReviewablePolicy::default()`, as a live server sends it. */
  const DEFAULT_POLICY: ReviewPolicyState = {
    excluded_kinds: ["parameter", "enum_variant"],
    exclude_non_public: true,
  };
  /** The fixture's four excluded symbols that carry no item. */
  const excluded = [
    "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Joined",
    "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Banned",
    "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:connect/param:timeout_ms",
    "rust::pkg:nmp-nip29/mod:store/trait:GroupStore/method:load/param:group_id",
  ];

  function renderWithPolicy(
    fixture: Fixture,
    policy: ReviewPolicyState | null,
    selectedKey: string | null = null,
  ) {
    return render(
      <SymbolTree
        nodes={fixture.nodes}
        items={fixture.items}
        collapsed={new Set<string>()}
        selectedKey={selectedKey}
        overscan={fixture.nodes.length}
        reviewPolicy={policy}
      />,
    );
  }

  it("gives a symbol the policy excludes no row at all", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    for (const key of excluded) {
      expect(document.querySelector(`[data-key="${key}"]`)).toBeNull();
    }
    expect(rows().length).toBe(nip29.nodes.length - excluded.length);
  });

  it("shows every row again when the session states no policy", () => {
    renderWithPolicy(nip29, null);
    expect(rows().length).toBe(nip29.nodes.length);
  });

  it("leaves every review item with exactly one row", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    const rendered = rows().map((row) => row.dataset.key);
    const itemIds = rendered
      .map((key) => nip29.nodes.find((n) => n.key === key)!.item_id)
      .filter((id): id is string => id !== null);
    expect(new Set(itemIds).size).toBe(itemIds.length);
    expect(new Set(itemIds)).toEqual(new Set(nip29.items.map((item) => item.id)));
  });

  it("lifts a private module's public child instead of dropping it", () => {
    const base = nip29.nodes[0]!;
    const nodes: TreeNode[] = [
      { ...base, key: "pkg", parent_key: null, kind: "package", name: "fava", item_id: null, reviewable: false, has_children: true },
      { ...base, key: "pkg/builder", parent_key: "pkg", kind: "module", name: "builder", visibility: "private", item_id: null, reviewable: false, has_children: true },
      { ...base, key: "pkg/builder/B", parent_key: "pkg/builder", kind: "struct", name: "FavaBuilder", visibility: "public", item_id: null, reviewable: false, has_children: false },
    ];
    render(
      <SymbolTree
        nodes={nodes}
        items={[]}
        collapsed={new Set<string>()}
        overscan={nodes.length}
        reviewPolicy={DEFAULT_POLICY}
      />,
    );

    expect(rows().map((row) => row.dataset.key)).toEqual(["pkg", "pkg/builder/B"]);
    // No indentation gap where the private module used to be.
    expect(rowByKey("pkg/builder/B").getAttribute("aria-level")).toBe("2");
    expect(rowByKey("pkg/builder/B").getAttribute("aria-setsize")).toBe("1");
  });

  it("describes the elided hierarchy in ARIA, never the real one", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    // `Membership` declares three variants. Two are item-less and elided; the
    // one the core still emitted an item for keeps its row, and it is now an
    // only child — the sibling count ARIA reports is the elided one.
    const surviving = rowByKey(
      "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Invited",
    );
    expect(surviving.getAttribute("aria-setsize")).toBe("1");
    expect(surviving.getAttribute("aria-posinset")).toBe("1");
    // And no indentation gap: it is still one level under its enum.
    const enumLevel = Number(
      rowByKey("rust::pkg:nmp-nip29/mod:group/enum:Membership").getAttribute(
        "aria-level",
      ),
    );
    expect(Number(surviving.getAttribute("aria-level"))).toBe(enumLevel + 1);
  });

  it("selects an elided symbol without inventing a row for it", () => {
    // This is the inspector path: a resolved type reference or a search result
    // can name a symbol the policy elided, and the reviewer must still be able
    // to look at it. Selection lands, the inspector reads it from `nodes`, and
    // the tree stays exactly as it was.
    const target = excluded[0]!;
    renderWithPolicy(nip29, DEFAULT_POLICY, target);

    expect(document.querySelector(`[data-key="${target}"]`)).toBeNull();
    expect(rows().length).toBe(nip29.nodes.length - excluded.length);
    expect(screen.queryAllByRole("treeitem", { selected: true })).toHaveLength(0);
  });

  it("composes with the kind filter without losing or duplicating a row", () => {
    const kinds = new Set<SymbolKind>(["struct", "method", "enum", "enum_variant"]);
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        collapsed={new Set<string>()}
        overscan={nip29.nodes.length}
        kindFilter={kinds}
        reviewPolicy={DEFAULT_POLICY}
      />,
    );

    const rendered = rows().map((row) => row.dataset.key!);
    // Each rule's removals, unioned — never a row twice, never one the other
    // rule already took away.
    const expected = nip29.nodes
      .filter((n) => kinds.has(n.kind))
      .filter((n) => n.item_id !== null || !excluded.includes(n.key))
      .map((n) => n.key);
    expect(rendered).toEqual(expected);
    expect(new Set(rendered).size).toBe(rendered.length);
  });

  it("never changes what the session requires", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    // Elision is presentation. The unresolved set is read from `items`, never
    // from the rendered rows, and the symbols themselves stay in the signed
    // surface either way.
    expect(unresolvedItemIds(nip29.items).size).toBe(
      nip29Readiness.pending.length + nip29Readiness.feedback_requested.length,
    );
  });

  it("has no axe violations with the policy applied", async () => {
    const { container } = renderWithPolicy(nip29, DEFAULT_POLICY);
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("kind filter", () => {
  /** Structs and their methods only: every module and the package are elided. */
  const structsAndMethods = new Set<SymbolKind>(["struct", "method"]);
  const publishRequest = "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest";
  const publishSend = `${publishRequest}/method:send`;
  /** A method whose whole ancestor chain — trait, module, package — is elided. */
  const traitMethod = "rust::pkg:nmp-nip29/mod:store/trait:GroupStore/method:load";

  function renderFiltered(kindFilter: ReadonlySet<SymbolKind>, collapsed = new Set<string>()) {
    return render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        collapsed={collapsed}
        overscan={nip29.nodes.length}
        kindFilter={kindFilter}
      />,
    );
  }

  it("removes the rows of an unchecked kind and lifts their children to the nearest visible ancestor", () => {
    renderFiltered(structsAndMethods);

    const rendered = rows();
    const kinds = new Set(
      rendered.map((row) => nip29.nodes.find((n) => n.key === row.dataset.key)!.kind),
    );
    // No module and no package survives as a row, even though every struct
    // sits inside one — an ancestor is structure now, not an extra row.
    expect(kinds).toEqual(new Set(["struct", "method"]));
    expect(rendered.length).toBe(
      nip29.nodes.filter((n) => n.kind === "struct" || n.kind === "method").length,
    );

    // The struct kept its methods; the module between it and the package is
    // simply gone from the indentation.
    expect(rowByKey(publishRequest).getAttribute("aria-level")).toBe("1");
    expect(rowByKey(publishSend).getAttribute("aria-level")).toBe("2");

    // And no group, section or heading was invented to stand in for the rows
    // the filter removed.
    const tree = screen.getByRole("tree");
    expect(within(tree).queryAllByRole("group")).toHaveLength(0);
    expect(within(tree).queryAllByRole("heading")).toHaveLength(0);
  });

  it("lifts a row to the top level when its whole ancestor chain is unchecked", () => {
    renderFiltered(structsAndMethods);

    // Its trait, its module and the package are all elided, so it is a root.
    expect(rowByKey(traitMethod).getAttribute("aria-level")).toBe("1");
  });

  it("describes the elided hierarchy in ARIA, counting every lifted sibling", () => {
    renderFiltered(structsAndMethods);

    const roots = rows().filter((row) => row.getAttribute("aria-level") === "1");
    // Nine structs plus the one method that lifted past its trait.
    expect(roots).toHaveLength(10);
    roots.forEach((row, at) => {
      expect(row.getAttribute("aria-posinset")).toBe(String(at + 1));
      expect(row.getAttribute("aria-setsize")).toBe("10");
    });

    // A struct's own methods are its whole sibling set at the new depth.
    const methodsOfStruct = nip29.nodes.filter(
      (n) => n.parent_key === publishRequest && n.kind === "method",
    );
    const send = rowByKey(publishSend);
    expect(send.getAttribute("aria-setsize")).toBe(String(methodsOfStruct.length));
    expect(send.getAttribute("aria-posinset")).toBe("1");
  });

  it("shows every kind when the filter is null, the default", () => {
    const first = renderWhole(nip29);
    const withoutFilter = rows().length;
    first.unmount();

    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        collapsed={new Set<string>()}
        overscan={nip29.nodes.length}
        kindFilter={null}
      />,
    );
    expect(rows().length).toBe(withoutFilter);
  });

  it("keeps expansion working for a row whose children arrived by elision", async () => {
    const user = userEvent.setup();
    // Uncontrolled expansion, so the reviewer's own collapse is what decides.
    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        overscan={nip29.nodes.length}
        kindFilter={structsAndMethods}
      />,
    );

    const struct = rowByKey(publishRequest);
    expect(struct.getAttribute("aria-expanded")).toBe("false");
    expect(
      document.querySelector(`[role="treeitem"][data-key="${publishSend}"]`),
    ).not.toBeInTheDocument();

    await user.click(struct.querySelector<HTMLElement>("[data-disclosure]")!);
    expect(rowByKey(publishRequest).getAttribute("aria-expanded")).toBe("true");
    expect(rowByKey(publishSend)).toBeInTheDocument();

    await user.click(
      rowByKey(publishRequest).querySelector<HTMLElement>("[data-disclosure]")!,
    );
    expect(
      document.querySelector(`[role="treeitem"][data-key="${publishSend}"]`),
    ).not.toBeInTheDocument();
  });

  it("never silently hides the selected row or its ancestors, even outside the filter", () => {
    const paramKey =
      "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay";
    const selectedNode = nip29.nodes.find((n) => n.key === paramKey)!;
    expect(selectedNode.kind).toBe("parameter");

    render(
      <SymbolTree
        nodes={nip29.nodes}
        items={nip29.items}
        collapsed={new Set<string>()}
        overscan={nip29.nodes.length}
        selectedKey={paramKey}
        // Excludes "parameter" and every one of its ancestors' kinds.
        kindFilter={new Set<SymbolKind>(["struct"])}
      />,
    );

    const row = rowByKey(paramKey);
    expect(row).toBeInTheDocument();
    expect(row.getAttribute("aria-selected")).toBe("true");
    for (const ancestor of ancestorKeys(nip29.nodes, paramKey)) {
      expect(rowByKey(ancestor)).toBeInTheDocument();
    }
  });

  it("flags the nearest visible row when the filter elided unresolved review work", () => {
    const hiddenNode = nip29.nodes.find((n) => n.key === publishSend)!;
    const hiddenItem = nip29.items.find((i) => i.id === hiddenNode.item_id);
    expect(hiddenItem).toBeDefined();
    expect(hiddenItem!.decision).not.toBe("approved");

    // Keeps the struct, elides its unresolved method: the work is now on a row
    // that does not exist, so the row that ate it has to say so.
    renderFiltered(new Set<SymbolKind>(["struct", "field"]));

    expect(
      document.querySelector(`[role="treeitem"][data-key="${publishSend}"]`),
    ).not.toBeInTheDocument();
    expect(rowByKey(publishRequest).getAttribute("aria-label")).toContain(
      "contains unresolved review work",
    );
  });

  it("says so on the tree itself when elided review work has no visible ancestor left", () => {
    // Nothing is checked, so every row is elided and the unresolved work lifts
    // past every ancestor. There is no row left to carry the marker.
    renderFiltered(new Set<SymbolKind>());

    expect(screen.getByRole("status")).toHaveTextContent(
      /hiding unresolved review work/i,
    );
  });

  it("renders nothing when no kind is checked — an empty tree, not an unfiltered one", () => {
    renderFiltered(new Set<SymbolKind>());
    expect(screen.queryAllByRole("treeitem")).toHaveLength(0);
  });

  it("keeps the required-decision set exactly what `items` says, filter or not", () => {
    const before = unresolvedItemIds(nip29.items);
    expect(before.size).toBeGreaterThan(0);

    renderFiltered(new Set<SymbolKind>(["method"]));
    expect(unresolvedItemIds(nip29.items)).toEqual(before);
  });

  it("leaves every decision, the pending set and readiness byte-identical", () => {
    const snapshot = (): string =>
      JSON.stringify({
        readiness: nip29Readiness,
        decisions: nip29.items.map((i) => [i.id, i.digest, i.decision]),
      });
    const before = snapshot();

    const shown = renderFiltered(structsAndMethods);
    expect(rows().length).toBeGreaterThan(0);
    expect(snapshot()).toBe(before);
    shown.unmount();

    // And with the filter turned all the way down, where no row renders at all.
    renderFiltered(new Set<SymbolKind>());
    expect(screen.queryAllByRole("treeitem")).toHaveLength(0);
    expect(snapshot()).toBe(before);

    expect(nip29Readiness.pending.length).toBeGreaterThan(0);
    expect(nip29Readiness.ready).toBe(false);
  });

  it("has no axe violations with a kind filter narrowing the tree", async () => {
    const { container } = renderFiltered(new Set<SymbolKind>(["method", "function"]));
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no axe violations while reporting work the filter hid entirely", async () => {
    const { container } = renderFiltered(new Set<SymbolKind>());
    expect(await axe(container)).toHaveNoViolations();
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

import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import { fixtureNodes } from "@/testing/session";

import edgeCases from "../../fixtures/edge-cases.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import { shapeFormColorClass } from "./rowFormat";
import { buildIndex, descendantsOf, flattenVisible, unsignedSubtrees } from "./rowModel";
import { SymbolTree } from "./SymbolTree";
import type { ReviewPolicyState, ShapeForm, SymbolKind, TreeNode } from "./types";

const nip29 = fixtureNodes(rustNip29);
const edge = fixtureNodes(edgeCases);

/** Everything expanded, with a window wide enough to render every row. */
function renderWhole(nodes: readonly TreeNode[], cursorKey: string | null = null) {
  return render(
    <SymbolTree
      nodes={nodes}
      collapsed={new Set<string>()}
      cursorKey={cursorKey}
      overscan={nodes.length}
    />,
  );
}

/** Every row, tree fully expanded — for tests about navigation mechanics
 * rather than about the default-collapse policy itself. */
function fullRows(nodes: readonly TreeNode[]) {
  const index = buildIndex(nodes);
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
 * The unsigned declaration that sits deepest in the tree, and its ancestor
 * chain — the "several levels deep" case the hidden-work glyph has to cover.
 */
function deepestUnsigned(nodes: readonly TreeNode[]): {
  node: TreeNode;
  ancestors: string[];
} {
  const candidates = nodes
    .filter((n) => n.reviewable && !n.signed)
    .map((node) => ({ node, ancestors: ancestorKeys(nodes, node.key) }));
  candidates.sort((a, b) => b.ancestors.length - a.ancestors.length);
  return candidates[0]!;
}

describe("nothing is invented and nothing is hidden", () => {
  it("renders exactly one row per node the server sent", () => {
    renderWhole(nip29);
    const rendered = rows();
    expect(rendered).toHaveLength(nip29.length);
    expect(rendered.map((r) => r.dataset.key)).toEqual(
      nip29.map((n) => n.key),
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

  it("keeps every unsigned declaration when a branch is collapsed", async () => {
    const user = userEvent.setup();
    const before = unsignedSubtrees(buildIndex(nip29));
    expect(before.size).toBeGreaterThan(0);

    render(<SymbolTree nodes={nip29} overscan={nip29.length} />);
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
    // What is unsigned is derived from the nodes, never from the rendered rows.
    expect(unsignedSubtrees(buildIndex(nip29))).toEqual(before);
  });

  it("flags a freshly-loaded, fully-collapsed ancestor that hides an unsigned declaration several levels deep", () => {
    const { ancestors } = deepestUnsigned(nip29);
    expect(ancestors.length).toBeGreaterThan(1);

    render(<SymbolTree nodes={nip29} overscan={nip29.length} />);

    // The outermost ancestor is a root row, so it is rendered even though
    // everything is collapsed; every row between it and the declaration itself
    // is not rendered at all, only implied by this one flag.
    const outermost = ancestors[ancestors.length - 1]!;
    const row = rowByKey(outermost);
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect(row.getAttribute("aria-label")).toContain("contains unsigned declarations");
    // The ancestor announces the branch. It says nothing about its own state,
    // and above all never claims anything is approved.
    expect(row.getAttribute("aria-label")).not.toContain("approved");
    expect(row.getAttribute("aria-label")).not.toContain("signature stored");
  });

  it("clears an ancestor's hidden-work flag once its branch is expanded down to the declaration", async () => {
    const user = userEvent.setup();
    const { node: unsignedNode, ancestors } = deepestUnsigned(nip29); // nearest-first

    render(<SymbolTree nodes={nip29} overscan={nip29.length} />);

    // Walk from the outermost ancestor down to the item's direct parent,
    // expanding one level at a time.
    for (let i = ancestors.length - 1; i >= 0; i -= 1) {
      const row = rowByKey(ancestors[i]!);
      if (row.getAttribute("aria-expanded") === "false") {
        await user.click(row.querySelector<HTMLElement>("[data-disclosure]")!);
      }
    }

    expect(rowByKey(unsignedNode.key)).toBeInTheDocument();
    for (const key of ancestors) {
      expect(rowByKey(key).getAttribute("aria-label")).not.toContain(
        "contains unsigned declarations",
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
    const parameters = nip29.filter((n) => n.kind === "parameter");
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

  it("puts no control on a row, whether or not it can be signed", () => {
    // Signing is per symbol and happens in the panel, over the declaration
    // text the reviewer is reading. A row names a declaration; it offers no
    // way to approve one, and there is nothing left here to tick.
    renderWhole(nip29);
    expect(nip29.some((node) => node.reviewable)).toBe(true);
    for (const node of nip29) {
      expect(within(rowByKey(node.key)).queryByRole("checkbox")).toBeNull();
    }
  });

  it("says nothing in any row's name about a choice the reviewer made", () => {
    // Every word in a row's accessible name reports something the server said.
    renderWhole(nip29);
    for (const node of nip29) {
      expect(rowByKey(node.key).getAttribute("aria-label")).not.toContain("selected for signing");
    }
  });

  it("exposes no control that signs anything", () => {
    // Every button in the tree is a type link, and there is no other control.
    renderWhole(nip29);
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
      const node = nip29.find((n) => n.key === key)!;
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
    // `ml-auto` group with the hidden-work glyph, the question marker and the
    // signature marker — not immediately after the name/shape.
    const kindLabelEl = Array.from(row.querySelectorAll("span")).find(
      (el) => el.textContent === "parameter",
    );
    expect(kindLabelEl).toBeDefined();
    expect(
      nameEl.compareDocumentPosition(kindLabelEl!) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // It sits in the trailing group alongside the state markers.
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
    const external = nip29.find((n) =>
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
        nodes={nip29}
        collapsed={new Set<string>()}
        overscan={nip29.length}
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
    const index = buildIndex(nip29);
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
    const { container } = render(<SymbolTree nodes={edge} />);
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("state is never carried by colour alone", () => {
  /** The fixture's reviewable rows, half of them carrying stored evidence. */
  function withState(): TreeNode[] {
    let at = 0;
    return nip29.map((n) => {
      if (!n.reviewable) return n;
      at += 1;
      if (at % 3 === 0) return { ...n, signed: true };
      if (at % 3 === 1) return { ...n, question: "why this name?" };
      return n;
    });
  }

  it("puts stored evidence and the question channel in the accessible name and a glyph", () => {
    const nodes = withState();
    render(
      <SymbolTree nodes={nodes} collapsed={new Set<string>()} overscan={nodes.length} />,
    );

    let signed = 0;
    let asked = 0;
    for (const node of nodes) {
      if (!node.reviewable) continue;
      const row = rowByKey(node.key);
      const label = row.getAttribute("aria-label")!;
      const text = row.textContent ?? "";

      if (node.signed) {
        expect(label).toContain("signature stored");
        expect(text).toContain("✓");
        signed += 1;
      }
      if (node.question !== null) {
        expect(label).toContain("question asked");
        expect(text).toContain("?");
        asked += 1;
      }
      // "Stored" is the whole claim. Nothing on a row may say more than that.
      expect(label).not.toContain("approved");
    }

    expect(signed).toBeGreaterThan(0);
    expect(asked).toBeGreaterThan(0);
  });
});

describe("what a row does not do", () => {
  const target = "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish";

  it("has no per-row control to click at all", async () => {
    const user = userEvent.setup();
    const cursor: string[] = [];
    render(
      <SymbolTree
        nodes={nip29}
        collapsed={new Set<string>()}
        overscan={nip29.length}
        onCursorKey={(key) => cursor.push(key)}
      />,
    );

    const row = rowByKey(target);
    expect(within(row).queryByRole("checkbox")).toBeNull();

    // Clicking the row places the cursor, which is all a row has ever done on
    // its own, and is what puts the declaration in the panel where the one
    // control that signs it lives.
    await user.click(row);
    expect(cursor).toEqual([target]);
  });

  it("expands the focused branch with Space, and leaves a leaf alone", async () => {
    // Space used to tick a row. With nothing to tick it is expansion, the same
    // as Enter, and there is no second action left for it to shadow. Real,
    // uncontrolled expansion state, so the toggle is genuine.
    const user = userEvent.setup();
    const branch = nip29.find((n) => n.has_children)!;
    render(<SymbolTree nodes={nip29} overscan={nip29.length} />);

    const row = rowByKey(branch.key);
    expect(row.getAttribute("aria-expanded")).toBe("false");
    row.focus();
    await user.keyboard(" ");
    expect(rowByKey(branch.key).getAttribute("aria-expanded")).toBe("true");

    // A leaf has nothing to expand, and Space no longer has anything else to do
    // to it.
    await user.keyboard("*");
    const leaf = nip29.find((n) => n.reviewable && !n.has_children)!;
    rowByKey(leaf.key).focus();
    await user.keyboard(" ");
    expect(rowByKey(leaf.key).getAttribute("aria-expanded")).toBeNull();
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
        nodes={nip29}
        overscan={nip29.length}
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
        nodes={nip29}
        overscan={nip29.length}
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
    expect(activeKey()).toBe(nip29[0]!.key);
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

  it("reports every row the cursor lands on", async () => {
    const cursor: string[] = [];
    const user = userEvent.setup();
    render(
      <SymbolTree
        nodes={nip29}
        overscan={nip29.length}
        onCursorKey={(key) => cursor.push(key)}
      />,
    );
    rows()[0]!.focus();
    await user.keyboard("*");
    expect(cursor).toEqual([]); // expanding does not move the cursor
    await user.keyboard("{ArrowDown}{ArrowDown}");
    const model = fullRows(nip29);
    expect(cursor).toEqual([model[1]!.node.key, model[2]!.node.key]);
  });
});

describe("expand actions", () => {
  const rootKey = "rust::pkg:nmp-nip29";

  it("selects a row and toggles its immediate children by one level when its name is clicked", async () => {
    const user = userEvent.setup();
    const selected: string[] = [];
    render(
      <SymbolTree
        nodes={nip29}
        overscan={nip29.length}
        onCursorKey={(key) => selected.push(key)}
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
        nodes={nip29}
        overscan={nip29.length}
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
        nodes={nip29}
        overscan={nip29.length}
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
        nodes={nip29}
        overscan={nip29.length}
      />,
    );
    const row = rowByKey(rootKey);
    const descendants = expandableDescendants(nip29, rootKey);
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
        nodes={nip29}
        overscan={nip29.length}
      />,
    );
    const descendants = expandableDescendants(nip29, rootKey);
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
        nodes={nip29}
        overscan={nip29.length}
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
    const groupDescendants = expandableDescendants(nip29, groupKey);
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
    fixture: readonly TreeNode[],
    policy: ReviewPolicyState | null,
    selectedKey: string | null = null,
  ) {
    return render(
      <SymbolTree
        nodes={fixture}
        collapsed={new Set<string>()}
        cursorKey={selectedKey}
        overscan={fixture.length}
        reviewPolicy={policy}
      />,
    );
  }

  it("gives a symbol the policy excludes no row at all", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    for (const key of excluded) {
      expect(document.querySelector(`[data-key="${key}"]`)).toBeNull();
    }
    expect(rows().length).toBe(nip29.length - excluded.length);
  });

  it("shows every row again when the session states no policy", () => {
    renderWithPolicy(nip29, null);
    expect(rows().length).toBe(nip29.length);
  });

  it("leaves every reviewable declaration with exactly one row", () => {
    renderWithPolicy(nip29, DEFAULT_POLICY);

    const rendered = rows().map((row) => row.dataset.key);
    const signable = rendered.filter((key) => nip29.find((n) => n.key === key)!.reviewable);
    expect(new Set(signable).size).toBe(signable.length);
    expect(new Set(signable)).toEqual(
      new Set(nip29.filter((n) => n.reviewable).map((n) => n.key)),
    );
  });

  it("lifts a private module's public child instead of dropping it", () => {
    const base = nip29[0]!;
    const nodes: TreeNode[] = [
      { ...base, key: "pkg", parent_key: null, kind: "package", name: "fava", reviewable: false, has_children: true },
      { ...base, key: "pkg/builder", parent_key: "pkg", kind: "module", name: "builder", visibility: "private", reviewable: false, has_children: true },
      { ...base, key: "pkg/builder/B", parent_key: "pkg/builder", kind: "struct", name: "FavaBuilder", visibility: "public", reviewable: false, has_children: false },
    ];
    render(
      <SymbolTree
        nodes={nodes}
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

    // `Membership` declares three variants. Two are not separately approvable
    // and are elided; the one the server marked reviewable keeps its row, and
    // it is now an only child — the sibling count ARIA reports is the elided
    // one.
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
    expect(rows().length).toBe(nip29.length - excluded.length);
    expect(screen.queryAllByRole("treeitem", { selected: true })).toHaveLength(0);
  });

  it("composes with the kind filter without losing or duplicating a row", () => {
    const kinds = new Set<SymbolKind>(["struct", "method", "enum", "enum_variant"]);
    render(
      <SymbolTree
        nodes={nip29}
        collapsed={new Set<string>()}
        overscan={nip29.length}
        kindFilter={kinds}
        reviewPolicy={DEFAULT_POLICY}
      />,
    );

    const rendered = rows().map((row) => row.dataset.key!);
    // Each rule's removals, unioned — never a row twice, never one the other
    // rule already took away.
    const expected = nip29
      .filter((n) => kinds.has(n.kind))
      .filter((n) => n.reviewable || !excluded.includes(n.key))
      .map((n) => n.key);
    expect(rendered).toEqual(expected);
    expect(new Set(rendered).size).toBe(rendered.length);
  });

  it("changes what renders and nothing about what would be signed", () => {
    const before = unsignedSubtrees(buildIndex(nip29));
    renderWithPolicy(nip29, DEFAULT_POLICY);

    // Elision is presentation. What is unsigned is read from the nodes, never
    // from the rendered rows.
    expect(unsignedSubtrees(buildIndex(nip29))).toEqual(before);
    expect(before.size).toBeGreaterThan(0);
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
        nodes={nip29}
        collapsed={collapsed}
        overscan={nip29.length}
        kindFilter={kindFilter}
      />,
    );
  }

  it("removes the rows of an unchecked kind and lifts their children to the nearest visible ancestor", () => {
    renderFiltered(structsAndMethods);

    const rendered = rows();
    const kinds = new Set(
      rendered.map((row) => nip29.find((n) => n.key === row.dataset.key)!.kind),
    );
    // No module and no package survives as a row, even though every struct
    // sits inside one — an ancestor is structure now, not an extra row.
    expect(kinds).toEqual(new Set(["struct", "method"]));
    expect(rendered.length).toBe(
      nip29.filter((n) => n.kind === "struct" || n.kind === "method").length,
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
    const methodsOfStruct = nip29.filter(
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
        nodes={nip29}
        collapsed={new Set<string>()}
        overscan={nip29.length}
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
        nodes={nip29}
        overscan={nip29.length}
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
    const selectedNode = nip29.find((n) => n.key === paramKey)!;
    expect(selectedNode.kind).toBe("parameter");

    render(
      <SymbolTree
        nodes={nip29}
        collapsed={new Set<string>()}
        overscan={nip29.length}
        cursorKey={paramKey}
        // Excludes "parameter" and every one of its ancestors' kinds.
        kindFilter={new Set<SymbolKind>(["struct"])}
      />,
    );

    const row = rowByKey(paramKey);
    expect(row).toBeInTheDocument();
    expect(row.getAttribute("aria-selected")).toBe("true");
    for (const ancestor of ancestorKeys(nip29, paramKey)) {
      expect(rowByKey(ancestor)).toBeInTheDocument();
    }
  });

  it("flags the nearest visible row when the filter elided an unsigned declaration", () => {
    const hidden = nip29.find((n) => n.key === publishSend)!;
    expect(hidden.reviewable).toBe(true);
    expect(hidden.signed).toBe(false);

    // Keeps the struct, elides its unsigned method: the work is now on a row
    // that does not exist, so the row that ate it has to say so.
    renderFiltered(new Set<SymbolKind>(["struct", "field"]));

    expect(
      document.querySelector(`[role="treeitem"][data-key="${publishSend}"]`),
    ).not.toBeInTheDocument();
    expect(rowByKey(publishRequest).getAttribute("aria-label")).toContain(
      "contains unsigned declarations",
    );
  });

  it("says so on the tree itself when an elided unsigned declaration has no visible ancestor left", () => {
    // Nothing is checked, so every row is elided and the unsigned work lifts
    // past every ancestor. There is no row left to carry the marker.
    renderFiltered(new Set<SymbolKind>());

    expect(screen.getByRole("status")).toHaveTextContent(/hiding unsigned declarations/i);
  });

  it("renders nothing when no kind is checked — an empty tree, not an unfiltered one", () => {
    renderFiltered(new Set<SymbolKind>());
    expect(screen.queryAllByRole("treeitem")).toHaveLength(0);
  });

  it("leaves every declaration and every signature untouched, filter or not", () => {
    // The filter is presentation. What each row would sign, and whether an
    // event already covers it, are fields on the nodes; narrowing the view to
    // nothing at all must leave both byte-identical.
    const snapshot = (): string =>
      JSON.stringify(nip29.map((n) => [n.key, n.reviewable, n.declaration, n.signed]));
    const before = snapshot();

    const shown = renderFiltered(structsAndMethods);
    expect(rows().length).toBeGreaterThan(0);
    expect(snapshot()).toBe(before);
    shown.unmount();

    // And with the filter turned all the way down, where no row renders at all.
    renderFiltered(new Set<SymbolKind>());
    expect(screen.queryAllByRole("treeitem")).toHaveLength(0);
    expect(snapshot()).toBe(before);

    expect(nip29.filter((n) => n.reviewable && !n.signed).length).toBeGreaterThan(0);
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

describe("hide signed", () => {
  const base = nip29[0]!;

  function tree(hideSigned?: boolean, cursorKey: string | null = null) {
    const nodes: TreeNode[] = [
      { ...base, key: "mod", parent_key: null, kind: "module", name: "mod", reviewable: false, signed: false, has_children: true },
      { ...base, key: "mod/done", parent_key: "mod", kind: "struct", name: "Done", reviewable: true, signed: true, has_children: false },
      { ...base, key: "mod/todo", parent_key: "mod", kind: "struct", name: "Todo", reviewable: true, signed: false, has_children: false },
    ];
    return render(
      <SymbolTree
        nodes={nodes}
        collapsed={new Set<string>()}
        cursorKey={cursorKey}
        overscan={nodes.length}
        {...(hideSigned === undefined ? {} : { hideSigned })}
      />,
    );
  }

  it("shows every row, signed or not, when omitted", () => {
    tree();
    expect(rows().map((row) => row.dataset.key)).toEqual(["mod", "mod/done", "mod/todo"]);
  });

  it("elides only the signed row when set", () => {
    tree(true);
    expect(rows().map((row) => row.dataset.key)).toEqual(["mod", "mod/todo"]);
  });

  it("never hides the cursor's row, even when it is signed", () => {
    tree(true, "mod/done");
    const row = rowByKey("mod/done");
    expect(row).toBeInTheDocument();
    expect(row.getAttribute("aria-selected")).toBe("true");
  });

  it("has no axe violations with signed rows hidden", async () => {
    const { container } = tree(true);
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("edge cases", () => {
  it("renders a 500-child container with correct positions", () => {
    renderWhole(edge);
    const parent = "rust::pkg:edge-cases/mod:wide/struct:WideRelayTable";
    const children = edge.filter((n) => n.parent_key === parent);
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
    const deepest = edge.find((n) => n.key.includes("mod:level_19"))!;
    expect(
      Math.max(...rows().map((r) => Number(r.getAttribute("aria-level")))),
    ).toBe(21);
    expect(rowByKey(deepest.key)).toBeInTheDocument();
  });

  it("renders very long names and summaries in full, truncating only visually", () => {
    renderWhole(edge);
    const longest = [...edge].sort(
      (a, b) => b.name.length - a.name.length,
    )[0]!;
    expect(longest.name.length).toBeGreaterThan(60);
    expect(rowByKey(longest.key).textContent).toContain(longest.name);

    const wordy = [...edge].sort(
      (a, b) => (b.summary?.length ?? 0) - (a.summary?.length ?? 0),
    )[0]!;
    expect(rowByKey(wordy.key).textContent).toContain(wordy.summary);
  });

  it("renders non-ASCII and RTL names literally", () => {
    renderWhole(edge);
    for (const name of ["Όμεγα", "שלום_עולם", "مرحبا_بالعالم"]) {
      const node = edge.find((n) => n.name === name)!;
      expect(rowByKey(node.key).textContent).toContain(name);
    }
  });

  it("keeps two keys that differ only by Unicode normalization distinct", () => {
    renderWhole(edge);
    const cafes = edge.filter((n) => n.name.normalize("NFC") === "CaféRelay");
    expect(cafes).toHaveLength(2);
    expect(cafes[0]!.key).not.toBe(cafes[1]!.key);
    for (const cafe of cafes) {
      expect(rowByKey(cafe.key)).toBeInTheDocument();
    }
  });

  it("does not treat a name that looks like a key as hierarchy", () => {
    renderWhole(edge);
    const forged = edge.find(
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
    const duplicates = edge.filter((n) => n.name === "relay");
    expect(duplicates.length).toBeGreaterThan(1);
    const keys = duplicates.map((n) => rowByKey(n.key).dataset.key);
    expect(new Set(keys).size).toBe(duplicates.length);
  });
});

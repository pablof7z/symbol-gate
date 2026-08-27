import { describe, expect, it } from "vitest";

import { SYMBOL_KINDS } from "@/api/types";
import type { SymbolKind } from "@/api/types";

import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  elideByKindFilter,
  kindsPresent,
  visibleByKindFilter,
} from "./kindVisibility";
import { buildIndex, flattenAll } from "./rowModel";
import type { TreeNode } from "./types";

/** A minimal node; every test overrides only what it is about. */
function node(partial: Partial<TreeNode> & Pick<TreeNode, "key">): TreeNode {
  return {
    parent_key: null,
    name: partial.key,
    kind: "module",
    visibility: "public",
    summary: null,
    shape: { form: "container", modifiers: [], bounds: [] },
    type_references: [],
    labels: [],
    generated: false,
    presence: "current",
    reviewable: false,
    item_id: null,
    has_children: false,
    extended_documentation: null,
    doc_links: [],
    ...partial,
  };
}

const session = rustNip29.session as unknown as { nodes: TreeNode[] };

describe("kindsPresent", () => {
  it("returns only kinds with at least one row, in SYMBOL_KINDS order", () => {
    const nodes = [
      node({ key: "a", kind: "method" }),
      node({ key: "b", kind: "struct" }),
      node({ key: "c", kind: "function" }),
      node({ key: "d", kind: "struct" }),
    ];
    // SYMBOL_KINDS order: struct, ..., function, method, ...
    expect(kindsPresent(nodes)).toEqual(["struct", "function", "method"]);
  });

  it("returns nothing for an empty tree", () => {
    expect(kindsPresent([])).toEqual([]);
  });

  it("never returns a kind absent from the current nodes", () => {
    const present = new Set(kindsPresent(session.nodes));
    for (const kind of SYMBOL_KINDS) {
      const actuallyThere = session.nodes.some((n) => n.kind === kind);
      expect(present.has(kind)).toBe(actuallyThere);
    }
  });

  it("respects the SYMBOL_KINDS declaration order regardless of node order", () => {
    const kinds = kindsPresent(session.nodes);
    const positions = kinds.map((k) => SYMBOL_KINDS.indexOf(k));
    expect(positions).toEqual([...positions].sort((a, b) => a - b));
  });
});

describe("visibleByKindFilter", () => {
  it("returns every key unchanged when the filter is null", () => {
    const index = buildIndex(session.nodes);
    const visible = visibleByKindFilter(index, null);
    expect(visible).toEqual(new Set(index.byKey.keys()));
  });

  it("keeps a node whose own kind is selected, and nothing else — being the ancestor of a match is not enough", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "fn", parent_key: "mod", kind: "function" }),
      node({ key: "other-mod", parent_key: "pkg", kind: "module" }),
      node({ key: "const", parent_key: "other-mod", kind: "constant" }),
    ];
    const index = buildIndex(nodes);
    const visible = visibleByKindFilter(index, new Set<SymbolKind>(["function"]));

    // `mod` and `pkg` survive as structure, through elision, not as rows.
    expect(visible).toEqual(new Set(["fn"]));
  });

  it("keeps an exempt key whatever its kind, so the selected row is never hidden", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "fn", parent_key: "pkg", kind: "function" }),
    ];
    const index = buildIndex(nodes);
    const visible = visibleByKindFilter(
      index,
      new Set<SymbolKind>(["function"]),
      new Set(["pkg"]),
    );

    expect(visible).toEqual(new Set(["fn", "pkg"]));
  });

  it("never invents a node: every visible key is a real key from the index", () => {
    const index = buildIndex(session.nodes);
    const visible = visibleByKindFilter(index, new Set<SymbolKind>(["method"]));
    for (const key of visible) {
      expect(index.byKey.has(key)).toBe(true);
    }
  });

  it("shows nothing for a filter matching no present kind", () => {
    const index = buildIndex(session.nodes);
    const visible = visibleByKindFilter(index, new Set<SymbolKind>(["macro"]));
    expect(visible.size).toBe(0);
  });

  it("shows everything when the filter includes every present kind", () => {
    const index = buildIndex(session.nodes);
    const visible = visibleByKindFilter(index, new Set(kindsPresent(session.nodes)));
    expect(visible).toEqual(new Set(index.byKey.keys()));
  });
});

describe("elideByKindFilter", () => {
  /**
   * The reviewer's own example. `A` is a container, `b` and `c` are of the kind
   * being unchecked, and each carries two children of a kind that stays.
   */
  const abc = [
    node({ key: "A", kind: "struct" }),
    node({ key: "A.b", parent_key: "A", kind: "module" }),
    node({ key: "A.b.1", parent_key: "A.b", kind: "function" }),
    node({ key: "A.b.2", parent_key: "A.b", kind: "function" }),
    node({ key: "A.c", parent_key: "A", kind: "module" }),
    node({ key: "A.c.1", parent_key: "A.c", kind: "function" }),
    node({ key: "A.c.2", parent_key: "A.c", kind: "function" }),
  ];
  const notModule = new Set<SymbolKind>(["struct", "function"]);

  it("hands back the very index it was given when the filter is null", () => {
    const index = buildIndex(session.nodes);
    expect(elideByKindFilter(index, null).index).toBe(index);
  });

  it("removes the unchecked rows and lifts their children to the nearest visible ancestor", () => {
    const view = elideByKindFilter(buildIndex(abc), notModule);
    const rows = flattenAll(view.index);

    // Four rows under `A`, in their original order: not merged, not sorted,
    // not deduplicated, even though `b` and `c` each contributed a "1" and a
    // "2". `b` and `c` themselves are gone.
    expect(rows.map((row) => row.node.key)).toEqual([
      "A",
      "A.b.1",
      "A.b.2",
      "A.c.1",
      "A.c.2",
    ]);
    expect(view.index.childrenOf.get("A")?.map((n) => n.key)).toEqual([
      "A.b.1",
      "A.b.2",
      "A.c.1",
      "A.c.2",
    ]);
  });

  it("computes depth over the elided tree, leaving no gap where a row was removed", () => {
    const view = elideByKindFilter(buildIndex(abc), notModule);

    // Two levels deep in the real tree, one level deep in what is rendered.
    expect(flattenAll(view.index).map((row) => row.level)).toEqual([1, 2, 2, 2, 2]);
  });

  it("counts the lifted rows as one sibling set, which is what ARIA must describe", () => {
    const view = elideByKindFilter(buildIndex(abc), notModule);
    const lifted = flattenAll(view.index).slice(1);

    expect(lifted.map((row) => row.posInSet)).toEqual([1, 2, 3, 4]);
    expect(lifted.map((row) => row.setSize)).toEqual([4, 4, 4, 4]);
  });

  it("makes a row that gained lifted children expandable, and one that lost them a leaf", () => {
    const view = elideByKindFilter(buildIndex(abc), notModule);
    const rows = flattenAll(view.index);

    expect(rows[0]!.expandable).toBe(true);
    expect(rows.slice(1).every((row) => !row.expandable)).toBe(true);
  });

  it("lifts a row two levels when both of its ancestors are hidden", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "inner", parent_key: "mod", kind: "module" }),
      node({ key: "fn", parent_key: "inner", kind: "function" }),
    ];
    const view = elideByKindFilter(
      buildIndex(nodes),
      new Set<SymbolKind>(["package", "function"]),
    );

    expect(flattenAll(view.index).map((row) => [row.node.key, row.level])).toEqual([
      ["pkg", 1],
      ["fn", 2],
    ]);
  });

  it("makes a root of a node whose whole ancestor chain is hidden", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "fn", parent_key: "mod", kind: "function" }),
    ];
    const view = elideByKindFilter(
      buildIndex(nodes),
      new Set<SymbolKind>(["function"]),
    );

    expect(view.index.roots.map((n) => n.key)).toEqual(["fn"]);
    expect(flattenAll(view.index).map((row) => row.level)).toEqual([1]);
  });

  it("names the nearest visible ancestor of every row it removed, or null when there is none", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "st", parent_key: "mod", kind: "struct" }),
      node({ key: "fld", parent_key: "st", kind: "field" }),
    ];
    const view = elideByKindFilter(
      buildIndex(nodes),
      new Set<SymbolKind>(["struct"]),
    );

    // `pkg` and `mod` lifted past every ancestor; `fld` still has `st` above it.
    expect(view.hostOf.get("pkg")).toBeNull();
    expect(view.hostOf.get("mod")).toBeNull();
    expect(view.hostOf.get("fld")).toBe("st");
    // A row that kept its place is not in `hostOf` at all.
    expect(view.hostOf.has("st")).toBe(false);
  });

  it("shows nothing at all when no kind is checked — an empty tree, not an unfiltered one", () => {
    const index = buildIndex(session.nodes);
    const view = elideByKindFilter(index, new Set<SymbolKind>());

    expect(flattenAll(view.index)).toEqual([]);
    expect(view.index.roots).toEqual([]);
    // Every real node is accounted for as elided; none of it is silently lost.
    expect(view.hostOf.size).toBe(index.nodes.length);
  });

  it("never invents a node: every node in the elided tree is the real one", () => {
    const index = buildIndex(session.nodes);
    const view = elideByKindFilter(index, new Set<SymbolKind>(["method", "field"]));

    expect(view.index.nodes.length).toBeGreaterThan(0);
    for (const elided of view.index.nodes) {
      expect(index.byKey.get(elided.key)).toBe(elided);
    }
  });

  it("leaves the whole projection untouched when every present kind is checked", () => {
    const index = buildIndex(session.nodes);
    const view = elideByKindFilter(index, new Set(kindsPresent(session.nodes)));

    expect(flattenAll(view.index).map((row) => row.node.key)).toEqual(
      flattenAll(index).map((row) => row.node.key),
    );
  });
});

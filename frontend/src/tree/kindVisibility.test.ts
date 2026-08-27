import { describe, expect, it } from "vitest";

import { SYMBOL_KINDS } from "@/api/types";
import type { SymbolKind } from "@/api/types";

import rustNip29 from "../../fixtures/rust-nip29.json";
import { kindsPresent, visibleByKindFilter } from "./kindVisibility";
import { buildIndex } from "./rowModel";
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
    examples: [],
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

  it("keeps a matching node and its real ancestors, dropping unrelated siblings", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "fn", parent_key: "mod", kind: "function" }),
      node({ key: "other-mod", parent_key: "pkg", kind: "module" }),
      node({ key: "const", parent_key: "other-mod", kind: "constant" }),
    ];
    const index = buildIndex(nodes);
    const visible = visibleByKindFilter(index, new Set<SymbolKind>(["function"]));

    expect(visible).toEqual(new Set(["fn", "mod", "pkg"]));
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

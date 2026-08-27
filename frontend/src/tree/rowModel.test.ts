import { describe, expect, it } from "vitest";

import edgeCases from "../../fixtures/edge-cases.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  ancestorsOf,
  buildIndex,
  defaultCollapsed,
  descendantsOf,
  flattenAll,
  flattenVisible,
  indexItems,
  reconcileCollapsed,
  unresolvedItemIds,
  unresolvedSubtrees,
} from "./rowModel";
import type { ReviewItemView, TreeNode } from "./types";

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

function item(partial: Partial<ReviewItemView> & Pick<ReviewItemView, "id">): ReviewItemView {
  return {
    digest: `digest-${partial.id}`,
    operation: "changed",
    symbol_key: `key-${partial.id}`,
    decision: "pending",
    approvable: true,
    completeness: { state: "complete" },
    changes: [],
    feedback: null,
    carried_feedback: [],
    note_path: "notes/x.md",
    ...partial,
  };
}

const session = rustNip29.session as unknown as {
  nodes: TreeNode[];
  items: ReviewItemView[];
};
const edge = edgeCases.session as unknown as {
  nodes: TreeNode[];
  items: ReviewItemView[];
};

describe("buildIndex", () => {
  it("builds the hierarchy from parent_key, not from the key string", () => {
    // `child` nests under `parent` even though its key shares no prefix with
    // it: this is what the server does when it reattaches a node to its
    // nearest surviving ancestor after an intermediate symbol is filtered out.
    const nodes = [
      node({ key: "a::root", has_children: true }),
      node({ key: "z::elsewhere/child", parent_key: "a::root" }),
    ];
    const index = buildIndex(nodes);

    expect(index.roots.map((n) => n.key)).toEqual(["a::root"]);
    expect(index.childrenOf.get("a::root")?.map((n) => n.key)).toEqual([
      "z::elsewhere/child",
    ]);
    expect(flattenAll(index).map((r) => [r.node.key, r.level])).toEqual([
      ["a::root", 1],
      ["z::elsewhere/child", 2],
    ]);
  });

  it("treats a node whose parent is absent as a root", () => {
    const nodes = [
      node({ key: "a" }),
      node({ key: "b", parent_key: "not-in-nodes" }),
    ];
    const index = buildIndex(nodes);
    expect(index.roots.map((n) => n.key)).toEqual(["a", "b"]);
  });

  it("does not treat a key-string prefix as a parent relationship", () => {
    // `a/b` looks like a child of `a` textually, but declares no parent.
    const index = buildIndex([node({ key: "a" }), node({ key: "a/b" })]);
    expect(index.roots.map((n) => n.key)).toEqual(["a", "a/b"]);
    expect(index.childrenOf.get("a")).toBeUndefined();
  });

  it("preserves server pre-order among siblings and across the walk", () => {
    const nodes = [
      node({ key: "root", has_children: true }),
      node({ key: "z", parent_key: "root" }),
      node({ key: "m", parent_key: "root", has_children: true }),
      node({ key: "m-child", parent_key: "m" }),
      node({ key: "a", parent_key: "root" }),
    ];
    expect(flattenAll(buildIndex(nodes)).map((r) => r.node.key)).toEqual([
      "root",
      "z",
      "m",
      "m-child",
      "a",
    ]);
  });

  it("keeps every node the server sent, even in a malformed cycle", () => {
    const nodes = [
      node({ key: "x", parent_key: "y" }),
      node({ key: "y", parent_key: "x" }),
      node({ key: "ok" }),
    ];
    const rows = flattenAll(buildIndex(nodes));
    expect(rows.map((r) => r.node.key).sort()).toEqual(["ok", "x", "y"]);
  });

  it("gives every node in a real fixture exactly one row", () => {
    const index = buildIndex(session.nodes);
    const rows = flattenAll(index);
    expect(rows).toHaveLength(session.nodes.length);
    expect(new Set(rows.map((r) => r.node.key)).size).toBe(session.nodes.length);
  });

  it("preserves the server's array order as tree order on a real fixture", () => {
    const rows = flattenAll(buildIndex(session.nodes));
    expect(rows.map((r) => r.node.key)).toEqual(session.nodes.map((n) => n.key));
  });

  it("agrees with the server's has_children flag on every fixture node", () => {
    for (const fixture of [session, edge]) {
      const index = buildIndex(fixture.nodes);
      for (const n of fixture.nodes) {
        const children = index.childrenOf.get(n.key) ?? [];
        expect(children.length > 0).toBe(n.has_children);
      }
    }
  });
});

describe("aria positions", () => {
  it("counts the full sibling set, not the visible one", () => {
    const index = buildIndex(edge.nodes);
    const rows = flattenAll(index);
    for (const row of rows) {
      const parent = row.node.parent_key;
      const siblings =
        parent !== null && index.byKey.has(parent)
          ? (index.childrenOf.get(parent) ?? [])
          : index.roots;
      expect(row.setSize).toBe(siblings.length);
      expect(siblings[row.posInSet - 1]?.key).toBe(row.node.key);
    }
  });

  it("handles the 500-child container and the 20-level chain", () => {
    const index = buildIndex(edge.nodes);
    const rows = flattenAll(index);
    expect(Math.max(...rows.map((r) => r.setSize))).toBe(500);
    expect(Math.max(...rows.map((r) => r.level))).toBe(21);
  });
});

describe("expansion", () => {
  const nodes = [
    node({ key: "root", has_children: true }),
    node({ key: "quiet", parent_key: "root", has_children: true }),
    node({ key: "quiet/leaf", parent_key: "quiet" }),
    node({ key: "busy", parent_key: "root", has_children: true }),
    node({
      key: "busy/pending",
      parent_key: "busy",
      reviewable: true,
      item_id: "i1",
    }),
  ];
  const index = buildIndex(nodes);

  it("collapses every node with a child, unconditionally", () => {
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("root")).toBe(true);
    expect(collapsed.has("quiet")).toBe(true);
    expect(collapsed.has("busy")).toBe(true);
  });

  it("collapses a branch that still carries unresolved work — the hiddenWork glyph, not expansion, is what keeps that visible", () => {
    const items = indexItems([item({ id: "i1", decision: "pending" })]);
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("busy")).toBe(true);
    expect(unresolvedSubtrees(index, items).has("busy")).toBe(true);
  });

  it("never collapses a leaf", () => {
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("quiet/leaf")).toBe(false);
    expect(collapsed.has("busy/pending")).toBe(false);
  });

  it("keeps a branch the reviewer collapsed collapsed across an update", () => {
    const userCollapsed = new Set(["busy"]);
    const known = new Set(index.byKey.keys());
    const next = reconcileCollapsed(userCollapsed, known, index);
    expect(next.has("busy")).toBe(true);
  });

  it("applies the default — now always collapsed — only to keys that are new in this projection", () => {
    const grown = buildIndex([
      ...nodes,
      node({ key: "fresh", parent_key: "root", has_children: true }),
      node({ key: "fresh/leaf", parent_key: "fresh" }),
    ]);
    // The reviewer had expanded every key they had already seen; `fresh` has
    // never been seen and takes the default.
    const next = reconcileCollapsed(
      new Set<string>(),
      new Set(index.byKey.keys()),
      grown,
    );
    expect(next.has("quiet")).toBe(false);
    expect(next.has("busy")).toBe(false);
    expect(next.has("fresh")).toBe(true);
  });

  it("hides rows but never items when a branch is collapsed", () => {
    const items = [item({ id: "i1", decision: "pending" })];
    const byId = indexItems(items);
    const open = flattenVisible(index, new Set());
    const shut = flattenVisible(index, new Set(["busy"]));

    expect(open.map((r) => r.node.key)).toContain("busy/pending");
    expect(shut.map((r) => r.node.key)).not.toContain("busy/pending");
    // The pending set is derived from items, so collapsing cannot touch it.
    expect(unresolvedItemIds(items)).toEqual(new Set(["i1"]));
    expect(unresolvedSubtrees(index, byId).has("busy")).toBe(true);
  });
});

describe("descendantsOf", () => {
  it("returns every descendant, not just immediate children", () => {
    const index = buildIndex([
      node({ key: "a", has_children: true }),
      node({ key: "b", parent_key: "a", has_children: true }),
      node({ key: "c", parent_key: "b" }),
      node({ key: "d", parent_key: "a" }),
    ]);
    expect(descendantsOf(index, "a").sort()).toEqual(["b", "c", "d"]);
  });

  it("excludes the node itself and anything outside its subtree", () => {
    const index = buildIndex([
      node({ key: "a", has_children: true }),
      node({ key: "a/child", parent_key: "a" }),
      node({ key: "unrelated" }),
    ]);
    expect(descendantsOf(index, "a")).not.toContain("a");
    expect(descendantsOf(index, "a")).not.toContain("unrelated");
  });

  it("is empty for a leaf", () => {
    const index = buildIndex([node({ key: "solo" })]);
    expect(descendantsOf(index, "solo")).toEqual([]);
  });

  it("terminates on a cycle", () => {
    const index = buildIndex([
      node({ key: "x", parent_key: "y", has_children: true }),
      node({ key: "y", parent_key: "x", has_children: true }),
    ]);
    expect(descendantsOf(index, "x").length).toBeLessThanOrEqual(2);
  });

  it("agrees with ancestorsOf: every descendant's ancestor chain includes the node", () => {
    const index = buildIndex(session.nodes);
    for (const root of index.roots.slice(0, 3)) {
      for (const key of descendantsOf(index, root.key)) {
        expect(ancestorsOf(index, key)).toContain(root.key);
      }
    }
  });
});

describe("unresolvedSubtrees", () => {
  it("marks every ancestor of unresolved work on a real fixture", () => {
    const index = buildIndex(session.nodes);
    const byId = indexItems(session.items);
    const carries = unresolvedSubtrees(index, byId);

    const unresolvedNodes = session.nodes.filter(
      (n) => n.item_id !== null && byId.get(n.item_id)?.decision !== "approved",
    );
    expect(unresolvedNodes.length).toBeGreaterThan(0);
    for (const n of unresolvedNodes) {
      expect(carries.has(n.key)).toBe(true);
      for (const ancestor of ancestorsOf(index, n.key)) {
        expect(carries.has(ancestor)).toBe(true);
      }
    }
  });

  it("does not mark a branch whose work is all approved", () => {
    const index = buildIndex([
      node({ key: "root", has_children: true }),
      node({ key: "done", parent_key: "root", reviewable: true, item_id: "i1" }),
    ]);
    const carries = unresolvedSubtrees(
      index,
      indexItems([item({ id: "i1", decision: "approved" })]),
    );
    expect(carries.size).toBe(0);
  });
});

describe("ancestorsOf", () => {
  it("returns the chain nearest-parent-first", () => {
    const index = buildIndex([
      node({ key: "a", has_children: true }),
      node({ key: "b", parent_key: "a", has_children: true }),
      node({ key: "c", parent_key: "b" }),
    ]);
    expect(ancestorsOf(index, "c")).toEqual(["b", "a"]);
  });

  it("terminates on a cycle", () => {
    const index = buildIndex([
      node({ key: "x", parent_key: "y" }),
      node({ key: "y", parent_key: "x" }),
    ]);
    expect(ancestorsOf(index, "x").length).toBeLessThanOrEqual(2);
  });
});

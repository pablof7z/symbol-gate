import { describe, expect, it } from "vitest";

import { fixtureNodes, node as makeNode, reviewableNode } from "@/testing/session";

import edgeCases from "../../fixtures/edge-cases.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  ancestorsOf,
  buildIndex,
  defaultCollapsed,
  descendantsOf,
  flattenAll,
  flattenVisible,
  reconcileCollapsed,
  unsignedSubtrees,
} from "./rowModel";
import type { TreeNode } from "./types";

/** A minimal node; every test overrides only what it is about. */
function node(partial: Partial<TreeNode> & Pick<TreeNode, "key">): TreeNode {
  return makeNode(partial.key, { kind: "module", ...partial });
}

// Real extractor hierarchies: a 500-child container and a 21-level chain are
// worth testing against something a repository actually produced. Only the
// fields this module reads come from them — see `fixtureNodes`.
const session = fixtureNodes(rustNip29);
const edge = fixtureNodes(edgeCases);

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
    const nodes = [node({ key: "a" }), node({ key: "b", parent_key: "not-in-nodes" })];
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

  it("gives every node in a real hierarchy exactly one row", () => {
    const index = buildIndex(session);
    const rows = flattenAll(index);
    expect(rows).toHaveLength(session.length);
    expect(new Set(rows.map((r) => r.node.key)).size).toBe(session.length);
  });

  it("preserves the server's array order as tree order on a real hierarchy", () => {
    const rows = flattenAll(buildIndex(session));
    expect(rows.map((r) => r.node.key)).toEqual(session.map((n) => n.key));
  });

  it("agrees with the server's has_children flag on every fixture node", () => {
    for (const nodes of [session, edge]) {
      const index = buildIndex(nodes);
      for (const n of nodes) {
        const children = index.childrenOf.get(n.key) ?? [];
        expect(children.length > 0).toBe(n.has_children);
      }
    }
  });
});

describe("aria positions", () => {
  it("counts the full sibling set, not the visible one", () => {
    const index = buildIndex(edge);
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
    const index = buildIndex(edge);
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
    reviewableNode("busy/unsigned", { parent_key: "busy" }),
  ];
  const index = buildIndex(nodes);

  it("collapses every node with a child, unconditionally", () => {
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("root")).toBe(true);
    expect(collapsed.has("quiet")).toBe(true);
    expect(collapsed.has("busy")).toBe(true);
  });

  it("collapses a branch that still holds an unsigned declaration — the hiddenWork glyph, not expansion, is what keeps that visible", () => {
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("busy")).toBe(true);
    expect(unsignedSubtrees(index).has("busy")).toBe(true);
  });

  it("never collapses a leaf", () => {
    const collapsed = defaultCollapsed(index);
    expect(collapsed.has("quiet/leaf")).toBe(false);
    expect(collapsed.has("busy/unsigned")).toBe(false);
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
    const next = reconcileCollapsed(new Set<string>(), new Set(index.byKey.keys()), grown);
    expect(next.has("quiet")).toBe(false);
    expect(next.has("busy")).toBe(false);
    expect(next.has("fresh")).toBe(true);
  });

  it("hides rows but never unsigned work when a branch is collapsed", () => {
    const open = flattenVisible(index, new Set());
    const shut = flattenVisible(index, new Set(["busy"]));

    expect(open.map((r) => r.node.key)).toContain("busy/unsigned");
    expect(shut.map((r) => r.node.key)).not.toContain("busy/unsigned");
    // Derived from the nodes, so collapsing cannot touch it.
    expect(unsignedSubtrees(index).has("busy")).toBe(true);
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
    const index = buildIndex(session);
    for (const root of index.roots.slice(0, 3)) {
      for (const key of descendantsOf(index, root.key)) {
        expect(ancestorsOf(index, key)).toContain(root.key);
      }
    }
  });
});

describe("unsignedSubtrees", () => {
  it("marks every ancestor of an unsigned declaration", () => {
    const index = buildIndex([
      node({ key: "root", has_children: true }),
      node({ key: "mid", parent_key: "root", has_children: true }),
      reviewableNode("mid/unsigned", { parent_key: "mid" }),
    ]);
    const carries = unsignedSubtrees(index);
    expect([...carries].sort()).toEqual(["mid", "mid/unsigned", "root"]);
  });

  it("does not mark a branch whose declarations are all covered by a stored event", () => {
    const index = buildIndex([
      node({ key: "root", has_children: true }),
      reviewableNode("done", { parent_key: "root", signed: true }),
    ]);
    expect(unsignedSubtrees(index).size).toBe(0);
  });

  it("ignores a row that is not separately approvable, however it looks", () => {
    // Context rows have nothing to sign, so an unsigned one is not work.
    const index = buildIndex([
      node({ key: "root", has_children: true }),
      node({ key: "context", parent_key: "root" }),
    ]);
    expect(unsignedSubtrees(index).size).toBe(0);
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

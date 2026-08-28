import { describe, expect, it } from "vitest";

import { SYMBOL_KINDS } from "@/api/types";
import type { ReviewPolicyState, SymbolKind } from "@/api/types";

import { fixtureNodes, node as makeNode } from "@/testing/session";

import rustNip29 from "../../fixtures/rust-nip29.json";
import typescriptApp from "../../fixtures/typescript-app.json";
import { buildIndex, flattenAll } from "./rowModel";
import {
  elideHiddenRows,
  filterFromHiddenKinds,
  hiddenKindsFor,
  isPolicyReviewable,
  kindsPresent,
  visibleRowKeys,
} from "./rowVisibility";
import type { TreeNode } from "./types";

/** A minimal node; every test overrides only what it is about. */
function node(partial: Partial<TreeNode> & Pick<TreeNode, "key">): TreeNode {
  return makeNode(partial.key, {
    name: partial.key,
    kind: "module",
    shape: { form: "container", modifiers: [], bounds: [] },
    ...partial,
  });
}

/**
 * `ReviewablePolicy::default()` as the server sends it: parameters and enum
 * variants are part of the declaration that owns them, and a known-private
 * symbol is nobody's to approve.
 */
const DEFAULT_POLICY: ReviewPolicyState = {
  excluded_kinds: ["parameter", "enum_variant"],
  exclude_non_public: true,
};

const session = fixtureNodes(rustNip29);
const tsSession = fixtureNodes(typescriptApp);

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
    const present = new Set(kindsPresent(session));
    for (const kind of SYMBOL_KINDS) {
      const actuallyThere = session.some((n: TreeNode) => n.kind === kind);
      expect(present.has(kind)).toBe(actuallyThere);
    }
  });

  it("respects the SYMBOL_KINDS declaration order regardless of node order", () => {
    const kinds = kindsPresent(session);
    const positions = kinds.map((k: SymbolKind) => SYMBOL_KINDS.indexOf(k));
    expect(positions).toEqual([...positions].sort((a, b) => a - b));
  });
});

describe("hiddenKindsFor and filterFromHiddenKinds", () => {
  const kinds: SymbolKind[] = ["struct", "function", "method"];

  it("round-trips an explicit selection through the hidden representation", () => {
    const shown = new Set<SymbolKind>(["struct", "method"]);
    const hidden = hiddenKindsFor(kinds, shown);
    expect(hidden).toEqual(["function"]);
    expect(filterFromHiddenKinds(kinds, hidden)).toEqual(shown);
  });

  it("stores no filter as no hidden kinds, and reads no hidden kinds back as no filter", () => {
    expect(hiddenKindsFor(kinds, null)).toEqual([]);
    expect(filterFromHiddenKinds(kinds, [])).toBeNull();
    expect(filterFromHiddenKinds(kinds)).toBeNull();
  });

  it("does not record a kind that is not present, and ignores one on the way back", () => {
    // "enum" was never a checkbox for this tree; excluding it from `shown`
    // must not manufacture a stored exclusion for a kind that isn't there.
    const shown = new Set<SymbolKind>(kinds);
    expect(hiddenKindsFor(kinds, shown)).toEqual([]);

    // A hidden list naming a kind the current session doesn't have (left over
    // from a rescan, or another repository's tree) is simply inert.
    expect(filterFromHiddenKinds(kinds, ["enum", "trait"])).toBeNull();
  });

  it("shows a kind the stored filter never named, including one that arrived after the filter was saved", () => {
    // The filter was saved back when "method" did not exist in this tree yet.
    const hidden = ["function"];
    const restored = filterFromHiddenKinds(kinds, hidden);
    expect(restored).not.toBeNull();
    expect(restored?.has("method")).toBe(true);
    expect(restored?.has("struct")).toBe(true);
    expect(restored?.has("function")).toBe(false);
  });
});

describe("isPolicyReviewable", () => {
  it("excludes a kind the policy named", () => {
    expect(isPolicyReviewable(node({ key: "p", kind: "parameter" }), DEFAULT_POLICY)).toBe(
      false,
    );
    expect(isPolicyReviewable(node({ key: "f", kind: "function" }), DEFAULT_POLICY)).toBe(
      true,
    );
  });

  it("excludes a known-private symbol, and only a known-private one", () => {
    const private_ = node({ key: "a", kind: "function", visibility: "private" });
    const unspecified = node({ key: "b", kind: "function", visibility: "unspecified" });
    const protected_ = node({ key: "c", kind: "function", visibility: "protected" });

    expect(isPolicyReviewable(private_, DEFAULT_POLICY)).toBe(false);
    // An extractor that reports no visibility must not lose its whole language.
    expect(isPolicyReviewable(unspecified, DEFAULT_POLICY)).toBe(true);
    // `exclude_non_public` is the policy's own name for a rule that tests
    // exactly `private`; anything else stays reviewable.
    expect(isPolicyReviewable(protected_, DEFAULT_POLICY)).toBe(true);
  });

  it("applies the policy it was given, not the default one", () => {
    const permissive: ReviewPolicyState = {
      excluded_kinds: [],
      exclude_non_public: false,
    };
    const private_ = node({ key: "a", kind: "parameter", visibility: "private" });
    expect(isPolicyReviewable(private_, permissive)).toBe(true);
  });

  it("judges visibility on the symbol's own declaration, never inherited", () => {
    // A private module re-exporting genuinely public API. Judging the child by
    // its ancestor would hide real API behind a private container.
    const child = node({
      key: "mod/Builder",
      parent_key: "mod",
      kind: "struct",
      visibility: "public",
    });
    expect(isPolicyReviewable(child, DEFAULT_POLICY)).toBe(true);
  });
});

describe("visibleRowKeys", () => {
  it("returns every key unchanged when no rule is stated", () => {
    const index = buildIndex(session);
    expect(visibleRowKeys(index, {})).toEqual(new Set(index.byKey.keys()));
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
    const visible = visibleRowKeys(index, {
      kinds: new Set<SymbolKind>(["function"]),
    });

    // `mod` and `pkg` survive as structure, through elision, not as rows.
    expect(visible).toEqual(new Set(["fn"]));
  });

  it("keeps an exempt key whatever its kind, so the selected row is never hidden", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "fn", parent_key: "pkg", kind: "function" }),
    ];
    const index = buildIndex(nodes);
    const visible = visibleRowKeys(index, {
      kinds: new Set<SymbolKind>(["function"]),
      exempt: new Set(["pkg"]),
    });

    expect(visible).toEqual(new Set(["fn", "pkg"]));
  });

  it("never invents a node: every visible key is a real key from the index", () => {
    const index = buildIndex(session);
    const visible = visibleRowKeys(index, { kinds: new Set<SymbolKind>(["method"]) });
    for (const key of visible) {
      expect(index.byKey.has(key)).toBe(true);
    }
  });

  it("shows nothing for a filter matching no present kind", () => {
    const index = buildIndex(session);
    const visible = visibleRowKeys(index, { kinds: new Set<SymbolKind>(["macro"]) });
    expect(visible.size).toBe(0);
  });

  it("shows everything when the filter includes every present kind", () => {
    const index = buildIndex(session);
    const visible = visibleRowKeys(index, {
      kinds: new Set(kindsPresent(session)),
    });
    expect(visible).toEqual(new Set(index.byKey.keys()));
  });

  it("drops a symbol the policy excludes, and keeps one it does not", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "priv", parent_key: "mod", kind: "function", visibility: "private" }),
      node({ key: "pub", parent_key: "mod", kind: "function", visibility: "public" }),
    ];
    const visible = visibleRowKeys(buildIndex(nodes), { review: DEFAULT_POLICY });

    expect(visible).toEqual(new Set(["mod", "pub"]));
  });

  it("keeps a symbol the server marked reviewable, because a signable declaration with no row is unreachable work", () => {
    // The server holds the policy the core actually applied. Where its answer
    // and this client's reading of `review` disagree, the server wins: nobody
    // can sign what has no row.
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({
        key: "priv",
        parent_key: "mod",
        kind: "function",
        visibility: "private",
        reviewable: true,
      }),
    ];
    const visible = visibleRowKeys(buildIndex(nodes), { review: DEFAULT_POLICY });

    expect(visible).toEqual(new Set(["mod", "priv"]));
  });

  it("applies no policy elision when the session did not state the policy", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "priv", parent_key: "mod", kind: "function", visibility: "private" }),
    ];
    const index = buildIndex(nodes);

    // Absent is "not stated", never "nothing is excluded".
    expect(visibleRowKeys(index, {})).toEqual(new Set(["mod", "priv"]));
    expect(visibleRowKeys(index, { review: null })).toEqual(new Set(["mod", "priv"]));
  });

  it("drops a signed row when hideSigned is set, and keeps an unsigned one", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "done", parent_key: "mod", kind: "function", signed: true }),
      node({ key: "todo", parent_key: "mod", kind: "function", signed: false }),
    ];
    const visible = visibleRowKeys(buildIndex(nodes), { hideSigned: true });

    expect(visible).toEqual(new Set(["mod", "todo"]));
  });

  it("shows every row, signed or not, when hideSigned is false or absent", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "done", parent_key: "mod", kind: "function", signed: true }),
    ];
    const index = buildIndex(nodes);

    expect(visibleRowKeys(index, {})).toEqual(new Set(["mod", "done"]));
    expect(visibleRowKeys(index, { hideSigned: false })).toEqual(new Set(["mod", "done"]));
  });

  it("keeps an exempt signed row even when hideSigned is set", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "done", parent_key: "mod", kind: "function", signed: true }),
    ];
    const visible = visibleRowKeys(buildIndex(nodes), {
      hideSigned: true,
      exempt: new Set(["done"]),
    });

    expect(visible).toEqual(new Set(["mod", "done"]));
  });
});

describe("elideHiddenRows", () => {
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
  const notModule = { kinds: new Set<SymbolKind>(["struct", "function"]) };

  it("hands back the very index it was given when no rule is stated", () => {
    const index = buildIndex(session);
    expect(elideHiddenRows(index, {}).index).toBe(index);
  });

  it("hands back the very index it was given when the rules remove nothing", () => {
    const index = buildIndex(session);
    const view = elideHiddenRows(index, {
      kinds: new Set(kindsPresent(session)),
      review: { excluded_kinds: [], exclude_non_public: false },
    });
    expect(view.index).toBe(index);
  });

  it("removes the unchecked rows and lifts their children to the nearest visible ancestor", () => {
    const view = elideHiddenRows(buildIndex(abc), notModule);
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
    expect(view.index.childrenOf.get("A")?.map((n: TreeNode) => n.key)).toEqual([
      "A.b.1",
      "A.b.2",
      "A.c.1",
      "A.c.2",
    ]);
  });

  it("computes depth over the elided tree, leaving no gap where a row was removed", () => {
    const view = elideHiddenRows(buildIndex(abc), notModule);

    // Two levels deep in the real tree, one level deep in what is rendered.
    expect(flattenAll(view.index).map((row) => row.level)).toEqual([1, 2, 2, 2, 2]);
  });

  it("counts the lifted rows as one sibling set, which is what ARIA must describe", () => {
    const view = elideHiddenRows(buildIndex(abc), notModule);
    const lifted = flattenAll(view.index).slice(1);

    expect(lifted.map((row) => row.posInSet)).toEqual([1, 2, 3, 4]);
    expect(lifted.map((row) => row.setSize)).toEqual([4, 4, 4, 4]);
  });

  it("makes a row that gained lifted children expandable, and one that lost them a leaf", () => {
    const view = elideHiddenRows(buildIndex(abc), notModule);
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
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["package", "function"]),
    });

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
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["function"]),
    });

    expect(view.index.roots.map((n: TreeNode) => n.key)).toEqual(["fn"]);
    expect(flattenAll(view.index).map((row) => row.level)).toEqual([1]);
  });

  it("names the nearest visible ancestor of every row it removed, or null when there is none", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "st", parent_key: "mod", kind: "struct" }),
      node({ key: "fld", parent_key: "st", kind: "field" }),
    ];
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["struct"]),
    });

    // `pkg` and `mod` lifted past every ancestor; `fld` still has `st` above it.
    expect(view.hostOf.get("pkg")).toBeNull();
    expect(view.hostOf.get("mod")).toBeNull();
    expect(view.hostOf.get("fld")).toBe("st");
    // A row that kept its place is not in `hostOf` at all.
    expect(view.hostOf.has("st")).toBe(false);
  });

  it("shows nothing at all when no kind is checked — an empty tree, not an unfiltered one", () => {
    const index = buildIndex(session);
    const view = elideHiddenRows(index, { kinds: new Set<SymbolKind>() });

    expect(flattenAll(view.index)).toEqual([]);
    expect(view.index.roots).toEqual([]);
    // Every real node is accounted for as elided; none of it is silently lost.
    expect(view.hostOf.size).toBe(index.nodes.length);
  });

  it("never invents a node: every node in the elided tree is the real one", () => {
    const index = buildIndex(session);
    const view = elideHiddenRows(index, {
      kinds: new Set<SymbolKind>(["method", "field"]),
    });

    expect(view.index.nodes.length).toBeGreaterThan(0);
    for (const elided of view.index.nodes) {
      expect(index.byKey.get(elided.key)).toBe(elided);
    }
  });

  it("leaves the whole projection untouched when every present kind is checked", () => {
    const index = buildIndex(session);
    const view = elideHiddenRows(index, {
      kinds: new Set(kindsPresent(session)),
    });

    expect(flattenAll(view.index).map((row) => row.node.key)).toEqual(
      flattenAll(index).map((row) => row.node.key),
    );
  });

  it("elides a signed row and lifts its unsigned children to the nearest visible ancestor", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "mod.done", parent_key: "mod", kind: "struct", signed: true }),
      node({ key: "mod.done.field", parent_key: "mod.done", kind: "field" }),
    ];
    const view = elideHiddenRows(buildIndex(nodes), { hideSigned: true });

    expect(flattenAll(view.index).map((row) => row.node.key)).toEqual(["mod", "mod.done.field"]);
    expect(view.hostOf.get("mod.done")).toBe("mod");
  });
});

describe("elideHiddenRows under a review policy", () => {
  it("gives a private function no row at all", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({
        key: "mod/qualified_source",
        parent_key: "mod",
        kind: "function",
        visibility: "private",
      }),
      node({
        key: "mod/render",
        parent_key: "mod",
        kind: "function",
        visibility: "public",
      }),
    ];
    const view = elideHiddenRows(buildIndex(nodes), { review: DEFAULT_POLICY });

    expect(flattenAll(view.index).map((row) => row.node.key)).toEqual([
      "mod",
      "mod/render",
    ]);
  });

  it("leaves the elided row's siblings and ancestors exactly where they were", () => {
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({ key: "mod", parent_key: "pkg", kind: "module" }),
      node({ key: "mod/a", parent_key: "mod", kind: "function" }),
      node({
        key: "mod/priv",
        parent_key: "mod",
        kind: "function",
        visibility: "private",
      }),
      node({ key: "mod/b", parent_key: "mod", kind: "function" }),
    ];
    const view = elideHiddenRows(buildIndex(nodes), { review: DEFAULT_POLICY });
    const rows = flattenAll(view.index);

    expect(rows.map((row) => [row.node.key, row.level])).toEqual([
      ["pkg", 1],
      ["mod", 2],
      ["mod/a", 3],
      ["mod/b", 3],
    ]);
    // The surviving siblings are one set of two, which is what ARIA describes.
    expect(rows.slice(2).map((row) => [row.posInSet, row.setSize])).toEqual([
      [1, 2],
      [2, 2],
    ]);
  });

  it("lifts a private module's public child rather than dropping it", () => {
    // fava's `FavaBuilder` lives in a private `mod builder` and is genuinely
    // public API. Eliding the module must never take the child with it.
    const nodes = [
      node({ key: "pkg", kind: "package" }),
      node({
        key: "pkg/builder",
        parent_key: "pkg",
        kind: "module",
        visibility: "private",
      }),
      node({
        key: "pkg/builder/FavaBuilder",
        parent_key: "pkg/builder",
        kind: "struct",
        visibility: "public",
        reviewable: true,
      }),
    ];
    const view = elideHiddenRows(buildIndex(nodes), { review: DEFAULT_POLICY });

    expect(flattenAll(view.index).map((row) => [row.node.key, row.level])).toEqual([
      ["pkg", 1],
      ["pkg/builder/FavaBuilder", 2],
    ]);
    // The module is gone as a row and its child hangs off the package.
    expect(view.hostOf.get("pkg/builder")).toBe("pkg");
  });

  it("removes a symbol from the rendering and from nothing else", () => {
    const nodes = [
      node({ key: "mod", kind: "module" }),
      node({ key: "mod/priv", parent_key: "mod", kind: "function", visibility: "private" }),
    ];
    const index = buildIndex(nodes);
    elideHiddenRows(index, { review: DEFAULT_POLICY });

    // The index the rest of the app searches and navigates by is untouched —
    // this is what keeps an elided symbol reachable from search and from a
    // resolved type reference, with the inspector describing it in full.
    expect(index.byKey.has("mod/priv")).toBe(true);
    expect(index.nodes).toHaveLength(2);
  });

  it("keeps exactly one row per reviewable declaration, on every fixture", () => {
    for (const fixture of [session, tsSession]) {
      const index = buildIndex(fixture);
      const view = elideHiddenRows(index, { review: DEFAULT_POLICY });
      const rows = flattenAll(view.index);

      const seen = new Map<string, number>();
      for (const row of rows) {
        if (!row.node.reviewable) continue;
        seen.set(row.node.key, (seen.get(row.node.key) ?? 0) + 1);
      }

      const reviewable = fixture.filter((n) => n.reviewable);
      expect(reviewable.length).toBeGreaterThan(0);
      for (const n of reviewable) expect(seen.get(n.key)).toBe(1);
      expect(seen.size).toBe(reviewable.length);
    }
  });

  it("elides exactly the fixture's non-reviewable parameters and variants", () => {
    const index = buildIndex(session);
    const view = elideHiddenRows(index, { review: DEFAULT_POLICY });

    const gone = index.nodes.filter((n: TreeNode) => !view.index.byKey.has(n.key));
    // Every one is excluded by the policy and is not separately approvable.
    expect(gone.length).toBeGreaterThan(0);
    for (const n of gone) {
      expect(n.reviewable).toBe(false);
      expect(isPolicyReviewable(n, DEFAULT_POLICY)).toBe(false);
    }
    expect(
      index.nodes.filter(
        (n: TreeNode) => !n.reviewable && !isPolicyReviewable(n, DEFAULT_POLICY),
      ).length,
    ).toBe(gone.length);
  });

  it("keeps a private row the server marked reviewable, even under the policy that excludes it", () => {
    // `typescript-app.json` has exactly this: a private property the core still
    // makes separately approvable.
    const index = buildIndex(tsSession);
    const view = elideHiddenRows(index, { review: DEFAULT_POLICY });

    const privateReviewable = tsSession.filter(
      (n: TreeNode) => n.visibility === "private" && n.reviewable,
    );
    expect(privateReviewable.length).toBeGreaterThan(0);
    for (const n of privateReviewable) {
      expect(view.index.byKey.has(n.key)).toBe(true);
    }
  });
});

describe("the kind filter and the review policy composed", () => {
  /**
   * A private module holding a public struct, whose own child is a method. The
   * two rules remove different rows on the same path, which is the case a
   * second, independent elision pass would get wrong.
   */
  const nodes = [
    node({ key: "pkg", kind: "package" }),
    node({ key: "pkg/builder", parent_key: "pkg", kind: "module", visibility: "private" }),
    node({ key: "pkg/builder/B", parent_key: "pkg/builder", kind: "struct" }),
    node({ key: "pkg/builder/B/run", parent_key: "pkg/builder/B", kind: "method" }),
    node({ key: "pkg/mod", parent_key: "pkg", kind: "module" }),
    node({ key: "pkg/mod/priv", parent_key: "pkg/mod", kind: "function", visibility: "private" }),
    node({ key: "pkg/mod/pub", parent_key: "pkg/mod", kind: "function" }),
  ];

  it("removes the union of what each rule removes, and nothing more", () => {
    const index = buildIndex(nodes);
    const byPolicy = elideHiddenRows(index, { review: DEFAULT_POLICY });
    const byKind = elideHiddenRows(index, {
      kinds: new Set<SymbolKind>(["package", "struct", "method", "function"]),
    });
    const both = elideHiddenRows(index, {
      kinds: new Set<SymbolKind>(["package", "struct", "method", "function"]),
      review: DEFAULT_POLICY,
    });

    const keys = (view: { index: { nodes: readonly TreeNode[] } }) =>
      new Set(view.index.nodes.map((n) => n.key));
    const removed = (view: { index: { nodes: readonly TreeNode[] } }) =>
      nodes.map((n) => n.key).filter((k) => !keys(view).has(k));

    expect(removed(byPolicy).sort()).toEqual(["pkg/builder", "pkg/mod/priv"]);
    expect(removed(byKind).sort()).toEqual(["pkg/builder", "pkg/mod"]);
    expect(removed(both).sort()).toEqual(["pkg/builder", "pkg/mod", "pkg/mod/priv"]);
  });

  it("re-parents a row exactly once when both rules removed something above it", () => {
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["package", "struct", "method", "function"]),
      review: DEFAULT_POLICY,
    });
    const rows = flattenAll(view.index);

    // `B` lifted past the private module; `pub` lifted past the unchecked one.
    // Neither is counted twice and neither is given a host that is itself gone.
    expect(rows.map((row) => [row.node.key, row.level])).toEqual([
      ["pkg", 1],
      ["pkg/builder/B", 2],
      ["pkg/builder/B/run", 3],
      ["pkg/mod/pub", 2],
    ]);
    for (const row of rows) {
      expect(view.hostOf.has(row.node.key)).toBe(false);
    }
    expect(view.index.childrenOf.get("pkg")?.map((n: TreeNode) => n.key)).toEqual([
      "pkg/builder/B",
      "pkg/mod/pub",
    ]);
  });

  it("names one host per removed row, and never a host that was itself removed", () => {
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["package", "struct", "method", "function"]),
      review: DEFAULT_POLICY,
    });

    for (const [, host] of view.hostOf) {
      if (host === null) continue;
      expect(view.index.byKey.has(host)).toBe(true);
    }
    expect([...view.hostOf.keys()].sort()).toEqual([
      "pkg/builder",
      "pkg/mod",
      "pkg/mod/priv",
    ]);
  });

  it("still shows a selected row the kind filter would hide, without exempting it from the policy", () => {
    const view = elideHiddenRows(buildIndex(nodes), {
      kinds: new Set<SymbolKind>(["package", "struct"]),
      review: DEFAULT_POLICY,
      exempt: new Set(["pkg/mod/pub", "pkg/mod", "pkg"]),
    });

    expect(flattenAll(view.index).map((row) => row.node.key)).toEqual([
      "pkg",
      "pkg/builder/B",
      "pkg/mod",
      "pkg/mod/pub",
    ]);
  });

  it("keeps every reviewable declaration's row on a real fixture with both rules applied", () => {
    const index = buildIndex(session);
    const kinds = new Set(kindsPresent(session));
    kinds.delete("module");
    const view = elideHiddenRows(index, { kinds, review: DEFAULT_POLICY });
    const rows = flattenAll(view.index);

    const keys = rows.filter((row) => row.node.reviewable).map((row) => row.node.key);
    // Unchecking `module` hides reviewable modules — that is the reviewer's own
    // choice — so the claim is one row per surviving declaration, not one row
    // per reviewable declaration in the session.
    expect(new Set(keys).size).toBe(keys.length);
    for (const row of rows) {
      expect(index.byKey.get(row.node.key)).toBe(row.node);
    }
  });
});

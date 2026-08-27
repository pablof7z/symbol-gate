/**
 * Following type references, and getting back.
 *
 * The guarantee under test is the one a reviewer notices immediately when it
 * breaks: following `RelayUrl`, then another type from there, then going back
 * must return them to the symbol they came from with the tree exactly as they
 * left it — same scroll offset, same expanded branches.
 *
 * The second guarantee is newer and quieter: every target is resolved from the
 * session already in hand. There is no request, so there is no pending state,
 * no failure that is not simply "no such key", and no response that can arrive
 * after the reviewer has followed something else.
 */

import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { MemberView, TreeNode } from "@/api/types";
import { createSelectionStore } from "@/state/selection";
import type { SelectionStore, TreeViewport } from "@/state/selection";
import { fixtureNodes, member } from "@/testing/session";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import { ancestorChain, unknownSymbolMessage, useTypeNavigation } from "./useTypeNavigation";

const nodes = fixtureNodes(edgeCasesJson);
const nodeByKey: ReadonlyMap<string, TreeNode> = new Map(nodes.map((node) => [node.key, node]));

const ALPHA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha/field:relay";
const BETA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Beta/field:relay";
const RELAY_URL = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";
const GHOST = "rust::pkg:ghost/struct:Nothing";

/** A parameter of a projected callable: a real target with no row of its own. */
const PARAM = `${RELAY_URL}/param:text`;
const owner = nodeByKey.get(RELAY_URL)!;
const memberByKey: ReadonlyMap<string, { member: MemberView; owner: TreeNode }> = new Map([
  [PARAM, { member: member(PARAM, { name: "text" }), owner }],
]);

interface Harness {
  store: SelectionStore;
  /** The fake tree's presentation, which the store snapshots on navigation. */
  viewport: { current: TreeViewport };
}

function harness(): Harness {
  const store = createSelectionStore();
  const viewport = { current: { scrollTop: 0, expandedKeys: [] as readonly string[] } };
  store.setViewportProvider(() => viewport.current);
  return { store, viewport };
}

function mount(h: Harness) {
  return renderHook(() => useTypeNavigation({ nodeByKey, memberByKey, store: h.store }));
}

describe("ancestorChain", () => {
  it("walks parent_key to the root, outermost first", () => {
    expect(ancestorChain(ALPHA_RELAY, nodeByKey)).toEqual([
      "rust::pkg:edge-cases",
      "rust::pkg:edge-cases/mod:ambiguity",
      "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha",
    ]);
  });

  it("returns nothing for a key that is not projected", () => {
    expect(ancestorChain(GHOST, nodeByKey)).toEqual([]);
  });

  it("terminates on a cyclic projection instead of hanging", () => {
    const cyclic = new Map<string, TreeNode>([
      ["a", { ...(nodeByKey.get(ALPHA_RELAY) as TreeNode), key: "a", parent_key: "b" }],
      ["b", { ...(nodeByKey.get(ALPHA_RELAY) as TreeNode), key: "b", parent_key: "a" }],
    ]);
    expect(ancestorChain("a", cyclic)).toEqual(["b"]);
  });
});

describe("a target that is a row", () => {
  it("moves the cursor to it, synchronously", () => {
    const h = harness();
    const { result } = mount(h);

    let outcome;
    act(() => {
      outcome = result.current.navigate(RELAY_URL);
    });

    expect(outcome).toEqual({ kind: "revealed", symbolKey: RELAY_URL });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
    expect(result.current.externalMember).toBeNull();
  });

  it("records history for a followed type but not for a chosen search result", () => {
    const h = harness();
    const { result } = mount(h);

    act(() => {
      result.current.reveal(ALPHA_RELAY);
    });
    expect(result.current.current?.viaTypeNavigation).toBe(false);
    expect(result.current.canGoBack).toBe(false);

    act(() => {
      result.current.navigate(RELAY_URL);
    });
    expect(result.current.current?.viaTypeNavigation).toBe(true);
    expect(result.current.canGoBack).toBe(true);
  });
});

describe("a target that is a member", () => {
  it("opens read-only on the declaration that contains it, and invents no row", () => {
    const h = harness();
    const { result } = mount(h);
    const projectionSize = nodeByKey.size;

    let outcome;
    act(() => {
      outcome = result.current.navigate(PARAM);
    });

    expect(outcome).toEqual({ kind: "read_only", symbolKey: PARAM });
    expect(result.current.current?.target).toEqual({ kind: "external", key: PARAM });
    expect(result.current.externalMember?.member.name).toBe("text");
    expect(result.current.externalMember?.owner).toBe(owner);
    expect(result.current.error).toBeNull();

    // The projection is untouched: no row was added, and it did not become a
    // projected cursor the tree would try to highlight.
    expect(nodeByKey.size).toBe(projectionSize);
    expect(nodeByKey.has(PARAM)).toBe(false);
    expect(result.current.current?.target.kind).not.toBe("projected");
  });

  it("prefers the row when a key is both a row and a member", () => {
    // Membership of the rendered projection is what decides, so a member map
    // that disagrees can never take a row away from the reviewer.
    const both = new Map(memberByKey);
    both.set(RELAY_URL, { member: member(RELAY_URL), owner });
    const h = harness();
    const { result } = renderHook(() =>
      useTypeNavigation({ nodeByKey, memberByKey: both, store: h.store }),
    );

    act(() => {
      result.current.navigate(RELAY_URL);
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
  });
});

describe("an unknown target", () => {
  it("states the concrete cause and fabricates nothing", () => {
    const h = harness();
    const { result } = mount(h);

    act(() => {
      result.current.reveal(ALPHA_RELAY);
    });
    const before = result.current.current;

    let outcome;
    act(() => {
      outcome = result.current.navigate(GHOST);
    });

    expect(outcome).toEqual({
      kind: "unknown",
      symbolKey: GHOST,
      message: unknownSymbolMessage(GHOST),
    });
    expect(result.current.error?.notFound).toBe(true);
    expect(result.current.error?.message).toBe(
      `No symbol with key ${GHOST} exists in this repository's surface.`,
    );

    // No placeholder symbol, and the reviewer did not move.
    expect(result.current.externalMember).toBeNull();
    expect(result.current.current).toEqual(before);
    expect(result.current.canGoBack).toBe(false);

    act(() => {
      result.current.dismissError();
    });
    expect(result.current.error).toBeNull();
  });

  it("clears the error as soon as the reviewer goes somewhere real", () => {
    const h = harness();
    const { result } = mount(h);

    act(() => {
      result.current.navigate(GHOST);
    });
    expect(result.current.error).not.toBeNull();

    act(() => {
      result.current.navigate(RELAY_URL);
    });
    expect(result.current.error).toBeNull();
  });
});

describe("browser-style back", () => {
  it("restores the symbol, the scroll position and the expansion state", () => {
    const h = harness();
    const { result } = mount(h);

    // Where the reviewer starts: one branch open, scrolled part-way down.
    h.viewport.current = {
      scrollTop: 120,
      expandedKeys: ["rust::pkg:edge-cases", "rust::pkg:edge-cases/mod:ambiguity"],
    };
    act(() => {
      result.current.reveal(ALPHA_RELAY);
    });

    // Follow `RelayUrl`. Leaving snapshots the viewport above onto that entry.
    act(() => {
      result.current.navigate(RELAY_URL);
    });

    // While on `RelayUrl` the reviewer opens another branch and scrolls on.
    h.viewport.current = {
      scrollTop: 480,
      expandedKeys: [
        "rust::pkg:edge-cases",
        "rust::pkg:edge-cases/mod:ambiguity",
        "rust::pkg:edge-cases/mod:relay",
      ],
    };

    // Follow a second type from there.
    act(() => {
      result.current.navigate(BETA_RELAY);
    });
    expect(result.current.current?.target.key).toBe(BETA_RELAY);

    // Back once: the `RelayUrl` viewpoint, as it was when it was left.
    act(() => {
      result.current.back();
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
    expect(h.store.getState().pendingViewportRestore).toEqual({
      scrollTop: 480,
      expandedKeys: [
        "rust::pkg:edge-cases",
        "rust::pkg:edge-cases/mod:ambiguity",
        "rust::pkg:edge-cases/mod:relay",
      ],
    });
    act(() => h.store.consumeViewportRestore());

    // Back twice: the original symbol, scroll offset and expansion.
    act(() => {
      result.current.back();
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: ALPHA_RELAY });
    expect(h.store.getState().pendingViewportRestore).toEqual({
      scrollTop: 120,
      expandedKeys: ["rust::pkg:edge-cases", "rust::pkg:edge-cases/mod:ambiguity"],
    });
    expect(result.current.canGoBack).toBe(false);
    expect(result.current.canGoForward).toBe(true);
  });

  it("comes back out of a member the same way it went in", () => {
    const h = harness();
    const { result } = mount(h);

    act(() => {
      result.current.reveal(ALPHA_RELAY);
    });
    act(() => {
      result.current.navigate(PARAM);
    });
    expect(result.current.externalMember?.member.name).toBe("text");

    act(() => {
      result.current.back();
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: ALPHA_RELAY });
    expect(result.current.externalMember).toBeNull();
  });

  it("returns from type navigation on Escape, and only from type navigation", () => {
    const h = harness();
    const { result } = mount(h);

    act(() => {
      result.current.reveal(ALPHA_RELAY);
    });
    // An ordinary cursor move is not a detour, so Escape has nothing to undo.
    let returned: boolean | null = null;
    act(() => {
      returned = result.current.escape();
    });
    expect(returned).toBe(false);
    expect(result.current.current?.target.key).toBe(ALPHA_RELAY);

    act(() => {
      result.current.navigate(RELAY_URL);
    });
    act(() => {
      returned = result.current.escape();
    });
    expect(returned).toBe(true);
    expect(result.current.current?.target.key).toBe(ALPHA_RELAY);
  });
});

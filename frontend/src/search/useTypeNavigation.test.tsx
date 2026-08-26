/**
 * Following type references, and getting back.
 *
 * The guarantee under test is the one a reviewer notices immediately when it
 * breaks: following `RelayUrl`, then another type from there, then going back
 * must return them to the symbol they came from with the tree exactly as they
 * left it — same scroll offset, same expanded branches.
 */

import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "@/api/errors";
import type { SessionView, Shape, SymbolView, TreeNode } from "@/api/types";
import { createSelectionStore } from "@/state/selection";
import type { SelectionStore, TreeViewport } from "@/state/selection";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import { ancestorChain, unknownSymbolMessage, useTypeNavigation } from "./useTypeNavigation";

const edgeCases = (edgeCasesJson as unknown as { session: SessionView }).session;
const nodeByKey: ReadonlyMap<string, TreeNode> = new Map(
  edgeCases.nodes.map((node) => [node.key, node]),
);

const ALPHA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha/field:relay";
const BETA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Beta/field:relay";
const RELAY_URL = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";
const OUTSIDE = "rust::pkg:external-crate/struct:ReadSource";

const EMPTY_SHAPE: Shape = { form: "unclassified", modifiers: [], bounds: [] };

/** A `GET /symbol` payload for a symbol the projection does not contain. */
function outsideSymbol(key = OUTSIDE): SymbolView {
  return {
    key,
    name: "ReadSource",
    kind: "struct",
    visibility: "public",
    summary: "Where a query reads from.",
    shape: EMPTY_SHAPE,
    type_references: [],
    labels: [],
    ancestors: [{ key: "rust::pkg:external-crate", name: "external-crate", kind: "package" }],
    source: "current",
    in_projection: false,
    item_id: null,
    extended_documentation: null,
    examples: [],
    doc_links: [],
  };
}

interface Harness {
  store: SelectionStore;
  loadSymbol: ReturnType<typeof vi.fn>;
  /** The fake tree's presentation, which the store snapshots on navigation. */
  viewport: { current: TreeViewport };
}

function harness(
  load: (key: string) => Promise<SymbolView> = async () => outsideSymbol(),
): Harness {
  const store = createSelectionStore();
  const viewport = { current: { scrollTop: 0, expandedKeys: [] as readonly string[] } };
  store.setViewportProvider(() => viewport.current);
  return { store, loadSymbol: vi.fn(load), viewport };
}

function mount(h: Harness) {
  return renderHook(() =>
    useTypeNavigation({ nodeByKey, store: h.store, loadSymbol: h.loadSymbol }),
  );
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
    expect(ancestorChain(OUTSIDE, nodeByKey)).toEqual([]);
  });

  it("terminates on a cyclic projection instead of hanging", () => {
    const cyclic = new Map<string, TreeNode>([
      ["a", { ...(nodeByKey.get(ALPHA_RELAY) as TreeNode), key: "a", parent_key: "b" }],
      ["b", { ...(nodeByKey.get(ALPHA_RELAY) as TreeNode), key: "b", parent_key: "a" }],
    ]);
    expect(ancestorChain("a", cyclic)).toEqual(["b"]);
  });
});

describe("a target inside the projection", () => {
  it("moves tree selection and never fetches", async () => {
    const h = harness();
    const { result } = mount(h);

    await act(async () => {
      await result.current.navigate(RELAY_URL);
    });

    expect(h.loadSymbol).not.toHaveBeenCalled();
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
    expect(result.current.externalSymbol).toBeNull();
  });

  it("records history for a followed type but not for a chosen search result", async () => {
    const h = harness();
    const { result } = mount(h);

    await act(async () => {
      await result.current.reveal(ALPHA_RELAY);
    });
    expect(result.current.current?.viaTypeNavigation).toBe(false);
    expect(result.current.canGoBack).toBe(false);

    await act(async () => {
      await result.current.navigate(RELAY_URL);
    });
    expect(result.current.current?.viaTypeNavigation).toBe(true);
    expect(result.current.canGoBack).toBe(true);
  });
});

describe("a known target outside the projection", () => {
  it("opens read-only and invents no tree row", async () => {
    const symbol = outsideSymbol();
    const h = harness(async () => symbol);
    const { result } = mount(h);
    const projectionSize = nodeByKey.size;

    await act(async () => {
      const outcome = await result.current.navigate(OUTSIDE);
      expect(outcome).toEqual({ kind: "read_only", symbolKey: OUTSIDE });
    });

    expect(h.loadSymbol).toHaveBeenCalledWith(OUTSIDE);
    expect(result.current.current?.target).toEqual({ kind: "external", key: OUTSIDE });
    expect(result.current.externalSymbol).toBe(symbol);
    expect(result.current.error).toBeNull();

    // The projection is untouched: no row was added for it, and it did not
    // become a projected selection the tree would try to highlight.
    expect(nodeByKey.size).toBe(projectionSize);
    expect(nodeByKey.has(OUTSIDE)).toBe(false);
    expect(result.current.current?.target.kind).not.toBe("projected");
  });

  it("prefers the projection when the server says the symbol is in it", async () => {
    // `in_projection` is the server's word; membership of the projection this
    // client actually rendered is the one that decides.
    const h = harness(async () => ({ ...outsideSymbol(RELAY_URL), in_projection: true }));
    const { result } = mount(h);

    await act(async () => {
      await result.current.navigate(RELAY_URL);
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
  });
});

describe("an unknown target", () => {
  it("states the concrete cause and fabricates nothing", async () => {
    const h = harness(async () => {
      throw new ApiError("not_found", "unknown symbol", 404);
    });
    const { result } = mount(h);

    await act(async () => {
      await result.current.reveal(ALPHA_RELAY);
    });
    const before = result.current.current;

    let outcome;
    await act(async () => {
      outcome = await result.current.navigate("rust::pkg:ghost/struct:Nothing");
    });

    expect(outcome).toEqual({
      kind: "unknown",
      symbolKey: "rust::pkg:ghost/struct:Nothing",
      message: unknownSymbolMessage("rust::pkg:ghost/struct:Nothing"),
    });
    expect(result.current.error?.notFound).toBe(true);
    expect(result.current.error?.message).toBe(
      "No symbol with key rust::pkg:ghost/struct:Nothing exists in the current or approved surface.",
    );

    // No placeholder symbol, and the reviewer did not move.
    expect(result.current.externalSymbol).toBeNull();
    expect(result.current.current).toEqual(before);
    expect(result.current.canGoBack).toBe(false);

    act(() => result.current.dismissError());
    expect(result.current.error).toBeNull();
  });

  it("reports a non-404 failure without claiming the symbol is absent", async () => {
    const h = harness(async () => {
      throw new ApiError("io", "the review process could not read the surface", 500);
    });
    const { result } = mount(h);

    let outcome;
    await act(async () => {
      outcome = await result.current.navigate(OUTSIDE);
    });

    expect(outcome).toMatchObject({ kind: "failed" });
    expect(result.current.error?.notFound).toBe(false);
    expect(result.current.error?.message).toBe(
      "the review process could not read the surface",
    );
  });
});

describe("browser-style back", () => {
  it("restores the symbol, the scroll position and the expansion state", async () => {
    const h = harness();
    const { result } = mount(h);

    // Where the reviewer starts: one branch open, scrolled part-way down.
    h.viewport.current = {
      scrollTop: 120,
      expandedKeys: ["rust::pkg:edge-cases", "rust::pkg:edge-cases/mod:ambiguity"],
    };
    await act(async () => {
      await result.current.reveal(ALPHA_RELAY);
    });

    // Follow `RelayUrl`. Leaving snapshots the viewport above onto that entry.
    await act(async () => {
      await result.current.navigate(RELAY_URL);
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
    await act(async () => {
      await result.current.navigate(BETA_RELAY);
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

  it("returns from type navigation on Escape, and only from type navigation", async () => {
    const h = harness();
    const { result } = mount(h);

    await act(async () => {
      await result.current.reveal(ALPHA_RELAY);
    });
    // An ordinary selection is not a detour, so Escape has nothing to undo.
    let returned: boolean | null = null;
    act(() => {
      returned = result.current.escape();
    });
    expect(returned).toBe(false);
    expect(result.current.current?.target.key).toBe(ALPHA_RELAY);

    await act(async () => {
      await result.current.navigate(RELAY_URL);
    });
    act(() => {
      returned = result.current.escape();
    });
    expect(returned).toBe(true);
    expect(result.current.current?.target.key).toBe(ALPHA_RELAY);
  });

  it("does not open a symbol the reviewer has already navigated past", async () => {
    let release: ((view: SymbolView) => void) | null = null;
    const slow = new Promise<SymbolView>((resolve) => {
      release = resolve;
    });
    const h = harness((key) => (key === OUTSIDE ? slow : Promise.resolve(outsideSymbol(key))));
    const { result } = mount(h);

    let slowOutcome: Promise<unknown> | null = null;
    await act(async () => {
      slowOutcome = result.current.navigate(OUTSIDE);
      await result.current.navigate(RELAY_URL);
    });
    expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });

    await act(async () => {
      release?.(outsideSymbol());
      await slowOutcome;
    });

    await waitFor(() => {
      expect(result.current.current?.target).toEqual({ kind: "projected", key: RELAY_URL });
    });
    expect(result.current.externalSymbol).toBeNull();
  });
});

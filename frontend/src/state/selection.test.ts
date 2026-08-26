import { beforeEach, describe, expect, it, vi } from "vitest";

import { createSelectionStore, type SelectionStore, type TreeViewport } from "./selection";

let store: SelectionStore;

beforeEach(() => {
  store = createSelectionStore();
});

const projected = (key: string) => ({ kind: "projected" as const, key });
const external = (key: string) => ({ kind: "external" as const, key });

describe("ordinary selection", () => {
  it("selects without recording history", () => {
    store.select(projected("rust::pkg:a"));
    store.select(projected("rust::pkg:a::Type"));

    expect(store.getState().current?.target.key).toBe("rust::pkg:a::Type");
    // Arrow keys, J/K, and the post-approval advance must not fill the back
    // stack; Escape would otherwise mean nothing in particular.
    expect(store.getState().canGoBack).toBe(false);
    expect(store.getState().current?.viaTypeNavigation).toBe(false);
  });

  it("ignores a redundant selection", () => {
    const listener = vi.fn();
    store.select(projected("rust::pkg:a"));
    store.subscribe(listener);

    store.select(projected("rust::pkg:a"));

    expect(listener).not.toHaveBeenCalled();
  });

  it("distinguishes a projected row from an out-of-projection symbol", () => {
    store.select(external("rust::pkg:other::RelayUrl"));

    expect(store.getState().current?.target.kind).toBe("external");
  });
});

describe("type navigation history", () => {
  it("goes back to the symbol the reviewer came from", () => {
    store.select(projected("rust::pkg:a::Group"));
    store.navigateToType(projected("rust::pkg:a::RelayUrl"));
    store.navigateToType(external("rust::pkg:b::Inner"));

    expect(store.getState().current?.target.key).toBe("rust::pkg:b::Inner");
    expect(store.getState().canGoBack).toBe(true);

    expect(store.goBack()).toBe(true);
    expect(store.getState().current?.target.key).toBe("rust::pkg:a::RelayUrl");

    expect(store.goBack()).toBe(true);
    expect(store.getState().current?.target.key).toBe("rust::pkg:a::Group");
    expect(store.getState().canGoBack).toBe(false);
  });

  it("goes forward again after going back", () => {
    store.select(projected("a"));
    store.navigateToType(projected("b"));
    store.goBack();

    expect(store.getState().canGoForward).toBe(true);
    expect(store.goForward()).toBe(true);
    expect(store.getState().current?.target.key).toBe("b");
  });

  it("drops the forward stack on a new navigation, as a browser does", () => {
    store.select(projected("a"));
    store.navigateToType(projected("b"));
    store.goBack();
    store.navigateToType(projected("c"));

    expect(store.getState().canGoForward).toBe(false);
    expect(store.getState().current?.target.key).toBe("c");
  });

  it("reports false when there is nowhere to go", () => {
    expect(store.goBack()).toBe(false);
    expect(store.goForward()).toBe(false);
  });
});

describe("Escape", () => {
  it("returns from type navigation", () => {
    store.select(projected("a"));
    store.navigateToType(projected("b"));

    expect(store.escapeTypeNavigation()).toBe(true);
    expect(store.getState().current?.target.key).toBe("a");
  });

  it("does nothing when the selection was not reached by following a type", () => {
    store.select(projected("a"));
    store.select(projected("b"));

    // The caller is told so, and can let Escape do whatever else it does.
    expect(store.escapeTypeNavigation()).toBe(false);
    expect(store.getState().current?.target.key).toBe("b");
  });
});

describe("tree viewport", () => {
  const viewport = (scrollTop: number, expandedKeys: string[]): TreeViewport => ({
    scrollTop,
    expandedKeys,
  });

  it("restores scroll position and expansion state on back", () => {
    let live = viewport(1280, ["rust::pkg:a", "rust::pkg:a::Mod"]);
    store.setViewportProvider(() => live);

    store.select(projected("rust::pkg:a::Group"));
    store.navigateToType(projected("rust::pkg:x::RelayUrl"));

    // The tree scrolled elsewhere while the reviewer was reading the type.
    live = viewport(0, []);

    expect(store.goBack()).toBe(true);
    expect(store.getState().pendingViewportRestore).toEqual({
      scrollTop: 1280,
      expandedKeys: ["rust::pkg:a", "rust::pkg:a::Mod"],
    });
  });

  it("restores the far side's viewport on forward too", () => {
    let live = viewport(100, ["a"]);
    store.setViewportProvider(() => live);

    store.select(projected("a"));
    store.navigateToType(projected("b"));
    live = viewport(900, ["a", "b"]);
    store.goBack();

    expect(store.getState().pendingViewportRestore?.scrollTop).toBe(100);
    store.consumeViewportRestore();

    live = viewport(101, ["a"]);
    store.goForward();
    expect(store.getState().pendingViewportRestore?.scrollTop).toBe(900);
  });

  it("clears the restore request once the tree has applied it", () => {
    store.setViewportProvider(() => viewport(42, ["a"]));
    store.select(projected("a"));
    store.navigateToType(projected("b"));
    store.goBack();

    expect(store.getState().pendingViewportRestore).not.toBeNull();
    store.consumeViewportRestore();
    expect(store.getState().pendingViewportRestore).toBeNull();
  });

  it("does not re-apply a stale viewport after an ordinary selection", () => {
    store.setViewportProvider(() => viewport(42, ["a"]));
    store.select(projected("a"));
    store.navigateToType(projected("b"));
    store.goBack();

    store.select(projected("c"));

    expect(store.getState().pendingViewportRestore).toBeNull();
  });

  it("survives a provider that throws mid-unmount", () => {
    store.setViewportProvider(() => {
      throw new Error("the scroll container is gone");
    });

    store.select(projected("a"));
    expect(() => {
      store.navigateToType(projected("b"));
    }).not.toThrow();
    expect(store.goBack()).toBe(true);
    expect(store.getState().pendingViewportRestore).toBeNull();
  });

  it("unregisters the provider", () => {
    const provider = vi.fn(() => viewport(1, []));
    const unregister = store.setViewportProvider(provider);
    unregister();

    store.select(projected("a"));
    store.navigateToType(projected("b"));

    expect(provider).not.toHaveBeenCalled();
  });
});

describe("history bound", () => {
  it("caps the back stack without losing the most recent entries", () => {
    store.select(projected("start"));
    for (let index = 0; index < 80; index += 1) {
      store.navigateToType(projected(`key-${index}`));
    }

    let depth = 0;
    while (store.goBack()) depth += 1;

    expect(depth).toBe(50);
    expect(store.getState().current?.target.key).toBe("key-29");
  });
});

describe("reset", () => {
  it("forgets the selection and both stacks", () => {
    store.select(projected("a"));
    store.navigateToType(projected("b"));
    store.reset();

    expect(store.getState().current).toBeNull();
    expect(store.getState().canGoBack).toBe(false);
    expect(store.getState().canGoForward).toBe(false);
  });
});

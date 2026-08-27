/**
 * Shared helpers for the inspector's tests. Not imported by any component, so
 * it never reaches the bundle.
 *
 * The checked-in fixtures under `frontend/fixtures/` are the real
 * `SessionResponse` payloads W-FIXTURES generates from the core, so the tests
 * assert against the shapes the server actually sends rather than against
 * hand-written objects that could quietly drift from the wire contract.
 */

import type { ReviewItemView, TreeNode } from "./deps";
import { NARROW_VIEWPORT_QUERY } from "./SplitLayout";

export type { CanonicalChange, ReviewItemView, SymbolView, TreeNode } from "./deps";

/** The `state: "ready"` half of a `SessionResponse`, which is all the panel needs. */
export interface SessionFixture {
  state: string;
  session: {
    nodes: TreeNode[];
    items: ReviewItemView[];
  };
}

/** The projected row for a canonical key. Throws rather than returning a stub. */
export function nodeForKey(fixture: SessionFixture, key: string): TreeNode {
  const node = fixture.session.nodes.find((candidate) => candidate.key === key);
  if (node === undefined) throw new Error(`fixture has no node ${key}`);
  return node;
}

/** The review item deciding a canonical key. Throws rather than returning a stub. */
export function itemForKey(fixture: SessionFixture, key: string): ReviewItemView {
  const item = fixture.session.items.find((candidate) => candidate.symbol_key === key);
  if (item === undefined) throw new Error(`fixture has no item for ${key}`);
  return item;
}

/**
 * jsdom has no `ResizeObserver`, and Radix's `ScrollArea` constructs one on
 * mount. F-SCAFFOLD owns `vitest.setup.ts`, so the stub lives here until it can
 * move there; it observes nothing, which is all a layout-free environment needs.
 */
export function installResizeObserver(): void {
  if ("ResizeObserver" in globalThis) return;
  class NoopResizeObserver implements ResizeObserver {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  }
  Object.defineProperty(globalThis, "ResizeObserver", {
    value: NoopResizeObserver,
    writable: true,
    configurable: true,
  });
}

/**
 * The text a reviewer can actually read.
 *
 * `Element.textContent` includes the CSS text of any `<style>` element inside
 * the subtree — Radix's `ScrollArea` injects one — which would make a
 * "no declaration braces" assertion pass or fail on stylesheet syntax rather
 * than on rendered content.
 */
export function visibleText(element: Element): string {
  const clone = element.cloneNode(true) as Element;
  for (const injected of clone.querySelectorAll("style, script")) injected.remove();
  return clone.textContent ?? "";
}

/** The review item a projected row names through `item_id`, or `null`. */
export function itemForNode(fixture: SessionFixture, node: TreeNode): ReviewItemView | null {
  if (node.item_id === null) return null;
  const item = fixture.session.items.find((candidate) => candidate.id === node.item_id);
  if (item === undefined) throw new Error(`fixture has no item ${node.item_id}`);
  return item;
}

/**
 * Make `matchMedia` answer as a narrow or a wide viewport, and return the
 * restore function.
 *
 * `SplitLayout` resolves the breakpoint itself, so a test that renders the shell
 * has no prop to reach for: the media query *is* the shell's answer, and
 * `vitest.setup.ts` installs an always-false stub, which is the wide layout.
 * Only {@link NARROW_VIEWPORT_QUERY} is answered `true`; every other query — the
 * coarse-pointer one `react-resizable-panels` reads on mount — keeps saying no.
 */
export function installViewport(narrow: boolean): () => void {
  const previous = window.matchMedia;
  window.matchMedia = ((query: string) =>
    ({
      matches: narrow && query === NARROW_VIEWPORT_QUERY,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }) as unknown as MediaQueryList) as typeof window.matchMedia;
  return () => {
    window.matchMedia = previous;
  };
}

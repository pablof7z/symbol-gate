/**
 * Shared helpers for the inspector's tests. Not imported by any component, so
 * it never reaches the bundle.
 *
 * Nodes come from `src/testing/session.ts`, which builds real `TreeNode`
 * values, and from the checked-in fixtures through `fixtureNodes` where a test
 * wants a shape a real extractor produced. See that module for why the session
 * fixtures are read through an adapter rather than directly.
 */

import type { TreeNode } from "./deps";
import { NARROW_VIEWPORT_QUERY } from "./SplitLayout";

export type { MemberView, TreeNode } from "./deps";

/** The projected row for a canonical key. Throws rather than returning a stub. */
export function nodeForKey(nodes: readonly TreeNode[], key: string): TreeNode {
  const node = nodes.find((candidate) => candidate.key === key);
  if (node === undefined) throw new Error(`fixture has no node ${key}`);
  return node;
}

/**
 * jsdom has no `ResizeObserver`, and Radix's `ScrollArea` constructs one on
 * mount. It observes nothing, which is all a layout-free environment needs.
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
 * "no source block" assertion pass or fail on stylesheet syntax rather than on
 * rendered content.
 */
export function visibleText(element: Element): string {
  const clone = element.cloneNode(true) as Element;
  for (const injected of clone.querySelectorAll("style, script")) injected.remove();
  return clone.textContent ?? "";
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

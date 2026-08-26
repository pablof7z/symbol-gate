import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, expect } from "vitest";
import * as axeMatchers from "vitest-axe/matchers";
import type { AxeMatchers } from "vitest-axe/matchers";

expect.extend(axeMatchers);

// React Testing Library's auto-cleanup depends on a global `afterEach` being
// installed before the library loads; registering it here is unconditional.
afterEach(() => {
  cleanup();
});

/*
 * jsdom implements no layout, so it ships none of the APIs below. Each one is
 * reached by a primitive this project actually uses, and each absence is a
 * `ReferenceError`/`TypeError` at render time rather than a soft failure, so the
 * stubs are part of the shared harness rather than every worker's own file.
 *
 * They are deliberately inert. A test that needs real geometry needs Playwright,
 * not a fake ResizeObserver — see `e2e/`.
 */

// Radix ScrollArea, Radix use-size (Toast, Popover), cmdk's CommandList.
if (!("ResizeObserver" in globalThis)) {
  globalThis.ResizeObserver = class ResizeObserverStub {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
}

// cmdk scrolls the active item into view on every selection change.
if (!Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = function scrollIntoViewStub(): void {};
}

// Radix ScrollArea and Radix Toast capture the pointer while dragging.
if (!Element.prototype.hasPointerCapture) {
  Element.prototype.hasPointerCapture = function hasPointerCaptureStub(): boolean {
    return false;
  };
  Element.prototype.setPointerCapture = function setPointerCaptureStub(): void {};
  Element.prototype.releasePointerCapture =
    function releasePointerCaptureStub(): void {};
}

// react-resizable-panels reads the coarse-pointer media query on mount.
if (!globalThis.matchMedia) {
  globalThis.matchMedia = (query: string): MediaQueryList =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }) as unknown as MediaQueryList;
}

// The type parameter list must match vitest's own `Assertion<T = any>` exactly
// or declaration merging is rejected.
declare module "vitest" {
  /* eslint-disable @typescript-eslint/no-explicit-any */
  interface Assertion<T = any> extends AxeMatchers {}
  interface AsymmetricMatchersContaining extends AxeMatchers {}
  /* eslint-enable @typescript-eslint/no-explicit-any */
}

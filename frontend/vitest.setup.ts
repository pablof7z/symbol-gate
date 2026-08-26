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

// The type parameter list must match vitest's own `Assertion<T = any>` exactly
// or declaration merging is rejected.
declare module "vitest" {
  /* eslint-disable @typescript-eslint/no-explicit-any */
  interface Assertion<T = any> extends AxeMatchers {}
  interface AsymmetricMatchersContaining extends AxeMatchers {}
  /* eslint-enable @typescript-eslint/no-explicit-any */
}

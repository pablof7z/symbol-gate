/**
 * End-to-end, accessibility, visual and performance configuration.
 *
 * There is no `webServer` here on purpose. Each test starts its own stub on its
 * own ephemeral loopback port, serving both `frontend/dist` and `/api/v1/*`
 * from one origin — the same arrangement `symbol-gate review` uses, and the
 * only arrangement in which `Origin` validation, `connect-src 'self'` and
 * `mode: "same-origin"` all mean what they mean in production. `globalSetup`
 * builds that bundle once.
 *
 * Everything that makes a screenshot vary is pinned rather than tolerated: a
 * fixed viewport, `prefers-reduced-motion: reduce`, disabled animations, and
 * fixture data with no clock, locale, or randomness in it.
 */

import { defineConfig, devices } from "@playwright/test";

/** Chromium only. The bundle ships inside a CLI that opens the local browser. */
const CHROMIUM = devices["Desktop Chrome"];

export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup.ts",
  outputDir: "./e2e/.artifacts",
  snapshotPathTemplate: "{testDir}/__screenshots__/{testFilePath}/{arg}{ext}",

  // The suite must not contain a test that passes only when it runs alone.
  fullyParallel: true,
  forbidOnly: process.env["CI"] === "true",
  retries: 0,
  // `exactOptionalPropertyTypes` forbids an explicit `undefined` here, so the
  // "let Playwright decide" case is spelled as its default rather than omitted.
  workers: process.env["CI"] === "true" ? 2 : "50%",
  timeout: 60_000,
  expect: { timeout: 10_000 },

  reporter: process.env["CI"] === "true" ? [["github"], ["list"]] : [["list"]],

  use: {
    ...CHROMIUM,
    // A fixed viewport is a precondition for both the virtualizer assertions
    // and the screenshots.
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 1,
    // Through `contextOptions`: this Playwright's `use` type does not carry
    // `reducedMotion` directly. `globals.css` keys its motion suppression off
    // it, and a screenshot of a half-finished transition is the classic flaky
    // visual test.
    contextOptions: { reducedMotion: "reduce" },
    colorScheme: "light",
    locale: "en-US",
    timezoneId: "UTC",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "off",
    // Same-origin by construction; each test's stub sets its own base URL.
    baseURL: undefined,
  },

  projects: [
    {
      name: "flows",
      testDir: "./e2e/specs",
      use: CHROMIUM,
    },
    {
      name: "a11y",
      testDir: "./e2e/a11y",
      use: CHROMIUM,
    },
    {
      name: "performance",
      testDir: "./e2e/performance",
      // 40 343 nodes and 2 918 review items: the walk that proves nothing was
      // capped is deliberately exhaustive and needs the room.
      timeout: 300_000,
      use: CHROMIUM,
    },
    {
      name: "visual",
      testDir: "./e2e/visual",
      use: {
        ...CHROMIUM,
        viewport: { width: 1440, height: 900 },
      },
      expect: {
        toHaveScreenshot: {
          // The suite asserts information hierarchy, not colour. A small
          // per-pixel tolerance absorbs subpixel text rasterisation without
          // absorbing a missing summary or a vanished parameter row.
          maxDiffPixelRatio: 0.01,
          animations: "disabled",
          caret: "hide",
          scale: "css",
        },
      },
    },
  ],
});

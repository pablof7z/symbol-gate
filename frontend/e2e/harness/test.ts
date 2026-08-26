/**
 * The extended `test` every spec imports.
 *
 * Three fixtures:
 *
 * - `stubOptions` — declarative, set per file with `test.use({ stubOptions })`.
 * - `stub` — a running protocol stub on its own loopback port, torn down after
 *   the test. One server per test, so no spec can see another's revisions.
 * - `app` — the page objects, already navigated with the token in the fragment.
 *
 * `startStub` is there for the specs that must build a session by hand or start
 * a second server mid-test.
 */

import { test as base } from "@playwright/test";
import { AppPage } from "./pages.ts";
import { startStubServer } from "./stub-server.ts";
import type { StubOptions, StubServer } from "./stub-server.ts";

interface Options {
  /** Which fixture and starting state the stub serves. */
  stubOptions: StubOptions;
}

interface Fixtures {
  /** The running stub for this test. */
  stub: StubServer;
  /** The application, opened and waiting on the tree. */
  app: AppPage;
  /** Start an additional stub whose lifetime this test owns. */
  startStub: (options?: StubOptions) => Promise<StubServer>;
}

export const test = base.extend<Options & Fixtures>({
  stubOptions: [{}, { option: true }],

  startStub: async ({}, use) => {
    const started: StubServer[] = [];
    await use(async (options: StubOptions = {}) => {
      const server = await startStubServer(options);
      started.push(server);
      return server;
    });
    await Promise.all(started.map((server) => server.close()));
  },

  stub: async ({ stubOptions, startStub }, use) => {
    await use(await startStub(stubOptions));
  },

  app: async ({ page, stub }, use) => {
    const app = new AppPage(page, stub);
    await app.open();
    await use(app);
  },
});

export { expect } from "@playwright/test";
export { AppPage, UI } from "./pages.ts";

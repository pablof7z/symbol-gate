/**
 * The harness's own smoke test.
 *
 * If this fails, nothing else in the suite means anything: it proves the stub
 * serves the real bundle under the real CSP, that the app opens a plain URL
 * with no fragment or query, and that the API version header actually reaches
 * the server. Every other spec depends on those facts silently.
 */

import { expect, test } from "../harness/test.ts";

test("the app loads the session over the real protocol", async ({ app, stub }) => {
  await expect(app.tree.root).toBeVisible();
  await expect(app.repositoryName).toHaveText(stub.session.view.repository.display_name);

  const session = stub.requestsTo("/session");
  expect(session.length).toBeGreaterThan(0);
  expect(session.every((entry) => entry.refusedWith === undefined)).toBe(true);
});

test("the app URL carries no fragment or query", async ({ app }) => {
  const url = new URL(app.page.url());
  expect(url.hash).toBe("");
  expect(url.search).toBe("");
});

test("the event stream is open and carries hello", async ({ app, stub }) => {
  await expect.poll(() => stub.openStreams()).toBeGreaterThan(0);
  await expect(app.tree.rows.first()).toBeVisible();
});

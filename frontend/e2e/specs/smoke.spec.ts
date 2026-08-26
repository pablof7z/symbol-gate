/**
 * The harness's own smoke test.
 *
 * If this fails, nothing else in the suite means anything: it proves the stub
 * serves the real bundle under the real CSP, that the app finds its token in
 * the URL fragment, and that the bearer token and API version header actually
 * reach the server. Every other spec depends on those four facts silently.
 */

import { expect, test } from "../harness/test.ts";

test("the app loads the session over the real protocol", async ({ app, stub }) => {
  await expect(app.tree.root).toBeVisible();
  await expect(app.repositoryName).toHaveText("nostr-mesh-protocol");

  const session = stub.requestsTo("/session");
  expect(session.length).toBeGreaterThan(0);
  expect(session.every((entry) => entry.refusedWith === undefined)).toBe(true);
});

test("the token leaves the address bar and never reaches web storage", async ({ app, stub }) => {
  expect(app.page.url()).not.toContain("#t=");
  expect(app.page.url()).not.toContain(stub.token);

  const storage = await app.storageDump();
  const dumped = JSON.stringify(storage);
  expect(dumped).not.toContain(stub.token);
});

test("the event stream is open and carries hello", async ({ app, stub }) => {
  await expect.poll(() => stub.openStreams()).toBeGreaterThan(0);
  await expect(app.tree.rows.first()).toBeVisible();
});

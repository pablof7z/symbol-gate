/**
 * The tree is the product — `tasks.md` 12.1, 12.2, 12.3.
 *
 * These three acceptance items are the ones a reviewer notices first: is the
 * actual hierarchy there, do context-bearing symbols carry their own summaries,
 * and are parameters real rows rather than a detail buried in a signature.
 */

import { expect, test } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";
import { loadSession } from "../harness/fixtures.ts";

test.describe("12.1 the complete actual context of a changed chain", () => {
  test("crate → module → enum → variant is all visible at once", async ({ app }) => {
    // Every ancestor of the changed variant, from the crate root down.
    const chain = [RUST.crate, RUST.groupModule, RUST.membership, RUST.membershipInvited];

    for (const key of chain) {
      await app.tree.scrollUntilRendered(key);
      const row = app.tree.row(key);
      await expect(row, `${key} must be a row in the tree`).toBeVisible();
    }

    // Depth is the actual source depth: crate 1, module 2, enum 3, variant 4.
    for (const [at, key] of chain.entries()) {
      await expect(app.tree.row(key)).toHaveAttribute("aria-level", String(at + 1));
    }
  });

  test("the changed variant's unchanged siblings are present as context", async ({ app }) => {
    // Rule 6 of the projection: a visible enum brings its direct variants.
    await expect(app.tree.row(RUST.membershipJoined)).toBeVisible();
    // Context is selectable but never approvable.
    await app.tree.select(RUST.membershipJoined);
    await expect(app.inspector.approve).toHaveCount(0);
  });

  test("a removed branch appears in its former actual location", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.legacyGroup);
    const removed = app.tree.row(RUST.legacyGroup);
    await expect(removed).toBeVisible();
    // Under the module it belonged to, not in a "Removed" section.
    await expect(app.tree.row(RUST.legacyModule)).toBeVisible();
    expect(await app.tree.accessibleName(RUST.legacyGroup)).toContain("removed");
  });

  test("every key the specs name is present in the fixture", async () => {
    // Guards the whole suite: a regenerated fixture that drops a symbol should
    // fail here once, loudly, rather than in fifteen places obscurely.
    const session = loadSession("rust-nip29");
    const present = new Set(session.nodes.map((node) => node.key));
    const missing = Object.values(RUST).filter((key) => !present.has(key));
    expect(missing).toEqual([]);
  });
});

test.describe("12.2 one-line summaries directly in the tree", () => {
  const containers = [
    { key: RUST.crate, summary: "Relay addressing and NIP-29 group vocabulary." },
    { key: RUST.cursorModule, summary: "Borrowed positions inside a page of results." },
    { key: RUST.cursor, summary: "A borrowed position inside a page of results." },
    { key: RUST.membership, summary: "How a public key relates to a group." },
    { key: RUST.relayUrl, summary: "A validated relay websocket address, always carried by value." },
    { key: RUST.groupStore, summary: "The contract a group store must satisfy." },
  ];

  for (const { key, summary } of containers) {
    test(`${key.split("/").pop() ?? key} shows its summary on its own row`, async ({ app }) => {
      await app.tree.scrollUntilRendered(key);
      const row = app.tree.row(key);
      // In the row's rendered text, not only in a tooltip or the inspector.
      await expect(row).toContainText(summary);
      // And exposed to assistive technology on the same row.
      expect(await app.tree.accessibleName(key)).toContain(summary);
    });
  }

  test("a required summary that is missing is stated plainly, not hidden", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.keyFingerprint);
    const row = app.tree.row(RUST.keyFingerprint);
    // The symbol is still shown. It is never hidden for lacking a summary.
    await expect(row).toBeVisible();
    await expect(row).toContainText("summary missing");
    expect(await app.tree.accessibleName(RUST.keyFingerprint)).toContain("summary missing");
  });
});

test.describe("12.3 parameters as first-class rows", () => {
  test("every named parameter of a callable is its own row", async ({ app }) => {
    const params = [RUST.createGroupIdParam, RUST.createRelayParam, RUST.createOwnerParam];

    await app.tree.scrollUntilRendered(RUST.createSimpleGroup);
    for (const key of params) {
      await app.tree.scrollUntilRendered(key);
      const row = app.tree.row(key);
      await expect(row, `${key} must be its own tree row`).toBeVisible();
      // A child of the callable, one level deeper.
      await expect(row).toHaveAttribute("aria-level", "4");
    }
  });

  test("a parameter row carries its declared type inline", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.createRelayParam);
    const row = app.tree.row(RUST.createRelayParam);
    await expect(row).toContainText("relay");
    await expect(row).toContainText("RelayUrl");
  });

  test("a method's parameters sit under the method, not under its type", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.send);
    const method = await app.tree.row(RUST.send).getAttribute("aria-level");
    const param = await app.tree.row(RUST.sendRelayParam).getAttribute("aria-level");
    expect(Number(param)).toBe(Number(method) + 1);
  });
});

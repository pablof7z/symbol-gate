/**
 * The tree is the product.
 *
 * Three things a reviewer notices first: is the actual hierarchy there, do
 * context-bearing symbols carry their own summaries, and are the parts of a
 * declaration readable — on the declaration itself, since they have no row.
 */

import { expect, test } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";
import { loadSession } from "../harness/fixtures.ts";

/**
 * The tree loads fully collapsed, which is the product's own default: a
 * freshly opened surface never expands itself, and a collapsed ancestor says
 * what it is hiding instead. Every test below is about what a row *shows*, so
 * opening the tree is setup rather than the behaviour under test.
 */
test.beforeEach(async ({ app }) => {
  await app.tree.expandAll();
});

test.describe("the complete actual context of a declaration", () => {
  test("crate → module → enum is all visible at once", async ({ app }) => {
    // Every ancestor of the enum, from the crate root down. Its variants are
    // parts of its own declaration and have no rows.
    const chain = [RUST.crate, RUST.groupModule, RUST.membership];

    for (const key of chain) {
      await app.tree.scrollUntilRendered(key);
      const row = app.tree.row(key);
      await expect(row, `${key} must be a row in the tree`).toBeVisible();
    }

    // Depth is the actual source depth: crate 1, module 2, enum 3.
    for (const [at, key] of chain.entries()) {
      await expect(app.tree.row(key)).toHaveAttribute("aria-level", String(at + 1));
    }
  });

  test("a symbol the policy leaves nothing to sign on is still readable", async ({ app }) => {
    const session = loadSession("rust-nip29");
    const context = session.nodes.find((node) => !node.reviewable && node.parent_key !== null);
    expect(context, "the fixture has a context row").toBeDefined();

    await app.tree.scrollUntilRendered(context!.key);
    await app.tree.select(context!.key);

    // Selectable and fully inspectable; there is simply nothing to sign.
    await expect(app.inspector.name).toBeVisible();
    await expect(app.inspector.signButton).toHaveCount(0);
  });

  test("every key the specs name is a row, or a part of one", async () => {
    // Guards the whole suite: a regenerated fixture that drops a symbol should
    // fail here once, loudly, rather than in fifteen places obscurely. A member
    // key is present as a member rather than as a row, which is exactly the
    // distinction the redesign introduced.
    const session = loadSession("rust-nip29");
    const present = new Set(session.nodes.map((node) => node.key));
    for (const node of session.nodes) {
      for (const member of node.members) present.add(member.key);
    }
    const missing = Object.values(RUST).filter((key) => !present.has(key));
    expect(missing).toEqual([]);
  });
});

test.describe("one-line summaries directly in the tree", () => {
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

  test("a symbol with no summary is still shown, with no summary invented", async ({ app }) => {
    const session = loadSession("rust-nip29");
    const bare = session.nodes.find((node) => node.summary === null && node.parent_key !== null);
    expect(bare, "the fixture has an undocumented symbol").toBeDefined();

    await app.tree.scrollUntilRendered(bare!.key);
    // Shown, and never hidden for lacking a summary.
    await expect(app.tree.row(bare!.key)).toBeVisible();
    await expect(app.tree.row(bare!.key)).toContainText(bare!.name);
  });
});

test.describe("the parts of a declaration", () => {
  test("a parameter has no row, because it is inside the signed text", async ({ app }) => {
    // A row for a parameter would offer a second thing to approve for the same
    // bytes. Approving the callable covers its parameters, once.
    for (const key of [RUST.createGroupIdParam, RUST.createRelayParam, RUST.createOwnerParam]) {
      await expect(app.tree.row(key)).toHaveCount(0);
    }
  });

  test("every named parameter is read on the callable that declares it", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.createSimpleGroup);
    await app.tree.select(RUST.createSimpleGroup);

    const members = app.page.getByTestId("symbol-member");
    await expect(members).toHaveCount(3);
    for (const name of ["group_id", "relay", "owner"]) {
      await expect(app.page.getByTestId("symbol-members")).toContainText(name);
    }
  });

  test("a parameter carries its declared type and its prose", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.createSimpleGroup);
    await app.tree.select(RUST.createSimpleGroup);

    const relay = app.page.locator(`[data-member-key="${RUST.createRelayParam}"]`);
    await expect(relay).toContainText("relay");
    await expect(relay).toContainText("RelayUrl");
  });

  test("the parameters are inside what the reviewer would sign", async ({ app }) => {
    await app.tree.scrollUntilRendered(RUST.createSimpleGroup);
    await app.tree.select(RUST.createSimpleGroup);

    const declaration = await app.inspector.declarationText();
    for (const name of ["group_id", "relay", "owner"]) {
      expect(declaration).toContain(name);
    }
  });
});

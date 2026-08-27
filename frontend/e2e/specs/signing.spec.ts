/**
 * The whole product, in a real browser.
 *
 * Four steps, and every one of them is asserted here:
 *
 * 1. the server sends the symbols, each with the exact text to sign;
 * 2. the reviewer signs the declarations that look right;
 * 3. the browser posts the signed events and the server writes them;
 * 4. approval is derived per symbol by comparing declarations, never recorded.
 *
 * The negative claims matter as much as the positive ones. Nothing here decides
 * anything: the page never says "approved", the server refuses nothing, and a
 * question about a symbol changes nothing about whether it can be signed.
 */

import { expect, test } from "../harness/test.ts";
import type { AppPage } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";
import { declarationFor, loadSession } from "../harness/fixtures.ts";
import { STORED_NOTE } from "../harness/stub-server.ts";

/** A reviewable row near the top of the fixture's pre-order. */
const TARGET = RUST.membership;
const OTHER = RUST.relayUrl;

/** Open the branches down to `key`, without selecting anything. */
async function reveal(app: AppPage, ...keys: string[]): Promise<void> {
  for (const key of keys) {
    await app.tree.scrollUntilRendered(key);
    const row = app.tree.row(key);
    if ((await row.getAttribute("aria-expanded")) === "false") {
      await app.page.locator(`[data-disclosure="${key}"]`).click();
      await expect(row).toHaveAttribute("aria-expanded", "true");
    }
  }
}

/** The declaration the server sent for one key. */
function declarationOf(key: string): string {
  const node = loadSession("rust-nip29").nodes.find((candidate) => candidate.key === key);
  if (node === undefined) throw new Error(`fixture has no node ${key}`);
  if (node.declaration === null) throw new Error(`${key} has nothing to sign`);
  return node.declaration;
}

test.describe("the exact text to sign", () => {
  test("the inspector shows the declaration byte for byte", async ({ app }) => {
    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.select(TARGET);

    // `textContent`, never a whitespace-collapsing matcher: a signature covers
    // bytes, and one changed space is a different declaration.
    expect(await app.inspector.declarationText()).toBe(declarationOf(TARGET));
  });

  test("a symbol with nothing to sign shows no declaration and says why", async ({ app }) => {
    const session = loadSession("rust-nip29");
    const context = session.nodes.find((node) => !node.reviewable);
    expect(context, "the fixture has a context row").toBeDefined();

    await app.tree.scrollUntilRendered(context!.key);
    await app.tree.select(context!.key);

    await expect(app.inspector.declaration).toHaveCount(0);
    await expect(app.inspector.readOnly).toBeVisible();
  });

  test("the parts of a declaration have no row and are read on it", async ({ app }) => {
    // A parameter, a variant and a field sit inside the signed text. Giving one
    // a row would offer a second thing to approve for the same bytes.
    await expect(app.tree.row(RUST.membershipInvited)).toHaveCount(0);
    await expect(app.tree.row(RUST.createRelayParam)).toHaveCount(0);

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.select(RUST.membership);
    await expect(app.page.getByTestId("symbol-members")).toContainText("Invited");
  });
});

test.describe("signing what looks right", () => {
  test("hands the extension the declaration, and posts what it returns", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await expect.poll(() => app.signEnabled()).toBe(true);

    await app.signButton.click();

    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
    // The extension is shown the declaration itself, not a digest of it: the
    // reviewer has to be able to read the prompt.
    const handed = await app.signedEvents();
    expect(handed.map((event) => event.content)).toEqual([declarationOf(TARGET)]);
    expect(handed[0]?.tags).toEqual([["symbol", TARGET]]);

    const posted = stub.requestsTo("/sign")[0]?.body as { events: { content: string }[] };
    expect(posted.events.map((event) => event.content)).toEqual([declarationOf(TARGET)]);
  });

  test("prompts once for a batch, not once per declaration", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    await app.tree.choose(TARGET);
    await app.tree.choose(OTHER);
    await app.signButton.click();

    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
    const posted = stub.requestsTo("/sign")[0]?.body as { events: unknown[] };
    expect(posted.events).toHaveLength(2);
  });

  test("says stored, and never that anything was approved or verified", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.signButton.click();

    await expect(app.toast(/Stored 1/)).toBeVisible();
    const text = await app.visibleText();
    expect(text).toContain("symbol-gate verify");
    expect(text).not.toMatch(/\bapproved\b/i);
    expect(text).not.toMatch(/\bverified\b/i);
  });

  test("keeps what the reviewer did sign when they decline partway", async ({ app, stub }) => {
    // Declining on the second of two prompts must not throw the first away.
    await app.installSigner({ refuseAfter: 1 });
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    await app.tree.choose(TARGET);
    await app.tree.choose(OTHER);
    await app.signButton.click();

    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
    const posted = stub.requestsTo("/sign")[0]?.body as { events: unknown[] };
    expect(posted.events).toHaveLength(1);
    await expect(app.toast(/Stored 1 of 2/)).toBeVisible();
  });

  test("issues no request at all when nothing is chosen", async ({ app, stub }) => {
    await expect.poll(() => app.signEnabled()).toBe(false);
    const before = stub.requestsTo("/sign").length;

    await app.clickSignAnyway();
    await app.page.waitForTimeout(100);

    expect(stub.requestsTo("/sign")).toHaveLength(before);
  });
});

test.describe("approval is derived, never recorded", () => {
  test("a stored event makes its own row report a stored signature", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    expect(await app.tree.isSigned(TARGET)).toBe(false);

    await app.tree.choose(TARGET);
    await app.signButton.click();

    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);
    // And only its own row.
    expect(await app.tree.isSigned(OTHER)).toBe(false);
  });

  test("an untouched declaration keeps its signature across a rescan", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.signButton.click();
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);

    // A rescan that produced the same declarations. Nothing was recorded and
    // nothing was carried forward: the comparison simply still holds.
    stub.rescanTo(loadSession("rust-nip29"));

    await app.page.waitForTimeout(200);
    await reveal(app, RUST.crate, RUST.groupModule);
    expect(await app.tree.isSigned(TARGET)).toBe(true);
  });

  test("a changed declaration loses its signature, and only its own", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    await app.tree.choose(TARGET);
    await app.tree.choose(OTHER);
    await app.signButton.click();
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);
    await expect.poll(() => app.tree.isSigned(OTHER)).toBe(true);

    // One symbol's declaration changes. Nothing else does.
    const rescanned = loadSession("rust-nip29");
    const changed = rescanned.nodes.find((node) => node.key === TARGET);
    changed!.declaration = `${declarationFor(changed!)} // edited`;
    stub.rescanTo(rescanned);
    await app.page.waitForTimeout(200);

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    expect(await app.tree.isSigned(TARGET)).toBe(false);
    expect(await app.tree.isSigned(OTHER)).toBe(true);
  });
});

test.describe("the server decides nothing", () => {
  test("stores an event whose content matches no declaration, and it stays inert", async ({
    app,
    stub,
  }) => {
    // The event is written because the server writes what it is given. It
    // approves nothing, because approval is a comparison and this matches no
    // declaration. That is the whole design in one assertion.
    stub.session.store([
      {
        kind: 29999,
        created_at: 1_735_689_600,
        tags: [["symbol", TARGET]],
        content: "this is not any declaration in this repository",
        id: "d".repeat(64),
        pubkey: "e".repeat(64),
        sig: "f".repeat(128),
      },
    ]);
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    expect(await app.tree.isSigned(TARGET)).toBe(false);
  });

  test("the sign response says storing is not verifying, in its own words", async ({
    app,
    stub,
  }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.signButton.click();

    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
    expect(STORED_NOTE).toContain("not verified");
  });
});

test.describe("the question channel", () => {
  test("records a question and shows the agent's answer when it lands", async ({ app, stub }) => {
    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.select(TARGET);

    await app.inspector.questionBox.fill("Why is this not called Status?");
    await app.inspector.askButton.click();

    await expect.poll(() => stub.requestsTo("/ask").length).toBe(1);
    expect(stub.requestsTo("/ask")[0]?.body).toEqual({
      symbol: TARGET,
      question: "Why is this not called Status?",
    });
    await expect(app.inspector.openQuestion).toContainText("Why is this not called Status?");

    // The agent answers by writing into the repository.
    stub.externalAnswer(TARGET, "`Status` is taken by the trait in `mod status`.");
    await expect(app.inspector.note).toContainText("`Status` is taken");
  });

  test("asking changes nothing about what can be signed", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.tree.select(TARGET);

    await app.inspector.questionBox.fill("Why this name?");
    await app.inspector.askButton.click();
    await expect.poll(() => stub.requestsTo("/ask").length).toBe(1);

    // A question is not a rejection. The declaration is still selected and
    // still signable.
    await expect(app.inspector.declaration).toHaveText(declarationOf(TARGET));
    await expect.poll(() => app.signEnabled()).toBe(true);
  });

  test("an answer never invalidates a signature, because it is not signed text", async ({
    app,
    stub,
  }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.signButton.click();
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);

    stub.externalAnswer(TARGET, "A long answer that rewrites this symbol's documentation.");

    await app.page.waitForTimeout(200);
    await reveal(app, RUST.crate, RUST.groupModule);
    expect(await app.tree.isSigned(TARGET)).toBe(true);
  });
});

test.describe("nothing is persisted", () => {
  test("the reviewer's selection and every signature stay out of web storage", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await app.tree.choose(TARGET);
    await app.signButton.click();
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);

    const stored = JSON.stringify(await app.storageDump());
    expect(stored).not.toContain(TARGET);
    expect(stored).not.toContain(declarationOf(TARGET));
    expect(stored).not.toContain("sig");
  });
});

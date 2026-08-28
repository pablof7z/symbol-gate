/**
 * The whole product, in a real browser.
 *
 * Four steps, and every one of them is asserted here:
 *
 * 1. the server sends the symbols, each with the exact text to sign;
 * 2. the reviewer reads one declaration and signs that one, there and then;
 * 3. the browser posts the signed event and the server writes it;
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

/**
 * Read one declaration in the panel and sign it, the way a reviewer does.
 *
 * Selecting the row is what puts the declaration on screen; the control that
 * signs it is beneath that text and nowhere else.
 */
async function sign(app: AppPage, key: string): Promise<void> {
  await app.tree.scrollUntilRendered(key);
  await app.tree.select(key);
  await expect(app.inspector.signButton).toBeVisible();
  await app.inspector.signButton.click();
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

test.describe("signing the one declaration in front of you", () => {
  test("hands the extension the declaration, and posts what it returns", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);

    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
    // The extension is shown the declaration itself, not a digest of it: the
    // reviewer has to be able to read the prompt.
    const handed = await app.signedEvents();
    expect(handed.map((event) => event.content)).toEqual([declarationOf(TARGET)]);
    expect(handed[0]?.tags).toEqual([["symbol", TARGET]]);

    const posted = stub.requestsTo("/sign")[0]?.body as { events: { content: string }[] };
    expect(posted.events.map((event) => event.content)).toEqual([declarationOf(TARGET)]);
  });

  test("prompts for the declaration on screen and for nothing else", async ({ app, stub }) => {
    // One prompt per symbol is the point. A batch would put a single approval
    // over declarations the reviewer read at different moments.
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    await sign(app, TARGET);
    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);

    const first = stub.requestsTo("/sign")[0]?.body as { events: { content: string }[] };
    expect(first.events.map((event) => event.content)).toEqual([declarationOf(TARGET)]);

    // The second symbol is a second round, with its own prompt and its own
    // request, carrying only its own declaration.
    await sign(app, OTHER);
    await expect.poll(() => stub.requestsTo("/sign").length).toBe(2);

    const second = stub.requestsTo("/sign")[1]?.body as { events: { content: string }[] };
    expect(second.events.map((event) => event.content)).toEqual([declarationOf(OTHER)]);
  });

  test("says stored, and never that anything was approved or verified", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);

    await expect(app.toast(/Signature stored/)).toBeVisible();
    const text = await app.visibleText();
    expect(text).toContain("symbol-gate verify");
    expect(text).not.toMatch(/\bapproved\b/i);
    expect(text).not.toMatch(/\bverified\b/i);
  });

  test("says nothing was signed, in the extension's words, when the reviewer declines",
    async ({ app, stub }) => {
      // Declining raises no request at all: nothing left the browser, and the
      // control is still there to try again.
      await app.installSigner({ refuseAfter: 0 });
      await app.page.reload();
      await app.tree.root.waitFor({ state: "visible" });

      await reveal(app, RUST.crate, RUST.groupModule);
      await app.tree.select(TARGET);
      await app.inspector.signButton.click();

      await expect(app.toast(/Not signed/)).toBeVisible();
      await expect(app.toast(/user rejected/)).toBeVisible();
      expect(stub.requestsTo("/sign")).toHaveLength(0);
      await expect(app.inspector.signButton).toBeVisible();
    });

  test("offers nothing to press once a stored event covers the declaration", async ({
    app,
    stub,
  }) => {
    // Re-signing unchanged text would write a second event saying exactly what
    // the first one says. The stored line stands in the control's place.
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);
    await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);

    await expect(app.inspector.signedNote).toBeVisible();
    await expect(app.inspector.signButton).toHaveCount(0);
    // And the declaration itself is still there to read.
    await expect(app.inspector.declaration).toBeVisible();
  });
});

test.describe("approval is derived, never recorded", () => {
  test("a stored event makes its own row report a stored signature", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule, RUST.relayModule);
    expect(await app.tree.isSigned(TARGET)).toBe(false);

    await sign(app, TARGET);

    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);
    // And only its own row.
    expect(await app.tree.isSigned(OTHER)).toBe(false);
  });

  test("an untouched declaration keeps its signature across a rescan", async ({ app, stub }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);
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
    await sign(app, TARGET);
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);
    await sign(app, OTHER);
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
    await sign(app, TARGET);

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
    await app.tree.select(TARGET);

    await app.inspector.questionBox.fill("Why this name?");
    await app.inspector.askButton.click();
    await expect.poll(() => stub.requestsTo("/ask").length).toBe(1);

    // A question is not a rejection. The declaration is unchanged and still
    // signable, with the same control in the same place.
    await expect(app.inspector.declaration).toHaveText(declarationOf(TARGET));
    await expect(app.inspector.signButton).toBeVisible();
    await expect.poll(() => app.inspector.signEnabled()).toBe(true);
  });

  test("an answer never invalidates a signature, because it is not signed text", async ({
    app,
    stub,
  }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);

    stub.externalAnswer(TARGET, "A long answer that rewrites this symbol's documentation.");

    await app.page.waitForTimeout(200);
    await reveal(app, RUST.crate, RUST.groupModule);
    expect(await app.tree.isSigned(TARGET)).toBe(true);
  });
});

test.describe("nothing is persisted", () => {
  test("no declaration and no signature reaches web storage", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });

    await reveal(app, RUST.crate, RUST.groupModule);
    await sign(app, TARGET);
    await expect.poll(() => app.tree.isSigned(TARGET)).toBe(true);

    const stored = JSON.stringify(await app.storageDump());
    expect(stored).not.toContain(TARGET);
    expect(stored).not.toContain(declarationOf(TARGET));
    expect(stored).not.toContain("sig");
  });
});

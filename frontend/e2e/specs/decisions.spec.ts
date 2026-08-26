/**
 * The decision flows of tasks 11.5 and 12.5–12.7, end to end.
 *
 * Approval, undo, feedback, presets, clearing, and the keyboard path — each one
 * driven through the real bundle against a stub that enforces the real
 * protocol: revision and digest checked on every mutation, a stale write
 * refused, nothing written when it is.
 *
 * The first test is the one that must never be weakened. Everything else in
 * this product is an affordance; "approving one thing approves exactly that
 * thing" is the product.
 */

import { expect, test } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";

test.describe("12.5 an explicit Approve is immediately available", () => {
  test("selecting a pending item shows an enabled Approve without opening a menu", async ({
    app,
  }) => {
    await app.tree.select(RUST.membershipInvited);

    await expect(app.inspector.approve).toBeVisible();
    await expect(app.inspector.approve).toBeEnabled();
  });

  test("unchanged context exposes no approval control at all", async ({ app }) => {
    // The crate root is context: present so its descendants have somewhere to
    // sit, never itself a decision.
    await app.tree.select(RUST.crate);

    await expect(app.inspector.approve).toHaveCount(0);
  });

  test("an item missing its required summary cannot be approved, and says why", async ({
    app,
  }) => {
    await app.tree.scrollUntilRendered(RUST.keyFingerprint);
    await app.tree.select(RUST.keyFingerprint);

    // Either absent or disabled, but never usable — and the concrete
    // requirement is named rather than a generic invalid-state message.
    const approve = app.inspector.approve;
    if ((await approve.count()) > 0) {
      await expect(approve).toBeDisabled();
    }
    await expect(app.inspector.root).toContainText(/summary/i);
  });
});

test.describe("12.6 approving moves exactly one item", () => {
  test("one approval marks one row and leaves every other row's state alone", async ({ app }) => {
    const before = await app.tree.decisionMarkers();

    await app.tree.select(RUST.membershipInvited);
    await app.inspector.approve.click();
    await expect.poll(() => app.tree.isApproved(RUST.membershipInvited)).toBe(true);

    const after = await app.tree.decisionMarkers();
    for (const [key, marker] of Object.entries(before)) {
      if (key === RUST.membershipInvited) continue;
      expect(after[key], `${key} changed state`).toBe(marker);
    }
  });

  test("no ancestor, descendant, or sibling inherits the approval", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    await app.inspector.approve.click();
    await expect.poll(() => app.tree.isApproved(RUST.membershipInvited)).toBe(true);

    // Its enum, its crate, its module, and the sibling variant beside it.
    for (const relative of [
      RUST.membership,
      RUST.crate,
      RUST.groupModule,
      RUST.membershipJoined,
    ]) {
      expect(
        await app.tree.isApproved(relative),
        `${relative} inherited an approval`,
      ).toBe(false);
    }
  });

  test("approving advances selection to the next pending item", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    await app.inspector.approve.click();

    await expect
      .poll(async () => await app.tree.selectedKey())
      .not.toBe(RUST.membershipInvited);
  });

  test("undo returns that exact item to pending and touches nothing else", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    await app.inspector.approve.click();
    await expect.poll(() => app.tree.isApproved(RUST.membershipInvited)).toBe(true);

    const after = await app.tree.decisionMarkers();

    await app.tree.select(RUST.membershipInvited);
    await app.inspector.undo.click();
    await expect.poll(() => app.tree.isApproved(RUST.membershipInvited)).toBe(false);

    const undone = await app.tree.decisionMarkers();
    for (const [key, marker] of Object.entries(after)) {
      if (key === RUST.membershipInvited) continue;
      expect(undone[key], `${key} changed during undo`).toBe(marker);
    }
  });
});

test.describe("11.5 feedback, presets, and clearing", () => {
  test("the composer is a button until it is asked for", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);

    // Collapsed: approving is the common case, and an always-open editor made
    // requesting changes the largest thing in the panel.
    await expect(app.inspector.openComposer).toBeVisible();
    await expect(app.inspector.feedbackBox).toHaveCount(0);

    await app.inspector.openComposer.click();
    await expect(app.inspector.feedbackBox).toBeVisible();
  });

  test("submitting feedback marks the row and blocks signing", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    const box = await app.inspector.feedbackBoxOpened();
    await box.fill("Find a name that says what this state means.");
    await app.inspector.submitFeedback.click();

    await expect.poll(() => app.tree.hasFeedback(RUST.membershipInvited)).toBe(true);
    expect(await app.signEnabled()).toBe(false);
  });

  test("clearing feedback returns the item to pending and never to approved", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    const box = await app.inspector.feedbackBoxOpened();
    await box.fill("Rename this.");
    await app.inspector.submitFeedback.click();
    await expect.poll(() => app.tree.hasFeedback(RUST.membershipInvited)).toBe(true);

    await app.tree.select(RUST.membershipInvited);
    await app.inspector.clearFeedback.click();

    await expect.poll(() => app.tree.hasFeedback(RUST.membershipInvited)).toBe(false);
    // The rule that is easiest to get subtly wrong: clearing is not approving.
    expect(await app.tree.isApproved(RUST.membershipInvited)).toBe(false);
  });

  test.describe("with a saved preset", () => {
    const PRESET = "Explain why this needs to exist instead of using an existing concept.";

    // Presets are user-local, so the stub holds none unless a test says so.
    test.use({ stubOptions: { presets: [{ id: "why", text: PRESET }] } });

    test("a preset fills the composer and submits nothing by itself", async ({ app }) => {
      await app.tree.select(RUST.membershipInvited);
      const box = await app.inspector.feedbackBoxOpened();

      await app.inspector.presetTrigger.click();
      await app.page.getByText(PRESET).click();

      await expect(box).toHaveValue(PRESET);
      // Inserted for editing, not sent: the reviewer's words stay theirs until
      // they say otherwise.
      expect(await app.tree.hasFeedback(RUST.membershipInvited)).toBe(false);
    });
  });
});

test.describe("11.5 the keyboard path", () => {
  test("A approves the selected item and advances", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    await app.tree.focus(RUST.membershipInvited);

    await app.page.keyboard.press("a");

    await expect.poll(() => app.tree.isApproved(RUST.membershipInvited)).toBe(true);
  });

  test("typing into the composer never fires a review shortcut", async ({ app }) => {
    await app.tree.select(RUST.membershipInvited);
    const box = await app.inspector.feedbackBoxOpened();
    await box.click();

    // The word a reviewer might genuinely type. Every letter in it is a
    // shortcut somewhere; none may fire while the caret is in a textarea.
    await app.page.keyboard.type("approve after a fair read");

    expect(await app.tree.isApproved(RUST.membershipInvited)).toBe(false);
    await expect(box).toHaveValue("approve after a fair read");
  });
});

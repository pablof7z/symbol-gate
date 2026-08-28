/**
 * The inspector on a phone, in a real browser.
 *
 * Below the breakpoint the split has nowhere to put the panel, so the inspector
 * becomes a Sheet over the whole tree. Everything here depends on a real media
 * query resolving, which is precisely what jsdom cannot do: `matchMedia` is a
 * stub there, and a unit test can only assert the rule, never that the browser
 * agrees a 390px viewport is narrow.
 *
 * The Sheet is a view of the cursor and never a second opinion about it, so
 * every test below also checks the tree still knows where the reviewer is.
 */

import { expect, test } from "../harness/test.ts";
import type { AppPage } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";

/** A phone in portrait. Well under the 767px breakpoint. */
test.use({ viewport: { width: 390, height: 844 } });

/**
 * Open the branches down to the variant, tapping the disclosure rather than the
 * row.
 *
 * The disclosure is the only way down the tree on a phone that does not also
 * select: a tap on the row body expands *and* selects, and selecting is what
 * puts the Sheet over the tree the reviewer was reading.
 */
async function expandTo(app: AppPage, ...keys: string[]): Promise<void> {
  for (const key of keys) {
    await app.page.locator(`[data-disclosure="${key}"]`).click();
    await expect(app.tree.row(key)).toHaveAttribute("aria-expanded", "true");
  }
}

/**
 * Tap a row's name.
 *
 * Not its middle, which is what `TreeView.select` clicks: at 390px a row's
 * middle is frequently one of its own type references, and tapping one of those
 * navigates instead of selecting.
 */
async function tapRow(app: AppPage, key: string, name: string): Promise<void> {
  await app.tree.row(key).getByText(name, { exact: true }).click();
  await expect(app.tree.row(key)).toHaveAttribute("aria-selected", "true");
}

test("putting the cursor on a row opens the inspector over the tree", async ({ app }) => {
  const sheet = app.page.getByTestId("inspector-sheet");
  await expect(sheet).toHaveCount(0);
  // There is no split at this width: the tree has the viewport to itself.
  await expect(app.page.locator("[data-panel]")).toHaveCount(0);

  await expandTo(app, RUST.crate, RUST.groupModule);
  await tapRow(app, RUST.membership, "Membership");

  await expect(sheet).toBeVisible();
  await expect(app.inspector.root).toHaveAttribute("data-symbol-key", RUST.membership);
  await expect(app.inspector.name).toHaveText("Membership");
});

test("dismissing the inspector returns to the tree with the cursor intact", async ({ app }) => {
  await expandTo(app, RUST.crate, RUST.groupModule);
  await tapRow(app, RUST.membership, "Membership");
  const sheet = app.page.getByTestId("inspector-sheet");
  await expect(sheet).toBeVisible();

  await app.page.getByRole("button", { name: "Close" }).click();

  await expect(sheet).toHaveCount(0);
  expect(await app.tree.selectedKey()).toBe(RUST.membership);
  // And asking again brings it back, which is the only way back on a phone.
  await tapRow(app, RUST.membership, "Membership");
  await expect(sheet).toBeVisible();
});

test("the declaration and the way to sign it are reachable inside the Sheet", async ({
  app,
  stub,
}) => {
  // The whole product on a phone: read the exact text and sign that text, both
  // inside the Sheet. The Sheet is modal, so a control anywhere else would be
  // out of reach at exactly the moment the reviewer wants it.
  await app.installSigner();
  await app.page.reload();
  await app.tree.root.waitFor({ state: "visible" });

  await expandTo(app, RUST.crate, RUST.groupModule);
  await tapRow(app, RUST.membership, "Membership");

  const sheet = app.page.getByTestId("inspector-sheet");
  await expect(sheet.getByTestId("declaration-text")).toBeVisible();
  await expect(sheet.getByTestId("declaration-sign")).toBeVisible();

  await sheet.getByTestId("declaration-sign").click();

  await expect.poll(() => stub.requestsTo("/sign").length).toBe(1);
  // And the row behind the Sheet learns it from the refetched session.
  await app.page.getByRole("button", { name: "Close" }).click();
  await expect(sheet).toHaveCount(0);
  await expect.poll(() => app.tree.isSigned(RUST.membership)).toBe(true);
});

test("the question box is usable inside the Sheet's focus trap", async ({ app, stub }) => {
  await expandTo(app, RUST.crate, RUST.groupModule);
  await tapRow(app, RUST.membership, "Membership");

  await app.inspector.questionBox.fill("Why this name?");
  await app.inspector.askButton.click();

  await expect.poll(() => stub.requestsTo("/ask").length).toBe(1);
  await expect(app.inspector.openQuestion).toContainText("Why this name?");
});

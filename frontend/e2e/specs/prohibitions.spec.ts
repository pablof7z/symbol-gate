/**
 * What the review surface must never show, and must always be usable as.
 *
 * The sweeps are negative claims over the whole rendered surface rather than
 * over one component, because that is the only place they can be made: a
 * component test proves its own component adds no counter, and says nothing
 * about the five others rendering beside it.
 *
 * # One deliberate exception
 *
 * The declaration block **is** a source declaration, in a `<pre>`, rendered
 * verbatim. That is the product: it is the exact text a signature covers, and
 * showing anything else would show the reviewer something other than what they
 * signed. Every sweep below therefore excludes it and asserts against the rest
 * of the surface — and separately asserts that it is the *only* such block.
 *
 * `reviewSurfaceText` and `expectNoSourceViewerChrome` in
 * `e2e/harness/forbidden.ts` predate that exception: the first sweeps the whole
 * inspector, and the second treats any `<pre>` on the surface as a source
 * viewer. Both would now fail on the declaration itself, so this file uses the
 * rule sets directly over text it has excluded the declaration from.
 */

import { expectNoAxeViolations } from "../harness/a11y.ts";
import {
  COUNTER_RULES,
  GENERATED_PROSE_RULES,
  KEY_MATERIAL_RULES,
  SOURCE_LOCATION_RULES,
  expectNoneOf,
} from "../harness/forbidden.ts";
import { expect, test } from "../harness/test.ts";
import type { AppPage } from "../harness/test.ts";
import { RUST } from "../harness/keys.ts";

/**
 * The visible text of the tree and the inspector, minus the declaration.
 *
 * The declaration is the one place a language declaration legitimately appears.
 * Everything else on the surface is subject to every rule.
 */
async function surfaceTextExceptDeclaration(app: AppPage): Promise<string> {
  return app.page.evaluate(() => {
    const parts: string[] = [];
    for (const region of document.querySelectorAll('[role="tree"], [data-testid="inspector"]')) {
      const clone = region.cloneNode(true) as HTMLElement;
      for (const skip of clone.querySelectorAll('[data-testid="declaration"], style, script')) {
        skip.remove();
      }
      parts.push(clone.textContent ?? "");
    }
    return parts.join("\n");
  });
}

/** Put the cursor on a reviewable declaration with everything on screen. */
async function openSomething(app: AppPage): Promise<void> {
  await app.tree.expandAll();
  await app.tree.scrollUntilRendered(RUST.membership);
  await app.tree.select(RUST.membership);
  await expect(app.inspector.declaration).toBeVisible();
}

test.describe("what the surface never shows", () => {
  test("no file path and no line number", async ({ app }) => {
    await openSomething(app);
    expectNoneOf(await surfaceTextExceptDeclaration(app), SOURCE_LOCATION_RULES, "the surface");
  });

  test("no generated rationale, importance score, or related-symbols section", async ({ app }) => {
    await openSomething(app);
    expectNoneOf(await surfaceTextExceptDeclaration(app), GENERATED_PROSE_RULES, "the surface");
  });

  test("no persistent counter, progress readout, or percentage", async ({ app }) => {
    await openSomething(app);
    expectNoneOf(await surfaceTextExceptDeclaration(app), COUNTER_RULES, "the surface");
  });

  test("no key material, even after a signing round", async ({ app }) => {
    await app.installSigner();
    await app.page.reload();
    await app.tree.root.waitFor({ state: "visible" });
    await openSomething(app);

    await app.tree.choose(RUST.membership);
    await app.signButton.click();
    await expect.poll(() => app.tree.isSigned(RUST.membership)).toBe(true);

    const whole = await app.html();
    expectNoneOf(whole, KEY_MATERIAL_RULES, "the whole document");
  });

  test("exactly one source block, and it is the declaration", async ({ app }) => {
    await openSomething(app);

    const blocks = await app.page.evaluate(() =>
      Array.from(document.querySelectorAll('[role="tree"], [data-testid="inspector"]'))
        .flatMap((region) => Array.from(region.querySelectorAll("pre, code")))
        .map((element) => element.getAttribute("data-testid")),
    );

    // Nothing else on the surface may be a source block, and no dashboard
    // chrome may be there at all.
    expect(blocks).toEqual(["declaration-text"]);
    await expect(app.page.locator('progress, [role="progressbar"]')).toHaveCount(0);
  });
});

test.describe("the surface is usable", () => {
  test("no axe violations on the loaded tree", async ({ app }, testInfo) => {
    await app.tree.expandAll();
    await expectNoAxeViolations(app.page, testInfo, { name: "tree" });
  });

  test("no axe violations with a declaration open and chosen", async ({ app }, testInfo) => {
    await openSomething(app);
    await app.tree.choose(RUST.membership);
    await expectNoAxeViolations(app.page, testInfo, { name: "inspector" });
  });

  test("no axe violations on the blocking screen", async ({ startStub, page }, testInfo) => {
    const stub = await startStub({ fixture: "blocked-extraction" });
    await page.goto(stub.appUrl);
    await page.getByRole("alert").waitFor({ state: "visible" });

    await expectNoAxeViolations(page, testInfo, { name: "blocked" });
  });
});

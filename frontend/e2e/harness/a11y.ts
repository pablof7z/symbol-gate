/**
 * Accessibility checks shared by every spec that needs them.
 *
 * axe is the floor, not the ceiling. It catches missing names, broken ARIA
 * relationships, and contrast failures; it cannot tell whether a reviewer can
 * complete a review from the keyboard, whether a change type survives without
 * colour, or whether focus lands somewhere sensible after an approval. Those
 * are separate specs, and they are the ones that matter most here.
 */

import AxeBuilder from "@axe-core/playwright";
import { expect } from "@playwright/test";
import type { Page, TestInfo } from "@playwright/test";

/**
 * Rules excluded from the automated sweep, each with a reason.
 *
 * Empty on purpose. A rule silenced without a reason is how an accessibility
 * suite stops meaning anything, so anything added here needs a sentence saying
 * what makes it a false positive on this product.
 */
const DISABLED_RULES: readonly string[] = [];

/** WCAG tags the review surface is held to. */
const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "best-practice"];

/**
 * Run axe over the page (or one region) and fail on any violation.
 *
 * The full violation list is attached to the test result, because "3 violations"
 * in a log tells a reader nothing about which control lost its name.
 */
export async function expectNoAxeViolations(
  page: Page,
  testInfo: TestInfo,
  options: { include?: string; name?: string } = {},
): Promise<void> {
  let builder = new AxeBuilder({ page }).withTags(TAGS);
  if (DISABLED_RULES.length > 0) builder = builder.disableRules([...DISABLED_RULES]);
  if (options.include !== undefined) builder = builder.include(options.include);

  const results = await builder.analyze();

  if (results.violations.length > 0) {
    await testInfo.attach(`axe-${options.name ?? "page"}.json`, {
      body: JSON.stringify(results.violations, null, 2),
      contentType: "application/json",
    });
  }

  expect(
    results.violations.map((violation) => `${violation.id}: ${violation.help}`),
    `axe violations on ${options.name ?? "the page"}`,
  ).toEqual([]);
}

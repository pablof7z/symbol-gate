/**
 * The sweeps behind the "this is not a code browser" invariants.
 *
 * `tasks.md` 12.9 is a negative acceptance test, and a negative test is only
 * worth anything if the search that proves the absence is written down. Each
 * rule below carries the pattern it searches for, so a failure names the exact
 * string that appeared and a reader can see what was actually looked for.
 *
 * Scope matters. These run over the **tree and the Review tab**, which are the
 * normal review experience. The Notes tab is deliberately outside: a note is
 * reviewer-authored Markdown that may legitimately quote a path or a snippet,
 * and sweeping it would be testing the reviewer's own prose.
 */

import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";

/** One forbidden pattern, and why the product forbids it. */
export interface ForbiddenRule {
  /** What the rule is called in a failure message. */
  name: string;
  /** The pattern searched for in the rendered text. */
  pattern: RegExp;
}

/**
 * Source-file paths and line numbers.
 *
 * `.symbol-gate/…` is not matched: a note's repository-relative path is note
 * storage, not source, and the design excludes source paths specifically.
 */
export const SOURCE_LOCATION_RULES: readonly ForbiddenRule[] = [
  { name: "a Rust source path", pattern: /[\w/.-]+\.rs\b/ },
  { name: "a TypeScript source path", pattern: /[\w/.-]+\.tsx?\b/ },
  { name: "a Python source path", pattern: /[\w/.-]+\.py\b/ },
  { name: "a src/ directory path", pattern: /(^|[\s(])(?:crates|src|lib|web)\/[\w/.-]+/m },
  { name: "an absolute POSIX path", pattern: /(^|[\s("'])\/(?:Users|home|var|tmp|opt)\// },
  { name: "an absolute Windows path", pattern: /[A-Z]:\\[\w\\.-]+/ },
  { name: "a file:line reference", pattern: /\.\w{1,4}:\d+\b/ },
];

/**
 * Copied source declarations.
 *
 * The tree and inspector render canonical *facts* — a declared type, a return
 * type, a payload — never a language declaration. A brace-delimited body or a
 * `pub`/`fn`/`impl` keyword run means source text got in.
 */
export const SOURCE_TEXT_RULES: readonly ForbiddenRule[] = [
  { name: "a Rust item declaration", pattern: /\b(?:pub\s+)?(?:enum|struct|trait|impl|mod)\s+\w+\s*[{<(]/ },
  { name: "a function body", pattern: /\bfn\s+\w+\s*\([^)]*\)\s*(?:->[^{]+)?\{/ },
  { name: "a TypeScript declaration", pattern: /\b(?:export\s+)?(?:interface|class|const\s+enum)\s+\w+\s*\{/ },
  { name: "a braced declaration body", pattern: /\{\s*\n\s*\w+\s*[:,]/ },
];

/**
 * Generated prose.
 *
 * Summaries are source-owned. Anything that reads like the application
 * explaining a symbol to the reviewer is a violation, and so is the
 * `What is this?` heading the design names explicitly.
 */
export const GENERATED_PROSE_RULES: readonly ForbiddenRule[] = [
  { name: "a `What is this?` heading", pattern: /What is this\?/i },
  { name: "a generated-rationale heading", pattern: /\b(?:Why this changed|Rationale|Explanation|AI summary|Generated summary)\b/i },
  { name: "a nearby-vocabulary section", pattern: /\b(?:Nearby vocabulary|Related concepts|Similar symbols)\b/i },
  { name: "a risk score", pattern: /\b(?:risk score|importance|confidence)\s*[:=]\s*\d/i },
];

/**
 * Persistent review counters and dashboard chrome.
 *
 * The tree shows what remains and `Sign`'s enabled state is the readiness
 * signal. A running total anywhere is the beginning of a dashboard.
 */
export const COUNTER_RULES: readonly ForbiddenRule[] = [
  { name: "a pending counter", pattern: /\b\d+\s+(?:pending|approved|rejected|remaining|reviewed|changed)\b/i },
  { name: "an X of Y progress readout", pattern: /\b\d+\s*(?:of|\/)\s*\d+\s*(?:items?|symbols?|approved|reviewed)\b/i },
  { name: "a labelled total", pattern: /\b(?:Pending|Approved|Rejected|Total|Progress)\s*[:=]\s*\d+/ },
  { name: "a percentage complete", pattern: /\b\d{1,3}\s?%\s*(?:complete|approved|done|reviewed)/i },
];

/**
 * Key material and raw signer transcripts.
 *
 * The private signer runs outside the browser. Nothing that looks like a key,
 * an armoured block, or a captured stderr may reach the DOM.
 */
export const KEY_MATERIAL_RULES: readonly ForbiddenRule[] = [
  { name: "a PEM block", pattern: /-----BEGIN [A-Z ]*(?:PRIVATE KEY|CERTIFICATE)-----/ },
  { name: "an SSH private key", pattern: /\bssh-(?:rsa|ed25519)\s+[A-Za-z0-9+/]{40,}/ },
  { name: "a bech32 secret key", pattern: /\bnsec1[02-9ac-hj-np-z]{20,}/ },
  { name: "a hex secret", pattern: /\b(?:private|secret)_?key\b\s*[:=]\s*\S/i },
  { name: "a raw signer transcript", pattern: /\b(?:stderr|stdout|Traceback|panicked at|exit status \d+)\b/i },
];

/**
 * Assert none of a rule set's patterns appear in some text.
 *
 * Failure names the rule and quotes the match, so the report says what leaked
 * rather than that "a sweep failed".
 */
export function expectNoneOf(
  text: string,
  rules: readonly ForbiddenRule[],
  where: string,
): void {
  const found = rules
    .map((rule) => ({ rule, match: rule.pattern.exec(text) }))
    .filter((hit): hit is { rule: ForbiddenRule; match: RegExpExecArray } => hit.match !== null)
    .map((hit) => `${hit.rule.name}: ${JSON.stringify(hit.match[0])}`);

  expect(found, `forbidden content in ${where}`).toEqual([]);
}

/** The visible text of the tree and the Review tab, with the Notes tab excluded. */
export async function reviewSurfaceText(page: Page): Promise<string> {
  return page.evaluate(() => {
    const parts: string[] = [];
    for (const region of document.querySelectorAll('[role="tree"], [data-testid="inspector"]')) {
      const clone = region.cloneNode(true) as HTMLElement;
      for (const notes of clone.querySelectorAll('[data-testid="inspector-notes"]')) {
        notes.remove();
      }
      parts.push(clone.textContent ?? "");
    }
    return parts.join("\n");
  });
}

/**
 * Assert the review surface renders no source viewer.
 *
 * Structural, not textual: a `<pre>` or a `<code>` inside the tree or the
 * Review tab is a source block whatever it happens to contain, and a
 * `progressbar` is dashboard chrome whatever its value.
 */
export async function expectNoSourceViewerChrome(page: Page): Promise<void> {
  const offenders = await page.evaluate(() => {
    const found: string[] = [];
    for (const region of document.querySelectorAll('[role="tree"], [data-testid="inspector-review"]')) {
      for (const element of region.querySelectorAll("pre, code, table, progress, [role='progressbar'], [role='table'], [role='grid']")) {
        found.push(element.tagName.toLowerCase());
      }
    }
    return found;
  });
  expect(offenders, "source-viewer or dashboard elements on the review surface").toEqual([]);
}

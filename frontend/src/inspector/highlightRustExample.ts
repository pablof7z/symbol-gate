/**
 * Rust syntax highlighting for fenced code blocks in a symbol's documentation.
 *
 * That documentation is only ever populated by the rustdoc extractor, so Rust
 * is the only grammar this bundles — highlight.js's core plus a single
 * language module, not the full distribution.
 */

import hljs from "highlight.js/lib/core";
import rust from "highlight.js/lib/languages/rust";

hljs.registerLanguage("rust", rust);

/** rustdoc directives that annotate a fence without naming another language. */
const RUSTDOC_DIRECTIVES = new Set([
  "no_run",
  "ignore",
  "should_panic",
  "compile_fail",
  "edition2015",
  "edition2018",
  "edition2021",
  "edition2024",
  "standalone_crate",
]);

/**
 * Whether a fence info string marks Rust source, per rustdoc's own
 * convention: an empty fence, `rust`, and rustdoc's execution directives are
 * all Rust; any other bare word (`text`, `json`, `sh`, ...) names a different
 * language and opts out of Rust highlighting.
 */
export function isRustExample(infoString: string | undefined): boolean {
  const tokens = (infoString ?? "")
    .split(",")
    .map((token) => token.trim())
    .filter((token) => token.length > 0);
  return tokens.every((token) => token === "rust" || RUSTDOC_DIRECTIVES.has(token));
}

/**
 * Rust-highlighted markup for a fenced example's code, safe to assign to
 * `innerHTML`: highlight.js escapes the source text itself and only ever adds
 * `<span class="hljs-...">` wrappers around it.
 */
export function highlightRust(code: string): string {
  return hljs.highlight(code, { language: "rust", ignoreIllegals: true }).value;
}

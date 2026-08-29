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
 * Drop rustdoc's hidden lines from an example, the way rustdoc renders it.
 *
 * A doc example compiles as a whole program, so it carries lines that make it
 * build but are not the point — the `use` imports, a trailing
 * `# Ok::<(), E>(())` to satisfy `?`. rustdoc marks these with a leading `#` and
 * never shows them; a reader is meant to see the lines that demonstrate the
 * thing, not the scaffolding that compiles it. This applies the same rule:
 *
 * - a line that is `#` or begins `# ` is hidden and removed;
 * - `##` is rustdoc's escape for a literal leading `#` (a real attribute, say),
 *   so one `#` is dropped and the line kept;
 * - indentation before the `#` is honored, matching rustdoc.
 *
 * Only ever run over a Rust example, since a `#` opens a comment in other
 * languages rather than hiding a line.
 */
export function stripHiddenLines(code: string): string {
  return code
    .split("\n")
    .filter((line) => {
      const trimmed = line.trimStart();
      if (trimmed.startsWith("##")) return true;
      return !(trimmed === "#" || trimmed.startsWith("# "));
    })
    .map((line) => {
      const trimmed = line.trimStart();
      if (!trimmed.startsWith("##")) return line;
      const indent = line.slice(0, line.length - trimmed.length);
      return indent + trimmed.slice(1);
    })
    .join("\n");
}

/**
 * Rust-highlighted markup for a fenced example's code, safe to assign to
 * `innerHTML`: highlight.js escapes the source text itself and only ever adds
 * `<span class="hljs-...">` wrappers around it.
 */
export function highlightRust(code: string): string {
  return hljs.highlight(code, { language: "rust", ignoreIllegals: true }).value;
}

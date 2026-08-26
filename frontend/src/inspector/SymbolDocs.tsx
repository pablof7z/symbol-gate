/**
 * A symbol's source-owned documentation beyond its one-line summary.
 *
 * The tree row carries one line and nothing more — a paragraph there would bury
 * the names a reviewer is scanning, which is the whole point of the tree. This
 * is where the rest of what source says lives, for the selected symbol only.
 *
 * Two things it is not:
 *
 * - **Not generated.** Every word here was written in the repository and is
 *   signed with the surface. Nothing on this screen is inferred, summarized, or
 *   filled in by the application.
 * - **Not a source viewer.** An example is a fenced block the author wrote as
 *   documentation, not an excerpt lifted out of the implementation. The design
 *   forbids showing implementation source, and this does not: the reviewer is
 *   reading what the symbol claims about itself.
 *
 * An example often settles in seconds a question the summary leaves open —
 * whether a name means what it appears to mean — which is exactly the judgement
 * this application exists to support.
 */

import type { DocExample, DocLink } from "./deps";

/** Props for {@link SymbolDocs}. */
export interface SymbolDocsProps {
  /** Prose beyond the one-line summary, `null` when source supplies none. */
  extended: string | null;
  /** Fenced examples from the symbol's documentation, in source order. */
  examples: readonly DocExample[];
  /** Intra-doc links from the symbol's documentation. */
  links?: readonly DocLink[];
  /** Follow a resolved link. Omitted where navigation is unavailable. */
  onNavigateToSymbol?: (symbolKey: string) => void;
}

/**
 * Extended prose and worked examples for the selected symbol.
 *
 * Renders nothing at all when source supplied neither, rather than an empty
 * section: a heading over nothing is the explanatory chrome this product does
 * without.
 */
export function SymbolDocs({
  extended,
  examples,
  links = [],
  onNavigateToSymbol,
}: SymbolDocsProps) {
  const prose = extended?.trim() ?? "";

  // Only resolved links are offered. An external or unresolved one stays out:
  // a control that cannot go anywhere is worse than plain text, and the same
  // rule already governs type references.
  const resolved = links.filter(
    (link): link is DocLink & { target: { kind: "resolved"; symbol_key: string } } =>
      link.target.kind === "resolved",
  );

  if (prose.length === 0 && examples.length === 0 && resolved.length === 0) return null;

  return (
    <section className="flex flex-col gap-3" data-testid="symbol-docs">
      {prose.length > 0 ? (
        // Raw Markdown, unrendered and unstyled beyond whitespace. What source
        // wrote is what the signature covers, so this shows those characters
        // rather than an interpretation of them.
        <p
          className="whitespace-pre-wrap text-sg-summary leading-relaxed text-[hsl(var(--sg-secondary))]"
          data-testid="symbol-extended-documentation"
        >
          {prose}
        </p>
      ) : null}

      {examples.map((example, index) => (
        <figure
          key={`${index}-${example.code.slice(0, 32)}`}
          className="flex flex-col gap-1"
          data-testid="symbol-example"
          data-info-string={example.info_string ?? ""}
        >
          {/* The fence info string, when the author wrote one: `no_run` and
              `ignore` change what the example claims, so they are not noise. */}
          {example.info_string !== undefined && example.info_string.length > 0 ? (
            <figcaption className="text-sg-secondary text-[hsl(var(--sg-muted))]">
              {example.info_string}
            </figcaption>
          ) : null}
          <pre className="overflow-x-auto border border-border bg-muted/40 p-2 font-mono text-sg-summary leading-snug">
            <code>{example.code}</code>
          </pre>
        </figure>
      ))}

      {resolved.length > 0 && onNavigateToSymbol !== undefined ? (
        <ul className="flex flex-wrap gap-x-3 gap-y-1" data-testid="symbol-doc-links">
          {resolved.map((link) => (
            <li key={link.target.symbol_key}>
              <button
                type="button"
                aria-label={`Go to ${link.text}`}
                data-testid="doc-link"
                data-symbol-key={link.target.symbol_key}
                className="rounded-[var(--radius)] font-mono text-sg-summary text-[hsl(var(--sg-type))] underline decoration-dotted underline-offset-2 hover:decoration-solid"
                onClick={() => onNavigateToSymbol(link.target.symbol_key)}
              >
                {link.text}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

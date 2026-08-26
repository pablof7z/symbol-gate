import { cn } from "@/lib/utils";

import type { DiffOp, SymbolAncestor, SymbolKind } from "./deps";
import { kindLabel } from "./factFormat";

export interface SymbolHeaderProps {
  /** The symbol's short name. Never a qualified path. */
  name: string;
  kind: SymbolKind;
  /**
   * The complete one-line summary. The tree truncates it to a single visual
   * line; the inspector is where the reviewer reads all of it, so nothing here
   * clamps or ellipsises.
   */
  summary: string | null;
  /**
   * True when the core reports the required summary is missing. Shown plainly
   * as missing — never filled in, never used to hide the symbol.
   */
  summaryMissing?: boolean;
  /** `added` / `removed` / `changed` for a review item; `null` for context. */
  operation?: DiffOp | null;
  /**
   * Ancestor chain, nearest parent first. Pass this **only** when the tree does
   * not already show the ancestors — that is, for an out-of-projection symbol
   * reference. Repeating a path the hierarchy already draws is exactly the
   * duplication the panel exists to avoid.
   */
  ancestors?: SymbolAncestor[];
  /** Rendered in place of the plain label list when F-NOTES supplies an editor. */
  labelsSlot?: React.ReactNode;
  labels: string[];
  className?: string;
}

/**
 * Name, subtle kind, complete summary, labels.
 *
 * The name is the dominant content; kind and operation sit beside it in
 * secondary weight. There is no heading above the summary: the design forbids
 * `What is this?` and every other explanatory caption, so the summary is simply
 * the next line of prose.
 */
export function SymbolHeader({
  name,
  kind,
  summary,
  summaryMissing = false,
  operation = null,
  ancestors,
  labels,
  labelsSlot,
  className,
}: SymbolHeaderProps) {
  const showAncestors = ancestors !== undefined && ancestors.length > 0;

  return (
    <header className={cn("space-y-1.5", className)} data-testid="symbol-header">
      {showAncestors ? (
        <p
          className="truncate font-mono text-[0.6875rem] text-[hsl(var(--sg-muted))]"
          data-testid="symbol-ancestors"
        >
          {[...ancestors].reverse().map((ancestor, index) => (
            <span key={ancestor.key}>
              {index > 0 ? (
                <span aria-hidden="true" className="px-1">
                  ›
                </span>
              ) : null}
              {ancestor.name}
            </span>
          ))}
        </p>
      ) : null}

      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <h2
          className="font-mono text-[0.9375rem] font-medium leading-tight text-[hsl(var(--sg-name))]"
          data-testid="symbol-name"
        >
          {name}
        </h2>
        <p className="text-[0.6875rem] text-[hsl(var(--sg-secondary))]">
          <span data-testid="symbol-kind">{kindLabel(kind)}</span>
          {operation !== null ? (
            <>
              <span aria-hidden="true" className="px-1">
                ·
              </span>
              <span data-testid="symbol-operation">{operation}</span>
            </>
          ) : null}
        </p>
      </div>

      {summary !== null && summary.length > 0 ? (
        <p
          className="text-[0.8125rem] leading-snug text-[hsl(var(--sg-secondary))]"
          data-testid="symbol-summary"
        >
          {summary}
        </p>
      ) : summaryMissing ? (
        <p
          className="text-[0.8125rem] italic leading-snug text-[hsl(var(--sg-muted))]"
          data-testid="symbol-summary-missing"
        >
          summary missing
        </p>
      ) : null}

      {labelsSlot !== undefined ? (
        <div data-testid="labels-slot">{labelsSlot}</div>
      ) : labels.length > 0 ? (
        <ul
          className="flex flex-wrap gap-1.5 text-[0.6875rem] text-[hsl(var(--sg-muted))]"
          data-testid="symbol-labels"
        >
          {labels.map((label) => (
            <li key={label} className="font-mono">
              {label}
            </li>
          ))}
        </ul>
      ) : null}
    </header>
  );
}

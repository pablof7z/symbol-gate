import { cn } from "@/lib/utils";

import type { SymbolKind } from "./deps";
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
   * The declaration this symbol is part of, for a member. Pass it **only** when
   * the tree does not already show the owner — a member has no row of its own,
   * so its name alone does not say where it lives. Repeating a path the
   * hierarchy already draws is exactly the duplication the panel exists to
   * avoid.
   */
  owner?: string;
  labels: string[];
  className?: string;
}

/**
 * Name, subtle kind, complete summary, labels.
 *
 * The name is the dominant content; the kind sits beside it in secondary
 * weight. There is no heading above the summary: the design forbids `What is
 * this?` and every other explanatory caption, so the summary is simply the next
 * line of prose.
 */
export function SymbolHeader({
  name,
  kind,
  summary,
  owner,
  labels,
  className,
}: SymbolHeaderProps) {
  return (
    <header className={cn("space-y-1.5", className)} data-testid="symbol-header">
      {owner !== undefined ? (
        <p
          className="truncate font-mono text-[0.6875rem] text-[hsl(var(--sg-muted))]"
          data-testid="symbol-owner"
        >
          {owner}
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
        </p>
      </div>

      {summary !== null && summary.length > 0 ? (
        <p
          className="text-[0.8125rem] leading-snug text-[hsl(var(--sg-secondary))]"
          data-testid="symbol-summary"
        >
          {summary}
        </p>
      ) : null}

      {labels.length > 0 ? (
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

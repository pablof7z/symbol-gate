/**
 * The shared fact layout, and the one way a value carrying type names is
 * rendered.
 *
 * A resolved type name becomes a real control; everything else stays plain
 * text, because a link with no destination is a lie about what is clickable.
 */

import { cn } from "@/lib/utils";

import type { TypeResolver } from "./factFormat";
import { ABSENT_VALUE_TEXT, resolveNothing, toFactSpans } from "./factFormat";

export interface TypeNavigation {
  /** Resolves a type name inside a value to the symbol key it names. */
  resolveType?: TypeResolver;
  /**
   * Opens the named symbol. A resolved type name renders as a real focusable
   * control only when this is supplied; without a destination a link would be
   * a lie, so the name stays plain text.
   */
  onNavigateToSymbol?: (symbolKey: string) => void;
}

/**
 * A value with the type names inside it made navigable where they resolve.
 * `null` — the fact is absent — reads as words, never as the literal string
 * "null".
 */
export function FactValue({
  value,
  resolveType = resolveNothing,
  onNavigateToSymbol,
  className,
}: TypeNavigation & { value: string | null; className?: string }) {
  if (value === null) {
    return (
      <span
        className={cn("italic text-[hsl(var(--sg-muted))]", className)}
        data-testid="fact-absent"
      >
        {ABSENT_VALUE_TEXT}
      </span>
    );
  }

  const spans = toFactSpans(value, resolveType);

  return (
    <span className={cn("font-mono", className)}>
      {spans.map((span, index) =>
        span.kind === "link" && onNavigateToSymbol !== undefined ? (
          <button
            // Spans come from one deterministic pass over one string, so the
            // index is stable for as long as the string is.
            key={`${index}-${span.text}`}
            type="button"
            aria-label={`Go to ${span.text}`}
            data-testid="type-link"
            data-symbol-key={span.symbolKey}
            className="rounded-[var(--radius)] text-[hsl(var(--sg-type))] underline decoration-dotted underline-offset-2 hover:decoration-solid"
            onClick={() => onNavigateToSymbol(span.symbolKey)}
          >
            {span.text}
          </button>
        ) : (
          <span key={`${index}-${span.text}`}>{span.text}</span>
        ),
      )}
    </span>
  );
}

export interface FactListProps {
  children: React.ReactNode;
  className?: string;
  testId?: string;
}

/** The shared two-column fact layout: short label, then value. */
export function FactList({ children, className, testId }: FactListProps) {
  return (
    <dl
      className={cn("grid grid-cols-[minmax(0,7.5rem)_minmax(0,1fr)] gap-x-3 gap-y-1", className)}
      data-testid={testId}
    >
      {children}
    </dl>
  );
}

export function FactRow({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <>
      <dt className="truncate text-[0.6875rem] leading-[1.125rem] text-[hsl(var(--sg-muted))]">
        {label}
      </dt>
      <dd className="min-w-0 break-words text-[0.75rem] leading-[1.125rem] text-[hsl(var(--sg-name))]">
        {children}
      </dd>
    </>
  );
}

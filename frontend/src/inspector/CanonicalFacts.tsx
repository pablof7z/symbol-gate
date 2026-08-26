import { cn } from "@/lib/utils";

import type { CanonicalChange } from "./deps";
import type { TypeResolver } from "./factFormat";
import { ABSENT_VALUE_TEXT, fieldLabel, resolveNothing, toFactSpans } from "./factFormat";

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
 * One side of a change, with the type names inside it made navigable where they
 * resolve. `null` — the field was absent on that side — reads as words, never
 * as the literal string "null".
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

export interface CanonicalFactsProps extends TypeNavigation {
  /**
   * The item's `changes` array, rendered one row per entry and nothing else.
   * The server has already decided which canonical fields differ; this
   * component adds no field, hides no field, and reorders nothing.
   */
  changes: CanonicalChange[];
  className?: string;
}

/**
 * Before/after for exactly the canonical fields that changed.
 *
 * Returns `null` for an empty `changes` array. That is the whole of the
 * added/removed case: the wire contract makes `changes` empty by construction
 * for those operations, and their tree row already carries the useful shape, so
 * an empty facts table would be the "redundant details block" the design
 * forbids rather than a neutral absence.
 */
export function CanonicalFacts({
  changes,
  resolveType,
  onNavigateToSymbol,
  className,
}: CanonicalFactsProps) {
  if (changes.length === 0) return null;

  return (
    <section className={className} aria-label="Canonical changes">
      <FactList testId="canonical-changes">
        {changes.map((change) => (
          <FactRow key={change.field} label={fieldLabel(change.field)}>
            <span data-testid="canonical-change" data-field={change.field}>
              <FactValue
                value={change.before}
                {...(resolveType !== undefined ? { resolveType } : {})}
                {...(onNavigateToSymbol !== undefined ? { onNavigateToSymbol } : {})}
              />
              <span aria-hidden="true" className="px-1.5 text-[hsl(var(--sg-muted))]">
                →
              </span>
              <span className="sr-only"> becomes </span>
              <FactValue
                value={change.after}
                {...(resolveType !== undefined ? { resolveType } : {})}
                {...(onNavigateToSymbol !== undefined ? { onNavigateToSymbol } : {})}
              />
            </span>
          </FactRow>
        ))}
      </FactList>
    </section>
  );
}

/**
 * The tree's row visibility filter: a trigger button and a popover with a
 * checkbox per declaration kind actually present in the session, plus a
 * "Hide signed" checkbox for rows a stored signature already covers.
 *
 * This is presentation only. It narrows which rows `SymbolTree` renders; it
 * never touches a declaration, a selection, or a stored signature, and it
 * cannot turn a kind into a synthetic grouping node — `SymbolTree` still
 * renders exactly the real rows the server sent, just fewer of them.
 *
 * There is no checkbox primitive in this codebase's shadcn set, so the list
 * is plain `<input type="checkbox">` elements under native `<label>`s,
 * styled with Tailwind utilities and the `--sg-*` tokens rather than a new
 * dependency.
 *
 * The popover's height is bounded by Radix's own
 * `--radix-popover-content-available-height` — the space actually left in the
 * viewport at the side Radix chose to open on — rather than a fixed number:
 * up to 26 kinds do not fit in a short fixed box, and a fixed box tall enough
 * for all of them would clip on a short viewport instead.
 */

import { ListFilter } from "lucide-react";

import type { SymbolKind } from "@/api/types";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { cn } from "@/lib/utils";

import { kindWords } from "./rowFormat";

export interface KindFilterProps {
  /** Kinds to offer as checkboxes, e.g. from `kindsPresent(nodes)`. */
  kinds: readonly SymbolKind[];
  /** `null` means no filter: every kind is shown. */
  value: ReadonlySet<SymbolKind> | null;
  /** Called with the next filter value, `null` to clear it. */
  onChange: (next: ReadonlySet<SymbolKind> | null) => void;
  /**
   * Whether rows a stored signature already covers are hidden. Defaults to
   * `false`. Omitting {@link onHideSignedChange} leaves the whole "Signed"
   * section out of the popover rather than rendering a control nothing drives.
   */
  hideSigned?: boolean;
  /** Called with the next hide-signed value. */
  onHideSignedChange?: (next: boolean) => void;
  className?: string;
}

/** The trigger's accessible name, with or without an active filter. */
function triggerLabel(active: boolean): string {
  return active ? "Filter by kind, filter active" : "Filter by kind";
}

/** The `+`-style trigger and its popover of kind checkboxes. */
export function KindFilter({
  kinds,
  value,
  onChange,
  hideSigned = false,
  onHideSignedChange,
  className,
}: KindFilterProps) {
  if (kinds.length === 0) return null;

  const isChecked = (kind: SymbolKind) => value === null || value.has(kind);
  // Active when at least one present kind is actually excluded — an explicit
  // selection that happens to cover every kind reads the same as no filter,
  // the reviewer sees every row either way — or when signed rows are hidden.
  const isActive = (value !== null && kinds.some((kind) => !value.has(kind))) || hideSigned;

  const toggle = (kind: SymbolKind) => {
    const next = new Set(value ?? kinds);
    if (next.has(kind)) next.delete(kind);
    else next.add(kind);
    onChange(next);
  };

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="icon"
          className={cn("relative", className)}
          aria-label={triggerLabel(isActive)}
          title="Show or hide tree rows by declaration kind"
        >
          <ListFilter aria-hidden="true" />
          {/* Decorative: the accessible name above already says "filter
              active". A count here would be exactly the persistent-counter
              chrome the review surface forbids. */}
          {isActive ? (
            <span
              aria-hidden="true"
              className="absolute right-1 top-1 h-1.5 w-1.5 rounded-full bg-primary"
            />
          ) : null}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        aria-label="Filter by kind"
        className="flex w-64 flex-col overflow-y-auto p-2"
        style={{ maxHeight: "var(--radix-popover-content-available-height)" }}
      >
        <div className="flex items-center justify-between gap-2 border-b border-border pb-2">
          <span className="text-sg-secondary">Kind</span>
          <span className="flex gap-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-6 px-2 text-xs"
              onClick={() => {
                onChange(null);
              }}
            >
              All
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-6 px-2 text-xs"
              onClick={() => {
                onChange(new Set());
              }}
            >
              None
            </Button>
          </span>
        </div>
        <div role="group" aria-label="Symbol kinds" className="flex flex-col gap-0.5 pt-2">
          {kinds.map((kind) => (
            <label
              key={kind}
              className="flex cursor-pointer items-center gap-2 rounded-sm px-1 py-1 text-sg-ui hover:bg-muted"
            >
              <input
                type="checkbox"
                checked={isChecked(kind)}
                onChange={() => {
                  toggle(kind);
                }}
                className="h-3.5 w-3.5 accent-primary"
              />
              {kindWords(kind)}
            </label>
          ))}
        </div>
        {onHideSignedChange ? (
          <div className="mt-2 flex flex-col gap-0.5 border-t border-border pt-2">
            <span className="px-1 text-sg-secondary">Status</span>
            <label className="flex cursor-pointer items-center gap-2 rounded-sm px-1 py-1 text-sg-ui hover:bg-muted">
              <input
                type="checkbox"
                checked={hideSigned}
                onChange={() => {
                  onHideSignedChange(!hideSigned);
                }}
                className="h-3.5 w-3.5 accent-primary"
              />
              Hide signed
            </label>
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  );
}

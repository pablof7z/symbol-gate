/**
 * Labels, rendered inline on a real symbol.
 *
 * A label is one sorted field of one existing symbol. It is never a parent,
 * never a section, never a grouping node, and this component is where that
 * invariant is easiest to break by accident — so it is enforced structurally:
 *
 * - no `<ul>`, no `role="list"`, no `role="group"`, no `role="treeitem"`. Inside
 *   a tree row, a list is not a stylistic choice; assistive technology reads it
 *   as the row's children, which is invented hierarchy in the one place that
 *   matters most.
 * - the labels are plain inline text nodes preceded by a visually hidden word
 *   naming them, so a screen reader hears "labels: public-api" as part of the
 *   row it belongs to rather than as a structure of its own.
 * - it is quieter than the symbol name by construction (`text-sg-secondary`),
 *   because a row of decorative badges is chrome, and chrome is not the product.
 */

import { cn } from "@/lib/utils";

/** Props for {@link LabelList}. */
export interface LabelListProps {
  /** The labels attached to this exact symbol. */
  labels: readonly string[];
  /** Extra classes for the inline container. */
  className?: string;
  /** The visually hidden word introducing the labels. */
  srPrefix?: string;
}

/** Inline label display for a tree row or the inspector. */
export function LabelList({
  labels,
  className,
  srPrefix = "labels",
}: LabelListProps): React.JSX.Element | null {
  if (labels.length === 0) return null;

  return (
    <span className={cn("inline-flex flex-wrap items-baseline gap-x-2", className)}>
      <span className="sr-only">{srPrefix}: </span>
      {labels.map((label) => (
        <span
          key={label}
          data-sg-label={label}
          className="text-sg-secondary text-sg-secondary font-sans"
        >
          {label}
        </span>
      ))}
    </span>
  );
}

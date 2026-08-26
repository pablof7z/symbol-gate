/**
 * A resolved type reference, as a real control.
 *
 * Only `target.kind === "resolved"` reaches this component; `external` and
 * `unresolved` references stay plain text, because presenting them as
 * activatable would promise navigation the repository cannot perform.
 */

import { memo } from "react";

export interface TypeLinkProps {
  /** The type text exactly as it appears in the declaration shape. */
  text: string;
  /** Canonical key of the symbol this occurrence resolves to. */
  symbolKey: string;
  /**
   * Whether this link takes part in the tab sequence.
   *
   * True only inside the row that currently holds tree focus. The tree uses a
   * roving tabindex, so every other row's links must stay out of the tab order
   * or Tab would walk the whole surface one type at a time.
   */
  tabbable: boolean;
  /** Called with the resolved key when the reviewer activates the link. */
  onNavigate: (symbolKey: string) => void;
  /** Called on Escape so the tree can take focus back to the row. */
  onEscape?: (() => void) | undefined;
}

function TypeLinkImpl({
  text,
  symbolKey,
  tabbable,
  onNavigate,
  onEscape,
}: TypeLinkProps) {
  return (
    <button
      type="button"
      // The visible text is the type; the accessible name says what activating
      // it does, which is not otherwise derivable from a bare type name.
      aria-label={`Go to type ${text}`}
      data-type-link={symbolKey}
      tabIndex={tabbable ? 0 : -1}
      className="rounded-sm text-sg-type underline decoration-dotted underline-offset-2 hover:decoration-solid"
      onClick={(event) => {
        // The row is a treeitem; a click that navigates must not also read as a
        // plain row selection.
        event.stopPropagation();
        onNavigate(symbolKey);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          event.stopPropagation();
          onNavigate(symbolKey);
          return;
        }
        if (event.key === "Escape") {
          event.stopPropagation();
          onEscape?.();
          return;
        }
        // Focus is inside an embedded control: arrow keys belong to it, not to
        // tree navigation, or the reviewer would be moved off the row mid-word.
        if (event.key.startsWith("Arrow") || event.key === "Home" || event.key === "End") {
          event.stopPropagation();
        }
      }}
    >
      {text}
    </button>
  );
}

export const TypeLink = memo(TypeLinkImpl);

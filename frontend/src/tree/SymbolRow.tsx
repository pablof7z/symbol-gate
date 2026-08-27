/**
 * One tree row.
 *
 * Renders the row anatomy in its fixed order: disclosure, selection marker,
 * name, compact declaration shape, labels, summary, then — right-aligned — the
 * declaration kind, the hidden-work glyph, the question marker, and the
 * signature marker. Names and types are the dominant content; everything else
 * is quieter, by token rather than by ad-hoc styling.
 *
 * # Two different meanings of "selected"
 *
 * `cursor` is where the reviewer is: the row the inspector is showing, one at a
 * time, announced as `aria-selected`. `selected` is membership of the set of
 * declarations the reviewer intends to sign next — the session store's
 * `selected` — which is many rows at once and survives moving the cursor
 * elsewhere. Only the second one leads to a signature.
 *
 * # The signature marker is not an approval marker
 *
 * `content.signed` says a stored event covers this exact declaration text. It
 * does not say a trusted key signed it, because nothing in the browser checked
 * that: `symbol-gate verify` does, against the repository's trusted keys. The
 * glyph's accessible word is "signature stored" for that reason, and no string
 * on this row may say "approved".
 *
 * The name's colour is keyed to `node.shape.form` ({@link shapeFormColorClass}
 * in `rowFormat.ts`), one hue per declaration-role bucket, so a type reads a
 * different colour than a callable or a data member. This is decorative
 * context, not state: it must stay visually distinct from — and is unrelated
 * to — the row-state colours the same row carries, which stay the only colours
 * that are ever load-bearing on their own (see "state roles — colour is
 * redundant, the glyph is required" in `frontend/README.md`).
 *
 * A note on class names: `text-sg-name`, `text-sg-type`, `text-sg-secondary`
 * and every `text-sg-form-*` bucket class are each both a `fontSize` key and a
 * `colors.sg` key in `tailwind.config.ts`, so one class carries the whole
 * role. Where a size class and a colour class must be combined they are
 * written as a plain string literal rather than through `cn`, because
 * `tailwind-merge` cannot tell a custom text size from a custom text colour
 * and would drop one of them.
 *
 * A plain click anywhere on the row selects it and, when the row is
 * expandable, also toggles its immediate children by one level (`onToggle`) —
 * the same one-level action the disclosure triangle's own plain click
 * performs. The disclosure triangle additionally expands the row's entire
 * collapsed subtree at once (`onExpandAll`) on an Alt/Option-click, matching
 * the VS Code/Finder convention that a modified click on a disclosure control
 * expands everything beneath it; the tree's `onKeyDown` binds the same
 * recursive action to `*` for a focused row. The triangle's own click stops
 * propagation so it stays toggle-only without also selecting — the one click
 * target on the row that doesn't select.
 */

import type { CSSProperties } from "react";
import { memo, useMemo } from "react";

import { cn } from "@/lib/utils";

import {
  CONVERSATION_GLYPH,
  HIDDEN_WORK_GLYPH,
  SELECTED_GLYPH,
  SIGNED_GLYPH,
  formatRow,
  rowAccessibleName,
  shapeFormColorClass,
} from "./rowFormat";
import type { ShapeSlot } from "./rowFormat";
import type { TreeRow } from "./rowModel";
import { TypeLink } from "./TypeLink";

/** Left padding of the first level, in pixels. */
const GUTTER = 6;
/** One level of hierarchy indentation; matches the `sg-indent` token. */
const INDENT = 14;

export interface SymbolRowProps {
  row: TreeRow;
  /** Position among the visible rows; the tree's focus target. */
  index: number;
  /** DOM id, stable per visible position. */
  rowId: string;
  /** Whether the reviewer's cursor is on this row. */
  cursor: boolean;
  /** Whether this declaration is in the set the reviewer intends to sign. */
  selected: boolean;
  /** Whether this row holds the tree's single tab stop. */
  tabbable: boolean;
  /** Collapsed, with unsigned declarations still inside the branch. */
  hiddenWork: boolean;
  rowHeight: number;
  onCursor: (index: number) => void;
  /** Add or remove this declaration from the set to sign. */
  onToggleSelected: (key: string) => void;
  onToggle: (key: string) => void;
  /** Expand this row and every collapsed descendant beneath it, at once. */
  onExpandAll: (key: string) => void;
  onNavigateToType: (symbolKey: string) => void;
  onEscapeFromLink: (index: number) => void;
}

type SlotContext = Pick<
  SymbolRowProps,
  "tabbable" | "index" | "onNavigateToType" | "onEscapeFromLink"
>;

function slotSegments(slot: ShapeSlot, slotAt: number, ctx: SlotContext) {
  return (
    <span key={slotAt} className="flex-none whitespace-pre text-sg-type">
      {slot.separator}
      {slot.segments.map((segment, at) =>
        segment.symbolKey === null ? (
          <span key={at}>{segment.text}</span>
        ) : (
          <TypeLink
            key={at}
            text={segment.text}
            symbolKey={segment.symbolKey}
            tabbable={ctx.tabbable}
            onNavigate={ctx.onNavigateToType}
            onEscape={() => ctx.onEscapeFromLink(ctx.index)}
          />
        ),
      )}
    </span>
  );
}

function SymbolRowImpl(props: SymbolRowProps) {
  const {
    row,
    index,
    rowId,
    cursor,
    selected,
    tabbable,
    hiddenWork,
    rowHeight,
    onCursor,
    onToggleSelected,
    onToggle,
    onExpandAll,
  } = props;
  const { node } = row;

  // Formatting lives inside the memoized row so selecting one declaration
  // reformats exactly one row, not the whole projection.
  const content = useMemo(() => formatRow(node, selected), [node, selected]);

  const style: CSSProperties = {
    height: rowHeight,
    paddingInlineStart: GUTTER + (row.level - 1) * INDENT,
  };

  return (
    <div
      role="treeitem"
      id={rowId}
      data-index={index}
      data-key={node.key}
      aria-level={row.level}
      aria-posinset={row.posInSet}
      aria-setsize={row.setSize}
      aria-selected={cursor}
      aria-expanded={row.expandable ? row.expanded : undefined}
      aria-label={rowAccessibleName(content, { hiddenWork })}
      tabIndex={tabbable ? 0 : -1}
      style={style}
      className={cn(
        "flex w-full items-center gap-1.5 overflow-hidden pr-2 outline-none",
        cursor ? "bg-accent" : "hover:bg-muted",
      )}
      onClick={() => {
        onCursor(index);
        if (row.expandable) onToggle(node.key);
      }}
    >
      {/* Disclosure. Decorative: expansion is announced through aria-expanded
          and driven from the keyboard by ArrowLeft/ArrowRight on the row
          itself, so a focusable control here would only lengthen the tab
          sequence without adding a capability. A plain click toggles one
          level; Alt/Option-click expands the whole subtree at once (the
          keyboard equivalent is `*` on the tree itself). */}
      {row.expandable ? (
        <span
          aria-hidden="true"
          data-disclosure={node.key}
          className="w-3 flex-none cursor-pointer text-center font-mono text-sg-secondary"
          onClick={(event) => {
            event.stopPropagation();
            if (event.altKey) onExpandAll(node.key);
            else onToggle(node.key);
          }}
        >
          {row.expanded ? "▾" : "▸"}
        </span>
      ) : (
        <span aria-hidden="true" className="w-3 flex-none" />
      )}

      {/* Selection marker. The one control on the row that leads to a
          signature, so it is a real checkbox rather than a click on the row:
          adding a declaration to the set you are about to sign must be
          deliberate and separately reachable from the keyboard. Rows the policy
          does not make separately approvable have nothing to sign and get an
          inert spacer instead. It stops propagation so choosing a declaration
          never also expands the branch. */}
      {content.reviewable ? (
        <span
          role="checkbox"
          aria-checked={content.selected}
          aria-label={`select ${content.name} for signing`}
          tabIndex={-1}
          data-select={node.key}
          className={cn(
            "sg-marker cursor-pointer",
            content.selected ? "text-sg-selected" : "text-sg-muted",
          )}
          onClick={(event) => {
            event.stopPropagation();
            onToggleSelected(node.key);
          }}
        >
          {content.selected ? SELECTED_GLYPH : "·"}
        </span>
      ) : (
        <span aria-hidden="true" className="sg-marker" />
      )}

      {/* Name. No click handler of its own: the row's own onClick already
          selects and (when expandable) toggles one level, and this is the
          row's dominant content, not a separate target. */}
      <span className={`flex-none whitespace-pre ${shapeFormColorClass(node.shape.form)}`}>
        {content.name}
      </span>

      {content.slots.map((slot, at) => slotSegments(slot, at, props))}

      {/* The declaring type, present only when no ancestor row carries it —
          a trait implemented for a type this repository does not own. Without
          it every impl of one trait renders as the same row. */}
      {content.owner !== null ? (
        <span className="flex-none whitespace-pre text-sg-secondary">
          {"on "}
          <span className="text-sg-type">{content.owner}</span>
        </span>
      ) : null}

      {content.labels.map((label) => (
        <span key={label} className="flex-none whitespace-pre text-sg-secondary">
          {label}
        </span>
      ))}

      {content.summary !== null ? (
        <span className="min-w-0 truncate text-sg-summary text-muted-foreground">
          {content.summary}
        </span>
      ) : null}

      <span className="ml-auto flex flex-none items-center gap-1.5">
        {content.kindLabel ? (
          <span className="flex-none text-sg-secondary">{content.kindLabel}</span>
        ) : null}
        {hiddenWork ? (
          <span aria-hidden="true" className="sg-marker text-sg-muted">
            {HIDDEN_WORK_GLYPH}
          </span>
        ) : null}
        {/* The question channel: `?` while the reviewer is waiting, `!` once
            an answer is on disk. */}
        <span aria-hidden="true" className={cn("sg-marker", content.conversation && "text-sg-asked")}>
          {content.conversation ? CONVERSATION_GLYPH[content.conversation] : ""}
        </span>
        {/* Stored evidence, never authorization. See the note atop this file. */}
        <span aria-hidden="true" className={cn("sg-marker", content.signed && "text-sg-signed")}>
          {content.signed ? SIGNED_GLYPH : ""}
        </span>
      </span>
    </div>
  );
}

/**
 * Memoized so selecting one declaration repaints one row.
 *
 * The tree passes stable callbacks, and the row recomputes its content only
 * when its own node or its own selection state changes.
 */
export const SymbolRow = memo(SymbolRowImpl);

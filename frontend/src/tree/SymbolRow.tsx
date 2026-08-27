/**
 * One tree row.
 *
 * Renders the row anatomy in its fixed order: disclosure, change marker, name,
 * compact declaration shape, labels, summary, then — right-aligned — the
 * declaration kind, the hidden-work glyph, and the decision marker. Names and
 * types are the dominant content; everything else is quieter, by token rather
 * than by ad-hoc styling.
 *
 * The name's colour is keyed to `node.shape.form` ({@link shapeFormColorClass}
 * in `rowFormat.ts`), one hue per declaration-role bucket, so a type reads a
 * different colour than a callable or a data member. This is decorative
 * context, not state: it must stay visually distinct from — and is unrelated
 * to — the change-type/decision-state colours the same row carries, which stay
 * the only colours that are ever load-bearing on their own (see "state roles —
 * colour is redundant, the glyph is required" in `frontend/README.md`).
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
  CHANGE_GLYPH,
  DECISION_GLYPH,
  HIDDEN_WORK_GLYPH,
  formatRow,
  rowAccessibleName,
  shapeFormColorClass,
} from "./rowFormat";
import type { ShapeSlot } from "./rowFormat";
import type { TreeRow } from "./rowModel";
import { TypeLink } from "./TypeLink";
import type { ReviewItemView } from "./types";

/** Left padding of the first level, in pixels. */
const GUTTER = 6;
/** One level of hierarchy indentation; matches the `sg-indent` token. */
const INDENT = 14;

export interface SymbolRowProps {
  row: TreeRow;
  /** The review item this row decides, undefined for unchanged context. */
  item: ReviewItemView | undefined;
  /** Position among the visible rows; the tree's focus target. */
  index: number;
  /** DOM id, stable per visible position. */
  rowId: string;
  selected: boolean;
  /** Whether this row holds the tree's single tab stop. */
  tabbable: boolean;
  /** Collapsed, with unresolved review work still inside the branch. */
  hiddenWork: boolean;
  rowHeight: number;
  onSelect: (index: number) => void;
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
    item,
    index,
    rowId,
    selected,
    tabbable,
    hiddenWork,
    rowHeight,
    onSelect,
    onToggle,
    onExpandAll,
  } = props;
  const { node } = row;

  // Formatting lives inside the memoized row so approving one item reformats
  // exactly one row, not the whole projection.
  const content = useMemo(() => formatRow(node, item), [node, item]);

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
      aria-selected={selected}
      aria-expanded={row.expandable ? row.expanded : undefined}
      aria-label={rowAccessibleName(content, { hiddenWork })}
      tabIndex={tabbable ? 0 : -1}
      style={style}
      className={cn(
        "flex w-full items-center gap-1.5 overflow-hidden pr-2 outline-none",
        selected ? "bg-accent" : "hover:bg-muted",
      )}
      onClick={() => {
        onSelect(index);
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

      {/* Change marker. Absent for unchanged context, by contract. The glyph is
          the state; colour only repeats it. */}
      <span
        aria-hidden="true"
        className={cn(
          "sg-marker",
          content.changeType === "added" && "text-sg-added",
          content.changeType === "removed" && "text-sg-removed",
          content.changeType === "changed" && "text-sg-changed",
        )}
      >
        {content.changeType ? CHANGE_GLYPH[content.changeType] : ""}
      </span>

      {/* Name. No click handler of its own: the row's own onClick already
          selects and (when expandable) toggles one level, and this is the
          row's dominant content, not a separate target. */}
      <span
        className={
          node.presence === "removed"
            ? `flex-none whitespace-pre ${shapeFormColorClass(node.shape.form)} line-through decoration-1`
            : `flex-none whitespace-pre ${shapeFormColorClass(node.shape.form)}`
        }
      >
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

      {content.summaryMissing ? (
        <span className="flex-none italic text-sg-secondary">summary missing</span>
      ) : content.summary !== null ? (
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
        <span
          aria-hidden="true"
          className={cn(
            "sg-marker",
            content.decision === "approved" && "text-sg-approved",
            content.decision === "feedback_requested" && "text-sg-feedback",
          )}
        >
          {content.decision ? DECISION_GLYPH[content.decision] : ""}
        </span>
      </span>
    </div>
  );
}

/**
 * Memoized so approving one item repaints one row.
 *
 * The tree passes stable callbacks and a per-row `content` object that changes
 * only when that row's node or review item changes.
 */
export const SymbolRow = memo(SymbolRowImpl);

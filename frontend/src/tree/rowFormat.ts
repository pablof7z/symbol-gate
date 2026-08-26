/**
 * Pure row-content formatting.
 *
 * Everything a row displays is derived here, with no React and no DOM, so the
 * product invariants — no source declarations, no invented text, names and
 * types dominant — are unit-testable independently of rendering.
 */

import type {
  Decision,
  DiffOp,
  ReviewItemView,
  SymbolKind,
  TreeNode,
  TypeRefRole,
  TypeReference,
} from "./types";

/**
 * Kinds whose one-line summary belongs directly in the row.
 *
 * These are the symbols a reviewer uses to orient: the surrounding vocabulary a
 * name is being judged against. Members and parameters show a summary only when
 * they have one, because their visible ancestor chain already carries context.
 */
export const CONTEXT_BEARING_KINDS: ReadonlySet<SymbolKind> = new Set<SymbolKind>([
  "repository",
  "package",
  "module",
  "namespace",
  "struct",
  "class",
  "enum",
  "union",
  "interface",
  "trait",
  "type_alias",
]);

const CALLABLE_KINDS: ReadonlySet<SymbolKind> = new Set<SymbolKind>([
  "function",
  "method",
  "constructor",
]);

/** Kinds rendered as `name: Type`. */
const TYPED_MEMBER_KINDS: ReadonlySet<SymbolKind> = new Set<SymbolKind>([
  "field",
  "property",
  "constant",
  "static",
  "parameter",
  "type_alias",
]);

/** One run of shape text, optionally pointing at a repository-owned symbol. */
export interface ShapeSegment {
  /** The literal text to render. */
  text: string;
  /** Non-null exactly when this run is a resolved, navigable type reference. */
  symbolKey: string | null;
}

/** One piece of compact declaration shape, such as `: RelayUrl` or `-> Publish`. */
export interface ShapeSlot {
  /** Punctuation rendered before the segments, e.g. `": "` or `" -> "`. */
  separator: string;
  /** The shape text, split so resolved types can become real controls. */
  segments: ShapeSegment[];
}

/** Everything one row displays, already decided. */
export interface RowContent {
  /** `added`, `removed`, `changed`, or null for unchanged context. */
  changeType: DiffOp | null;
  /** The dominant content. */
  name: string;
  /** Compact declaration shape, in render order. */
  slots: ShapeSlot[];
  /** Subtle declaration kind, null when the shape already says it. */
  kindLabel: string | null;
  /** Signed labels; annotations on a real symbol, never hierarchy. */
  labels: string[];
  /** One-line summary when it belongs in the row. */
  summary: string | null;
  /** True when the core says a required summary is missing. */
  summaryMissing: boolean;
  /** `approved` / `feedback_requested`; null for pending and for context. */
  decision: Exclude<Decision, "pending"> | null;
}

/**
 * Collapse a canonical shape string to exactly one line.
 *
 * The core already normalizes shape text to one line; this is a second gate, so
 * a shape that somehow arrived with a newline becomes a long row rather than a
 * multi-line block that would read as copied source.
 *
 * The text is otherwise rendered verbatim. Rewriting a record variant payload
 * or a TypeScript branded type to drop its braces would show the reviewer a
 * declaration the source does not have, and the product's rule is that no
 * *source block* appears — not that a canonical one-line shape may not contain
 * the same punctuation the language uses.
 */
export function sanitizeShapeText(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

const IDENTIFIER_CHAR = /[\p{L}\p{N}_$]/u;

function isWholeToken(text: string, start: number, end: number): boolean {
  const before = start > 0 ? text[start - 1] : undefined;
  const after = end < text.length ? text[end] : undefined;
  if (before !== undefined && IDENTIFIER_CHAR.test(before)) return false;
  if (after !== undefined && IDENTIFIER_CHAR.test(after)) return false;
  return true;
}

/**
 * Split shape text so every resolved type occurrence becomes its own segment.
 *
 * Matching is literal (never a constructed regex) so a symbol name containing
 * regex punctuation cannot change the meaning of the scan, and whole-token so
 * `Read` never matches inside `ReadSource`. Longer references are placed first
 * so `Vec<RelayUrl>` wins over `RelayUrl` when the core resolved both.
 */
export function segmentizeType(
  text: string,
  references: readonly TypeReference[],
): ShapeSegment[] {
  const resolved = references.filter(
    (r) => r.target.kind === "resolved" && r.text.length > 0,
  );
  if (text.length === 0 || resolved.length === 0) {
    return text.length === 0 ? [] : [{ text, symbolKey: null }];
  }

  const ordered = [...resolved].sort(
    (a, b) => b.text.length - a.text.length || (a.text < b.text ? -1 : 1),
  );

  const claimed: boolean[] = new Array<boolean>(text.length).fill(false);
  const marks: { start: number; end: number; symbolKey: string }[] = [];

  for (const reference of ordered) {
    if (reference.target.kind !== "resolved") continue;
    let from = 0;
    for (;;) {
      const at = text.indexOf(reference.text, from);
      if (at < 0) break;
      const end = at + reference.text.length;
      let free = isWholeToken(text, at, end);
      for (let i = at; free && i < end; i += 1) {
        if (claimed[i] === true) free = false;
      }
      if (free) {
        for (let i = at; i < end; i += 1) claimed[i] = true;
        marks.push({ start: at, end, symbolKey: reference.target.symbol_key });
        from = end;
      } else {
        from = at + 1;
      }
    }
  }

  if (marks.length === 0) return [{ text, symbolKey: null }];
  marks.sort((a, b) => a.start - b.start);

  const segments: ShapeSegment[] = [];
  let cursor = 0;
  for (const mark of marks) {
    if (mark.start > cursor) {
      segments.push({ text: text.slice(cursor, mark.start), symbolKey: null });
    }
    segments.push({
      text: text.slice(mark.start, mark.end),
      symbolKey: mark.symbolKey,
    });
    cursor = mark.end;
  }
  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), symbolKey: null });
  }
  return segments;
}

function slot(
  separator: string,
  raw: string | null | undefined,
  role: TypeRefRole | TypeRefRole[],
  node: TreeNode,
): ShapeSlot | null {
  if (raw === null || raw === undefined) return null;
  const text = sanitizeShapeText(raw);
  if (text.length === 0) return null;
  const roles = Array.isArray(role) ? role : [role];
  const references = node.type_references.filter((r) => roles.includes(r.role));
  return { separator, segments: segmentizeType(text, references) };
}

/**
 * The compact declaration shape for one node.
 *
 * A full language declaration is never produced: only the single fact that
 * makes the name legible — a member's type, a callable's return, a variant's
 * payload, or a type parameter's bounds.
 */
export function shapeSlots(node: TreeNode): ShapeSlot[] {
  const { shape, kind } = node;
  const slots: ShapeSlot[] = [];

  if (CALLABLE_KINDS.has(kind)) {
    const returns = slot(" -> ", shape.return_type, "return_type", node);
    if (returns) slots.push(returns);
    return slots;
  }

  if (kind === "enum_variant") {
    const payload = slot("", shape.payload, "payload", node);
    if (payload) slots.push(payload);
    return slots;
  }

  if (kind === "type_parameter" || kind === "lifetime_parameter") {
    if (shape.bounds.length > 0) {
      const bounds = slot(
        ": ",
        shape.bounds.join(" + "),
        ["bound", "implements", "extends"],
        node,
      );
      if (bounds) slots.push(bounds);
    }
    return slots;
  }

  if (TYPED_MEMBER_KINDS.has(kind)) {
    const declared = slot(": ", shape.declared_type, "declared_type", node);
    if (declared) slots.push(declared);
    return slots;
  }

  // Types and contracts: show what they extend or implement, nothing else.
  if (shape.bounds.length > 0) {
    const bounds = slot(
      ": ",
      shape.bounds.join(" + "),
      ["bound", "implements", "extends"],
      node,
    );
    if (bounds) slots.push(bounds);
  }
  return slots;
}

/**
 * The subtle kind annotation, or null when the shape already conveys it.
 *
 * `publish -> PublishRequest` is unmistakably a callable and
 * `MissingEventId(EventId)` unmistakably a variant, so repeating the kind there
 * is noise competing with the name.
 */
export function kindLabel(node: TreeNode): string | null {
  const { kind, shape } = node;
  if (CALLABLE_KINDS.has(kind) && shape.return_type) return null;
  if (kind === "enum_variant" && shape.payload) return null;
  return kind.replace(/_/g, " ");
}

/** The change marker, or null for unchanged context. */
export function changeType(
  node: TreeNode,
  item: ReviewItemView | undefined,
): DiffOp | null {
  if (!node.reviewable) return null;
  if (node.presence === "removed") return "removed";
  return item?.operation ?? null;
}

/** Whether this node's summary belongs directly in its row. */
export function showsSummaryInRow(node: TreeNode): boolean {
  if (CONTEXT_BEARING_KINDS.has(node.kind)) return true;
  return node.summary !== null && node.summary.length > 0;
}

/**
 * Glyphs for change type and decision state.
 *
 * These are the characters `globals.css` defines as `--sg-glyph-*`, but the
 * tree renders them as real text nodes rather than through the `::before`
 * variants of `.sg-marker-*`. A generated-content glyph exists only where a
 * stylesheet is applied; a text node is in the accessibility tree, in the
 * clipboard, and in a test's rendered output. Colour comes from the same
 * `--sg-*` tokens either way, and remains redundant with the glyph.
 */
export const CHANGE_GLYPH: Readonly<Record<DiffOp, string>> = {
  added: "+",
  removed: "−",
  changed: "∼",
};

/** Glyphs for the two non-pending decisions. Pending has no marker. */
export const DECISION_GLYPH: Readonly<
  Record<Exclude<Decision, "pending">, string>
> = {
  approved: "✓",
  feedback_requested: "✎",
};

/** Marker for a collapsed branch that still hides unresolved review work. */
export const HIDDEN_WORK_GLYPH = "•";

/** The words behind each marker, used to build a row's accessible name. */
const CHANGE_WORD: Readonly<Record<DiffOp, string>> = {
  added: "added",
  removed: "removed",
  changed: "changed",
};

const DECISION_WORD: Readonly<Record<Exclude<Decision, "pending">, string>> = {
  approved: "approved",
  feedback_requested: "feedback requested",
};

/** The rendered text of one shape slot, separator included. */
export function shapeSlotText(slot: ShapeSlot): string {
  return slot.separator + slot.segments.map((s) => s.text).join("");
}

/**
 * The row's accessible name.
 *
 * Set as `aria-label` on the `treeitem` so the name is composed deliberately
 * rather than accumulated from whatever descendants happen to render. Every
 * state a sighted reviewer reads from a glyph appears here as a word, which is
 * what makes change type and decision state independent of colour.
 */
export function rowAccessibleName(
  content: RowContent,
  options: { hiddenWork?: boolean } = {},
): string {
  const parts: string[] = [];
  if (content.changeType) parts.push(CHANGE_WORD[content.changeType]);
  parts.push(content.name + content.slots.map(shapeSlotText).join(""));
  if (content.kindLabel) parts.push(content.kindLabel);
  if (content.labels.length > 0) parts.push(`labels ${content.labels.join(" ")}`);
  if (content.summaryMissing) parts.push("summary missing");
  else if (content.summary) parts.push(content.summary);
  if (content.decision) parts.push(DECISION_WORD[content.decision]);
  if (options.hiddenWork === true) parts.push("contains unresolved review work");
  return parts.join(", ");
}

/** Assemble everything one row renders. */
export function formatRow(
  node: TreeNode,
  item: ReviewItemView | undefined,
): RowContent {
  const summaryMissing = item?.completeness.state === "missing_summary";
  const hasSummary = node.summary !== null && node.summary.length > 0;
  const decision =
    item !== undefined && item.decision !== "pending" ? item.decision : null;

  return {
    changeType: changeType(node, item),
    name: node.name,
    slots: shapeSlots(node),
    kindLabel: kindLabel(node),
    labels: node.labels,
    summary: hasSummary && showsSummaryInRow(node) ? node.summary : null,
    summaryMissing,
    decision,
  };
}

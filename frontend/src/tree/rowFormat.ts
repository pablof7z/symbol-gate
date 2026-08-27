/**
 * Pure row-content formatting.
 *
 * Everything a row displays is derived here, with no React and no DOM, so the
 * product invariants — no source declarations, no invented text, names and
 * types dominant — are unit-testable independently of rendering.
 */

import type {
  ShapeForm,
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
  /** Whether a human approves this declaration on its own. */
  reviewable: boolean;
  /** Whether the reviewer has picked this declaration for the next signing. */
  selected: boolean;
  /**
   * Whether a stored event already covers this exact declaration.
   *
   * Evidence, never authorization: nothing behind it consulted a trusted key.
   * Rendered as "signature stored", and never as "approved".
   */
  signed: boolean;
  /** The state of this symbol's question channel, `null` when it is unused. */
  conversation: ConversationState | null;
  /**
   * The declaring type, shown only when no ancestor row carries it.
   *
   * A row's context normally comes from the rows above it. A symbol whose
   * declared parent is not in the tree — a trait implemented for a type this
   * repository does not own — has no such row, and without this it renders
   * identically to every sibling impl of the same trait. `IntoContactAuthors`
   * is implemented seven times in one crate; all seven produced the same row.
   *
   * Read from the symbol's own key, so it names what the source says and
   * invents nothing.
   */
  owner: string | null;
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
 * Suppressed only where the shape leaves nothing to say. `MissingEventId(EventId)`
 * can be an enum variant and nothing else, so repeating "enum variant" there is
 * noise competing with the name.
 *
 * A return arrow does **not** qualify, though it looks as though it should.
 * `delivery_policy -> Self` says the symbol is callable, but not whether it is a
 * method called on a value or a free function called standalone — and that
 * changes how a reviewer would invoke it. The design suppresses the kind when
 * "the syntax alone is insufficient" is false; for callables it is not false,
 * because `->` distinguishes callable from non-callable and stops there.
 */
export function kindLabel(node: TreeNode): string | null {
  const { kind, shape } = node;
  if (kind === "enum_variant" && shape.payload) return null;
  return kindWords(kind);
}

/**
 * A symbol kind as prose, independent of any one node's shape: `enum_variant`
 * reads `enum variant`. {@link kindLabel} is the row-anatomy rule built on top
 * of this — it additionally suppresses the label where a node's own shape
 * already says it. A caller with only a `SymbolKind`, not a node, wants this
 * function instead — the kind-filter checkbox list is the first one.
 */
export function kindWords(kind: SymbolKind): string {
  return kind.replace(/_/g, " ");
}

/**
 * The Tailwind class carrying one hue per {@link ShapeForm} bucket, applied to
 * a row's name text.
 *
 * Each class bundles the same size and weight as `text-sg-name` with its own
 * colour — see `tailwind.config.ts`'s `fontSize`/`colors.sg` entries and the
 * note atop `SymbolRow.tsx` for why a size+colour combination is a single
 * named class rather than two classes composed through `cn`. `unclassified`
 * has no bucket colour of its own: it renders as the plain `text-sg-name`
 * colour rather than inventing a ninth arbitrary hue for a bucket that means
 * "none of the above."
 *
 * This is decorative context, not state: it must stay visually distinct from
 * the row-state colours the same row also carries (see `globals.css`'s
 * `--sg-selected`/`--sg-signed`/`--sg-asked`), which remain the only colours a
 * reviewer must treat as meaningful without reading the row's glyph or
 * accessible name.
 */
const SHAPE_FORM_COLOR_CLASS: Readonly<Record<ShapeForm, string>> = {
  container: "text-sg-form-container",
  type_decl: "text-sg-form-type-decl",
  contract_decl: "text-sg-form-contract-decl",
  callable: "text-sg-form-callable",
  data_member: "text-sg-form-data-member",
  variant: "text-sg-form-variant",
  parameter_decl: "text-sg-form-parameter-decl",
  macro_decl: "text-sg-form-macro-decl",
  unclassified: "text-sg-name",
};

/** The name's colour class for one node, keyed to its declaration-role bucket. */
export function shapeFormColorClass(form: ShapeForm): string {
  return SHAPE_FORM_COLOR_CLASS[form];
}

/**
 * Where a symbol's question channel stands, or null when it was never used.
 *
 * One marker, not two: whose turn it is is the only thing a reviewer scanning
 * the tree needs from it.
 */
export type ConversationState =
  /** The reviewer asked; nothing has been written back. */
  | "asked"
  /** An answer is on disk. */
  | "answered";

/** The state of one node's question channel, or null when it is unused. */
export function conversationState(node: TreeNode): ConversationState | null {
  if (node.note !== null) return "answered";
  if (node.question !== null) return "asked";
  return null;
}

/** Whether this node's summary belongs directly in its row. */
export function showsSummaryInRow(node: TreeNode): boolean {
  if (CONTEXT_BEARING_KINDS.has(node.kind)) return true;
  return node.summary !== null && node.summary.length > 0;
}

/**
 * Row-state glyphs, rendered as real text nodes.
 *
 * A generated-content glyph exists only where a stylesheet was applied; a text
 * node is in the accessibility tree, in the clipboard, and in a test's rendered
 * output. Colour comes from the `--sg-selected`/`--sg-signed`/`--sg-asked`
 * tokens and remains redundant with the glyph.
 */

/** Marker for a declaration the reviewer has picked for the next signing. */
export const SELECTED_GLYPH = "◆";

/** Marker for a declaration some stored event already covers. */
export const SIGNED_GLYPH = "✓";

/** Question-channel glyphs: who the symbol is waiting on. */
export const CONVERSATION_GLYPH: Readonly<Record<ConversationState, string>> = {
  asked: "?",
  answered: "!",
};

/** Marker for a collapsed branch that still hides unsigned declarations. */
export const HIDDEN_WORK_GLYPH = "•";

/**
 * The words behind each marker, used to build a row's accessible name.
 *
 * "signature stored" rather than "signed" or "approved": the row knows an event
 * exists and nothing more, and the accessible name is exactly where an
 * overstated word would be believed.
 */
const SIGNED_WORD = "signature stored";

const CONVERSATION_WORD: Readonly<Record<ConversationState, string>> = {
  asked: "question asked",
  answered: "answered",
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
  if (content.selected) parts.push("selected for signing");
  parts.push(content.name + content.slots.map(shapeSlotText).join(""));
  // Screen-reader users have the same problem sighted ones do: seven impls
  // of one trait announce identically without the declaring type.
  if (content.owner) parts.push(`on ${content.owner}`);
  if (content.kindLabel) parts.push(content.kindLabel);
  if (content.labels.length > 0) parts.push(`labels ${content.labels.join(" ")}`);
  if (content.summary) parts.push(content.summary);
  if (content.signed) parts.push(SIGNED_WORD);
  if (content.conversation) parts.push(CONVERSATION_WORD[content.conversation]);
  if (options.hiddenWork === true) parts.push("contains unsigned declarations");
  return parts.join(", ");
}

/** Assemble everything one row renders. */
/**
 * The declaring type named in a key's second-to-last segment.
 *
 * Only for a row with no parent in the tree: everything else gets its context
 * from the ancestors above it, and repeating it would be the redundant
 * qualified path the design refuses.
 */
export function ownerFromKey(node: TreeNode): string | null {
  if (node.parent_key !== null) return null;

  const segments = node.key.split("/");
  const parent = segments[segments.length - 2];
  if (parent === undefined) return null;

  // `<kind-tag>:<name>`, and the name may itself contain a colon — `&'a Vec`
  // will not, but a TypeScript type can — so split once only.
  const at = parent.indexOf(":");
  if (at < 0) return null;
  const name = parent.slice(at + 1);
  return name.length > 0 ? name : null;
}

export function formatRow(node: TreeNode, selected: boolean): RowContent {
  const hasSummary = node.summary !== null && node.summary.length > 0;

  return {
    name: node.name,
    slots: shapeSlots(node),
    kindLabel: kindLabel(node),
    labels: node.labels,
    summary: hasSummary && showsSummaryInRow(node) ? node.summary : null,
    reviewable: node.reviewable,
    // A row that is not separately approvable cannot be picked, whatever the
    // selection happens to contain — the basket is keyed, and a stale key must
    // not paint a marker onto a row that has nothing to sign.
    selected: node.reviewable && selected,
    signed: node.reviewable && node.signed,
    conversation: conversationState(node),
    owner: ownerFromKey(node),
  };
}

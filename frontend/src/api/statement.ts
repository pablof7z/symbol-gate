/**
 * The approval statement: what the reviewer signs.
 *
 * The signed content is the reviewed material itself, verbatim — one entry per
 * symbol approved in this sitting, carrying its canonical key, name, kind,
 * declaration shape, and description, exactly as the page rendered them.
 *
 * # Why this is composed here and not handed down by the server
 *
 * A statement the server issued and the browser passed through unread would put
 * the reviewer back where they started: committing a key to bytes they cannot
 * check. The material has to come from the same place the rendering came from,
 * which is the session this store is already holding. Everything below is read
 * out of `SessionView` — the same `nodes` array the tree draws from — so what
 * gets signed and what was on screen have one source rather than two.
 *
 * That is not the browser being trusted. It is the opposite: because the browser
 * chooses the bytes, the server can no longer confirm them by remembering what
 * it issued, so it re-derives the statement from a fresh scan and compares. A
 * page that rendered one thing and signed another produces a mismatch naming the
 * symbols that differ — which is the finding, not an error to retry.
 *
 * The bytes must match `symbol_gate_core::approval::ApprovalStatement`'s
 * canonical form exactly. See {@link canonicalJson}.
 */

import { canonicalJson, type JsonValue } from "./canonical";
import type { DiffOp, SessionView, Shape, SymbolKind, TreeNode } from "./types";

/** The statement format version this build signs and verifies. */
export const STATEMENT_FORMAT_VERSION = 1;

/** One symbol the reviewer approved, as it was put in front of them. */
export interface ApprovedSymbol {
  /** The canonical key that identifies this declaration. */
  key: string;
  /** The declared name as written in source. */
  name: string;
  /** The declaration role. */
  kind: SymbolKind;
  /** Whether the symbol was added, changed, or removed. */
  operation: DiffOp;
  /** The normalized declaration shape, in its canonical spelling. */
  shape: JsonValue;
  /** The one-line description, absent when source supplies none. */
  summary?: string;
}

/** The document the reviewer's key signs. */
export interface ApprovalStatement {
  /** Statement format version. */
  format_version: number;
  /** The repository this approval belongs to. */
  repository_id: string;
  /** Whether this adopts a baseline or accepts a change. */
  approval_kind: "baseline" | "change";
  /** Digest of the canonical policy projection. */
  policy_sha256: string;
  /** Digest of the canonical surface being approved. */
  surface_sha256: string;
  /** Digest of the previously approved surface; absent for a baseline. */
  previous_surface_sha256?: string;
  /** Monotonic approval sequence, starting at 1 for the baseline. */
  sequence: number;
  /** Every symbol this approval covers, sorted by canonical key. */
  approved: ApprovedSymbol[];
}

/**
 * A symbol named by a review item but absent from the session's rows.
 *
 * The contract guarantees every item has a row, so this is a broken session
 * rather than a state to render. Signing stops: a statement with a hole in it
 * would be a statement claiming to cover something nobody was shown.
 */
export class MissingRowError extends Error {
  /** The canonical key that has an item but no row. */
  readonly symbolKey: string;

  constructor(symbolKey: string) {
    super(
      `the session has a review item for ${symbolKey} but no row for it, so there is no ` +
        "material to sign for that symbol",
    );
    this.name = "MissingRowError";
    this.symbolKey = symbolKey;
  }
}

/**
 * Build the statement for everything approved in this sitting.
 *
 * One signature covers every approved symbol. Per-symbol prompts are not a
 * design option at the scale this tool is for — a first approval over a real
 * repository is thousands of items — and the content is still the real material
 * for every one of them.
 */
export function approvalStatement(session: SessionView): ApprovalStatement {
  const rows = new Map<string, TreeNode>(session.nodes.map((node) => [node.key, node]));

  const approved: ApprovedSymbol[] = session.items
    .filter((item) => item.decision === "approved")
    .map((item) => {
      const node = rows.get(item.symbol_key);
      if (node === undefined) throw new MissingRowError(item.symbol_key);
      const entry: ApprovedSymbol = {
        key: node.key,
        name: node.name,
        kind: node.kind,
        operation: item.operation,
        shape: canonicalShape(node.shape),
      };
      // Absent, not null: the canonical form omits a description source did not
      // supply, and a present `null` would be different bytes.
      if (node.summary !== null) entry.summary = node.summary;
      return entry;
    })
    .sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));

  const statement: ApprovalStatement = {
    format_version: STATEMENT_FORMAT_VERSION,
    repository_id: session.repository.id,
    approval_kind: session.mode,
    policy_sha256: session.policy.digest,
    surface_sha256: session.surface_digest,
    sequence: session.approval.next_sequence,
    approved,
  };
  const previous = session.approval.previous_surface_digest;
  if (previous !== null) statement.previous_surface_sha256 = previous;
  return statement;
}

/**
 * The canonical spelling of a shape the wire delivered.
 *
 * The wire makes `modifiers` and `bounds` always-present arrays so the renderer
 * never has to test for them; the canonical form omits them when empty, so that
 * an empty list cannot alter a digest. Undoing that convenience is the one
 * transformation between what the page renders and what it signs, and it is
 * whitespace-level: no value changes, only whether an empty one is written.
 */
export function canonicalShape(shape: Shape): JsonValue {
  const out: { [key: string]: JsonValue } = { form: shape.form };
  if (shape.declared_type !== undefined) out.declared_type = shape.declared_type;
  if (shape.return_type !== undefined) out.return_type = shape.return_type;
  if (shape.payload !== undefined) out.payload = shape.payload;
  if (shape.default_value !== undefined) out.default_value = shape.default_value;
  if (shape.modifiers.length > 0) out.modifiers = [...shape.modifiers];
  if (shape.bounds.length > 0) out.bounds = [...shape.bounds];
  return out;
}

/** The exact bytes to sign, as a string. */
export function statementJson(session: SessionView): string {
  return canonicalJson(approvalStatement(session) as unknown as JsonValue);
}

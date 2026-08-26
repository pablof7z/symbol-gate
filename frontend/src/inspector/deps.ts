/**
 * Temporary local mirror of the wire contract in `docs/REVIEW-API.md`.
 *
 * F-CLIENT owns `src/api/types.ts` and `src/state/**`; neither existed when the
 * inspector was written. Every type the inspector needs is declared once here so
 * that reconciling with F-CLIENT is a single-file change: when `@/api/types`
 * lands, each block below collapses into `export type { … } from "@/api/types"`
 * and nothing else in `src/inspector/` moves.
 *
 * The inspector deliberately consumes no state hooks. It is presentational:
 * F-SHELL passes the selected subject in, and passes the decision and notes
 * slots in. That keeps `useSession`/`useSelection` out of this directory
 * entirely, so this file only ever needs to mirror *types*.
 */

/** `symbol_gate_core::symbol::SymbolKind`'s wire names. */
export type SymbolKind =
  | "repository"
  | "package"
  | "module"
  | "namespace"
  | "struct"
  | "class"
  | "enum"
  | "union"
  | "interface"
  | "trait"
  | "type_alias"
  | "function"
  | "method"
  | "constructor"
  | "field"
  | "property"
  | "constant"
  | "static"
  | "enum_variant"
  | "parameter"
  | "type_parameter"
  | "lifetime_parameter"
  | "macro"
  | "local"
  | "other";

export type Visibility =
  | "public"
  | "package"
  | "module"
  | "protected"
  | "private"
  | "unspecified";

export type ShapeForm =
  | "container"
  | "type_decl"
  | "contract_decl"
  | "callable"
  | "data_member"
  | "variant"
  | "parameter_decl"
  | "macro_decl"
  | "unclassified";

export type TypeRefRole =
  | "declared_type"
  | "return_type"
  | "payload"
  | "bound"
  | "implements"
  | "extends";

export type DiffOp = "added" | "removed" | "changed";

export type Decision = "pending" | "approved" | "feedback_requested";

export interface Shape {
  form: ShapeForm;
  declared_type?: string;
  return_type?: string;
  payload?: string;
  default_value?: string;
  arity?: number;
  modifiers: string[];
  bounds: string[];
}

export type TypeRefTarget =
  | { kind: "resolved"; symbol_key: string }
  | { kind: "external"; moniker: string }
  | { kind: "unresolved" };

export interface TypeReference {
  role: TypeRefRole;
  text: string;
  target: TypeRefTarget;
}

export interface TreeNode {
  key: string;
  parent_key: string | null;
  name: string;
  kind: SymbolKind;
  visibility: Visibility;
  summary: string | null;
  shape: Shape;
  type_references: TypeReference[];
  labels: string[];
  generated: boolean;
  presence: "current" | "removed";
  reviewable: boolean;
  item_id: string | null;
  has_children: boolean;
}

export interface CanonicalChange {
  field: string;
  before: string | null;
  after: string | null;
}

export type Completeness =
  | { state: "complete" }
  | { state: "missing_summary"; symbol_key: string };

export interface ReviewItemView {
  id: string;
  digest: string;
  operation: DiffOp;
  symbol_key: string;
  decision: Decision;
  approvable: boolean;
  completeness: Completeness;
  changes: CanonicalChange[];
  feedback: { message: string } | null;
  carried_feedback: { message: string }[];
  note_path: string;
}

export interface SymbolAncestor {
  key: string;
  name: string;
  kind: SymbolKind;
}

export interface SymbolView {
  key: string;
  name: string;
  kind: SymbolKind;
  visibility: Visibility;
  summary: string | null;
  shape: Shape;
  type_references: TypeReference[];
  labels: string[];
  ancestors: SymbolAncestor[];
  source: "current" | "approved";
  in_projection: boolean;
  item_id: string | null;
}

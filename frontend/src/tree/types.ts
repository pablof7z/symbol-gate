/**
 * The wire types the tree consumes.
 *
 * These mirror `docs/REVIEW-API.md` exactly. They live here only because
 * `@/api/types` (F-CLIENT / W-WIRE) had not landed when the tree was built; the
 * whole tree imports its types from this one module, so reconciling with the
 * real client is a single edit to this file:
 *
 *     export type { TreeNode, ReviewItemView, ... } from "@/api/types";
 *
 * Nothing here is a second source of truth: `docs/REVIEW-API.md` is law.
 */

/** Wire names of `symbol_gate_core::symbol::SymbolKind`. */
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

/** Normalized declared visibility. */
export type Visibility =
  | "public"
  | "package"
  | "module"
  | "protected"
  | "private"
  | "unspecified";

/** Which declaration family a shape describes. */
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

/** Where in a declaration a type occurrence was found. */
export type TypeRefRole =
  | "declared_type"
  | "return_type"
  | "payload"
  | "bound"
  | "implements"
  | "extends";

/** The three kinds of difference the core reports. */
export type DiffOp = "added" | "removed" | "changed";

/** A reviewer's decision on one review item. */
export type Decision = "pending" | "approved" | "feedback_requested";

/**
 * Normalized one-line declaration shape.
 *
 * The optional members are `?: T | null` rather than `T | null` so a fixture or
 * client that omits an absent field is still assignable under
 * `exactOptionalPropertyTypes`.
 */
export interface Shape {
  form: ShapeForm;
  declared_type?: string | null;
  return_type?: string | null;
  payload?: string | null;
  default_value?: string | null;
  arity?: number | null;
  modifiers: string[];
  bounds: string[];
}

/** Where a type occurrence points. Only `resolved` is navigable. */
export type TypeTarget =
  | { kind: "resolved"; symbol_key: string }
  | { kind: "external"; moniker: string }
  | { kind: "unresolved" };

/** One type occurrence inside a declaration. */
export interface TypeReference {
  role: TypeRefRole;
  text: string;
  target: TypeTarget;
}

/** One row of the deterministic server projection. Never invented client-side. */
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

/** One canonical field that differs between the approved and current surface. */
export interface CanonicalChange {
  field: string;
  before: string | null;
  after: string | null;
}

/** Whether an item carries everything approval requires. */
export type Completeness =
  | { state: "complete" }
  | { state: "missing_summary"; symbol_key: string };

/** One independently approvable unit of review work. */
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

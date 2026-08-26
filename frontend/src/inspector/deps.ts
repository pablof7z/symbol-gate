/**
 * The inspector's single point of contact with the wire contract.
 *
 * Every type used under `src/inspector/` is imported through this file rather
 * than from `@/api/types` directly, so a rename on the wire side is one edit
 * here instead of one per component. `SymbolAncestor` is the only alias: the
 * wire calls it `AncestorView`, and the panel talks about ancestors.
 *
 * The inspector consumes no session or selection hook. It is presentational —
 * F-SHELL passes the selected subject in, and passes the decision and notes
 * slots in — so nothing but types crosses this boundary.
 */

export type {
  AncestorView as SymbolAncestor,
  CanonicalChange,
  Completeness,
  Decision,
  DiffOp,
  DocExample,
  DocLink,
  FeedbackView,
  ReviewItemView,
  Shape,
  ShapeForm,
  SymbolKind,
  SymbolView,
  TreeNode,
  TypeRefRole,
  TypeRefTarget,
  TypeReference,
  Visibility,
} from "@/api/types";

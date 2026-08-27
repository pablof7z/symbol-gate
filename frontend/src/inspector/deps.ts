/**
 * The inspector's single point of contact with the wire contract.
 *
 * Every type used under `src/inspector/` is imported through this file rather
 * than from `@/api/types` directly, so a rename on the wire side is one edit
 * here instead of one per component.
 *
 * The inspector consumes no session or selection hook. It is presentational —
 * the shell passes the subject in, and passes the question form in — so nothing
 * but types crosses this boundary.
 */

export type {
  DocLink,
  MemberView,
  Shape,
  ShapeForm,
  SymbolKind,
  TreeNode,
  TypeRefRole,
  TypeRefTarget,
  TypeReference,
  Visibility,
} from "@/api/types";

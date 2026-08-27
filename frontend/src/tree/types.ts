/**
 * The wire types the tree consumes.
 *
 * One re-export, so the tree has exactly one seam with the API client and no
 * second definition of a contract `docs/REVIEW-API.md` already owns.
 */

export type {
  CanonicalChange,
  Completeness,
  Decision,
  DiffOp,
  ReviewItemView,
  ReviewPolicyState,
  Shape,
  ShapeForm,
  SymbolKind,
  TreeNode,
  TypeRefRole,
  TypeReference,
  TypeRefTarget,
  Visibility,
} from "@/api/types";

/** Public surface of the symbol tree. */

export { SymbolTree } from "./SymbolTree";
export type { SymbolTreeProps } from "./SymbolTree";

export { SymbolRow } from "./SymbolRow";
export type { SymbolRowProps } from "./SymbolRow";

export { TypeLink } from "./TypeLink";
export type { TypeLinkProps } from "./TypeLink";

export {
  ancestorsOf,
  buildIndex,
  defaultCollapsed,
  descendantsOf,
  flattenAll,
  flattenVisible,
  indexItems,
  reconcileCollapsed,
  rowIndexByKey,
  unresolvedItemIds,
  unresolvedSubtrees,
} from "./rowModel";
export type { TreeIndex, TreeRow } from "./rowModel";

export {
  CHANGE_GLYPH,
  CONTEXT_BEARING_KINDS,
  DECISION_GLYPH,
  HIDDEN_WORK_GLYPH,
  changeType,
  formatRow,
  kindLabel,
  kindWords,
  rowAccessibleName,
  sanitizeShapeText,
  segmentizeType,
  shapeFormColorClass,
  shapeSlotText,
  shapeSlots,
  showsSummaryInRow,
} from "./rowFormat";
export type { RowContent, ShapeSegment, ShapeSlot } from "./rowFormat";

export { ROW_HEIGHT, useVirtualRows } from "./useVirtualRows";
export type { VirtualWindow } from "./useVirtualRows";

export {
  elideHiddenRows,
  filterFromHiddenKinds,
  hiddenKindsFor,
  isPolicyReviewable,
  kindsPresent,
  visibleRowKeys,
} from "./rowVisibility";
export type { ElidedTree, RowRules } from "./rowVisibility";

export { KindFilter } from "./KindFilter";
export type { KindFilterProps } from "./KindFilter";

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
  rowAccessibleName,
  sanitizeShapeText,
  segmentizeType,
  shapeSlotText,
  shapeSlots,
  showsSummaryInRow,
} from "./rowFormat";
export type { RowContent, ShapeSegment, ShapeSlot } from "./rowFormat";

export { ROW_HEIGHT, useVirtualRows } from "./useVirtualRows";
export type { VirtualWindow } from "./useVirtualRows";

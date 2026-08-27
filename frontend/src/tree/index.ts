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
  reconcileCollapsed,
  rowIndexByKey,
  unsignedSubtrees,
} from "./rowModel";
export type { TreeIndex, TreeRow } from "./rowModel";

export {
  CONTEXT_BEARING_KINDS,
  CONVERSATION_GLYPH,
  HIDDEN_WORK_GLYPH,
  SELECTED_GLYPH,
  SIGNED_GLYPH,
  conversationState,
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
export type {
  ConversationState,
  RowContent,
  ShapeSegment,
  ShapeSlot,
} from "./rowFormat";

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

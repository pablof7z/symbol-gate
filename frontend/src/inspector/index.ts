/** Public surface of the selected-symbol panel. */

export { Inspector } from "./Inspector";
export type {
  AskSlotContext,
  InspectorProps,
  InspectorSlots,
  InspectorSubject,
  SignSlotContext,
} from "./Inspector";

export { FactList, FactRow, FactValue } from "./Facts";
export type { FactListProps, TypeNavigation } from "./Facts";

export { SymbolMembers, membersHeading } from "./SymbolMembers";
export type { SymbolMembersProps } from "./SymbolMembers";

export { SymbolHeader } from "./SymbolHeader";
export type { SymbolHeaderProps } from "./SymbolHeader";

export {
  MIN_INSPECTOR_SIZE,
  MIN_TREE_SIZE,
  NARROW_VIEWPORT_QUERY,
  SplitLayout,
} from "./SplitLayout";
export type { SplitLayoutProps } from "./SplitLayout";

export { useInspectorSheet } from "./useInspectorSheet";
export type { InspectorSheet } from "./useInspectorSheet";

export {
  ABSENT_VALUE_TEXT,
  buildTypeResolver,
  firstResolver,
  kindLabel,
  resolveNothing,
  toFactSpans,
  tokenizeFactValue,
  visibilityLabel,
} from "./factFormat";
export type { FactSpan, FactToken, TypeResolver } from "./factFormat";

/** Public surface of the selected-symbol panel. */

export { Inspector } from "./Inspector";
export type {
  DecisionSlotContext,
  InspectorProps,
  InspectorSlots,
  InspectorSubject,
  LabelsSlotContext,
  NotesSlotContext,
} from "./Inspector";

export { CanonicalFacts, FactList, FactRow, FactValue } from "./CanonicalFacts";
export type { CanonicalFactsProps, FactListProps, TypeNavigation } from "./CanonicalFacts";

export { SymbolMembers, memberKindFor, selectMembers } from "./SymbolMembers";
export type { SymbolMembersProps } from "./SymbolMembers";

export { SymbolHeader } from "./SymbolHeader";
export type { SymbolHeaderProps } from "./SymbolHeader";

export { InspectorTabs } from "./InspectorTabs";
export type { InspectorTab, InspectorTabsProps } from "./InspectorTabs";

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
  CANONICAL_FIELD_LABELS,
  buildTypeResolver,
  fieldLabel,
  firstResolver,
  isKnownField,
  kindLabel,
  resolveNothing,
  toFactSpans,
  tokenizeFactValue,
  visibilityLabel,
} from "./factFormat";
export type { FactSpan, FactToken, TypeResolver } from "./factFormat";

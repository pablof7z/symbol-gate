/**
 * On-demand search and browser-style type navigation.
 *
 * Both exist to help a reviewer find and follow vocabulary. Neither can change
 * which items require approval: nothing exported here accepts an item id, an
 * item digest, or a session revision, so no amount of searching, filtering, or
 * navigating can move an item out of the pending set or enable signing.
 */

export {
  SearchPalette,
  isCommandKey,
  isSearchKey,
  isTypingTarget,
} from "./SearchPalette";
export type { SearchPaletteProps } from "./SearchPalette";

export {
  DEFAULT_SEARCH_LIMIT,
  EMPTY_SEARCH_INDEX,
  MATCH_FIELDS,
  SCORES,
  ancestorContext,
  ancestorKeysFromSymbolKey,
  buildSearchIndex,
  compareResults,
  isNavigableTypeReference,
  parseSymbolKey,
  queryTerms,
  resultAccessibleName,
  scoreDocument,
  scoreTerm,
  searchSymbols,
  unescapeKeySegment,
} from "./searchIndex";
export type {
  MatchField,
  SearchDocument,
  SearchIndex,
  SearchOptions,
  SearchResult,
  SymbolKeySegment,
} from "./searchIndex";

export { ancestorChain, unknownSymbolMessage, useTypeNavigation } from "./useTypeNavigation";
export type {
  NavigationEntry,
  NavigationError,
  NavigationHost,
  NavigationMode,
  NavigationOutcome,
  TreeViewport,
  TypeNavigationController,
} from "./useTypeNavigation";

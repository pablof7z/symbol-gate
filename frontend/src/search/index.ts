/**
 * On-demand search and browser-style type navigation.
 *
 * Both exist to help a reviewer find and follow vocabulary. Neither can sign
 * anything or select anything for signing: no amount of searching, filtering,
 * or navigating changes what a signature would cover.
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
  NavigationError,
  NavigationOutcome,
  TypeNavigationController,
  TypeNavigationOptions,
} from "./useTypeNavigation";

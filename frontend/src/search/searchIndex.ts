/**
 * The client-side search index over an already-loaded session.
 *
 * Everything here is pure: no React, no network, no module state. The index is
 * built once from `SessionView.nodes` and reused until the session is replaced,
 * because search is a presentation lens over data the reviewer already has. It
 * must never issue a request, and it must never change which review items exist
 * or are required for signing — nothing in this file can, since nothing here
 * touches a declaration, a selection, or a stored signature.
 *
 * Ranking is deterministic by construction: scores come from a fixed tier
 * table, and equal scores break by the node's index in `nodes`, which is the
 * canonical pre-order tree order the server guarantees. No object iteration
 * order reaches the result list.
 */

import type { SymbolKind, TreeNode, TypeReference } from "@/api/types";

// ---------------------------------------------------------------------------
// Canonical key parsing
//
// `docs/REVIEW-API.md` guarantees every projected node's parent is also in
// `nodes`, so projected ancestry is read from the node map. A resolved type
// reference may point *outside* the projection, and then the canonical key is
// the only ancestry available without a round trip. `symbol_gate_core`'s
// `SymbolKey` renders as `<language>::<segment>/<segment>/…` where a segment is
// `<kind-tag>:<name>` with an optional `#<disambiguator>`, so the chain is real
// data carried in the key rather than a synthesized label.
// ---------------------------------------------------------------------------

/** Maps a canonical key's kind tag back to the wire `SymbolKind`. */
const KIND_BY_TAG: Readonly<Record<string, SymbolKind>> = {
  repo: "repository",
  pkg: "package",
  mod: "module",
  ns: "namespace",
  struct: "struct",
  class: "class",
  enum: "enum",
  union: "union",
  iface: "interface",
  trait: "trait",
  alias: "type_alias",
  fn: "function",
  method: "method",
  ctor: "constructor",
  field: "field",
  prop: "property",
  const: "constant",
  static: "static",
  variant: "enum_variant",
  param: "parameter",
  tparam: "type_parameter",
  lparam: "lifetime_parameter",
  macro: "macro",
  local: "local",
  other: "other",
};

/** The escapes `SymbolKey::child` applies to a name before keying it. */
const SEGMENT_UNESCAPES: Readonly<Record<string, string>> = {
  "%2F": "/",
  "%23": "#",
  "%3A": ":",
  "%25": "%",
};

/**
 * Reverse `symbol_gate_core::symbol::escape_segment`.
 *
 * One pass, so a name that legitimately contains the literal text `%2F` — keyed
 * as `%252F` — decodes to `%2F` and not to `/`.
 */
export function unescapeKeySegment(raw: string): string {
  return raw.replace(
    /%2F|%23|%3A|%25/g,
    (match) => SEGMENT_UNESCAPES[match] ?? match,
  );
}

/** One decoded segment of a canonical key. */
export interface SymbolKeySegment {
  /** The declaration role the segment's tag names, `null` when unrecognized. */
  kind: SymbolKind | null;
  /** The declared name, with key escapes reversed. */
  name: string;
  /** The adapter-supplied overload disambiguator, `null` when there is none. */
  disambiguator: string | null;
}

/**
 * Decode a canonical key into its language prefix and named segments.
 *
 * Returns `null` for a key with no `<language>::` prefix, which the core treats
 * as an extraction failure and which this module therefore never fabricates
 * ancestry for.
 */
export function parseSymbolKey(
  key: string,
): { language: string; segments: SymbolKeySegment[] } | null {
  const split = key.indexOf("::");
  if (split < 0) return null;
  const language = key.slice(0, split);
  const rest = key.slice(split + 2);
  if (rest === "") return { language, segments: [] };

  const segments = rest.split("/").map((raw): SymbolKeySegment => {
    const colon = raw.indexOf(":");
    const tag = colon < 0 ? "" : raw.slice(0, colon);
    const tail = colon < 0 ? raw : raw.slice(colon + 1);
    const hash = tail.indexOf("#");
    const name = hash < 0 ? tail : tail.slice(0, hash);
    const disambiguator = hash < 0 ? null : tail.slice(hash + 1);
    return {
      kind: KIND_BY_TAG[tag] ?? null,
      name: unescapeKeySegment(name),
      disambiguator:
        disambiguator === null ? null : unescapeKeySegment(disambiguator),
    };
  });
  return { language, segments };
}

/**
 * The chain of ancestor keys, root first.
 *
 * Mirrors `SymbolKey::ancestors()` reversed. The language root (`rust::`) is
 * included because it is a real key the server may also have projected.
 */
export function ancestorKeysFromSymbolKey(key: string): string[] {
  const split = key.indexOf("::");
  if (split < 0) return [];
  const language = key.slice(0, split);
  const rest = key.slice(split + 2);
  if (rest === "") return [];

  const parts = rest.split("/");
  const out: string[] = [`${language}::`];
  for (let i = 0; i < parts.length - 1; i += 1) {
    out.push(`${language}::${parts.slice(0, i + 1).join("/")}`);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Documents
// ---------------------------------------------------------------------------

/** Every field a query can match, in the order the tier table ranks them. */
export const MATCH_FIELDS = [
  "name",
  "path",
  "kind",
  "summary",
  "label",
  "shape",
] as const;

/** Which searchable field produced a result's score. */
export type MatchField = (typeof MATCH_FIELDS)[number];

/**
 * The score tiers, highest first.
 *
 * Deliberately coarse and free of length or recency heuristics: a tier is the
 * whole score, so equal-tier results are genuinely equal and fall through to
 * the tree-order tie-break. That is what makes the ordering reproducible.
 */
export const SCORES = {
  /** The whole name equals the term, ignoring case. */
  nameExact: 100,
  /** The name starts with the term. */
  namePrefix: 80,
  /** The name contains the term. */
  nameSubstring: 60,
  /** The actual hierarchy path contains the term. */
  path: 40,
  /** The declaration kind contains the term. */
  kind: 30,
  /** The source-owned one-line summary contains the term. */
  summary: 25,
  /** One of the symbol's labels contains the term. */
  label: 20,
  /** The normalized declaration shape contains the term. */
  shape: 15,
} as const;

/** One searchable symbol. */
export interface SearchDocument {
  /** Canonical identity of the symbol. */
  readonly key: string;
  /**
   * Position in the canonical pre-order tree.
   *
   * The index in `SessionView.nodes` for a projected symbol. Symbols reachable
   * only through a type reference sort after every projected row, in the order
   * their referring node appears, so the ordering stays total and stable.
   */
  readonly order: number;
  /** Declared name as written in source. */
  readonly name: string;
  /** Declaration role. */
  readonly kind: SymbolKind;
  /**
   * Actual ancestor names, root first, excluding the symbol itself.
   *
   * For a projected symbol these are read from the projection. For one known
   * only through a type reference they are decoded from its canonical key.
   */
  readonly ancestorNames: readonly string[];
  /** Source-owned one-line summary; `null` when source supplies none. */
  readonly summary: string | null;
  /** Signed labels attached to this exact symbol. */
  readonly labels: readonly string[];
  /** Normalized declaration shape text, for display; empty when there is none. */
  readonly shapeText: string;
  /**
   * Whether the symbol is a row in the current projection.
   *
   * `false` means selecting it opens a read-only inspector view through
   * `GET /symbol`; it never becomes a tree row.
   */
  readonly projected: boolean;
  /** Whether the projected row is one approvable unit of review work. */
  readonly reviewable: boolean;

  /** Lowercased {@link name}. */
  readonly nameLower: string;
  /** Lowercased ancestor chain plus name, joined the way the key joins them. */
  readonly pathLower: string;
  /** Lowercased declaration kind. */
  readonly kindLower: string;
  /** Lowercased summary; empty when there is none. */
  readonly summaryLower: string;
  /** Lowercased labels joined by a space; empty when there are none. */
  readonly labelsLower: string;
  /** Lowercased normalized declaration shape text; empty when there is none. */
  readonly shapeLower: string;
}

/** The built index. Rebuild it only when the session is replaced. */
export interface SearchIndex {
  /** Every searchable symbol, in {@link SearchDocument.order}. */
  readonly documents: readonly SearchDocument[];
  /** Lookup by canonical key. */
  readonly byKey: ReadonlyMap<string, SearchDocument>;
}

/** One ranked hit. */
export interface SearchResult {
  /** The symbol that matched. */
  readonly document: SearchDocument;
  /** The tier score. Higher ranks first. */
  readonly score: number;
  /** Which field produced {@link score}. */
  readonly field: MatchField;
}

/** The empty index, used before a session has loaded. */
export const EMPTY_SEARCH_INDEX: SearchIndex = {
  documents: [],
  byKey: new Map(),
};

/** The normalized declaration-shape text a query can match. */
function shapeText(node: Pick<TreeNode, "shape">): string {
  const { shape } = node;
  const parts: string[] = [];
  if (shape.declared_type !== undefined) parts.push(shape.declared_type);
  if (shape.return_type !== undefined) parts.push(shape.return_type);
  if (shape.payload !== undefined) parts.push(shape.payload);
  if (shape.default_value !== undefined) parts.push(shape.default_value);
  parts.push(...shape.bounds, ...shape.modifiers);
  return parts.join(" ");
}

/**
 * Whether a type reference names a repository-owned symbol the reviewer can
 * navigate to.
 *
 * `external` and `unresolved` targets stay plain, non-interactive text: making
 * them links that fail is worse than leaving them as prose.
 */
export function isNavigableTypeReference(
  reference: TypeReference,
): reference is TypeReference & {
  target: { kind: "resolved"; symbol_key: string };
} {
  return reference.target.kind === "resolved";
}

/**
 * Build the index from one session's projection.
 *
 * Linear in the number of nodes: ancestry is accumulated along a walk of the
 * pre-order array rather than re-derived per node, so depth does not multiply
 * the cost.
 */
export function buildSearchIndex(nodes: readonly TreeNode[]): SearchIndex {
  const documents: SearchDocument[] = [];
  const byKey = new Map<string, SearchDocument>();

  // Ancestor names for a projected node, memoized by key. `nodes` is pre-order
  // and the server guarantees every non-root node's parent is present, so a
  // parent's chain is always already computed when its child is reached.
  const chains = new Map<string, readonly string[]>();
  const namesByKey = new Map<string, string>();
  for (const node of nodes) namesByKey.set(node.key, node.name);

  for (let index = 0; index < nodes.length; index += 1) {
    const node = nodes[index];
    if (node === undefined) continue;

    const parentKey = node.parent_key;
    const parentChain =
      parentKey === null ? [] : (chains.get(parentKey) ?? keyChain(parentKey));
    // Prefer the parent row's declared name over the one encoded in its key:
    // the core normalizes a name for display but keys it as the adapter gave
    // it, so the two can legitimately differ.
    const parentName =
      parentKey === null
        ? null
        : (namesByKey.get(parentKey) ?? nameFromKey(parentKey));
    const chain =
      parentName === null ? parentChain : [...parentChain, parentName];
    chains.set(node.key, chain);

    const document = makeDocument({
      key: node.key,
      order: index,
      name: node.name,
      kind: node.kind,
      ancestorNames: chain,
      summary: node.summary,
      labels: node.labels,
      shape: shapeText(node),
      projected: true,
      reviewable: node.reviewable,
    });
    documents.push(document);
    byKey.set(document.key, document);
  }

  // A resolved type reference may name a symbol the projection does not
  // contain. It is a real, known symbol, so it is searchable — and selecting it
  // opens a read-only view rather than inventing a tree row for it.
  // Order is the array index throughout, so it stays a total order over the
  // whole index: projected rows keep pre-order, and referenced-only symbols
  // follow in the order their first referring row appears.
  for (const node of nodes) {
    for (const reference of node.type_references) {
      if (!isNavigableTypeReference(reference)) continue;
      const key = reference.target.symbol_key;
      if (byKey.has(key)) continue;

      const parsed = parseSymbolKey(key);
      const segments = parsed?.segments ?? [];
      const last = segments[segments.length - 1];
      const document = makeDocument({
        key,
        order: documents.length,
        name: last?.name ?? reference.text,
        kind: last?.kind ?? "other",
        ancestorNames: segments.slice(0, -1).map((segment) => segment.name),
        summary: null,
        labels: [],
        shape: "",
        projected: false,
        reviewable: false,
      });
      documents.push(document);
      byKey.set(key, document);
    }
  }

  return { documents, byKey };
}

/** Ancestor names decoded from a canonical key, root first. */
function keyChain(key: string): readonly string[] {
  const parsed = parseSymbolKey(key);
  if (parsed === null) return [];
  return parsed.segments.slice(0, -1).map((segment) => segment.name);
}

/** The declared name a canonical key's last segment carries. */
function nameFromKey(key: string): string | null {
  const parsed = parseSymbolKey(key);
  const last = parsed?.segments[parsed.segments.length - 1];
  return last?.name ?? null;
}

/** Assemble a document and its lowercased haystacks. */
function makeDocument(input: {
  key: string;
  order: number;
  name: string;
  kind: SymbolKind;
  ancestorNames: readonly string[];
  summary: string | null;
  labels: readonly string[];
  shape: string;
  projected: boolean;
  reviewable: boolean;
}): SearchDocument {
  return {
    key: input.key,
    order: input.order,
    name: input.name,
    kind: input.kind,
    ancestorNames: input.ancestorNames,
    summary: input.summary,
    labels: input.labels,
    shapeText: input.shape,
    projected: input.projected,
    reviewable: input.reviewable,
    nameLower: input.name.toLowerCase(),
    pathLower: [...input.ancestorNames, input.name].join("::").toLowerCase(),
    kindLower: input.kind.toLowerCase(),
    summaryLower: (input.summary ?? "").toLowerCase(),
    labelsLower: input.labels.join(" ").toLowerCase(),
    shapeLower: input.shape.toLowerCase(),
  };
}

// ---------------------------------------------------------------------------
// Ranking
// ---------------------------------------------------------------------------

/**
 * Split a raw query into lowercased terms.
 *
 * Multiple terms are ANDed. That is what lets a reviewer disambiguate two
 * `Config`s by typing `simple_group config` without the palette having to guess
 * which half is a path.
 */
export function queryTerms(query: string): string[] {
  return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

/** The best tier one term reaches against one document, or `null` for no match. */
export function scoreTerm(
  document: SearchDocument,
  term: string,
): { score: number; field: MatchField } | null {
  if (document.nameLower === term)
    return { score: SCORES.nameExact, field: "name" };
  if (document.nameLower.startsWith(term))
    return { score: SCORES.namePrefix, field: "name" };
  if (document.nameLower.includes(term))
    return { score: SCORES.nameSubstring, field: "name" };
  if (document.pathLower.includes(term))
    return { score: SCORES.path, field: "path" };
  if (document.kindLower.includes(term))
    return { score: SCORES.kind, field: "kind" };
  if (document.summaryLower.includes(term))
    return { score: SCORES.summary, field: "summary" };
  if (document.labelsLower.includes(term))
    return { score: SCORES.label, field: "label" };
  if (document.shapeLower.includes(term))
    return { score: SCORES.shape, field: "shape" };
  return null;
}

/**
 * Score a whole query against one document.
 *
 * Every term must match somewhere or the document is not a hit at all. The
 * document's score is the weakest term's tier, so adding a term can only ever
 * narrow and demote — never promote a document past one that matched more
 * strongly on every term. `field` names the field that produced that weakest
 * tier, which is the reason the document ranks where it does.
 */
export function scoreDocument(
  document: SearchDocument,
  terms: readonly string[],
): { score: number; field: MatchField } | null {
  let weakest: { score: number; field: MatchField } | null = null;
  for (const term of terms) {
    const hit = scoreTerm(document, term);
    if (hit === null) return null;
    if (weakest === null || hit.score < weakest.score) weakest = hit;
  }
  return weakest;
}

/** How to bound a search. */
export interface SearchOptions {
  /** Maximum results to return. Defaults to 50. */
  limit?: number;
  /** Restrict to projected rows. Defaults to false. */
  projectedOnly?: boolean;
}

/** The default result cap. Ranking is over every document regardless. */
export const DEFAULT_SEARCH_LIMIT = 50;

/**
 * Rank every document against a query.
 *
 * Pure and total: the same index and the same query always produce the same
 * array, because the comparator falls through from the tier score to
 * {@link SearchDocument.order}, and `order` is unique across the index.
 */
export function searchSymbols(
  index: SearchIndex,
  query: string,
  options: SearchOptions = {},
): SearchResult[] {
  const terms = queryTerms(query);
  if (terms.length === 0) return [];

  const limit = options.limit ?? DEFAULT_SEARCH_LIMIT;
  const projectedOnly = options.projectedOnly ?? false;

  const hits: SearchResult[] = [];
  for (const document of index.documents) {
    if (projectedOnly && !document.projected) continue;
    const scored = scoreDocument(document, terms);
    if (scored === null) continue;
    hits.push({ document, score: scored.score, field: scored.field });
  }

  hits.sort(compareResults);
  return limit >= 0 && hits.length > limit ? hits.slice(0, limit) : hits;
}

/** Higher tier first, then canonical tree order. Never object iteration order. */
export function compareResults(a: SearchResult, b: SearchResult): number {
  if (a.score !== b.score) return b.score - a.score;
  return a.document.order - b.document.order;
}

/**
 * The ancestor context a result row shows.
 *
 * The complete real chain, so two symbols with the same short name in different
 * parents are distinguishable at a glance. Never a synthesized grouping label,
 * and never a heading: this is the symbol's actual ancestry, rendered flat.
 */
export function ancestorContext(document: SearchDocument): string {
  return document.ancestorNames.join(" › ");
}

/** The accessible name a result row exposes, ancestry included. */
export function resultAccessibleName(document: SearchDocument): string {
  const context = ancestorContext(document);
  const where =
    context === "" ? "" : ` in ${document.ancestorNames.join(", ")}`;
  const scope = document.projected ? "" : ", outside the reviewed tree";
  return `${document.name}, ${document.kind.replace(/_/g, " ")}${where}${scope}`;
}

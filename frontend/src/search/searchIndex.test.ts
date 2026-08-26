/**
 * The index and the ranking, against the real generated fixtures.
 *
 * Two things are being defended here. One is that every field the design
 * promises is actually searchable. The other is that the ordering is a
 * function of the input and nothing else — no object iteration order, no
 * insertion accident, no dependence on which of two equal-scoring symbols the
 * engine happened to visit first.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

import { describe, expect, it } from "vitest";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import rustNip29Json from "../../fixtures/rust-nip29.json";
import type { SessionView, Shape, TreeNode } from "@/api/types";

import {
  DEFAULT_SEARCH_LIMIT,
  ancestorContext,
  ancestorKeysFromSymbolKey,
  buildSearchIndex,
  compareResults,
  isNavigableTypeReference,
  parseSymbolKey,
  queryTerms,
  resultAccessibleName,
  scoreTerm,
  searchSymbols,
  unescapeKeySegment,
} from "./searchIndex";
import type { SearchDocument, SearchResult } from "./searchIndex";

const edgeCases = (edgeCasesJson as unknown as { session: SessionView }).session;
const nip29 = (rustNip29Json as unknown as { session: SessionView }).session;

const ALPHA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha/field:relay";
const BETA_RELAY = "rust::pkg:edge-cases/mod:ambiguity/struct:Beta/field:relay";
const MANY_CHANGES = "rust::pkg:edge-cases/mod:changes/struct:Host/method:many_changes";
const RELAY_URL = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";

function documentFor(key: string): SearchDocument {
  const found = buildSearchIndex(edgeCases.nodes).byKey.get(key);
  if (found === undefined) throw new Error(`fixture is missing ${key}`);
  return found;
}

function keysOf(results: readonly SearchResult[]): string[] {
  return results.map((result) => result.document.key);
}

const EMPTY_SHAPE: Shape = { form: "unclassified", modifiers: [], bounds: [] };

/** A minimal node. Only the fields a given assertion cares about are set. */
function node(partial: Partial<TreeNode> & Pick<TreeNode, "key" | "name">): TreeNode {
  return {
    parent_key: null,
    kind: "struct",
    visibility: "public",
    summary: null,
    shape: EMPTY_SHAPE,
    type_references: [],
    labels: [],
    generated: false,
    presence: "current",
    reviewable: false,
    item_id: null,
    has_children: false,
    extended_documentation: null,
    examples: [],
    doc_links: [],
    ...partial,
  };
}

describe("canonical key decoding", () => {
  it("splits a key into language and named segments", () => {
    const parsed = parseSymbolKey(ALPHA_RELAY);
    expect(parsed?.language).toBe("rust");
    expect(parsed?.segments.map((segment) => [segment.kind, segment.name])).toEqual([
      ["package", "edge-cases"],
      ["module", "ambiguity"],
      ["struct", "Alpha"],
      ["field", "relay"],
    ]);
  });

  it("keeps an overload disambiguator out of the name", () => {
    const parsed = parseSymbolKey("ts::method:read#1");
    expect(parsed?.segments[0]?.name).toBe("read");
    expect(parsed?.segments[0]?.disambiguator).toBe("1");
  });

  it("reverses segment escaping in one pass", () => {
    expect(unescapeKeySegment("a%2Fb")).toBe("a/b");
    // `%252F` is a name that literally contains `%2F`; decoding twice would
    // turn it into a separator and forge a level of hierarchy.
    expect(unescapeKeySegment("a%252Fb")).toBe("a%2Fb");
  });

  it("walks ancestors back up, root first", () => {
    expect(ancestorKeysFromSymbolKey(ALPHA_RELAY)).toEqual([
      "rust::",
      "rust::pkg:edge-cases",
      "rust::pkg:edge-cases/mod:ambiguity",
      "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha",
    ]);
  });

  it("returns null for a key with no language prefix", () => {
    expect(parseSymbolKey("not-a-key")).toBeNull();
  });
});

describe("index construction", () => {
  it("indexes every projected node once, in tree order", () => {
    const index = buildSearchIndex(edgeCases.nodes);
    expect(index.documents).toHaveLength(edgeCases.nodes.length);
    expect(index.documents.map((document) => document.key)).toEqual(
      edgeCases.nodes.map((treeNode) => treeNode.key),
    );
    expect(index.documents.map((document) => document.order)).toEqual(
      edgeCases.nodes.map((_, position) => position),
    );
  });

  it("carries the real ancestor chain, not a synthesized label", () => {
    expect(documentFor(ALPHA_RELAY).ancestorNames).toEqual(["edge-cases", "ambiguity", "Alpha"]);
    expect(documentFor(BETA_RELAY).ancestorNames).toEqual(["edge-cases", "ambiguity", "Beta"]);
  });

  it("adds a searchable document for a resolved type outside the projection", () => {
    const index = buildSearchIndex([
      node({
        key: "rust::pkg:app/struct:Query",
        name: "Query",
        type_references: [
          {
            role: "declared_type",
            text: "ReadSource",
            target: { kind: "resolved", symbol_key: "rust::pkg:core/mod:io/struct:ReadSource" },
          },
        ],
      }),
    ]);

    const referenced = index.byKey.get("rust::pkg:core/mod:io/struct:ReadSource");
    expect(referenced).toBeDefined();
    expect(referenced?.projected).toBe(false);
    expect(referenced?.name).toBe("ReadSource");
    expect(referenced?.kind).toBe("struct");
    expect(referenced?.ancestorNames).toEqual(["core", "io"]);
    // It is searchable, but it is not a row: the projection is unchanged.
    expect(index.documents.filter((document) => document.projected)).toHaveLength(1);
  });

  it("does not index an external or unresolved reference at all", () => {
    const index = buildSearchIndex([
      node({
        key: "rust::pkg:app/struct:Query",
        name: "Query",
        type_references: [
          { role: "declared_type", text: "Vec", target: { kind: "external", moniker: "std::vec" } },
          { role: "return_type", text: "Mystery", target: { kind: "unresolved" } },
        ],
      }),
    ]);
    expect(index.documents).toHaveLength(1);
    expect(searchSymbols(index, "Mystery")).toEqual([]);
    expect(searchSymbols(index, "Vec")).toEqual([]);
  });

  it("classifies which references are navigable", () => {
    expect(
      isNavigableTypeReference({
        role: "declared_type",
        text: "RelayUrl",
        target: { kind: "resolved", symbol_key: RELAY_URL },
      }),
    ).toBe(true);
    expect(
      isNavigableTypeReference({
        role: "return_type",
        text: "PublishReceipt",
        target: { kind: "unresolved" },
      }),
    ).toBe(false);
    expect(
      isNavigableTypeReference({
        role: "declared_type",
        text: "Vec",
        target: { kind: "external", moniker: "std::vec::Vec" },
      }),
    ).toBe(false);
  });
});

describe("every promised field matches", () => {
  const index = buildSearchIndex(edgeCases.nodes);

  it("matches a symbol name", () => {
    expect(keysOf(searchSymbols(index, "RelayUrl"))).toContain(RELAY_URL);
  });

  it("matches an actual hierarchy path", () => {
    const results = searchSymbols(index, "ambiguity");
    expect(keysOf(results)).toContain(ALPHA_RELAY);
    const hit = results.find((result) => result.document.key === ALPHA_RELAY);
    expect(hit?.field).toBe("path");
  });

  it("matches a declaration kind", () => {
    const results = searchSymbols(index, "enum_variant");
    expect(results.length).toBeGreaterThan(0);
    expect(results.every((result) => result.document.kind === "enum_variant")).toBe(true);
  });

  it("matches a source-owned summary", () => {
    const results = searchSymbols(index, "websocket");
    expect(keysOf(results)).toEqual([RELAY_URL]);
    expect(results[0]?.field).toBe("summary");
  });

  it("matches a label", () => {
    const results = searchSymbols(index, "publish");
    const hit = results.find((result) => result.document.key === MANY_CHANGES);
    expect(hit).toBeDefined();
    expect(hit?.field).toBe("label");
    expect(hit?.document.labels).toContain("publish");
  });

  it("matches a normalized declaration shape", () => {
    const byReturnType = searchSymbols(index, "PublishError");
    expect(keysOf(byReturnType)).toContain(MANY_CHANGES);
    expect(
      byReturnType.find((result) => result.document.key === MANY_CHANGES)?.field,
    ).toBe("shape");

    // A modifier is part of the shape too.
    expect(keysOf(searchSymbols(index, "unsafe"))).toContain(MANY_CHANGES);
  });

  it("matches a declared type on a field", () => {
    const results = searchSymbols(index, "RelayUrl");
    expect(keysOf(results)).toContain(ALPHA_RELAY);
  });
});

describe("ranking", () => {
  const index = buildSearchIndex(edgeCases.nodes);

  it("prefers exact name, then prefix, then substring, then other fields", () => {
    const document = documentFor(RELAY_URL);
    expect(scoreTerm(document, "relayurl")?.score).toBe(100);
    expect(scoreTerm(document, "relay")?.score).toBe(80);
    expect(scoreTerm(document, "layurl")?.score).toBe(60);
    expect(scoreTerm(document, "edge-cases")?.score).toBe(40);
    expect(scoreTerm(document, "struct")?.score).toBe(30);
    expect(scoreTerm(document, "validated")?.score).toBe(25);
    expect(scoreTerm(document, "nothing-here")).toBeNull();
  });

  it("puts the exact name match first", () => {
    const results = searchSymbols(index, "relay");
    expect(results[0]?.document.name.toLowerCase()).toBe("relay");
  });

  it("ANDs multiple terms and scores by the weakest one", () => {
    const both = searchSymbols(index, "relay alpha");

    // Both terms hit `Alpha/field:relay` — `relay` as an exact name, `alpha`
    // in its actual path — so it scores its weakest term, 40, and leads.
    expect(both[0]?.document.key).toBe(ALPHA_RELAY);
    expect(both[0]?.score).toBe(40);

    // `Alpha` itself matches too: its name exactly, and `relay` only through
    // its summary. The weakest term is what ranks it, so it comes second and
    // an exact name match on one term cannot promote it past a stronger pair.
    expect(both[1]?.document.key).toBe("rust::pkg:edge-cases/mod:ambiguity/struct:Alpha");
    expect(both[1]?.score).toBe(25);

    // Nothing named `Beta` survives a query that also demands `alpha`.
    expect(keysOf(both)).not.toContain(BETA_RELAY);
    expect(searchSymbols(index, "relay nonexistent")).toEqual([]);
  });

  it("is a pure function of the index and the query", () => {
    const first = searchSymbols(index, "relay");
    const second = searchSymbols(index, "relay");
    expect(keysOf(second)).toEqual(keysOf(first));

    // And of the input nodes, not of this particular index object.
    const rebuilt = buildSearchIndex(edgeCases.nodes);
    expect(keysOf(searchSymbols(rebuilt, "relay"))).toEqual(keysOf(first));
  });

  it("breaks equal scores by tree order and never by iteration order", () => {
    const results = searchSymbols(index, "relay");
    const groups = new Map<number, number[]>();
    for (const result of results) {
      const bucket = groups.get(result.score) ?? [];
      bucket.push(result.document.order);
      groups.set(result.score, bucket);
    }
    for (const [, orders] of groups) {
      expect(orders).toEqual([...orders].sort((a, b) => a - b));
    }

    // Two documents on the same tier resolve by `order` alone.
    const alpha = documentFor(ALPHA_RELAY);
    const beta = documentFor(BETA_RELAY);
    const tie = (left: SearchDocument, right: SearchDocument): number =>
      compareResults(
        { document: left, score: 100, field: "name" },
        { document: right, score: 100, field: "name" },
      );
    expect(alpha.order).toBeLessThan(beta.order);
    expect(tie(alpha, beta)).toBeLessThan(0);
    expect(tie(beta, alpha)).toBeGreaterThan(0);
    expect(tie(alpha, alpha)).toBe(0);
  });

  it("ranks over every symbol even when the result list is capped", () => {
    const capped = searchSymbols(index, "e", { limit: 3 });
    const uncapped = searchSymbols(index, "e", { limit: -1 });
    expect(capped).toHaveLength(3);
    expect(uncapped.length).toBeGreaterThan(3);
    expect(keysOf(capped)).toEqual(keysOf(uncapped).slice(0, 3));
  });

  it("returns nothing for an empty query rather than everything", () => {
    expect(searchSymbols(index, "")).toEqual([]);
    expect(searchSymbols(index, "   ")).toEqual([]);
    expect(queryTerms("  Two  Terms ")).toEqual(["two", "terms"]);
  });
});

describe("equal short names stay distinguishable", () => {
  const index = buildSearchIndex(edgeCases.nodes);

  it("gives each same-named result its own real ancestor context", () => {
    const results = searchSymbols(index, "relay").filter(
      (result) => result.document.name === "relay",
    );
    expect(results.length).toBeGreaterThan(1);

    const contexts = results.map((result) => ancestorContext(result.document));
    expect(new Set(contexts).size).toBe(contexts.length);
    expect(contexts).toContain("edge-cases › ambiguity › Alpha");
    expect(contexts).toContain("edge-cases › ambiguity › Beta");
  });

  it("names a result for assistive technology with its ancestry", () => {
    expect(resultAccessibleName(documentFor(ALPHA_RELAY))).toBe(
      "relay, field in edge-cases, ambiguity, Alpha",
    );
  });

  it("says plainly when a result is outside the reviewed tree", () => {
    const index2 = buildSearchIndex([
      node({
        key: "rust::pkg:app/struct:Query",
        name: "Query",
        type_references: [
          {
            role: "declared_type",
            text: "ReadSource",
            target: { kind: "resolved", symbol_key: "rust::pkg:core/struct:ReadSource" },
          },
        ],
      }),
    ]);
    const referenced = index2.byKey.get("rust::pkg:core/struct:ReadSource");
    expect(referenced).toBeDefined();
    expect(resultAccessibleName(referenced as SearchDocument)).toContain(
      "outside the reviewed tree",
    );
  });
});

describe("search is a lens and nothing more", () => {
  it("cannot reach a decision, a digest, or readiness", () => {
    const before = JSON.stringify(nip29);
    const index = buildSearchIndex(nip29.nodes);

    for (const query of ["relay", "publish", "struct", "", "  ", "no such symbol anywhere"]) {
      searchSymbols(index, query);
    }

    expect(JSON.stringify(nip29)).toBe(before);
    // The documents carry no item id, no digest, and no decision, so nothing
    // downstream of them can change one either.
    for (const document of index.documents) {
      expect(Object.keys(document)).not.toContain("item_id");
      expect(Object.keys(document)).not.toContain("digest");
      expect(Object.keys(document)).not.toContain("decision");
    }
  });
});

describe("performance on the large surface", () => {
  const here = dirname(fileURLToPath(import.meta.url));
  const archive = join(here, "..", "..", "fixtures", "large-surface.json.gz");
  const large = (
    JSON.parse(gunzipSync(readFileSync(archive)).toString("utf8")) as { session: SessionView }
  ).session;

  it("stays usable on tens of thousands of symbols", () => {
    expect(large.nodes.length).toBeGreaterThan(35_000);

    const buildStart = performance.now();
    const index = buildSearchIndex(large.nodes);
    const buildMs = performance.now() - buildStart;

    expect(index.documents.length).toBeGreaterThanOrEqual(large.nodes.length);

    // Prefix-typing a name is the worst realistic case: the first keystrokes
    // match almost everything, so every document is scored and sorted.
    const queries = ["r", "re", "rel", "relay", "relay url", "struct", "zzzz"];
    let slowest = 0;
    for (const query of queries) {
      const start = performance.now();
      const results = searchSymbols(index, query, { limit: DEFAULT_SEARCH_LIMIT });
      const elapsed = performance.now() - start;
      slowest = Math.max(slowest, elapsed);
      expect(results.length).toBeLessThanOrEqual(DEFAULT_SEARCH_LIMIT);
    }

    // Generous bounds: this asserts the implementation is not accidentally
    // quadratic, not that a particular machine is fast.
    expect(buildMs).toBeLessThan(4_000);
    expect(slowest).toBeLessThan(1_500);
  });

  it("keeps the ordering deterministic at that size", () => {
    const index = buildSearchIndex(large.nodes);
    expect(keysOf(searchSymbols(index, "relay"))).toEqual(
      keysOf(searchSymbols(buildSearchIndex(large.nodes), "relay")),
    );
  });
});

/**
 * Pure formatting for the inspector's facts. No React, no state, no I/O.
 *
 * Everything here turns a server-owned string into a *presentation* of that
 * same string. Nothing here invents a value, rewrites one, or drops one.
 */

import type { SymbolKind, TypeReference, Visibility } from "./deps";

/**
 * How an absent value reads. Rendering the literal string "null" would state a
 * value that was never there.
 */
export const ABSENT_VALUE_TEXT = "not present";

/** A symbol kind as prose: `enum_variant` reads `enum variant`. */
export function kindLabel(kind: SymbolKind): string {
  return kind.replace(/_/g, " ");
}

/**
 * Visibility as it belongs in the facts list, or `null` when it says nothing.
 * `unspecified` is the core's "the language did not state one"; printing it
 * would add a row that carries no judgement.
 */
export function visibilityLabel(visibility: Visibility): string | null {
  return visibility === "unspecified" ? null : visibility;
}

/** One piece of a fact value: either inert text or a candidate type name. */
export type FactToken =
  | { kind: "text"; text: string }
  | { kind: "identifier"; text: string };

const IDENTIFIER = /[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*/g;

/**
 * Split a rendered one-line value into inert text and identifier candidates.
 *
 * The identifiers are only *candidates*: whether one becomes a navigable
 * control is decided by a resolver, never by this function. `private` and
 * `public` tokenize exactly like `RelayUrl` does; only the resolver knows that
 * two of them are not types.
 */
export function tokenizeFactValue(value: string): FactToken[] {
  const tokens: FactToken[] = [];
  let cursor = 0;
  IDENTIFIER.lastIndex = 0;

  for (
    let match = IDENTIFIER.exec(value);
    match !== null;
    match = IDENTIFIER.exec(value)
  ) {
    if (match.index > cursor) {
      tokens.push({ kind: "text", text: value.slice(cursor, match.index) });
    }
    tokens.push({ kind: "identifier", text: match[0] });
    cursor = match.index + match[0].length;
  }

  if (cursor < value.length) {
    tokens.push({ kind: "text", text: value.slice(cursor) });
  }
  return tokens;
}

/**
 * Maps a type name as it appears inside a fact value to the canonical symbol
 * key it names, or `null` when nothing resolves it.
 *
 * Returning `null` is the normal case and is not an error: external and
 * unresolved types stay readable, non-interactive text.
 */
export type TypeResolver = (name: string) => string | null;

/** A resolver that resolves nothing. Every type name stays plain text. */
export const resolveNothing: TypeResolver = () => null;

/**
 * Build a resolver from the type references the server attached to the selected
 * symbol.
 *
 * Only `resolved` targets are indexed — `external` and `unresolved` references
 * must stay plain text per the wire contract. A reference whose text names
 * exactly one identifier (`RelayUrl`, `crate::relay::RelayUrl`) also indexes
 * that identifier and its last path segment, so the bare name inside a value
 * links. A reference whose text names several (`Option<RelayUrl>`) indexes only
 * its exact text: guessing which of the several the key refers to would attach
 * the wrong destination to a real type name, which is worse than no link.
 *
 * This only ever knows the *current* symbol's references. Values from the
 * before side of a diff belong to the previous surface, so a caller that can
 * resolve against the whole session should pass its own resolver to the
 * inspector instead.
 */
export function buildTypeResolver(references: TypeReference[]): TypeResolver {
  const byName = new Map<string, string>();

  for (const reference of references) {
    if (reference.target.kind !== "resolved") continue;
    const key = reference.target.symbol_key;
    const text = reference.text.trim();
    if (text.length === 0) continue;

    if (!byName.has(text)) byName.set(text, key);

    const identifiers = text.match(IDENTIFIER) ?? [];
    if (identifiers.length !== 1) continue;

    const only = identifiers[0];
    if (only === undefined) continue;
    if (!byName.has(only)) byName.set(only, key);

    const segments = only.split("::");
    const last = segments[segments.length - 1];
    if (last !== undefined && !byName.has(last)) byName.set(last, key);
  }

  return (name) => byName.get(name.trim()) ?? null;
}

/** Compose resolvers, first non-null wins. Used to layer session-wide over local. */
export function firstResolver(...resolvers: TypeResolver[]): TypeResolver {
  return (name) => {
    for (const resolve of resolvers) {
      const key = resolve(name);
      if (key !== null) return key;
    }
    return null;
  };
}

/** One rendered span of a fact value. */
export type FactSpan =
  | { kind: "text"; text: string }
  | { kind: "link"; text: string; symbolKey: string };

/**
 * Turn one side of a canonical change into spans, marking the parts that are
 * navigable type names.
 *
 * A value that resolves *as a whole* becomes a single link, so
 * `Option<RelayUrl>` stays one control rather than fragmenting into two. Only
 * when the whole value does not resolve are its identifiers considered
 * individually.
 */
export function toFactSpans(value: string, resolve: TypeResolver): FactSpan[] {
  const whole = resolve(value);
  if (whole !== null) {
    return [{ kind: "link", text: value, symbolKey: whole }];
  }

  return tokenizeFactValue(value).map((token) => {
    if (token.kind === "text") return token;
    const key = resolve(token.text);
    return key === null
      ? { kind: "text" as const, text: token.text }
      : { kind: "link" as const, text: token.text, symbolKey: key };
  });
}

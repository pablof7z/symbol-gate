/**
 * Session payloads for the end-to-end harness.
 *
 * # Where the data comes from
 *
 * The four `blocked-*.json` fixtures are served verbatim: a `BlockingView` is
 * unchanged by the declaration redesign, and those are real payloads the core
 * produced.
 *
 * The *session* fixtures are not yet regenerated — they still carry `presence`,
 * `item_id`, `items` and `readiness`, none of which exist on the wire any more.
 * Their hierarchies, names, kinds, shapes and type references are untouched by
 * the redesign, so those are read through {@link fixtureNodes} and the fields
 * the current wire adds are filled in here. Everything about *what is signed*
 * comes from this file, never from a fixture.
 *
 * Nothing here invents a symbol: the tree a spec sees is the tree a real
 * extractor produced. What it invents is one plausible declaration string per
 * reviewable row, because the fixtures predate declarations existing at all.
 */

import { gunzipSync } from "node:zlib";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { fixtureNodes, policy, session } from "../../src/testing/session.ts";
import type { MemberView, SessionResponse, SessionView, SymbolKind, TreeNode } from "./wire.ts";

/** Every fixture `frontend/fixtures/` publishes, by the name tests use. */
export const FIXTURE_NAMES = [
  "rust-nip29",
  "rust-baseline",
  "typescript-app",
  "ready-to-sign",
  "edge-cases",
  "large-surface",
  "blocked-baseline",
  "blocked-coverage",
  "blocked-extraction",
  "blocked-trusted-key",
] as const;

/** A fixture that `loadFixture` can resolve. */
export type FixtureName = (typeof FIXTURE_NAMES)[number];

/** `frontend/fixtures`, resolved from this file rather than from `cwd`. */
const FIXTURE_DIR = fileURLToPath(new URL("../../fixtures/", import.meta.url));

/**
 * Parsed fixtures, keyed by name.
 *
 * Cached because `large-surface` is 40 343 nodes and re-parsing it per test
 * would dominate the run. Callers never receive this object: {@link loadSession}
 * hands out a structural copy so one test's mutations cannot reach another's.
 */
const cache = new Map<FixtureName, SessionResponse>();

/** Read one fixture as the `SessionResponse` the server would send. */
export function loadFixture(name: FixtureName): SessionResponse {
  const cached = cache.get(name);
  if (cached !== undefined) return cached;

  const parsed = adapt(name, readFixtureJson(name));
  cache.set(name, parsed);
  return parsed;
}

/**
 * A fresh, independently mutable `SessionView` from a `ready` fixture.
 *
 * Throws on a `blocked` fixture: a caller that wanted the blocking screen wants
 * {@link loadFixture}, and silently handing back an empty session would turn a
 * wiring mistake into a passing test.
 */
export function loadSession(name: FixtureName): SessionView {
  const response = loadFixture(name);
  if (response.state !== "ready") {
    throw new Error(`fixture ${name} is a blocked response, not a session`);
  }
  return structuredClone(response.session);
}

/**
 * The declaration text for one reviewable row.
 *
 * Deterministic and derived only from the node, so a spec can predict exactly
 * what the extension will be asked to sign, and so re-serving the same fixture
 * produces the same bytes. It is not real source: the point of a declaration in
 * these tests is that it is a *specific string* the browser must carry through
 * untouched, not that it parses.
 */
export function declarationFor(node: TreeNode): string {
  const shape = node.shape;
  const parts = [...shape.modifiers, node.kind, node.name];
  if (node.members.length > 0) {
    // The members are inside the signed text, which is the whole reason
    // approving the owner covers them.
    parts.push(`(${node.members.map((member) => member.name).join(", ")})`);
  }
  if (shape.declared_type !== undefined) parts.push(`: ${shape.declared_type}`);
  if (shape.return_type !== undefined) parts.push(`-> ${shape.return_type}`);
  if (shape.payload !== undefined) parts.push(shape.payload);
  if (shape.bounds.length > 0) parts.push(`where ${shape.bounds.join(" + ")}`);
  return parts.join(" ");
}

function readFixtureJson(name: FixtureName): unknown {
  // The gzipped fixture is the only one whose on-disk name differs.
  const gzipped = `${FIXTURE_DIR}${name}.json.gz`;
  const plain = `${FIXTURE_DIR}${name}.json`;
  try {
    return JSON.parse(gunzipSync(readFileSync(gzipped)).toString("utf8")) as unknown;
  } catch {
    return JSON.parse(readFileSync(plain, "utf8")) as unknown;
  }
}

/**
 * Which child kinds a declaration contains rather than declares.
 *
 * Mirrors `hosts_member` in `crates/symbol-gate-core/src/declaration.rs`. It is
 * duplicated here rather than imported because the harness must not load the
 * core, and it is small enough that the duplication is visible: a parameter
 * belongs to the callable it is declared in, a variant to its enum or union,
 * and a field to the type that holds it.
 */
function hostsMember(owner: SymbolKind, child: SymbolKind): boolean {
  const CALLABLE: SymbolKind[] = ["function", "method", "constructor", "macro"];
  const VARIANT_OWNER: SymbolKind[] = ["enum", "union"];
  const FIELD_OWNER: SymbolKind[] = ["struct", "class", "interface", "union"];

  if (CALLABLE.includes(owner)) {
    return child === "parameter" || child === "type_parameter" || child === "lifetime_parameter";
  }
  if (VARIANT_OWNER.includes(owner) && child === "enum_variant") return true;
  return FIELD_OWNER.includes(owner) && child === "field";
}

/**
 * Bring a fixture up to the shape `docs/REVIEW-API.md` specifies.
 *
 * A blocked fixture passes through untouched. A session fixture keeps its
 * hierarchy, loses everything the redesign removed, and — the part that matters
 * most — **folds its member rows into their owners**, because the real server
 * does. A parameter, a variant and a field have no row: they sit inside the
 * declaration text that owns them, so approving the owner covers them and
 * nothing is ever signed twice.
 *
 * Each remaining reviewable row gains the `symbol` and `declaration` a
 * signature is built from, and nothing starts out signed — a spec that wants
 * stored evidence signs for it.
 */
function adapt(name: FixtureName, raw: unknown): SessionResponse {
  const document = raw as { state?: string };
  if (document.state === "blocked") return raw as SessionResponse;

  const all = fixtureNodes(raw);
  const byKey = new Map(all.map((node) => [node.key, node]));

  const membersOf = new Map<string, MemberView[]>();
  const folded = new Set<string>();
  for (const node of all) {
    if (node.parent_key === null) continue;
    const owner = byKey.get(node.parent_key);
    if (owner === undefined || !hostsMember(owner.kind, node.kind)) continue;
    folded.add(node.key);
    const list = membersOf.get(owner.key) ?? [];
    list.push({
      key: node.key,
      name: node.name,
      kind: node.kind,
      shape: node.shape,
      summary: node.summary,
      type_references: node.type_references,
    });
    membersOf.set(owner.key, list);
  }

  const nodes = all
    .filter((node) => !folded.has(node.key))
    .map((node) => {
      const members = membersOf.get(node.key) ?? [];
      const withMembers: TreeNode = {
        ...node,
        members,
        // A row whose only children were folded in is a leaf now.
        has_children: all.some(
          (other) => other.parent_key === node.key && !folded.has(other.key),
        ),
      };
      return withMembers.reviewable
        ? { ...withMembers, symbol: node.key, declaration: declarationFor(withMembers) }
        : withMembers;
    });

  return {
    state: "ready",
    schema_version: 1,
    api_version: 1,
    session: session(nodes, {
      repository: { id: `sg-${name}`, display_name: name },
      policy: policy(),
    }),
  };
}

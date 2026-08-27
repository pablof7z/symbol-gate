/**
 * Typed builders for review sessions, for unit tests.
 *
 * # Why not the fixtures
 *
 * `frontend/fixtures/` holds real `SessionResponse` documents generated from
 * the core, and the four `blocked-*.json` ones are still exactly what the
 * server sends — tests that need a blocking screen read those. The six
 * *session* fixtures still carry the pre-declaration wire shape (`presence`,
 * `item_id`, `items`, `readiness`, `revision`), so a unit test that read one
 * today would be asserting against a payload the server can no longer produce.
 *
 * Until they are regenerated, session-shaped test data comes from here. These
 * builders return real `SessionView`/`TreeNode` values, so the compiler is what
 * keeps them from drifting from `src/api/types.ts` — the same guarantee the
 * fixtures gave, enforced at build time rather than by regeneration.
 *
 * Nothing here invents behaviour: every builder takes a plain overrides object
 * and fills the remaining required fields with the emptiest legal value.
 */

import type {
  MemberView,
  PolicyState,
  SessionResponse,
  SessionView,
  Shape,
  SignedEvent,
  TreeNode,
  UnsignedEvent,
} from "@/api/types";

/** The emptiest legal shape: a declaration that declares nothing extra. */
export function shape(overrides: Partial<Shape> = {}): Shape {
  return { form: "unclassified", modifiers: [], bounds: [], ...overrides };
}

/**
 * A projected row.
 *
 * `key` is the only required field. A row is context by default — not
 * reviewable, nothing to sign — because that is the shape most rows in a real
 * session have, and a test that wants a signable row should have to say so.
 */
export function node(key: string, overrides: Partial<TreeNode> = {}): TreeNode {
  return {
    key,
    parent_key: null,
    name: key.split(/[/:]/).pop() ?? key,
    kind: "function",
    visibility: "public",
    summary: null,
    shape: shape(),
    type_references: [],
    labels: [],
    generated: false,
    has_children: false,
    members: [],
    extended_documentation: null,
    doc_links: [],
    reviewable: false,
    symbol: null,
    declaration: null,
    signed: false,
    question: null,
    note: null,
    ...overrides,
  };
}

/**
 * A row a human approves on its own.
 *
 * `symbol` and `declaration` are derived from the key unless overridden,
 * because the invariant that matters is that a reviewable row has both: the
 * store builds one event per selected row from exactly those two fields, and a
 * row missing either is silently unsignable.
 */
export function reviewableNode(key: string, overrides: Partial<TreeNode> = {}): TreeNode {
  const name = overrides.name ?? key.split(/[/:]/).pop() ?? key;
  return node(key, {
    reviewable: true,
    symbol: key,
    declaration: `fn ${name}()`,
    ...overrides,
  });
}

/** A part of a declaration: a parameter, a variant, a field. */
export function member(key: string, overrides: Partial<MemberView> = {}): MemberView {
  return {
    key,
    name: key.split(/[/:]/).pop() ?? key,
    kind: "parameter",
    shape: shape({ form: "parameter_decl" }),
    summary: null,
    type_references: [],
    ...overrides,
  };
}

/** The policy in force. Excludes nothing and is unsigned unless overridden. */
export function policy(overrides: Partial<PolicyState> = {}): PolicyState {
  return {
    digest: "0".repeat(64),
    signed: false,
    review: { excluded_kinds: [], exclude_non_public: false },
    ...overrides,
  };
}

/** A complete review surface over the given rows, in the order given. */
export function session(nodes: TreeNode[], overrides: Partial<SessionView> = {}): SessionView {
  return {
    repository: { id: "repo-under-test", display_name: "repo" },
    policy: policy(),
    nodes,
    ...overrides,
  };
}

/** The `state: "ready"` response the client returns for {@link session}. */
export function readyResponse(view: SessionView): SessionResponse {
  return { state: "ready", schema_version: 1, api_version: 1, session: view };
}

/**
 * A plausible signature over exactly the event handed over.
 *
 * The values are structurally valid and cryptographically meaningless. Whether
 * a signature is genuine is the local process's judgement, and the Rust
 * contract suite is where that is exercised against real BIP-340 — a browser
 * test that "verified" one here would be asserting its own arithmetic.
 */
export function signedEvent(event: UnsignedEvent, at = 0): SignedEvent {
  const hex = (n: number, width: number) => n.toString(16).padStart(width, "0");
  return {
    ...event,
    id: hex(at, 64),
    pubkey: "b".repeat(64),
    sig: "c".repeat(128),
  };
}

// ---------------------------------------------------------------------------
// Reading the session fixtures that have not been regenerated yet
// ---------------------------------------------------------------------------

/**
 * The subset of a fixture node the redesign did not touch.
 *
 * Names, kinds, visibilities, summaries, shapes, type references, labels and
 * the `parent_key`/`has_children` hierarchy mean exactly what they always did,
 * so a test about *rendering* is still better served by real extractor output
 * than by a hand-written shape. What changed is which symbols get a row and
 * what a signature covers, and none of that is read from here.
 */
interface FixtureNode {
  key: string;
  parent_key: string | null;
  name: string;
  kind: TreeNode["kind"];
  visibility: TreeNode["visibility"];
  summary: string | null;
  shape: Shape;
  type_references: TreeNode["type_references"];
  labels: string[];
  generated: boolean;
  has_children: boolean;
  extended_documentation: string | null;
  doc_links: TreeNode["doc_links"];
  /** The old wire's flag. Still means "a human approves this on its own". */
  reviewable: boolean;
}

/**
 * Adapt one fixture's nodes to the current `TreeNode`.
 *
 * Every field the current wire adds is filled in from the fixture where it can
 * be — a reviewable row gets a `symbol` and a `declaration` derived from its
 * key and name — and left at its emptiest legal value where it cannot. Nothing
 * here is a claim about what the server would send for those fields; a test
 * that asserts on signing state must build its nodes instead.
 *
 * Member kinds are **not** folded into their owners here. The server does that
 * (`hosts_member`), so a fixture predating the change still carries them as
 * rows; a test about the member path builds its own nodes.
 */
export function fixtureNodes(raw: unknown): TreeNode[] {
  const document = raw as { session: { nodes: FixtureNode[] } };
  return document.session.nodes.map((n) =>
    node(n.key, {
      parent_key: n.parent_key,
      name: n.name,
      kind: n.kind,
      visibility: n.visibility,
      summary: n.summary,
      shape: n.shape,
      type_references: n.type_references,
      labels: n.labels,
      generated: n.generated,
      has_children: n.has_children,
      extended_documentation: n.extended_documentation,
      doc_links: n.doc_links,
      reviewable: n.reviewable,
      ...(n.reviewable ? { symbol: n.key, declaration: `${n.kind} ${n.name}` } : {}),
    }),
  );
}

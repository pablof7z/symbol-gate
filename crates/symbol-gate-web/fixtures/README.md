# Review-session fixtures

Each file here is one complete `SessionResponse` document, exactly as
`GET /api/v1/session` returns it, valid against `docs/REVIEW-API.md`. They are the
shared input for Rust unit tests, React component tests, Playwright runs, visual
regression, and the performance budget.

**These are not repository fixtures.** `fixtures/` at the repository root holds
small *source repositories* (`rust-basic`, `ts-basic`) that the core extracts and
diffs; it is owned by the core build. What lives here is the *result* of a review
session over such a repository — already projected, already diffed, already
decided. The two directories never contain the same kind of thing.

`frontend/fixtures/` holds symbolic links to these exact files, so there is one
copy and it cannot drift. Edit the file here; the frontend sees it immediately.

## The fixtures

| file | nodes | items | what it is for |
|---|---|---|---|
| `rust-nip29.json` | 64 | 38 | The worked `nmp-nip29` hierarchy from design.md § Symbol tree, fleshed out. The default fixture for tree, inspector, decision, notes, label, and type-navigation work. Tasks 4.6, 5.2–5.6, 7.1–7.2, 11.6, 12.1–12.5. |
| `rust-baseline.json` | 57 | 57 | `mode: "baseline"`, no previous surface, every item an addition. Drives the `Sign baseline` wording and the single grandfathering confirmation. Tasks 10.6, 12.10. |
| `typescript-app.json` | 29 | 23 | The same review model over TypeScript: namespaces, classes, interfaces, properties, overloaded methods, union aliases, generics. Proves task 12.12 — the hierarchy, decision, notes, and signing model is unchanged across languages. |
| `ready-to-sign.json` | 64 | 38 | The `rust-nip29` surface with every item approved: `readiness.ready: true`, `blocking_reason: null`. The signing-enabled state. Tasks 10.2, 10.3, 12.10. |
| `policy-only-change.json` | 57 | 0 | A consequential policy edit that produced **no symbol change at all**: nothing pending, `Sign` enabled, and only `policy.changed_since_signed` between the reviewer and signing something they were never shown. `changed_fields` names real `Policy` paths. |
| `edge-cases.json` | 558 | 31 | The shapes that break tree components. Task 5.7, 6.3, 11.1–11.3. See below. |
| `large-surface.json.gz` | 41,153 | 2,980 | The performance fixture (task 11.7): tens of thousands of canonical symbols and thousands of review items, generated, not hand-written. |
| `blocked-extraction.json` | — | — | `state: "blocked"`, `extraction_failed`. Task 2.6. |
| `blocked-coverage.json` | — | — | `state: "blocked"`, `coverage_uncovered`. Task 2.6. |
| `blocked-baseline.json` | — | — | `state: "blocked"`, `approval_evidence_invalid`. Task 2.6. |
| `blocked-trusted-key.json` | — | — | `state: "blocked"`, `trusted_key_missing`. Task 2.6. |

### What `rust-nip29.json` covers

Kinds: package, module, struct, enum, trait, type alias, function, method, field,
property, constant, static, enum variant (with and without a payload), type
parameter, lifetime parameter, parameter.

Operations: 21 additions, 10 changes, 7 removals — including `mod:legacy`, a whole
removed subtree shown in its former actual location, and `struct:RelayUrl/field:port`,
a single removal shown under a parent that is still current.

Changed canonical fields, across the changed items: `labels`, `parent_key`,
`position_within_parent`, `resolved_type_references`, `shape.arity`, `shape.bounds`,
`shape.declared_type`, `shape.modifiers`, `shape.payload`, `shape.return_type`,
`summary`, `visibility`. `method:send` carries three at once; every addition carries
none.

`parent_key` changes without the key changing: `mod:cursor` entered the surface, so
`struct:Cursor` reattached one level deeper while keeping its canonical identity.

Decisions: 30 pending, 6 approved, 2 `feedback_requested` with a `feedback.message`,
and one item (`struct:SimpleGroup`) carrying `carried_feedback` from a superseded
digest.

Completeness: `struct:KeyFingerprint` is a new context-bearing symbol with no
source-owned summary — `completeness: {state: "missing_summary"}`, `approvable: false`,
still visible in the tree, and named in `readiness.incomplete`.

Type references: `RelayUrl`, `GroupId`, `PublicKey`, `PublishRequest`, `EventId`, and
`SimpleGroup` resolve to real nodes; `serde::Serialize` is `external`;
`TimestampMillis` is `unresolved`. Labels `groups` and `publish` sit on real symbols
and never on a container of their own.

### What `edge-cases.json` covers

- a 169-character identifier and a 475-character summary (truncation);
- names containing `/`, `#`, `:`, and `%`, plus one whose name is a complete forged
  key — all escaped in the key, so none of them forges hierarchy;
- `Café` precomposed (U+00E9) and decomposed (`e` + U+0301) as two distinct symbols,
  a Greek identifier, and Hebrew and Arabic right-to-left names;
- `struct:WideRelayTable` with 500 direct children (virtualization);
- a chain 20 levels deep, `Deepest` at `aria-level` 20;
- `Alpha::relay` and `Beta::relay`: identical short names in different parents;
- `struct:Reattached`, whose `parent_key` is the package while its key still names
  the filtered-out `mod:internal` — a tree that nests by key text puts this row in
  the wrong place;
- an item with an empty `changes` array and one with seven;
- `enum:Undocumented`, which owes a summary and lacks it, beside `variant:Silent` and
  several parameters, which owe none and lack one too.

## Regenerating `large-surface.json.gz`

`generate.rs` is a standalone, dependency-free program. It is deliberately not part
of the crate: Vitest and Playwright must never need a Rust toolchain, so the output
is committed and only regeneration needs `rustc`.

```sh
rustc -O --edition 2021 crates/symbol-gate-web/fixtures/generate.rs -o /tmp/sg-generate
/tmp/sg-generate crates/symbol-gate-web/fixtures/large-surface.json
gzip -9 -n -f crates/symbol-gate-web/fixtures/large-surface.json
```

Every choice comes from one seeded xorshift, so two runs on two machines produce
byte-identical output. `gzip -n` drops the timestamp, so the archive is
reproducible too.

Uncompressed it is 23.7 MiB, which is too large to commit; gzipped it is 1.20 MiB,
so **only the `.gz` is committed**. Loading it takes two lines:

```ts
import { gunzipSync } from "node:zlib";
import { readFileSync } from "node:fs";
const large = JSON.parse(gunzipSync(readFileSync("fixtures/large-surface.json.gz")).toString());
```

Its shape: 41,153 nodes across 25 packages, maximum depth 10, widest sibling list
over 400, and 2,980 review items (2,069 added, 659 changed, 252 removed; 2,081
pending, 598 approved, 301 with feedback, 5 blocked on a missing summary), with
8,633 resolved type references, 22 external and 33 unresolved.

## Validating

`generate.rs` doubles as the validator, for the same reason it is dependency-free:
whoever edits a fixture must be able to check it.

```sh
rustc -O --edition 2021 crates/symbol-gate-web/fixtures/generate.rs -o /tmp/sg-generate
/tmp/sg-generate --check crates/symbol-gate-web/fixtures/*.json
gzip -dc crates/symbol-gate-web/fixtures/large-surface.json.gz | /tmp/sg-generate --check -
```

### Invariants it enforces

Structure

- every non-root node's `parent_key` names another node in the same array;
- `has_children` is true exactly when some node names this one as its parent;
- pre-order: a node always appears after its parent, and every subtree is
  contiguous — checked by requiring each node's parent to be an ancestor that is
  still open;
- keys are unique.

Keys

- `<language>::<segment>/<segment>/…`, each segment `<kind-tag>:<name>` with an
  optional `#<disambiguator>`;
- the segment's kind tag matches the node's `kind`, and the unescaped segment name
  matches the node's `name`;
- `/`, `#`, `:`, and `%` appear inside a name only as `%2F`, `%23`, `%3A`, `%25`.

Items

- `item_id !== null` exactly when `reviewable === true`;
- every `items[].id` appears exactly once among the nodes' `item_id`s, and every
  node's `item_id` has a matching item;
- `id` is `item-` plus the first 16 characters of `digest`, and `digest` is 64
  lowercase hex;
- an item's `symbol_key` names a node that carries that item's id;
- `operation === "removed"` exactly when the node's `presence === "removed"`;
- `changes` is empty unless `operation === "changed"`, is sorted by field name, and
  no entry lists identical or doubly-absent values;
- `approvable` mirrors `completeness.state === "complete"`;
- `missing_summary` names a node that is context-bearing and has no summary;
- `feedback` is present exactly when `decision === "feedback_requested"`;
- `note_path` is `.symbol-gate/notes/<first 32 hex of sha256(symbol_key)>.md`.

Enumerations — every value is a member of the contract's union: `SymbolKind`,
`Visibility`, `ShapeForm`, `TypeRefRole`, `DiffOp`, `Decision`, `presence`, `mode`,
`completeness.state`, `target.kind`, and `blocking.code` against
`symbol_gate_core::ErrorCode`'s wire strings. `shape.form` must also be the form
that node's `kind` implies.

Type references — every `resolved` target names a node in the same projection;
`external` targets carry a moniker; `unresolved` targets carry nothing else.

Policy — `policy.digest` is 64 lowercase hex, `changed_since_signed` is a boolean,
`changed_fields` is a list of non-empty field names, and it is empty whenever
`changed_since_signed` is false. The retired `policy_digest` field must be absent.
An empty `nodes` array is accepted only when `items` is empty too.

Readiness — `pending`, `feedback_requested`, and `incomplete` match the item set
exactly; `ready` is true exactly when all three are empty; `blocking_reason` is
present exactly when `ready` is false.

Envelope — `schema_version` and `api_version` are 1; a `ready` response carries only
`session` and a `blocked` response only `blocking`; a blocked `remedy` is null or a
runnable `symbol-gate …` command; `repository.display_name` is a bare directory
name, never a path.

Baseline — a `mode: "baseline"` session has only additions and no removed nodes.

## Carried approvals

`docs/REVIEW-API.md` § *Carried approvals must be visually distinct* is a
presentation rule with no wire field: the client remembers, in memory only, which
digests it approved in this sitting, and renders every other `approved` item as
*carried*. No fixture can carry that state, and none tries to. `ready-to-sign.json`
is the fixture for it: loaded fresh, all 38 of its approvals are carried, which is
exactly the case the rule exists for.

## Conventions the contract left open

- **Top-level nodes carry `parent_key: null`.** The projection does not include the
  bare `rust::` / `ts::` language root as a row, so the outermost package or
  repository is a root.
- **`shape` sub-fields are omitted when absent** rather than sent as `null`, matching
  `Shape`'s `skip_serializing_if`. `modifiers` and `bounds` are always present, even
  when empty.
- **`changes` omits the umbrella `shape` field** that `changed_fields` emits alongside
  its dotted sub-names; only the specific `shape.*` rows appear, because those are the
  ones with a rendered before/after.
- **`name` and `kind` never appear in `changes`.** Both are part of the canonical key,
  and diff items are matched by key, so a change to either is a removal plus an
  addition. No fixture fabricates one.
- **Digests are deterministic but synthetic.** An item's `digest` is
  `sha256("<operation>|<symbol_key>")` and the surface and policy digests are
  `sha256` of a fixture-specific string. They are well-formed and stable, but they
  are not the core's canonical digests, which hash the full before/after nodes.
- **Node order within a parent is fixed by the fixture, not by a sorting rule.**
  Only pre-order and subtree contiguity are contractual; do not assume siblings are
  alphabetical.
- **`local` and `other` never appear.** `SymbolKindPolicy::default()` excludes both,
  so a fixture that contained them would be describing a policy no repository has
  by default. Every other `SymbolKind` appears in at least one fixture.

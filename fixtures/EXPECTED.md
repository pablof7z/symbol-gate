# Expected extraction — the integration oracle

What a correct extraction must contain for `rust-basic` and `ts-basic`, and what
each mutation must do to it. Every list here was produced by running the real
indexer on the real fixture and projecting its output; nothing is hand-guessed.
See `INDEXER-NOTES.md` for how the raw SCIP output gets there.

## How to read the keys

Keys are given in **canonical-key shape**, not as literal strings to compare:

```
<language>::<kind-tag>:<name>/<kind-tag>:<name>/...
```

matching `SymbolKey::child` in `crates/symbol-gate-core/src/symbol.rs`, with `/`,
`#`, `:` and `%` percent-escaped inside a name. Assert the **kind, name and
parent chain**; the exact rendering of a module name is the extractor worker's
call, and this document should be re-derived rather than argued with if that
choice differs.

## Adapter decisions this oracle assumes

These are not free choices — each is forced by something the indexer does or does
not report, documented in `INDEXER-NOTES.md`. If the extractor makes a different
choice, this whole file changes.

1. **A crate/package is a node**, synthesized from the package name in the SCIP
   symbol string. Neither indexer emits a package symbol.
2. **The Rust crate-root module (`crate/`) folds into its package node** and
   supplies its summary from the crate's `//!` documentation. Otherwise every
   crate would produce a nameless module child.
3. **Rust `impl` blocks fold away.** `query/impl#[ReadRequest]route().` becomes
   `struct:ReadRequest/method:route`; `query/impl#[ReadRequest][Planner]plan().`
   becomes `struct:ReadRequest/method:plan`. The impl-block symbols themselves —
   `kind: TypeAlias`, empty `display_name` — are dropped.
4. **`self`, `let` bindings and closure parameters are dropped.** For Rust the
   test is membership in the parent callable's own `signature_documentation`; for
   TypeScript it is simply that declared parameters have global symbols and
   locals are `local N`.
5. **The synthetic `Self` type parameter rust-analyzer attaches to a trait is
   dropped.**
6. **Parameter and generic-parameter position comes from parsing the parent's
   signature**, in declaration order. SCIP carries no ordinal, and the `local N`
   counter is emission order, not declaration order — in `ReadRequest::new` the
   counter order is `group, origin, limit` but in `ReadRequest::route` the params
   interleave with body locals.
7. **TypeScript constructors are nodes named `<constructor>`**, and their
   summaries are suppressed, because scip-typescript copies the class's TSDoc onto
   the constructor and discards the constructor's own.
8. **Anonymous object-type members are not nodes.** The `Scope` union in
   `ts-basic` contributes exactly one node, the alias.

---

## `rust-basic` — expected surface

64 nodes. `rust-analyzer 1.96.0`.

| Canonical key | Summary |
|---|---|
| `rust::pkg:nmp-nip29` | yes |
| `rust::pkg:nmp-nip29/const:PROTOCOL_VERSION` | yes |
| `rust::pkg:nmp-nip29/mod:group` | yes |
| `rust::pkg:nmp-nip29/mod:group/struct:GroupId` | yes |
| `rust::pkg:nmp-nip29/mod:group/struct:GroupId/field:home` | yes |
| `rust::pkg:nmp-nip29/mod:group/struct:GroupId/field:name` | yes |
| `rust::pkg:nmp-nip29/mod:relay` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/field:host` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/field:secure` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:as_url` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:new` | yes |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:new/param:host [pos 0] type=String` | **missing** |
| `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:new/param:secure [pos 1] type=bool` | **missing** |
| `rust::pkg:nmp-nip29/static:DEFAULT_RELAY_HOST` | yes |
| `rust::pkg:nmp-query` | yes |
| `rust::pkg:nmp-query/alias:RelaySet` | yes |
| `rust::pkg:nmp-query/const:MAX_FANOUT` | yes |
| `rust::pkg:nmp-query/fn:client_tag` | yes |
| `rust::pkg:nmp-query/fn:describe_client` | yes |
| `rust::pkg:nmp-query/fn:effective_limit` | yes |
| `rust::pkg:nmp-query/fn:effective_limit/param:requested [pos 0] type=usize` | **missing** |
| `rust::pkg:nmp-query/fn:plan_fanout` | yes |
| `rust::pkg:nmp-query/fn:plan_fanout/param:relays [pos 0] type=Vec<RelayUrl>` | **missing** |
| `rust::pkg:nmp-query/mod:missing_summary` | yes |
| `rust::pkg:nmp-query/mod:missing_summary/struct:UndocumentedBudget` | **missing** |
| `rust::pkg:nmp-query/mod:missing_summary/struct:UndocumentedBudget/field:max_events` | yes |
| `rust::pkg:nmp-query/mod:query` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author/field:pubkey` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author/field:relay` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Everything` | yes |
| `rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Relays` | yes |
| `rust::pkg:nmp-query/mod:query/struct:Cursor` | yes |
| `rust::pkg:nmp-query/mod:query/struct:Cursor/field:offset` | yes |
| `rust::pkg:nmp-query/mod:query/struct:Cursor/field:remaining` | yes |
| `rust::pkg:nmp-query/mod:query/struct:Cursor/lparam:'a [pos 0]` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:Cursor/tparam:T [pos 1]` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:QueryId` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/alias:Plan` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:group` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:limit` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:origin` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:new` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:new/param:group [pos 0] type=GroupId` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:new/param:limit [pos 2] type=u32` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:new/param:origin [pos 1] type=RelayUrl` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:plan` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:plan/param:budget [pos 1] type=u32` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:plan/param:destination_relays [pos 0] type=Vec<RelayUrl>` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route` | yes |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays [pos 0] type=Vec<RelayUrl>` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:include_origin [pos 2] type=bool` | **missing** |
| `rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:page_size [pos 1] type=u32` | **missing** |
| `rust::pkg:nmp-query/mod:query/trait:Planner` | yes |
| `rust::pkg:nmp-query/mod:query/trait:Planner/alias:Plan` | yes |
| `rust::pkg:nmp-query/mod:query/trait:Planner/const:PLANNER_MAX_FANOUT` | yes |
| `rust::pkg:nmp-query/mod:query/trait:Planner/method:plan` | yes |
| `rust::pkg:nmp-query/mod:query/trait:Planner/method:plan/param:budget [pos 1] type=u32` | **missing** |
| `rust::pkg:nmp-query/mod:query/trait:Planner/method:plan/param:destination_relays [pos 0] type=Vec<RelayUrl>` | **missing** |
| `rust::pkg:nmp-query/static:CLIENT_NAME` | yes |

### Assertions worth making explicitly

- `rust::pkg:nmp-query/mod:missing_summary/struct:UndocumentedBudget` is the one
  context-bearing node with **no summary**. It must appear in the surface with an
  explicit missing-summary value, and it is the baseline-grandfathering case.
- `struct:ReadRequest/field:group` has `declared_type = "GroupId"` resolving to
  `rust::pkg:nmp-nip29/mod:group/struct:GroupId` — a **cross-package**
  `TypeReference` with `role: DeclaredType`.
- `struct:Cursor` has exactly two declaration-parameter children: `lparam:'a` at
  position 0 and `tparam:T` at position 1. Lifetime versus type parameter is
  distinguishable only by the leading apostrophe; rust-analyzer reports both as
  `kind: TypeParameter`.
- `fn:plan_fanout` has exactly **one** child, `param:relays`. Its body declares
  `limit`, `chosen`, `is_secure`, `relay` and the closure parameter `candidate`,
  none of which may appear.
- Visibility: `fn:describe_client` is `Public`, `fn:effective_limit` is
  `Package` (`pub(crate)`), `fn:client_tag` is `Module` (no modifier). All three
  are recoverable only from the `signature_documentation` prefix.
- `enum:Scope/variant:Relays` carries payload `Vec<RelayUrl>` in its shape and has
  **no children**; `variant:Author` has two field children. rust-analyzer emits no
  child symbols for tuple payloads.
- `struct:QueryId` has **no** field child. rust-analyzer emits none for tuple
  structs.
- `struct:ReadRequest/alias:Plan` is the associated type of the `Planner` impl.
  Its extracted summary is the entire rustdoc of `std::vec::Vec`, because
  rust-analyzer documents an impl's associated type with the right-hand side's
  documentation. **Open question for the extractor worker**: either suppress
  summaries on impl associated types, or accept a nonsense summary on this node.

---

## `ts-basic` — expected surface

62 nodes. `scip-typescript 0.4.0`.

| Canonical key | Summary |
|---|---|
| `ts::pkg:@nmp%2Fnip29/mod:src%2Fgroup.ts` | **missing** |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Fgroup.ts/iface:GroupId` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Fgroup.ts/iface:GroupId/field:home` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Fgroup.ts/iface:GroupId/field:name` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Findex.ts` | **missing** |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Findex.ts/const:PROTOCOL_VERSION` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts` | **missing** |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/enum:Transport` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/enum:Transport/variant:Ws` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/enum:Transport/variant:Wss` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/fn:formatEndpoint` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/fn:formatEndpoint/param:endpoint [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/iface:RelayEndpoint` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/iface:RelayEndpoint/field:host` | yes |
| `ts::pkg:@nmp%2Fnip29/mod:src%2Frelay.ts/iface:RelayEndpoint/field:transport` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Findex.ts` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts/class:UndocumentedBudget` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts/class:UndocumentedBudget/ctor:<constructor>` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts/class:UndocumentedBudget/ctor:<constructor>/param:maxEvents [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts/class:UndocumentedBudget/field:maxEvents` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts/alias:Scope` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts/enum:Ordering` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts/enum:Ordering/variant:Newest` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts/enum:Ordering/variant:Oldest` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/alias:RelaySet` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/ctor:<constructor>` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/ctor:<constructor>/param:remaining [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/field:offset` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/field:remaining` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/method:next` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:Cursor/tparam:T` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/ctor:<constructor>` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/ctor:<constructor>/param:group [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/ctor:<constructor>/param:limit [pos 2]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/ctor:<constructor>/param:origin [pos 1]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/field:group` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/field:lastPlan` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/field:limit` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/field:origin` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/field:plannerMaxFanout` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:plan` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:plan/param:budget [pos 1]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:plan/param:destinationRelays [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:route` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:route/param:destinationRelays [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:route/param:includeOrigin [pos 2]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/class:ReadRequest/method:route/param:pageSize [pos 1]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/const:MAX_FANOUT` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/fn:effectiveLimit` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/fn:effectiveLimit/param:requested [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/fn:planFanout` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/fn:planFanout/param:relays [pos 0]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/iface:Planner` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/iface:Planner/field:plannerMaxFanout` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/iface:Planner/method:plan` | yes |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/iface:Planner/method:plan/param:budget [pos 1]` | **missing** |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts/iface:Planner/method:plan/param:destinationRelays [pos 0]` | **missing** |

### Assertions worth making explicitly

- `ts::pkg:@nmp%2Fquery/mod:src%2Fmissing-summary.ts/class:UndocumentedBudget` is
  the deliberate missing-summary case.
- **Every module node has a missing summary.** scip-typescript never attaches a
  file's TSDoc header to the module symbol, so all seven modules report no
  summary even though five of them carry one in source. If modules are treated as
  context-bearing, every TypeScript module needs grandfathering. **This needs a
  product decision before 8.8 can pass cleanly.**
- `class:ReadRequest/field:group` has `declared_type = "GroupId"` resolving to
  `ts::pkg:@nmp%2Fnip29/mod:src%2Fgroup.ts/iface:GroupId` — the cross-package
  reference.
- `class:ReadRequest/field:lastPlan` is `private` in source and
  **indistinguishable from a public field** in the index. Expect
  `Visibility::Unspecified` for every TypeScript member.
- `class:ReadRequest` carries an `is_implementation` relationship to
  `iface:Planner`, and `method:plan`/`field:plannerMaxFanout` each carry one to
  their interface counterpart. rust-analyzer has no equivalent, so nothing in the
  core may require it.
- `fn:planFanout` has exactly **one** child, `param:relays`.
- `alias:Scope` has no children.
- `const:PROTOCOL_VERSION` in `@nmp/nip29` is declared without a type annotation,
  so its hover is `var PROTOCOL_VERSION: 29` and its `declared_type` is the
  literal `29`. Changing the *value* changes the surface. This is left in the
  fixture deliberately; `MAX_FANOUT` in `@nmp/query` is annotated `: number` and
  does not have the problem.

---

## Mutation oracles

Each entry gives the exact diff a correct implementation must produce, applied to
a fresh copy of the pristine fixture. `unchanged` lines are the assertions that
catch over-reporting, and are as load-bearing as the `added` lines.

Rust keys below are abbreviated with `Q = rust::pkg:nmp-query`,
`N = rust::pkg:nmp-nip29`. TypeScript keys with
`TQ = ts::pkg:@nmp%2Fquery/mod:src%2Fquery.ts`,
`TF = ts::pkg:@nmp%2Fquery/mod:src%2Fquery%2Ffilters.ts`.

### `rust-basic-mutations/add-symbols` — 8.2

`added` (10):

| Key | Kind | Notes |
|---|---|---|
| `rust::pkg:nmp-relaypool` | package | summary from the new crate's `//!` doc |
| `Q/mod:budget` | module | summary from the new module's `//!` doc |
| `Q/mod:query/struct:PageToken` | struct | unit struct, no children |
| `Q/mod:query/trait:Retry` | trait | empty trait; no synthetic `Self` child |
| `Q/mod:query/struct:ReadRequest/field:retry_budget` | field | `declared_type = "u32"` |
| `Q/mod:query/struct:ReadRequest/method:budget_of` | method | arity 0 after dropping `self` |
| `Q/mod:query/struct:ReadRequest/method:route/param:max_events` | param | position 3, `declared_type = "u32"` |
| `Q/mod:query/mod:filters/enum:Scope/variant:Muted` | variant | unit variant |
| `Q/mod:query/mod:filters/enum:Ordering` | enum | |
| `Q/mod:query/mod:filters/enum:Ordering/variant:Newest` | variant | |

`changed` (1): `Q/mod:query/struct:ReadRequest/method:route` — `shape.arity` 3 → 4, nothing else.

`removed`: none.

`unchanged`: `Q/mod:query/struct:ReadRequest`, `Q/mod:query/mod:filters/enum:Scope`,
`Q/mod:query`, `Q/mod:query/mod:filters`, `rust::pkg:nmp-query`,
`Q/mod:query/struct:ReadRequest/method:new` (its body changed, its declaration did not).

### `rust-basic-mutations/body-only` — 8.5

Diff is **empty**. `added = removed = changed = []`. Any signed approval stays valid.

### `rust-basic-mutations/format-only` — 4.6

Diff is **empty**.

### `rust-basic-mutations/rename-parameter` — 8.6

`removed` (1): `Q/mod:query/struct:ReadRequest/method:route/param:destination_relays`
`added` (1): `Q/mod:query/struct:ReadRequest/method:route/param:target_relays` — position 0, `declared_type = "Vec<RelayUrl>"`
`changed`: none.
`unchanged`: `…/method:route` itself, and `Q/mod:query/trait:Planner/method:plan/param:destination_relays`.

### `rust-basic-mutations/retype-parameter` — 8.6, 4.7

`changed` (1): `Q/mod:query/struct:ReadRequest/method:route/param:page_size` — `shape.declared_type` `"u32"` → `"u16"`; key, position (1), name, kind, parent all unchanged.
`added` / `removed`: none.
`unchanged`: `…/method:route`.

### `rust-basic-mutations/change-summary` — 8.7

`changed` (1): `Q/mod:query/struct:ReadRequest` — `summary` only.
`added` / `removed`: none.
`unchanged`: all six children of `ReadRequest`, and — critically — no impl-block node exists to also change.

### `rust-basic-mutations/move-declaration` — 4.1

`removed` (1): `Q/mod:query/struct:QueryId`
`added` (1): `Q/mod:query/mod:filters/struct:QueryId` — identical name, kind, visibility, summary, shape; only `parent_key` differs.
`changed`: none.

### `ts-basic-mutations/add-symbols` — 8.2 via 8.8

`added` (12):

| Key | Kind |
|---|---|
| `ts::pkg:@nmp%2Frelaypool` | package |
| `ts::pkg:@nmp%2Frelaypool/mod:src%2Findex.ts` | module (**no summary**) |
| `ts::pkg:@nmp%2Frelaypool/mod:src%2Findex.ts/const:POOL_SIZE` | const |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fbudget.ts` | module (**no summary**) |
| `ts::pkg:@nmp%2Fquery/mod:src%2Fbudget.ts/const:DEFAULT_RETRY_BUDGET` | const |
| `TQ/class:PageToken` | class |
| `TQ/iface:Retry` | interface |
| `TQ/class:ReadRequest/field:retryBudget` | field |
| `TQ/class:ReadRequest/method:budgetOf` | method |
| `TQ/class:ReadRequest/method:route/param:maxEvents` | param, position 3 |
| `TF/enum:Ordering/variant:Arbitrary` | variant |
| `TF/enum:Priority` | enum |
| `TF/enum:Priority/variant:Background` | variant |

`changed` (1): `TQ/class:ReadRequest/method:route` — `shape.arity` 3 → 4.
`removed`: none.
`unchanged`: `TQ/class:ReadRequest`, `TF/enum:Ordering`, `TQ` module, `TF` module, `ts::pkg:@nmp%2Fquery`.

### `ts-basic-mutations/body-only` — 8.5 via 8.8

Diff is **empty**.

### `ts-basic-mutations/format-only` — 4.6 via 8.8

Diff is **empty**.

### `ts-basic-mutations/rename-parameter` — 8.6 via 8.8

`removed` (1): `TQ/class:ReadRequest/method:route/param:destinationRelays`
`added` (1): `TQ/class:ReadRequest/method:route/param:targetRelays` — position 0, `declared_type = "RelaySet"`
`changed`: none.
`unchanged`: `TQ/class:ReadRequest/method:route`, `TQ/iface:Planner/method:plan/param:destinationRelays`, `TQ/class:ReadRequest/method:plan/param:destinationRelays`.

### `ts-basic-mutations/retype-parameter` — 8.6 via 8.8

`changed` (1): `TQ/class:ReadRequest/method:route/param:pageSize` — `shape.declared_type` `"number"` → `"8 | 16 | 32"`.
`added` / `removed`: none.
`unchanged`: `TQ/class:ReadRequest/method:route`.

### `ts-basic-mutations/change-summary` — 8.7 via 8.8

`changed` (1): `TQ/class:ReadRequest` — `summary` only.
`added` / `removed`: none.
`unchanged`: all children of `ReadRequest`, **including `ctor:<constructor>`** — which requires suppressing constructor summaries, since scip-typescript reports the class's new paragraph on the constructor too.

### `ts-basic-mutations/move-declaration` — 4.1 via 8.8

`removed` (1): `TQ/alias:RelaySet`
`added` (1): `TF/alias:RelaySet` — identical name, kind, summary, shape; only `parent_key` differs.
`changed`: none. Every declaration that *uses* `RelaySet` is unchanged.

---

## What these fixtures do not yet exercise

Stated plainly so nobody assumes coverage that is not there.

- **8.9 cross-platform.** Everything here was measured on macOS/arm64 only. Neither
  indexer was run on Linux or Windows, so the notes about output filenames,
  toolchain resolution and timings are single-platform.
- **Generated declarations.** No fixture contains a build script, a proc macro, or
  a codegen step, so `Origin::Generated` and the "generated coverage unsupported"
  failure path are untested. Adding this needs a `build.rs` emitting a type, which
  changes the fixture's build requirements.
- **Overload disambiguation.** Neither language fixture declares two callables
  that collide on the same canonical key, so `disambiguator` is never non-`None`.
  TypeScript function overloads are the natural place to add this.
- **Labels.** `Policy` labels are attached by key outside extraction, so no fixture
  content can exercise them; task 4.4 needs a policy-level fixture, not a source one.
- **Macros.** `SymbolKind::Macro` is unexercised. `rust-basic` declares no
  `macro_rules!`.
- **Unresolved type references.** Every type in both fixtures resolves. The
  `TypeRefTarget::Unresolved` path has no fixture; producing one deliberately
  requires a type error, which would break `cargo build` / `tsc --noEmit`.
- **A second inherent impl block for one type.** `rust-basic` has exactly one
  inherent impl per type, so the impl-folding rule is never asked to merge two.
- **Namespaces.** `SymbolKind::Namespace` is unexercised; `ts-basic` uses ES
  modules, not `namespace` blocks.
- **Non-ASCII identifiers and Unicode normalization.** Every declaration in both
  fixtures is ASCII, so `unicode-normalization` in canonicalization is untested by
  these fixtures.

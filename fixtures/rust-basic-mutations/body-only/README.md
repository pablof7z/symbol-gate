# `body-only` (Rust)

**One line:** rewrites four implementation bodies and renames every local binding and closure parameter inside them, changing no declaration.

Drives tasks.md 8.5 and 4.6.

## What it changes

| File | Change |
|---|---|
| `crates/nmp-nip29/src/relay.rs` | `RelayUrl::as_url` body: `if`→`match`, local `scheme` → `prefix` |
| `crates/nmp-query/src/lib.rs` | `plan_fanout` body: locals `limit`→`ceiling`, `chosen`→`selected`, `is_secure`→`prefers_tls`, `relay`→`endpoint`, **closure parameter** `candidate`→`entry`; `effective_limit` body: `if`/`else` → `usize::min` |
| `crates/nmp-query/src/query.rs` | `Planner::plan` impl body: local `cap`→`ceiling`, cast → `usize::try_from`; `ReadRequest::route` body: locals `out`→`routed`, `keep`→`kept` |

## Expected surface effect

**Empty diff.** No `added`, no `removed`, no `changed`. The signed approval must remain valid.

Verified: the only SCIP records that differ between pristine and mutated are `local N` symbols of kind `Variable`, plus one `local N` of kind `Parameter` — the closure parameter. Every globally-addressable symbol, its `documentation` and its `signature_documentation` are byte-identical.

## The trap this mutation exists to catch

rust-analyzer reports a closure's parameter as `SymbolInformation { kind: Parameter, enclosing_symbol: <the enclosing function> }` — not the closure. An adapter that promotes every `kind: Parameter` local to a review item will invent a parameter `candidate` on `plan_fanout` and this mutation will then rename it, producing a spurious removal + addition. The parameters that are real are exactly the names appearing in the parent callable's own `signature_documentation`.

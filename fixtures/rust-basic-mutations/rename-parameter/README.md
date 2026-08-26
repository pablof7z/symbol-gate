# `rename-parameter` (Rust)

**One line:** renames the first parameter of `ReadRequest::route` from `destination_relays` to `target_relays`.

Drives tasks.md 8.6.

## What it changes

`crates/nmp-query/src/query.rs` only: the parameter name in `ReadRequest::route`'s declaration and the one use of it in the body. `Planner::plan`'s identically-named parameter is deliberately untouched, so the diff must not reach it.

## Expected surface effect

`removed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays`

`added`:
- `pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:target_relays` — position 0, `shape.declared_type = "Vec<RelayUrl>"`

`changed`: none.

`unchanged`:
- `method:route` itself. Its arity, return type, modifiers and summary are all identical; a parameter rename reopens **only** the parameter, under its callable. This is the whole point of 8.6.
- `trait:Planner/method:plan/param:destination_relays` — the same name under a different callable is a different symbol.

## The trap this mutation exists to catch

rust-analyzer's `signature_documentation.text` for `route` **does** change, because it spells the parameter names:

```
pub fn route(&self, destination_relays: Vec<RelayUrl>, ...) -> Vec<RelayUrl>
pub fn route(&self, target_relays: Vec<RelayUrl>, ...) -> Vec<RelayUrl>
```

An adapter that stores that text verbatim in the callable's `Shape` will mark `route` changed too, producing two review items where the spec requires one. Derive `arity`, `return_type` and `modifiers` from the signature; never keep the signature text itself.

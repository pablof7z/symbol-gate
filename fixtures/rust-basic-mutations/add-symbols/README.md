# `add-symbols` (Rust)

**One line:** adds a crate, a module, a struct, an enum, an enum variant, a trait, a method, a field, and a parameter, each as an isolated change.

Drives tasks.md 8.2.

## What it changes

| File | Change |
|---|---|
| `Cargo.toml` | adds `crates/nmp-relaypool` to `members` |
| `Cargo.lock` | pre-resolved so the mutation reverts to a byte-identical fixture |
| `crates/nmp-relaypool/{Cargo.toml,src/lib.rs}` | **new crate**, doc comment only, no declarations of its own |
| `crates/nmp-query/src/lib.rs` | adds `pub mod budget;` |
| `crates/nmp-query/src/budget.rs` | **new module**, doc comment only, no declarations of its own |
| `crates/nmp-query/src/query.rs` | **new struct** `PageToken`, **new trait** `Retry`, **new field** `ReadRequest::retry_budget`, **new method** `ReadRequest::budget_of`, **new parameter** `max_events` on `ReadRequest::route`; `ReadRequest::new` body updated to initialise the new field |
| `crates/nmp-query/src/query/filters.rs` | **new enum variant** `Scope::Muted`, **new enum** `Ordering` with variant `Newest` |

## Expected surface effect

`added` (verified against `rust-analyzer scip` output):

- `pkg:nmp-relaypool` — new package; carries the crate's `//!` summary
- `pkg:nmp-query/mod:budget` — new module
- `pkg:nmp-query/mod:query/struct:PageToken`
- `pkg:nmp-query/mod:query/trait:Retry`
- `pkg:nmp-query/mod:query/struct:ReadRequest/field:retry_budget`
- `pkg:nmp-query/mod:query/struct:ReadRequest/method:budget_of`
- `pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:max_events` (position 3)
- `pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Muted`
- `pkg:nmp-query/mod:query/mod:filters/enum:Ordering`
- `pkg:nmp-query/mod:query/mod:filters/enum:Ordering/variant:Newest`

`changed`:

- `pkg:nmp-query/mod:query/struct:ReadRequest/method:route` — `shape.arity` 3 → 4 only. Nothing else about `route` changes.

`unchanged` (the child-independence assertions):

- `struct:ReadRequest` — a new field does not touch the struct node
- `enum:Scope` — a new variant does not touch the enum node
- `mod:query`, `mod:filters`, `pkg:nmp-query` — new members do not touch their containers
- `method:new` — its body changed, its declaration did not

`removed`: none.

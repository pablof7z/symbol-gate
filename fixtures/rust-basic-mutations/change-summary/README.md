# `change-summary` (Rust)

**One line:** rewrites the first documentation paragraph of the container `ReadRequest`.

Drives tasks.md 8.7 and 4.7.

## What it changes

`crates/nmp-query/src/query.rs` only:

```
- /// A request to read events from one group across a relay set.
+ /// A bounded read of one group's events over a chosen relay set.
```

## Expected surface effect

`changed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest` — `summary` only.

`added` / `removed`: none.

`unchanged`:
- Every child of `ReadRequest`: `field:group`, `field:origin`, `field:limit`, `method:new`, `method:route`, `method:plan`. A container summary change reopens the container and nothing else, and invents no hierarchy.

## The trap this mutation exists to catch

rust-analyzer emits an extra `SymbolInformation` for every `impl` block — `query/impl#[ReadRequest]` and `query/impl#[ReadRequest][Planner]`, both with `kind: TypeAlias`, an **empty** `display_name`, and a copy of the *implemented type's* documentation. Both of them change here. If impl blocks become surface nodes, this one-paragraph edit fans out into three review items, two of them nameless. Impl blocks must be folded away: their members belong directly to the implementing type.

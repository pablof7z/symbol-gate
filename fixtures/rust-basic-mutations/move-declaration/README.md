# `move-declaration` (Rust)

**One line:** moves `QueryId` from module `query` to module `query::filters`, byte for byte.

Drives tasks.md 4.1 and the "no semantic rename detection in V1" decision.

## What it changes

`crates/nmp-query/src/query.rs` loses the `QueryId` declaration; `crates/nmp-query/src/query/filters.rs` gains it verbatim, doc comment and derives included.

## Expected surface effect

`removed`:
- `pkg:nmp-query/mod:query/struct:QueryId`

`added`:
- `pkg:nmp-query/mod:query/mod:filters/struct:QueryId` — identical `name`, `kind`, `visibility`, `summary` and `shape`; only `parent_key` differs

`changed`: none.

## What this asserts

A declaration's actual parent is part of its identity, so moving it to a different real parent is a removal plus an addition — not a no-op like moving it between lines (see `format-only`), and not a rename. The pair must be two independent review items.

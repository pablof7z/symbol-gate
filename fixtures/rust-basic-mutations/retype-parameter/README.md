# `retype-parameter` (Rust)

**One line:** changes the declared type of `ReadRequest::route`'s `page_size` parameter from `u32` to `u16`.

Drives tasks.md 8.6 and 4.7.

## What it changes

`crates/nmp-query/src/query.rs` only: `page_size: u32` becomes `page_size: u16`. The body is untouched — `page_size as usize` still compiles.

## Expected surface effect

`changed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:page_size` — `shape.declared_type` `"u32"` → `"u16"`. The key, name, kind, parent and `position_within_parent` (1) are all unchanged, so this is a `changed` item, not a removal plus an addition.

`added` / `removed`: none.

`unchanged`:
- `method:route` — same arity, same return type. See the trap in `rename-parameter/README.md`: rust-analyzer's signature text for `route` changes here too.

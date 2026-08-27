# `change-extended-doc` (Rust)

**One line:** adds a second doc paragraph to `ReadRequest`, leaving its first paragraph (summary) untouched.

Drives tasks.md 3.2 (`add-rustdoc-support`).

## What it changes

`crates/nmp-query/src/query.rs` only:

```
 /// A request to read events from one group across a relay set.
+///
+/// Bounded by `limit`, and always scoped to a single group.
 #[derive(Debug, Clone)]
 pub struct ReadRequest {
```

## Expected surface effect

`changed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest` — `extended_documentation` only. `summary` is unchanged because it is still the first paragraph, unaltered.

`added` / `removed`: none. No other symbol reopens.

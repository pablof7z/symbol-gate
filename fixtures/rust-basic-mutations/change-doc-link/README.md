# `change-doc-link` (Rust)

**One line:** adds a second doc paragraph to `ReadRequest` containing one intra-doc link that resolves (`` [`Cursor`] ``, declared in the same file) and one that does not (`` [`Nonexistent`] ``).

Drives tasks.md 3.2 (`add-rustdoc-support`).

## What it changes

`crates/nmp-query/src/query.rs` only:

```
 /// A request to read events from one group across a relay set.
+///
+/// See [`Cursor`] for paging through results, and [`Nonexistent`] for
+/// nothing at all.
 #[derive(Debug, Clone)]
 pub struct ReadRequest {
```

## Expected surface effect

`changed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest` — `extended_documentation` and `doc_links`. The new paragraph is itself the extended documentation, and it is the paragraph a link was added to, so both move together; a link cannot be added without adding the text it appears in.
  - `doc_links` contains `Cursor`, resolved to `pkg:nmp-query/mod:query/struct:Cursor`.
  - `doc_links` contains `Nonexistent`, unresolved — no symbol in the surface has that name.

`added` / `removed`: none. No other symbol reopens.

# `format-only` (Rust)

**One line:** reflows and reorders source without changing a single declaration.

Drives tasks.md 4.6.

## What it changes

| File | Change |
|---|---|
| `crates/nmp-query/src/lib.rs` | moves `MAX_FANOUT` and `CLIENT_NAME` above `RelaySet`; moves `describe_client` above `client_tag`; re-wraps the `plan_fanout` doc comment at different line breaks; adds a non-doc `//` comment and blank lines; collapses `if` bodies onto one line; splits `effective_limit`'s parameter list across lines |
| `crates/nmp-query/src/query.rs` | swaps the two `use` lines; moves `pub mod filters;` below them; re-wraps the `ReadRequest::group` and `Cursor` doc comments; swaps `type Plan` and `const PLANNER_MAX_FANOUT` inside `trait Planner`; splits `Planner::plan`'s parameter list across lines; joins `ReadRequest::route`'s onto one line; swaps `route` and `new` inside the inherent impl; moves `impl Planner for ReadRequest` below `impl ReadRequest` |
| `crates/nmp-nip29/src/relay.rs` | brace on its own line; blank line between fields; re-wraps the `RelayUrl` doc comment; swaps `new` and `as_url` inside the impl; splits `new`'s parameter list across lines |

## Expected surface effect

**Empty diff.** No `added`, no `removed`, no `changed`.

Verified: the projected SCIP output (symbol, kind, name, enclosing symbol, normalized first documentation paragraph, normalized signature) is **identical**, line for line, to the pristine fixture — including the `local N` rows.

## What this asserts

- Line and column positions never reach the surface.
- Sibling order carries no meaning for module items, trait items, impl blocks, or impl members, so none of them gets a `position_within_parent`.
- Doc comments are normalized: re-wrapping a summary paragraph at different line breaks yields the same one-line summary.
- Splitting or joining a parameter list does not change the callable — but note that rust-analyzer itself wraps `signature_documentation` text once a signature grows past roughly sixty characters, so the adapter must normalize that text to one line regardless.

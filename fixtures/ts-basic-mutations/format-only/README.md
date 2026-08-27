# `format-only` (TypeScript)

**One line:** reflows and reorders source without changing a single declaration.

Drives tasks.md 4.6 and 8.8.

## What it changes

| File | Change |
|---|---|
| `packages/nmp-nip29/src/relay.ts` | moves `enum Transport` below `formatEndpoint`; brace on its own line; blank line between interface members; splits `formatEndpoint`'s parameter list across lines and joins its body onto one; adds a non-doc `//` comment |
| `packages/nmp-query/src/query.ts` | swaps the named imports; moves `MAX_FANOUT` above `RelaySet`; swaps the two members of `interface Planner`; reorders every member of `class ReadRequest` (private field first, `route` before the constructor, `plan` last); moves `effectiveLimit` above `Cursor`; swaps `next` and the constructor inside `Cursor`; re-wraps the `ReadRequest`, `ReadRequest.group`, `Cursor` and `planFanout` TSDoc paragraphs at different line breaks; joins several bodies onto one line |

## Expected surface effect

**Empty diff.** No `added`, no `removed`, no `changed`.

Verified: the projected SCIP output is **identical**, line for line, to the pristine fixture — including the `local N` rows.

## What this asserts

- Line and column positions never reach the surface.
- Class member order, interface member order and module declaration order carry no meaning, so none of them gets a `position_within_parent`.
- Re-wrapping a TSDoc summary paragraph at different line breaks yields the same one-line summary.
- Splitting or joining a parameter list does not change the callable.

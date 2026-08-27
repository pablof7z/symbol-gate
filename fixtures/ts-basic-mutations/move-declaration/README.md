# `move-declaration` (TypeScript)

**One line:** moves the `RelaySet` type alias from module `src/query.ts` to module `src/query/filters.ts`, byte for byte.

Drives tasks.md 4.1 and 8.8.

## What it changes

`packages/nmp-query/src/query.ts` loses the `RelaySet` declaration and gains
`import { RelaySet } from "./query/filters.js";`. `packages/nmp-query/src/query/filters.ts`
gains the declaration verbatim, TSDoc included.

## Expected surface effect

`removed`:
- `pkg:@nmp/query/mod:src/query.ts/alias:RelaySet`

`added`:
- `pkg:@nmp/query/mod:src/query/filters.ts/alias:RelaySet` — identical `name`, `kind`, `visibility`, `summary` and `shape`; only `parent_key` differs

`changed`: none.

Verified: nothing else moves. The many declarations that *use* `RelaySet` keep
their hover text unchanged, because the hover names the alias, not its
definition site.

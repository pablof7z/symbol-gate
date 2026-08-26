# `body-only` (TypeScript)

**One line:** rewrites four implementation bodies and renames every local binding and the arrow-closure parameter inside them, changing no declaration.

Drives tasks.md 8.5 and 8.8.

## What it changes

`packages/nmp-query/src/query.ts` only:

- `ReadRequest.plan` body: `cap` → `ceiling`, `Math.min` → conditional
- `ReadRequest.route` body: `out` → `routed`, `keep` → `kept`, spread → `Array.from`
- `planFanout` body: `limit` → `ceiling`, `chosen` → `selected`, `isSecure` → `prefersTls`, `relay` → `endpoint`, **closure parameter** `candidate` → `entry`
- `effectiveLimit` body: conditional → `Math.min`

## Expected surface effect

**Empty diff.** No `added`, no `removed`, no `changed`. The signed approval must remain valid.

Verified: the only SCIP records that differ are document-scoped `local N` symbols.
scip-typescript gives every declared parameter a global symbol and every body
binding — including a closure's parameters — a `local N` symbol, so for
TypeScript the local/declaration boundary is exactly the `local ` symbol prefix.
This is the opposite of rust-analyzer, where declared parameters are also
`local N`.

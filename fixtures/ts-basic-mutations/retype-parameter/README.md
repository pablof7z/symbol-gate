# `retype-parameter` (TypeScript)

**One line:** changes the declared type of `ReadRequest.route`'s `pageSize` parameter from `number` to the union `8 | 16 | 32`.

Drives tasks.md 8.6, 4.7 and 8.8.

## What it changes

`packages/nmp-query/src/query.ts` only: `pageSize: number` becomes `pageSize: 8 | 16 | 32`. The body is untouched — the union is assignable to `number`.

## Expected surface effect

`changed`:
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:route/param:pageSize` — `shape.declared_type` `"number"` → `"8 | 16 | 32"`. Same key, so a `changed` item, not a removal plus an addition.

`added` / `removed`: none.

`unchanged`:
- `method:route` — same arity, same return type. Its hover fence changes; see the trap in `rename-parameter/README.md`.

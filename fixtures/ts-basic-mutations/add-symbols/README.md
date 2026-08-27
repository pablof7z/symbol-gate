# `add-symbols` (TypeScript)

**One line:** adds a package, a module, a class, an interface, an enum, an enum member, a method, a field, and a parameter, each as an isolated change.

Drives tasks.md 8.2 through 8.8.

## What it changes

| File | Change |
|---|---|
| `packages/nmp-relaypool/{package.json,src/index.ts}` | **new package** `@nmp/relaypool`, holding one documented `const` |
| `package-lock.json` | pre-resolved so the mutation reverts to a byte-identical fixture |
| `packages/nmp-query/src/budget.ts` | **new module**, holding one documented `const` |
| `packages/nmp-query/src/query.ts` | **new class** `PageToken`, **new interface** `Retry`, **new field** `ReadRequest.retryBudget`, **new method** `ReadRequest.budgetOf`, **new parameter** `maxEvents` on `ReadRequest.route` |
| `packages/nmp-query/src/query/filters.ts` | **new enum member** `Ordering.Arbitrary`, **new enum** `Priority` with member `Background` |

Unlike the Rust `add-symbols`, the new package and the new module each carry one
declaration. An empty `.ts` file is not a module in TypeScript and the indexer
emits nothing for it.

## Expected surface effect

`added` (verified against `scip-typescript index` output):

- `pkg:@nmp/relaypool` and its module `src/index.ts`
- `pkg:@nmp/relaypool/mod:src/index.ts/const:POOL_SIZE`
- `pkg:@nmp/query/mod:src/budget.ts`
- `pkg:@nmp/query/mod:src/budget.ts/const:DEFAULT_RETRY_BUDGET`
- `pkg:@nmp/query/mod:src/query.ts/class:PageToken`
- `pkg:@nmp/query/mod:src/query.ts/iface:Retry`
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/field:retryBudget`
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:budgetOf`
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:route/param:maxEvents` (position 3)
- `pkg:@nmp/query/mod:src/query/filters.ts/enum:Ordering/variant:Arbitrary`
- `pkg:@nmp/query/mod:src/query/filters.ts/enum:Priority`
- `pkg:@nmp/query/mod:src/query/filters.ts/enum:Priority/variant:Background`

`changed`:

- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:route` — `shape.arity` 3 → 4 only.

`unchanged`: `class:ReadRequest`, `enum:Ordering`, `mod:src/query.ts`, `mod:src/query/filters.ts`, `pkg:@nmp/query`.

`removed`: none.

Note: the two new module symbols have **no** summary. See `../INDEXER-NOTES.md` —
scip-typescript never attaches a module's TSDoc header to the module symbol.

# `change-summary` (TypeScript)

**One line:** rewrites the first TSDoc paragraph of the container `ReadRequest`.

Drives tasks.md 8.7 and 8.8.

## What it changes

`packages/nmp-query/src/query.ts` only:

```
- /** A request to read events from one group across a relay set. */
+ /** A bounded read of one group's events over a chosen relay set. */
```

## Expected surface effect

`changed`:
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest` — `summary` only.

`added` / `removed`: none.

`unchanged`:
- Every child of `ReadRequest`: `field:group`, `field:origin`, `field:limit`, `field:lastPlan`, `field:plannerMaxFanout`, `method:plan`, `method:route`, and their parameters.

## The trap this mutation exists to catch

TypeScript attributes a class's TSDoc to that class's **constructor** as well, so
scip-typescript reports the new paragraph on `ReadRequest#<constructor>()` too.
Unless the adapter suppresses constructor summaries inherited from the class,
this one-paragraph edit produces two review items instead of one. Verified: the
constructor's own TSDoc (`/** Build a request for one group. */`) is discarded by
the indexer and replaced with the class's, so there is nothing to lose by
suppressing it.

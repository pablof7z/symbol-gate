# `rename-parameter` (TypeScript)

**One line:** renames the first parameter of `ReadRequest.route` from `destinationRelays` to `targetRelays`.

Drives tasks.md 8.6 and 8.8.

## What it changes

`packages/nmp-query/src/query.ts` only: the parameter name in `ReadRequest.route`'s declaration and the one use of it in the body. `Planner.plan` and `ReadRequest.plan` keep their identically-named parameters, so the diff must not reach them.

## Expected surface effect

`removed`:
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:route/param:destinationRelays`

`added`:
- `pkg:@nmp/query/mod:src/query.ts/class:ReadRequest/method:route/param:targetRelays` — position 0, `shape.declared_type = "RelaySet"`

`changed`: none.

`unchanged`:
- `method:route` itself.
- `iface:Planner/method:plan/param:destinationRelays` and `class:ReadRequest/method:plan/param:destinationRelays`.

## The trap this mutation exists to catch

scip-typescript has no `signature_documentation`; the only signature it gives you
is the hover code fence in `documentation[0]`, and that fence **spells the
parameter names**:

```
(method) route(destinationRelays: RelaySet, pageSize: number, includeOrigin: boolean): RelayEndpoint[]
(method) route(targetRelays: RelaySet, pageSize: number, includeOrigin: boolean): RelayEndpoint[]
```

An adapter that stores the fence verbatim in the callable's `Shape` will mark
`route` changed too. Parse `arity` and `return_type` out of it; never keep it.

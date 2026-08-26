# Fixtures

Real, buildable repositories that drive the end-to-end verification in section 8
of the build plan, plus the mutations that move them and the oracle that says
what each move must do to the extracted surface.

```
rust-basic/             a two-crate Cargo workspace
rust-basic-mutations/   seven overlay mutations of it, with apply.sh
ts-basic/               a two-package npm workspace
ts-basic-mutations/     the same seven mutations, adapted
INDEXER-NOTES.md        what rust-analyzer and scip-typescript actually emit
EXPECTED.md             the oracle: expected surface and expected diff per mutation
```

Neither fixture is a member of the parent Cargo workspace or npm project. Each
Rust fixture `Cargo.toml` carries its own `[workspace]` table to detach it, and
`cargo metadata` at the repository root still reports exactly
`symbol-gate-core` and `symbol-gate`.

## Building and indexing

```sh
cd rust-basic
cargo build                 # 0 warnings
rust-analyzer scip .        # writes index.scip

cd ../ts-basic
npm install                 # links the two workspace packages
npx tsc --noEmit            # clean
npx --yes @sourcegraph/scip-typescript@0.4.0 index --no-progress-bar
```

`rust-basic/rust-toolchain.toml` pins the toolchain and requests the
`rust-analyzer` component; without it the rustup proxy resolves against whatever
default toolchain the working directory inherits and can fail.

`ts-basic/package-lock.json` is committed. `node_modules/`, `target/` and
`*.scip` are gitignored in both fixtures, so a consumer must run `cargo build` /
`npm install` before indexing.

## What `rust-basic` covers

Two crates, `nmp-nip29` and `nmp-query`, the second depending on the first so
that cross-package type references exist.

- modules, including the nested `query::filters`
- `ReadRequest`: a documented struct whose `group` field is typed by `GroupId`
  from the *other* crate
- `QueryId`: a tuple struct
- `Cursor<'a, T>`: a generic struct with one lifetime and one type parameter
- `Scope`: a documented enum with a unit variant, a tuple variant carrying
  `Vec<RelayUrl>`, and a struct variant
- `Planner`: a documented trait with an associated type, an associated constant,
  and a method with named parameters and a return type
- `impl Planner for ReadRequest`
- `impl ReadRequest`, whose `route(&self, destination_relays: Vec<RelayUrl>, …)`
  takes several named parameters
- `RelaySet` (type alias), `MAX_FANOUT` (const), `CLIENT_NAME` (static)
- `describe_client` (`pub`), `effective_limit` (`pub(crate)`), `client_tag`
  (private)
- `plan_fanout`, whose body declares four locals and a closure with its own
  parameter — none of which may become review items
- `missing_summary::UndocumentedBudget`, the one context-bearing declaration
  deliberately left without a doc comment

## What `ts-basic` covers

Two npm workspace packages, `@nmp/nip29` and `@nmp/query`, the second depending
on the first. Package names are scoped on purpose, so canonical-key escaping of
`/` inside a name is exercised.

- modules, including the nested `src/query/filters.ts`
- `RelayEndpoint`, `GroupId`, `Planner`: documented interfaces
- `ReadRequest`: a documented class with a constructor, four fields, a `private`
  member, and `route(destinationRelays: RelaySet, …): RelayEndpoint[]`
- `Cursor<T>`: a generic class
- `RelaySet` and `Scope`: documented type aliases
- `Transport` and `Ordering`: enums
- `planFanout`, whose body declares locals and an arrow closure with its own
  parameter
- `missing-summary.ts`'s `UndocumentedBudget`, the one declaration deliberately
  left without TSDoc

## Mutations

See `rust-basic-mutations/README.md` and `ts-basic-mutations/README.md`. Both
directories expose the same seven mutations and the same driver:

```sh
./apply.sh --list
./apply.sh <mutation> <copy-of-the-fixture>
./apply.sh --revert <mutation> <copy-of-the-fixture>
```

All fourteen were applied, built or type-checked, re-indexed, and reverted while
this documentation was written; the apply/revert round trip leaves the fixture
byte-identical.

## Warning

`INDEXER-NOTES.md` documents several places where a naive SCIP adapter produces
wrong output — closure parameters attributed to the enclosing function, impl
blocks becoming nameless nodes, callable signature text carrying parameter names.
The mutations exist to make those failures visible. Read it before writing the
adapter, not after.

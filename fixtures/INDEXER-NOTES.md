# Indexer notes

What the two first-party indexers actually emit for `rust-basic` and `ts-basic`.
Everything below was produced by running the commands shown on the fixtures in
this directory and reading the resulting SCIP index; nothing is inferred from
documentation.

Measured 2026-08-26 on macOS 25.5.0 / arm64.

---

## Rust — `rust-analyzer scip`

| | |
|---|---|
| Command | `rust-analyzer scip .` run with the fixture root as the working directory |
| Binary | `~/.cargo/bin/rust-analyzer` (a rustup proxy) |
| Tool version | `rust-analyzer 1.96.0 (ac68faa2 2026-05-25)`, reported verbatim in `Index.metadata.tool_info.version` |
| Toolchain | pinned by `rust-basic/rust-toolchain.toml` (`channel = "stable"`, `components = ["rust-analyzer"]`). Without that file the proxy resolves against the default toolchain and fails with `Unknown binary 'rust-analyzer' in official toolchain 'nightly-…'` |
| Output | `index.scip` in the working directory. Not configurable on this version — there is no `--output` flag |
| Wall clock | 1.9–2.6 s warm, 5.8 s including `cargo metadata` on a cold target directory |
| Index size | 37,831 bytes, 7 documents, 81 `SymbolInformation` records |
| Prerequisite | none beyond a resolvable Cargo workspace; `cargo build` is not required first |
| Exit status | 0 |

`Index.metadata`: `project_root` is an absolute `file://` URL, `text_document_encoding` is `UTF8`, `Index.external_symbols` is empty.

### Does it emit named parameters as their own SCIP symbols? **Yes — but as `local N`.**

Every declared parameter gets a `SymbolInformation` with `kind: Parameter`, its
`display_name` set to the parameter name, `enclosing_symbol` set to the owning
callable's global symbol, and `signature_documentation.text` set to
`"<name>: <Type>"`. Example:

```
symbol:               local 14
kind:                 Parameter
display_name:         "destination_relays"
enclosing_symbol:     rust-analyzer cargo nmp-query 0.1.0 query/impl#[ReadRequest]route().
signature_documentation: "destination_relays: Vec<RelayUrl>"
```

Three consequences the adapter must handle:

1. **`local N` is not identity.** The number is a per-document counter assigned in
   emission order and interleaved across declarations — in `nmp-query/src/lib.rs`
   the sequence is `relays`(param), `limit`(var), `chosen`(var), `is_secure`(var),
   `candidate`(closure param), `relay`(var), `requested`(param of the *next*
   function). Adding a line anywhere renumbers everything after it. Identity must
   come from `enclosing_symbol` + `display_name`.
2. **Parameter position is not reported.** There is no ordinal field. It must be
   recovered either from the order of the parameters' definition occurrences in
   the document, or by parsing the parent callable's `signature_documentation`.
3. **Body locals and closure parameters are in the same namespace.** `kind: Variable`
   covers `let` bindings; `kind: SelfParameter` covers `self`. A closure's
   parameter is emitted as `kind: Parameter` whose `enclosing_symbol` is the
   **enclosing function**, not the closure — see `plan_fanout`'s `candidate`.
   Filtering on `kind: Parameter` alone therefore invents a parameter on the
   enclosing function. The reliable test is membership in the parent callable's
   own `signature_documentation` text. `rust-basic-mutations/body-only` exists to
   catch exactly this.

### Generic and lifetime parameters? **Yes, both — but with one kind.**

`Cursor<'a, T>` yields two records, both `kind: TypeParameter`,
`enclosing_symbol` = the struct:

```
display_name "'a", signature "'a"
display_name "T",  signature "T"
```

A lifetime is distinguishable only by the leading `'` in its name. There is no
`LifetimeParameter` kind in the output.

A **synthetic `Self`** appears as `kind: TypeParameter`, `display_name "Self"`,
`signature "Self: Planner + ?Sized"`, enclosed by the trait. It is not a source
declaration and must be dropped. It appears for `trait Planner` (which has a
method) and not for the empty `trait Retry` added by the `add-symbols` mutation,
so its presence cannot be relied on either way.

### `signature_documentation`? **Populated for every symbol, text only.**

`language` is `"rust"` and `text` is the rendered declaration —
`pub fn route(&self, destination_relays: Vec<RelayUrl>, page_size: u32, include_origin: bool) -> Vec<RelayUrl>`.
Two caveats:

- `signature_documentation.occurrences` is **always empty** (0 of 81 symbols have
  any). Type references inside a signature cannot be resolved from it. They must
  be resolved from the enclosing `Document.occurrences`, whose ranges do fall
  inside the declaration's source range and do carry the target symbol, including
  cross-crate (`… cargo nmp-nip29 0.1.0 relay/RelayUrl#`) and external
  (`… cargo alloc https://github.com/rust-lang/rust/library/alloc vec/Vec#`).
- The text is **wrapped across lines** once a signature grows past roughly sixty
  characters. Adding `max_events: u32` to `route` flips its signature from one
  line to six. Normalize to one line before it reaches anything canonical.

Visibility is only available as a prefix of this text: `pub `, `pub(crate) `, or
nothing.

### Doc comments? **Yes, in full.**

`documentation` is a `Vec<String>`; rust-analyzer puts the whole raw Markdown doc
comment in element 0, paragraphs separated by `\n\n`. `//!` inner docs land on the
module symbol, including the crate root. The first non-empty paragraph is a
faithful summary source.

One hazard: an associated type in a trait **impl** carries the documentation of
the *right-hand side* type, not of the associated type. `impl Planner for
ReadRequest { type Plan = Vec<RelayUrl>; }` produces a symbol documented with the
entire 8 KB rustdoc of `std::vec::Vec`.

### Declaration classes it silently omits

Confirmed by reading the index, not by assumption:

- **Tuple-struct fields.** `pub struct QueryId(pub u64);` produces exactly one
  symbol, the struct. There is no `.0` field symbol.
- **Tuple-variant payloads.** `Relays(Vec<RelayUrl>)` produces one `EnumMember`
  whose signature is `Relays(Vec<RelayUrl>)` and no child symbols. Struct variants
  *do* get field children (`Scope#Author#pubkey.`, `Scope#Author#relay.`).
- **Packages.** There is no package/crate `SymbolInformation`. A crate surfaces
  only as a `crate/` module symbol carrying the `//!` doc, plus the crate name and
  version embedded in every symbol string
  (`rust-analyzer cargo nmp-query 0.1.0 …`). A package node must be synthesized
  from that, and a package description must come from `Cargo.toml`.
- **Relationships.** `SymbolInformation.relationships` is empty for all 81
  symbols. Trait implementations are not reported as relationships; they show up
  only as impl-block symbols and occurrences.

### Records it emits that are not declarations

- **Impl blocks.** `query/impl#[ReadRequest]` and `query/impl#[ReadRequest][Planner]`,
  both `kind: TypeAlias`, both with an **empty `display_name`**, both carrying a
  copy of the implementing type's documentation. Members are named *through* the
  impl block — `query/impl#[ReadRequest]route().` — so real hierarchy requires
  rewriting `impl#[T]` and `impl#[T][Trait]` back to `T`. If impl blocks become
  nodes, editing `ReadRequest`'s doc comment changes three symbols instead of one
  (see `rust-basic-mutations/change-summary`).
- `enclosing_symbol` is **empty for every globally-addressable symbol**. Parentage
  for anything that is not a `local N` must be parsed out of the SCIP symbol
  string's descriptor grammar (`query/ReadRequest#group.`).

### Non-fatal diagnostics on stderr

Indexing `rust-basic` logs, and still exits 0:

```
ERROR Bug: definition at crates/nmp-nip29/src/relay.rs:5:16-5:21 should have been in an SCIP document but was not.
```

Line 5, columns 16–21 (zero-based) is the token `Clone` inside
`#[derive(Debug, Clone, PartialEq, Eq)]` on `RelayUrl`. The index is complete
otherwise. **The extractor must not treat stderr content as failure**; use the
exit status and index validity. This diagnostic is reproducible and appears in
every run of every `rust-basic` mutation.

---

## TypeScript — `scip-typescript index`

| | |
|---|---|
| Command | `npx --yes @sourcegraph/scip-typescript@0.4.0 index --no-progress-bar` run with the fixture root as the working directory |
| Tool version | `scip-typescript 0.4.0`, reported verbatim in `Index.metadata.tool_info.version` |
| Output | `index.scip` in the working directory; `--output <path>` is supported |
| Wall clock | 1.0–1.5 s |
| Index size | 23,617 bytes, 7 documents, 116 `SymbolInformation` records |
| Prerequisite | `npm install` must have run — the indexer loads the project's own `typescript` for parsing. It resolves `lib.*.d.ts` against its **own bundled TypeScript 5.9.3**, not the project's 5.6.3, so stdlib monikers carry `npm typescript 5.9.3` |
| Exit status | 0, no stderr diagnostics |

`Document.language` is the **empty string** for every document.
`Index.external_symbols` is empty.

Multi-package layout works without `--yarn-workspaces` or `--pnpm-workspaces`:
package identity is taken from the nearest `package.json` to each file, so
`ts-basic`'s `@nmp/nip29` and `@nmp/query` are attributed separately and
cross-package references resolve.

### Does it emit named parameters as their own SCIP symbols? **Yes — globally.**

Every declared parameter of a function, method or constructor gets a fully
qualified symbol with a `(name)` descriptor suffix:

```
scip-typescript npm @nmp/query 0.1.0 src/`query.ts`/ReadRequest#route().(destinationRelays)
```

This is much better than the Rust case: the symbol is stable identity, and body
locals and arrow-closure parameters are `local N` instead, so **the
local/declaration boundary is exactly the `local ` prefix**. Parameter position
is still not reported and must be recovered from occurrence order or by parsing
the callable's hover text.

Constructor parameter properties (`constructor(public group: GroupId)`) are
reported as `(property) group: GroupId` rather than `(parameter) …`, so a
parameter property is indistinguishable from a field by hover text alone. The
`ts-basic` fixture avoids them and declares the fields separately; a real
repository will hit this.

### Generic parameters? **Yes. Lifetimes: not applicable.**

`class Cursor<T>` yields `src/`query.ts`/Cursor#[T]` — descriptor `[T]`, hover
`T: T`. Its definition occurrence is in the document, so its position is
recoverable.

### `signature_documentation`? **Never. Not once.**

All 116 symbols have `signature_documentation` unset. The only signature
information is the first element of `documentation`, a fenced code block:

```
documentation[0] = "```ts\n(method) route(destinationRelays: RelaySet, pageSize: number, includeOrigin: boolean): RelayEndpoint[]\n```"
documentation[1] = "Route this request, honouring the caller's relay set and page size."
```

That fence is the **only** source of declaration kind and declared type, because:

- `SymbolInformation.kind` is `UnspecifiedKind` for **every** symbol.
- `SymbolInformation.display_name` is **empty** for every symbol.
- `SymbolInformation.enclosing_symbol` is **empty** for every symbol.

So for TypeScript, name, kind and parentage all have to be parsed out of the SCIP
symbol string's descriptor grammar, and declared type out of the hover fence.
Observed fence prefixes in this fixture: `module "x.ts"`, `class C`,
`interface I`, `enum E`, `(enum member) M = v`, `type A`, `var X: T`,
`(property) p: T`, `(method) m(...): T`, `constructor(...): C`,
`(parameter) p: T`, and a bare `T: T` for a type parameter.

Two hazards in the fence:

- `const` is rendered as `var`. `const` versus `let` is not recoverable.
- An unannotated `export const PROTOCOL_VERSION = 29` renders as
  `var PROTOCOL_VERSION: 29` — the *literal* type. Changing the value changes the
  declared type and therefore the surface. `ts-basic` keeps one such declaration
  (`@nmp/nip29`'s `PROTOCOL_VERSION`) on purpose and annotates the others.

### Doc comments? **Yes, except on modules.**

TSDoc prose arrives as `documentation[1]`, paragraphs separated by `\n\n`. Three
behaviours worth pinning:

- **Module TSDoc is dropped.** Every module symbol's documentation is only the
  `module "x.ts"` fence, no matter what TSDoc header the file carries. Verified on
  all seven documents. If modules are treated as context-bearing, every
  TypeScript module will report a missing summary and will need baseline
  grandfathering or a policy exemption. **This needs a product decision.**
- **A class's TSDoc is copied onto its constructor**, replacing whatever TSDoc the
  constructor itself carries. Verified: `ReadRequest`'s constructor is documented
  `/** Build a request for one group. */` in source and comes out with the class's
  paragraph instead.
- **A leading TSDoc block attaches to the next declaration.** A file-header
  `/** … */` becomes the first declaration's summary. `ts-basic`'s
  `missing-summary.ts` uses a plain `/* … */` header for this reason; with a TSDoc
  header, `UndocumentedBudget` picks up a summary it is not supposed to have.

### Declaration classes it silently omits

- **Visibility.** A `private` member's hover is `(property) lastPlan: RelaySet` —
  identical in form to a public one. There is no modifier anywhere in the SCIP
  output. `ReadRequest.lastPlan` in the fixture is private and indistinguishable
  from `ReadRequest.origin`. **TypeScript visibility is not recoverable from
  scip-typescript 0.4.0.** Every TypeScript member will have to be
  `Visibility::Unspecified` unless the extractor parses source itself.
- **Members of anonymous object types.** The `Scope` discriminated union in
  `src/query/filters.ts` has its `kind`/`relays`/`pubkey`/`relay` properties
  emitted as `local N`, so a union's arms produce no reviewable children. Only the
  alias itself is a symbol.
- **`export *` re-exports.** `src/index.ts` in both packages produces exactly one
  symbol, the module. Re-exports create no symbols and no relationships.
- **Packages.** As in Rust, there is no package `SymbolInformation`; package name
  and version live only in the symbol string prefix. A package description must
  come from `package.json`.

### What it does emit that rust-analyzer does not

`SymbolInformation.relationships` is populated: `ReadRequest#` carries
`is_implementation` to `Planner#`, and each implementing member carries
`is_implementation`/`is_reference`/`is_definition` to the interface member it
satisfies. This is usable for `TypeRefRole::Implements` in TypeScript but has no
Rust counterpart, so the core must not require it.

---

## Reproducing

```sh
cd fixtures/rust-basic && cargo build && rust-analyzer scip .
cd fixtures/ts-basic   && npm install && npx tsc --noEmit \
  && npx --yes @sourcegraph/scip-typescript@0.4.0 index --no-progress-bar
```

Both write `index.scip` into the fixture root; both fixtures gitignore it.

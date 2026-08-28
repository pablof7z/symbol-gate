# The canonical surface

The canonical surface is the deterministic list of every declaration a repository
declares under one signed policy. Identical source, policy, extractor versions, and
normalization version produce a byte-identical surface on any machine.

**The surface is not what is signed.** A signature covers one symbol's
*declaration* — a short rendering of the name, kind, visibility and members a
reader sees written — and there is one signature per symbol. The surface is where
declarations come from; it is never itself hashed into an approval. That is what
lets one changed declaration cost one approval and leave every other signature
standing.

This document is the contract the review web application consumes. Field names,
enum wire strings, the key grammar, and the canonicalization rules are stable
within a schema version; adding a schema version is how they change.

Everything here is taken from `crates/symbol-gate-core/src/`: `symbol.rs` for the
node model, `surface.rs` for the surface document, `canonical.rs` for
canonicalization, `declaration.rs` for the declaration renderer and the readable
symbol path, `policy.rs` for policy, `approval.rs` for the event store, and
`verify.rs` for the question every symbol is asked.

## The canonical node

One reviewable name is one `CanonicalNode`. A node carries only information owned
by that symbol.

| Field | Type | Meaning |
| --- | --- | --- |
| `language` | string | Language identifier the symbol belongs to, matching the key prefix and the extractor's configured `language`. |
| `key` | string | Canonical identity. See [the key grammar](#the-canonical-key-grammar). |
| `parent_key` | string, optional | The nearest ancestor of this key that is itself a node in this surface. Always a real ancestor of the key — an extractor that reports an unrelated parent is rejected with `extraction_incomplete` — and re-pointed upward by `scan` when policy filtering removed the original parent. Absent for a root node, and absent whenever the extractor reported no parent and none could be recovered, so **absent does not by itself mean top level**. Derive the full path from the key; use `Surface::ancestors_of` for the ancestors that exist as nodes. |
| `name` | string | The declared name as written in source, normalized to one line. |
| `kind` | string | Declaration role. One of the [kind wire names](#kinds). |
| `disambiguator` | string, optional | Adapter-supplied overload discriminator, present only where the language permits overloads. |
| `position_within_parent` | integer, optional | Zero-based ordinal among siblings *whose order is semantically significant* — parameters, generic parameters, positional variants. Absent where sibling order carries no meaning, so reordering unordered members manufactures no review work. |
| `visibility` | string | `public`, `package`, `module`, `protected`, `private`, or `unspecified`. `unspecified` means the extractor did not report visibility; it is not a synonym for private. |
| `summary` | string, optional | The normalized one-line source-owned summary. Absent when source supplies none. Never AI-generated. |
| `extended_documentation` | string, optional | Normalized Markdown beyond the summary, excluding any `# Examples` section. Rust-only today. See [documentation](#documentation). |
| `examples` | array of object, optional | Fenced code blocks from a `# Examples` doc section, in source order. Rust-only today. See [documentation](#documentation). Omitted when empty. |
| `doc_links` | array of object, optional | Sorted, deduplicated intra-doc links written in this symbol's own documentation. Rust-only today. See [documentation](#documentation). Omitted when empty. |
| `shape` | object | The normalized declaration role. See [shape](#shape). |
| `resolved_type_references` | array, optional | Sorted, deduplicated type occurrences from this declaration. See [type references](#type-references). Omitted when empty. |
| `labels` | array of string, optional | Sorted, deduplicated signed labels attached to this exact key. Omitted when empty. |
| `origin` | object | `{"kind":"source_authored"}` or `{"kind":"generated","generator":"<string or null>"}`. |

Optional fields are omitted from the serialization when absent or empty, so
`"labels": []` never appears. A consumer must treat an absent array as empty and an
absent optional as null.

### Shape

`shape` describes what a declaration declares. It is never a copied implementation
body, and every text field is normalized to a single line.

| Field | Type | Meaning |
| --- | --- | --- |
| `form` | string | `container`, `type_decl`, `contract_decl`, `callable`, `data_member`, `variant`, `parameter_decl`, `macro_decl`, or `unclassified`. |
| `declared_type` | string, optional | Declared type text for fields, parameters, constants, and aliases. |
| `return_type` | string, optional | Return type text for callables. |
| `payload` | string, optional | Enum variant payload text. |
| `default_value` | string, optional | Declared default value, where the language has one. |
| `modifiers` | array of string, optional | Sorted, deduplicated declaration modifiers such as `async` or `readonly`. |
| `bounds` | array of string, optional | Sorted, deduplicated bounds, supertraits, or extends clauses. |

`form` is the only required member; it defaults to `unclassified` when an adapter
does not classify a declaration.

`Shape` deliberately carries no parameter count, and no field on any node is
derived from that node's children. The parameter nodes are the record of how many
parameters there are. A derived count would make one added parameter move two
nodes, and a node that moves because a child moved is a node nobody edited being
put back in front of a reviewer.

That is a rule about *nodes*. A **declaration** is the opposite: it renders a
callable's parameters, an enum's variants and a type's fields inside the owner's
text, so approving the owner covers them and nothing is ever signed twice. See
[the declaration](#the-declaration).

### Type references

Each entry links one type occurrence in this declaration to what it resolves to.
Type references never create hierarchy.

| Field | Type | Meaning |
| --- | --- | --- |
| `role` | string | `declared_type`, `return_type`, `payload`, `bound`, `implements`, or `extends`. |
| `text` | string | The deterministic displayed text of the occurrence, retained even when unresolved. |
| `target` | object | `{"kind":"resolved","symbol_key":"…"}`, `{"kind":"external","moniker":"…"}`, or `{"kind":"unresolved"}`. |

A type Symbol Gate cannot resolve keeps its `text` and records
`{"kind":"unresolved"}`. It is never silently discarded — an unresolved type is
visible information, and losing it would hide a change.

`scan` downgrades any `resolved` target whose node did not survive policy
filtering into an `external` target carrying that key as its moniker, so a
reference in a signed surface never points at a key the surface does not contain,
and the relationship stays visible instead of being dropped. A target outside the
repository is reported the same way, which is why an external `moniker` reads like
a key — `rust::pkg:alloc/mod:vec/other:Vec` — without being one. Resolve only
`resolved` targets; never look up a moniker.

How each preset arrives at these is in
[what the first-party presets supply](#what-the-first-party-presets-supply), and it
is worth reading before building navigation on them.

### Documentation

`summary` is the only documentation field every preset populates. The Rust
preset (`rust-analyzer scip`) additionally splits a symbol's own `///`/`//!`
doc comment into `extended_documentation`, `examples`, and `doc_links`, so
that a description and its examples live beside the symbol in ordinary Rust
documentation rather than in Symbol Gate-specific metadata. TypeScript keeps
today's one-line-summary behavior; these three fields stay absent or empty
for every non-Rust node, and nothing about their schema is language-specific
— any adapter could populate them.

- **`extended_documentation`** is the Markdown that follows the first
  paragraph, with any `# Examples` section (heading and fenced blocks)
  removed. Its Markdown syntax is preserved, but whitespace is normalized
  deterministically: line endings and trailing whitespace are stripped, runs
  of blank lines collapse to one, and a paragraph's own internal line breaks
  collapse to single spaces — the same treatment `rustfmt` (or hand editing)
  gives a rewrapped `///` comment, so reflowing a paragraph at a different
  width does not reopen approval. A heading, blockquote, or list item keeps
  its own line breaks, since those are Markdown-significant. Absent when
  there is no prose beyond the summary.
- **`examples`** is an ordered array of `{"info_string":"…","code":"…"}`,
  one entry per fenced code block found under a `# Examples` heading, in
  source order. `info_string` is the fence's info string exactly as written
  (`rust`, `no_run`, `ignore`, `should_panic`, `compile_fail`, or empty).
  `code` is the fenced block's contents, byte-for-byte, aside from a single
  trailing newline trim — Symbol Gate consumes an example, it never rewrites
  it, so it stays valid input to `rustdoc`/`cargo test --doc`. Prose written
  inside a `# Examples` section, between or around its code blocks, is not
  itself promoted anywhere: the section's reviewable content is its code.
  Omitted when empty.
- **`doc_links`** is a sorted, deduplicated array of
  `{"text":"…","target":{...}}`, one entry per distinct intra-doc link found
  in the symbol's own documentation (for example `` [`RelayUrl`] ``,
  `[relay::RelayUrl]`, or a disambiguated `` [`struct@RelayUrl`] ``). `text`
  is the link as written, backticks stripped. `target` is
  `{"kind":"resolved","symbol_key":"…"}` when the link's last path segment
  uniquely names another node in the same surface, or `{"kind":"unresolved"}`
  otherwise — an ambiguous or missing match is a normal, signed,
  reviewable state, never an error and never a guess. Resolution is
  best-effort name matching against the surface being built, not rustc's
  path resolution: rust-analyzer's SCIP output does not encode intra-doc
  links as occurrences, so there is nothing more precise to consult. Omitted
  when empty.

Like `summary`, none of these three fields is ever generated, inferred, or
substituted — a symbol with no doc comment reports all of them absent or
empty, exactly as one with a doc comment reports its own. Only source-owned
text ever appears here, consistent with [no AI judgment of whether a name is
good](../scope.md#no-ai-judgment-of-whether-a-name-is-good).

A symbol's own `summary`, `extended_documentation`, `examples`, and
`doc_links` come only from a doc comment attached directly to that symbol —
never from a parent, sibling, or containing declaration. A struct field or
enum variant with its own doc comment reports its own content on its own
node; an undocumented parameter (Rust has no stable syntax for documenting
one directly) reports all four absent or empty, and is still extracted and
reviewable.

These three fields are ordinary members of `CanonicalNode`, and they are part of
the surface exactly as `summary` already is. They are **not** part of any
declaration: editing an example, adding a paragraph, or changing a doc link
changes what the review application shows a reader and costs no approval. See
[what a declaration must never contain](#what-a-declaration-contains-and-what-it-must-never-contain).
Source line and column are never part of this or any canonical content — moving a
doc comment to a different line or file, without changing its text, changes
nothing here.

**A worked example.** Two real scans of `fixtures/rust-basic` with one of its
`rust-basic-mutations` applied, showing `struct:ReadRequest` after each edit.

With `# Examples` added to its doc comment (`change-examples`):

```json
{
  "summary": "A request to read events from one group across a relay set.",
  "examples": [
    { "code": "let limit = 10;\nassert!(limit > 0);" },
    {
      "info_string": "no_run",
      "code": "# use nmp_query::query::ReadRequest;\n# use nmp_nip29::group::GroupId;\n# use nmp_nip29::relay::RelayUrl;\nlet group = GroupId { name: \"root\".into(), home: RelayUrl::new(\"example.test\".into(), true) };\nlet request = ReadRequest::new(group, RelayUrl::new(\"example.test\".into(), true), 10);"
    }
  ]
}
```

`info_string` is omitted for the first example: its fence was written plain,
with no language tag. `summary` is untouched, and `extended_documentation` is
absent — the doc comment has no prose outside the `# Examples` section.

With a resolving and a non-resolving intra-doc link added instead
(`change-doc-link`):

```json
{
  "summary": "A request to read events from one group across a relay set.",
  "extended_documentation": "See [`Cursor`] for paging through results, and [`Nonexistent`] for nothing at all.",
  "doc_links": [
    {
      "text": "Cursor",
      "target": { "kind": "resolved", "symbol_key": "rust::pkg:nmp-query/mod:query/struct:Cursor" }
    },
    { "text": "Nonexistent", "target": { "kind": "unresolved" } }
  ]
}
```

`Cursor` is a real struct declared in the same file, so it resolves.
`Nonexistent` names nothing in the surface, so it stays `unresolved` rather
than guessing — a normal, signed, reviewable state. Both mutations move only
`struct:ReadRequest`'s node, and neither moves its declaration, so neither costs
an approval.

### Kinds

The `kind` wire name identifies the declaration role; the tag is what appears
inside a canonical key. Context-bearing kinds owe a one-line summary when they are
new or changed.

| Wire name | Key tag | Context-bearing | Parameter |
| --- | --- | --- | --- |
| `repository` | `repo` | yes | no |
| `package` | `pkg` | yes | no |
| `module` | `mod` | yes | no |
| `namespace` | `ns` | yes | no |
| `struct` | `struct` | yes | no |
| `class` | `class` | yes | no |
| `enum` | `enum` | yes | no |
| `union` | `union` | yes | no |
| `interface` | `iface` | yes | no |
| `trait` | `trait` | yes | no |
| `type_alias` | `alias` | yes | no |
| `function` | `fn` | no | no |
| `method` | `method` | no | no |
| `constructor` | `ctor` | no | no |
| `field` | `field` | no | no |
| `property` | `prop` | no | no |
| `constant` | `const` | no | no |
| `static` | `static` | no | no |
| `enum_variant` | `variant` | no | no |
| `parameter` | `param` | no | yes |
| `type_parameter` | `tparam` | no | yes |
| `lifetime_parameter` | `lparam` | no | yes |
| `macro` | `macro` | no | no |
| `local` | `local` | no | no |
| `other` | `other` | no | no |

The default policy includes every kind except `local` and `other`. `local` exists
so that a future policy can opt into local bindings explicitly; `other` exists so
an adapter can report a declaration class Symbol Gate does not model without
pretending it is something else.

## What a node deliberately does not contain

An implementation body. A file path. A source range. A Git commit. A timestamp. An
absolute path. A locale-dependent rendering. Any list of its own children.

Paths and ranges are inspection metadata. `scan` returns them in a separate
`locations` map keyed by symbol key, and writes them to an inspection-only sidecar
under `.symbol-gate/work/` that verification ignores. Moving a declaration between
lines, reformatting a file, or renaming a file changes none of them into surface
changes. Moving a declaration to a different actual parent does change the surface,
because the parent is part of the key.

The absence of a Git commit is deliberate and load-bearing: approval survives
rebases, cherry-picks, and implementation-body edits, because none of those change
what was signed. See [trust-model.md](trust-model.md).

## Why a node's content is independent of its children

**A node's canonical content never mentions its children.**

Without this, every added leaf would mark its parent, its grandparent, and the
package changed, and a reviewer approving a package would be approving a change
they did not read. It also forecloses inherited approval by construction:
approving a container cannot approve a child, because the container's content
never contained the child.

It holds because there is no field on a parent derived from its children, rather
than because a rule enforces it. Adding a method to a trait, or a symbol to a
module, leaves the trait and the module byte-identical.

The one place children *do* appear is the declaration, and only for the children
that are not declarations in their own right: a parameter, a variant, a field. They
have no signature of their own precisely because they are inside their owner's. See
[the declaration](#the-declaration) for which children those are and why the two
rules do not contradict each other.

## The canonical key grammar

```
key       = language "::" [ segment *( "/" segment ) ]
segment   = kind-tag ":" name [ "#" disambiguator ]
```

`SymbolKey::root("rust")` is `rust::`. Each child appends `/` and a segment, except
directly under the root, where the `::` already separates.

```
rust::
rust::pkg:nmp-nip29
rust::pkg:nmp-nip29/mod:relay
rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl
rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/field:host
typescript::mod:src/mod:reader/class:Reader/method:read#1
```

The four grammar characters are percent-escaped inside a name or disambiguator, so
a declaration cannot forge hierarchy by being named `a/struct:B`:

| Character | Escape |
| --- | --- |
| `/` | `%2F` |
| `#` | `%23` |
| `:` | `%3A` |
| `%` | `%25` |

A field literally named `a/b#c:d%e` at the root of `rust` gets the key
`rust::field:a%2Fb%23c%3Ad%25e`, whose parent is `rust::` — as it should be.

A key is derived from language, actual parent identity, kind, name, and the
adapter's disambiguator. It never contains a file path or a source range, and it
never contains a package **version** — a dependency bump must not churn every key
in the surface. Because the kind is in the key, a declaration that changes kind
gets a new key, and therefore a new symbol path, and therefore no signature.

The same is true of renames and moves. **Symbol Gate does not attempt semantic
rename detection.** A renamed or moved declaration is simply a symbol nobody has
signed yet; the one it replaced is no longer asked about, because a symbol that no
longer exists is not a symbol whose approval could be missing. The reviewer decides
whether that is what happened, by reading the declaration in front of them.

Ancestor keys are derived textually with `SymbolKey::ancestors()`, so a client can
reconstruct a full path without consulting the surface. `Surface::ancestors_of`
filters that chain to the ancestors that actually exist as nodes — the language
root `rust::` normally has no node of its own, and a consumer must not assume every
ancestor key resolves.

## Canonicalization

Canonical JSON is an RFC 8785-style profile, implemented in `canonical.rs`:

- Object members sorted by UTF-16 code unit, not by byte and not by Unicode
  scalar. `{"Z":4,"a":2,"b":1,"é":3}`.
- No insignificant whitespace anywhere.
- **No floating point.** A float in a value that is about to be canonicalized is an
  error (`malformed`), not a rounding decision. Every numeric field in every
  Symbol Gate document is an integer.
- Strings escape `"`, `\`, backspace, form feed, LF, CR, and tab as their short
  escapes, and every other control character below `U+0020` as `\u00xx`. Non-ASCII
  characters are emitted literally as UTF-8.
- Arrays keep their order; the producer is responsible for having sorted them.

Text reaching a canonical field is normalized first:

- A leading UTF-8 BOM is stripped.
- CRLF and lone CR become LF.
- Text is normalized to Unicode NFC.
- Tabs become a single space; trailing whitespace is trimmed on every line.
- One-line fields — `name`, `summary`, every `shape` text field, every type
  reference `text`, and each `doc_links` entry's `text` — additionally collapse
  all whitespace runs to a single space, so a doc comment rewrapped at a
  different width is not a surface change.
- `extended_documentation` keeps its line breaks (it is Markdown, not one
  line), but a paragraph's own internal line breaks still collapse to single
  spaces, blank-line runs collapse to one, and leading/trailing blank blocks
  are trimmed — the multi-line counterpart of the one-line rule above. A
  fenced code block, heading, blockquote, or list item keeps its lines as
  written. `examples[].code` is never normalized this way: it stays
  byte-for-byte (aside from one trailing newline trim), because it must
  remain valid `rustdoc`/doctest input, not merely readable prose.

Multi-valued canonical fields are sorted and deduplicated: `labels`,
`shape.modifiers`, `shape.bounds`, `doc_links`, and `resolved_type_references`.
`examples` is the one array kept in source order rather than sorted — the
order examples appear in a doc comment is itself part of what an author
wrote. Surface nodes are stored sorted by key, and `Surface::new` deduplicates
by key on construction.

`normalization_version` is `1`. It is part of the signed policy digest, so bumping
it invalidates every signed surface and forces explicit reapproval. That is the
intended cost: a change to what normalization means is a change to what was
approved.

Nothing machine-specific reaches a digest. No timestamps, no absolute paths, no
locale, no hash-map iteration order — every collection that reaches canonical form
is a `BTreeMap`, a `BTreeSet`, or an explicitly sorted `Vec`.

## The declaration

A **declaration** is the short rendering of one symbol that a signature covers. It
is produced by `declaration.rs`, and there is exactly one implementation: the review
application receives the rendered string on the wire, the browser hands that string
to the reviewer's signer, and `verify` re-renders it and compares byte for byte. One
renderer means what is displayed, what is signed, and what is checked cannot come
apart.

```
pub struct RelayUrl {
    pub host: String,
    pub secure: bool,
}
```

```
pub fn plan(destination_relays: Vec<RelayUrl>, budget: u32) -> Self::Plan
```

```
pub enum Scope {
    Author { pubkey: String, relay: RelayUrl },
    Everything,
    Relays(Vec<RelayUrl>),
}
```

Those three are real output, from `fixtures/rust-basic`. The renderer is
per-language: `rust()` writes Rust, `typescript()` writes TypeScript, and a
language with no renderer of its own falls back to a neutral `kind name` form.
Adding a language means adding a renderer, never changing what a signature means.

### What a declaration contains, and what it must never contain

It contains the name, the declaration kind, the declared visibility, and the
members — parameters, generic parameters, variants, fields.

**It never contains documentation.** Not the summary, not the extended
documentation, not the examples, not the doc links. This is the rule the question
channel rests on: a reviewer asks about a symbol, an agent answers by rewriting
that symbol's documentation, and if the answer moved the declaration the reviewer
would have to re-approve a name that did not change — and every answer would look
like an API change. So the renderer never reads a documentation field, and
`e2e_languages.rs` asserts it against what the real indexers emit.

It never contains an implementation body, a file path, a line number, a Git commit,
or a timestamp, for the same reasons a node does not.

### Members: inside the declaration, never beside it

Some children are not declarations in their own right. `hosts_member(owner, child)`
in `declaration.rs` decides which, and the answer is:

| Owner | Members |
| --- | --- |
| function, method, constructor, macro | parameters, type parameters, lifetime parameters |
| struct, class, interface, union, enum, trait, type alias | type parameters, lifetime parameters |
| enum, union | variants |
| struct, class, interface, union | fields, properties |
| enum variant | fields, properties |

**One rule, stated once: nothing that appears inside another symbol's rendered
declaration is separately signable.** Approving the owner covers it, once. Giving
a parameter its own signature would offer the same change for approval twice, and
would allow the meaningless state where `route(relay)` is approved while
`relay`'s own type is not.

The converse matters as much, and is where this went wrong four separate times: a
member folded in here **must** actually be rendered, or it is a name nobody ever
approves. `Property` was missing from the table, so every TypeScript class
rendered as `class ReadRequest {}` — telling a reviewer nothing, and leaving that
signature valid when a property's type changed. A variant's own fields were
folded into nothing, and a type's generic parameters likewise, so `Cursor`
rendered as `pub struct Cursor { remaining: &'a [T] }` using `'a` and `T` it
never declared.

`e2e_languages.rs` asserts both directions as a property over both fixtures: for
every symbol, everything folded into it appears in its text, and nothing folded
into it is separately approvable.

The fold is transitive. A record variant's fields are members of the variant and
the variant is a member of the enum, so the fields reach the enum's text two hops
up:

```
pub enum Scope {
    Author { pubkey: String, relay: RelayUrl },
    Everything,
    Relays(Vec<RelayUrl>),
}
```

Members render in declaration order, because a signature over `(a, b)` must not be
a signature over `(b, a)`.

### The readable symbol path

An approval event's `symbol` tag is a readable path, not a canonical key:

```
nmp_query::query::filters::Scope
@nmp/query::src::query.ts::ReadRequest::route
```

`symbol_path` derives it from the key by dropping the language prefix, undoing
the grammar's percent-escaping, and turning a package name's hyphens into
underscores. **Every other segment survives**, including modules, an impl's
`other:` type, and an overload's `#` disambiguator.

#### Why every segment

The path is an identity, not a location. An approval is filed under it and
`verify` finds an approval by looking one up, so two declarations sharing a path
are one declaration as far as approval is concerned — and if their rendered text
also matches, **signing one approves the other**.

This function used to drop `mod:` and `other:` segments and the disambiguator, on
the reasoning that a module is where a declaration lives rather than what it is.
That is true of a location and false of an identity. Four consequences, all
observed rather than argued:

- `p::a::helper` and `p::b::helper` were one symbol. Two same-named private
  helpers in different modules is ordinary code.
- `symbol-gate status` printed `nmp_query` five times: a package and its four
  modules were one entry.
- Adding a module to a package made the *package* lose its approval.
- **Moving a public type to a different module was invisible.** Same path, same
  declaration text — a declaration does not name its module — so the signature
  over the old location still matched.

`crates/symbol-gate-core/tests/symbol_path_collision.rs` holds all four as tests
permanently. `verify` additionally refuses outright, with `malformed`, if two
reviewable symbols ever do share a path: a guard that should never fire, kept
because the failure it prevents is not a wrong answer but a confidently wrong
one.

#### It is the declaration site, not an import path

A type declared in a private module and re-exported at the crate root keeps its
declaration path. `FavaBuilder` is written in `mod builder` and `pub use`d at the
crate root, so Rust code says `fava::FavaBuilder` and its symbol path is
`fava::builder::FavaBuilder`.

That is deliberate. The path names where the declaration a signature covers is
written; an import route is a different fact, and one that can change without the
declaration changing at all.

#### A crate root is a module, and reads oddly the first time

`rust-analyzer` reports a crate's root module — its `lib.rs` — as `mod:crate`, so
its symbol path is `nmp_query::crate` and its rendered declaration is `mod crate`.
Beside it sits the package node, `nmp_query`, whose declaration is
`package nmp-query`.

Two entries whose names look almost the same, and they are genuinely two
declarations: one is the package, one is the module written in `lib.rs`. Under the
old path function both collapsed to `nmp_query`, which is part of why a package and
its four modules printed as five identical lines. Nothing to fix — it is what the
indexer reports and what the reviewer signs — but it is the first thing in the
output that looks like a bug and is not.

## What the first-party presets supply

SCIP is a wide format and real indexers fill in different parts of it. Observed
against `rust-analyzer 1.96.0` and `scip-typescript 0.4.0`, and recorded in
`crates/symbol-gate-core/src/extractor/scip_adapter.rs`:

| | rust-analyzer | scip-typescript |
| --- | --- | --- |
| symbol kind | always set | always unspecified |
| display name | set | always empty |
| signature documentation | set, with no occurrences inside it | absent |
| declaration text | from the signature | fenced block in the first documentation chunk |
| parameters | `local` symbols with an enclosing symbol | real descriptors |
| relationships | none | `is_implementation` for `extends` / `implements` |

Three consequences shape what a surface can say. The first two are things the
adapter reconstructs; the third is a limit that stands.

**Type references are attributed, not read off.** Neither preset marks up its own
signature text, so there is no "this token is that symbol" annotation to copy.
The adapter instead walks the index's ordinary reference occurrences and attributes
each to the nearest enclosing declaration whose own parsed shape names that type,
assigning the role — `declared_type`, `return_type`, `payload`, `bound` — from
where the occurrence falls within the parsed declaration. An occurrence it cannot
place is dropped rather than guessed at. This works for both presets: in the Rust
fixture, 23 of 68 nodes carry references, including cross-package ones. For
TypeScript, `is_implementation` relationships are additionally recorded as
`implements`, because that is the only signal that a class changed its base — the
hover text drops the `extends` clause entirely.

Because attribution is positional, a reference is evidence that a type is named in
a declaration, not a compiler-grade fact about it. Absence of a reference is not
evidence that a type is unused.

**Package nodes are synthesized.** No indexer emits a `SymbolInformation` for a
package, but a package is a reviewable declaration in its own right and a label
binds to a node rather than to a key fragment. The adapter therefore creates one
node per package the repository declares, taking its summary from the nearest
enclosing manifest — `[package].description` in `Cargo.toml`, `description` in
`package.json`. A package with no description simply has no summary; it is still
reviewable, because a declaration is a name and a shape and nothing about it
requires documentation.

**Generated origin is never claimed.** SCIP has a generated symbol role and the
adapter honors it when present, but neither preset sets it. So
`supports_generated_origin` is always `false` for both, and a policy with
`generated_code = "require"` fails closed with `coverage_unsupported` rather than
reporting a completeness nothing can deliver.

Visibility is recovered only where the indexer's declaration text keeps it, and
both presets keep enough. rust-analyzer preserves `pub` and `pub(crate)`, so Rust
visibility is exact, including the private default. For TypeScript, a `private`
member reports `private` and an exported one reports `public` — in the fixture,
`ReadRequest.lastPlan` is `private` where `ReadRequest.limit` is `public`, so a
member changing visibility changes its declaration rather than being an invisible
edit.

Where a language attaches no visibility to a declaration class, the field stays
`unspecified` rather than being guessed: parameters, enum variants, modules, and
packages report `unspecified` in the TypeScript fixture, and that is the honest
answer rather than a defaulted `public`.

**Documentation depth is currently Rust-only.** Both presets populate
`summary` the same way — the first non-empty prose paragraph. Only the Rust
preset additionally splits the rest of a doc comment into
`extended_documentation`, `examples`, and `doc_links` (see
[documentation](#documentation)); scip-typescript's `documentation` chunks
are read the same way they always were, one line, nothing more. This is a
preset-scope limitation, not a schema one — the three fields are ordinary
`CanonicalNode` members any adapter could populate.

### Rust parameter identity

rust-analyzer reports parameters as `local` symbols rather than descriptors, so a
local carrying an enclosing symbol is attached to that declaration's key. That
needs a guard: closure parameters are reported the same way, so a closure binding
named like a real parameter would collide with it. Parameters are admitted only
when their name appears in the enclosing declaration's own parsed parameter list,
matched in definition-occurrence order. Anything left over is a body-local binding
and is dropped with a diagnostic — which is what the `local N … matches no declared
parameter` lines in a scan's `diagnostics` are.

`position_within_parent` comes from that parsed parameter list — the declared slot
index — not from occurrence order, so it is stable against the indexer reordering
its output. Value parameters and generic parameters have separate ordinal spaces,
and a receiver (`self`, `this`) occupies slot 0 of the value space.

### What Rust keys actually look like

```
rust::pkg:nmp-nip29
rust::pkg:nmp-nip29/mod:crate
rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/field:host
rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays
rust::pkg:nmp-query/mod:query/trait:Planner/method:plan/param:budget
rust::pkg:nmp-query/mod:query/struct:Cursor/lparam:'a
```

An inherent or trait `impl` block contributes **no** key segment: a method on
`impl ReadRequest` sits directly under `struct:ReadRequest`, which is where a
reader looks for it. The crate root appears as `mod:crate`, alongside the package
node.

## The documents

### The surface, as `scan` builds it

**No file.** The surface is built fresh by every `scan` and by every `verify`, and
nothing persists it: a surface on disk would be a repository-controlled document
that a later run might believe. There was once an `approved/surface.json`; it is
gone, and so is the whole idea of an approved surface as a single object.

`ScanResult::surface` is what a client receives. Canonical JSON, schema version 1.
Six of the 68 nodes from a scan of `fixtures/rust-basic`, shown indented:

```json
{
  "nodes": [
    {
      "key": "rust::pkg:nmp-nip29",
      "kind": "package",
      "language": "rust",
      "name": "nmp-nip29",
      "origin": { "kind": "source_authored" },
      "shape": { "form": "container" },
      "summary": "Relay addressing and NIP-29 group vocabulary shared across the fixture workspace.",
      "visibility": "unspecified"
    },
    {
      "key": "rust::pkg:nmp-nip29/mod:relay",
      "kind": "module",
      "language": "rust",
      "name": "relay",
      "origin": { "kind": "source_authored" },
      "parent_key": "rust::pkg:nmp-nip29",
      "shape": { "form": "container" },
      "summary": "Relay addresses.",
      "visibility": "public"
    },
    {
      "key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
      "kind": "struct",
      "language": "rust",
      "name": "RelayUrl",
      "origin": { "kind": "source_authored" },
      "parent_key": "rust::pkg:nmp-nip29/mod:relay",
      "shape": { "form": "type_decl" },
      "summary": "A validated relay websocket address.",
      "extended_documentation": "Held by value everywhere so that a relay set is a plain `Vec<RelayUrl>`.",
      "visibility": "public"
    },
    {
      "key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/field:host",
      "kind": "field",
      "language": "rust",
      "name": "host",
      "origin": { "kind": "source_authored" },
      "parent_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
      "resolved_type_references": [
        {
          "role": "declared_type",
          "target": {
            "kind": "external",
            "moniker": "rust::pkg:alloc/mod:string/other:String"
          },
          "text": "String"
        }
      ],
      "shape": { "declared_type": "String", "form": "data_member" },
      "summary": "Host portion of the relay address, without a scheme.",
      "visibility": "public"
    },
    {
      "key": "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route",
      "kind": "method",
      "language": "rust",
      "name": "route",
      "origin": { "kind": "source_authored" },
      "parent_key": "rust::pkg:nmp-query/mod:query/struct:ReadRequest",
      "shape": {
        "form": "callable",
        "return_type": "Vec<RelayUrl>"
      },
      "summary": "Route this request, honouring the caller's relay set and page size.",
      "visibility": "public"
    },
    {
      "key": "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays",
      "kind": "parameter",
      "language": "rust",
      "name": "destination_relays",
      "origin": { "kind": "source_authored" },
      "parent_key": "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route",
      "position_within_parent": 1,
      "resolved_type_references": [
        {
          "role": "declared_type",
          "target": {
            "kind": "resolved",
            "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl"
          },
          "text": "RelayUrl"
        },
        {
          "role": "declared_type",
          "target": {
            "kind": "external",
            "moniker": "rust::pkg:alloc/mod:vec/other:Vec"
          },
          "text": "Vec"
        }
      ],
      "shape": { "declared_type": "Vec<RelayUrl>", "form": "parameter_decl" },
      "visibility": "unspecified"
    }
  ],
  "normalization_version": 1,
  "schema_version": 1
}
```

Serialized it is one line with no insignificant whitespace. `scan` reports a
`surface_digest` over it, which is useful for telling two scans apart and is
**not** what anything signs — see [the declaration](#the-declaration).

Things to read out of it:

The package node's summary is its `Cargo.toml` description — a package has no doc
comment to take one from, so a manifest description is the source. Its visibility
is `unspecified` because a crate does not declare one, which is not the same as
private.

The parameter is a first-class node with its own key, its own declared slot, and
its own type text. It has no summary, and that is correct — parameters are not
context-bearing, and their callable and type supply the context. Its
`position_within_parent` is `1` because the receiver `self` holds slot `0`.

`route`'s *node* does **not** list its parameters, and carries no count of them
either: its canonical content is independent of what hangs beneath it, so adding a
fourth parameter leaves this node byte-identical. `route`'s *declaration* does list
them, which is why adding a parameter costs `route` its approval and costs nothing
else anything. The two rules are the same rule seen from either end — the node is
what the surface stores, the declaration is what a human signs.

The parameter's two type references show the split that matters for navigation:
`RelayUrl` resolves to a node in this surface, in a *different package*, so a client
can navigate to it; `Vec` is external, keeps its display text, and is not
navigable. The `moniker` on an external target is rendered in the same key grammar,
which makes it readable — but it is not a key in this surface and nothing resolves
it.

### `.symbol-gate/policy.toml`

Authored as TOML, hashed as a canonical JSON projection, so TOML formatting,
comments, and key order never change the signed digest. This is what
`symbol-gate init` wrote for `fixtures/rust-basic`:

```toml
format_version = 1
repository_id = "sg-5e84dd416d245ebd6ced0448452f0136"
normalization_version = 1
roots = [
    "crates/nmp-nip29",
    "crates/nmp-query",
]
exclude = [
    "**/.git/**",
    "**/.symbol-gate/**",
    "**/dist/**",
    "**/node_modules/**",
    "**/target/**",
    "**/vendor/**",
]
source_globs = [
    "**/*.c", "**/*.cc", "**/*.cpp", "**/*.cs", "**/*.go", "**/*.h", "**/*.hpp",
    "**/*.java", "**/*.js", "**/*.jsx", "**/*.kt", "**/*.mjs", "**/*.php", "**/*.py",
    "**/*.rb", "**/*.rs", "**/*.scala", "**/*.swift", "**/*.ts", "**/*.tsx",
]
generated_code = "exclude"
include_test_code = false
labels = []

[[extractors]]
id = "rust"
language = "rust"
preset = "rust-analyzer-scip"
protocol = "scip"
command = ["rust-analyzer", "scip", ".", "--output", ".symbol-gate/work/rust.scip"]
version_command = ["rust-analyzer", "--version"]
pinned_version = "rust-analyzer 1.96.0 (ac68faa2 2026-05-25)"
output_path = ".symbol-gate/work/rust.scip"
claims = ["**/*.rs"]
timeout_secs = 900
unindexed_files = "fail"

[symbol_kinds]
included = [
    "class", "constant", "constructor", "enum", "enum_variant", "field",
    "function", "interface", "lifetime_parameter", "macro", "method",
    "module", "namespace", "package", "parameter", "property",
    "repository", "static", "struct", "trait", "type_alias",
    "type_parameter", "union",
]

[reviewable]
excluded_kinds = [
    "parameter",
    "enum_variant",
]
exclude_non_public = true
```

Its canonical projection digests to

```
ddd6b8f3ec52a6167ce46d820fb420952991b3e5e40677df9d3f33ac25066670
```

`source_globs` and `symbol_kinds.included` are the defaults: every source extension
Symbol Gate recognizes, and every declaration kind except `local` and `other`. They
are written out because they are signed — a default that changes in a later build
must not silently change what a repository approved. `pinned_version` is the whole
first line the version command printed, commit hash included.

`[symbol_kinds]` and `[reviewable]` answer two different questions and both are
signed. `symbol_kinds.included` decides what reaches the surface at all — an
excluded kind is invisible to search, to navigation, and to the tree.
`[reviewable]` decides which of the symbols that *are* in the surface a human is
asked to approve on their own; the rest stay fully readable and simply have no
signature of their own.

`[reviewable]` is not the only thing that decides that. A parameter, a variant or
a field is also excluded by being a *member* — part of the declaration that
contains it — which is a structural fact about the language rather than a policy
choice, and is not configurable. See
[members](#members-inside-the-declaration-never-beside-it).

What that looks like on the wire: a non-reviewable node is still a full node, and
says so by carrying nothing signable. `client_tag`, a module-private helper in
`fixtures/rust-basic`, reaches the review application as

```json
{
  "key": "rust::pkg:nmp-query/fn:client_tag",
  "name": "client_tag",
  "kind": "function",
  "visibility": "private",
  "summary": "Module-private helper, exercising a third visibility level.",
  "reviewable": false,
  "symbol": null,
  "declaration": null,
  "signed": false
}
```

Readable, navigable, and part of the tree — with no symbol path to file an approval
under and no declaration text to sign. That is why the fixture's session carries 34
nodes and 33 signable declarations. `exclude_non_public` is doing the work here:
turn it off and `client_tag` becomes a thirty-fourth thing to sign.

The policy is signed like any declaration: one event, tagged `policy`, whose
content is the canonical projection. `verify` checks it **before** it runs a single
extractor, because the policy decides which symbols are reviewable at all — an
unsigned one could remove symbols from review and `verify` would happily report
that everything left is approved.

Labels are a list of bindings, absent here because the fixture has none:

```toml
[[labels]]
symbol_key = "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl"
values = ["public-api", "wire-format"]
```

Adding that stanza changes the policy digest, so it requires a new signature — which
is the point: a label is a signed annotation, and changing one reopens review for
the symbol it names.

Field meanings:

| Field | Meaning |
| --- | --- |
| `format_version` | Policy document version. Must be `1`; anything else is `policy_invalid`. |
| `repository_id` | Stable identity generated once at `init` — `sg-` plus 32 hex characters of randomness. Never derived from a path, so moving or cloning a repository preserves it and two repositories cannot collide. |
| `normalization_version` | Must match the build's normalization contract version. |
| `roots` | Repository-relative source roots, sorted. Textually confined to the repository: a root containing `..` is `policy_invalid`. |
| `exclude` | Globs removed from scope entirely, sorted. |
| `source_globs` | Which files under a root count as source. Deliberately broad by default: a language with no configured extractor must surface as an uncovered-file failure, not silently vanish from scope. |
| `extractors` | Configured extractors, sorted by `id`. |
| `symbol_kinds.included` | Declaration classes that reach the surface at all, sorted by wire name. |
| `reviewable.excluded_kinds` | Kinds that are extracted but never separately approved, sorted. Defaults to `parameter` and `enum_variant`. |
| `reviewable.exclude_non_public` | Whether a symbol whose *own* declared visibility is `private` is excluded from review. `true` by default. Only `private` counts: a symbol whose extractor reports no visibility stays reviewable, because scip-typescript reports none for anything and treating absence as private would stop reviewing an entire language. |
| `generated_code` | `exclude`, `include`, or `require`. `require` fails with `coverage_unsupported` when an extractor cannot report generated origin — which, today, both first-party presets cannot. |
| `include_test_code` | `false` by default. A test name is not part of a codebase's declared architecture, and reviewing assertions buries the declarations that matter. Turning it on is an explicit policy decision, and being signed it is itself reviewable. |
| `labels` | Signed label bindings, sorted by symbol key, each with sorted deduplicated values. |

Per extractor:

| Field | Meaning |
| --- | --- |
| `id` | Unique within the policy. |
| `language` | Language identifier; every candidate this extractor reports must declare it and key under `<language>::`. |
| `preset` | The first-party preset this was derived from, when any. |
| `protocol` | `scip` (the command writes a SCIP index) or `native` (the command writes a Symbol Gate candidate document on stdout). |
| `command` | Argv, run with the repository root as working directory. |
| `version_command` | Argv whose first non-empty stdout line identifies the executable. Omit it and the pinned version is accepted unverified. |
| `pinned_version` | The exact executable identity this policy was approved against. A drift is `policy_changed`, not an extraction detail. |
| `output_path` | Where a `scip` extractor writes its index. Defaults to `index.scip`; the presets point it at `.symbol-gate/work/<id>.scip`, which is scratch and never in scope. Any pre-existing file there is deleted before the run, so a committed index can never be consumed as evidence. |
| `claims` | Globs of the source files this extractor claims. Every in-scope file must be claimed exactly once. |
| `timeout_secs` | Seconds before the process is killed and scanning fails closed. Default 900. |
| `unindexed_files` | `fail` (default) or `allow_unreported`, for indexers known to omit symbol-free documents. Both presets use `fail`, because both were observed to emit a Document even for a source file containing only a comment — so a claimed file missing from the index means the indexer never saw it. |
| `env` | Environment variables for the process, sorted by name. |

Every field in the projection is signed. Changing an included path, an exclusion, a
source glob, a symbol kind, an extractor identity, an extractor version, the
generated-code treatment, the test-code treatment, a label, or the normalization
version changes the digest and requires a new human approval.

### `.symbol-gate/approved/events/<three-words>.json`

One signed approval event per file. Append-only: signing a symbol today must not
disturb the evidence covering a symbol nobody has touched in a year, so nothing
here is ever overwritten and nothing is ever cleaned up.

```json
{
  "id": "2f7a…",
  "pubkey": "e1c0…",
  "created_at": 1735689600,
  "kind": 29999,
  "tags": [["symbol", "nmp_nip29::RelayUrl"]],
  "content": "pub struct RelayUrl {\n    pub host: String,\n    pub secure: bool,\n}",
  "sig": "9b41…"
}
```

A standard NIP-01 event, so a standard Nostr signer can produce the signature.
`content` is one symbol's declaration, **verbatim** — not a digest of it, so the
signer's own prompt shows the reviewer the text they are approving. `tags` names
the symbol and nothing else.

There is deliberately **no `d` tag, no repository id, and no protocol marker.** A
signature says a trusted key approved this declaration text, which is true wherever
that text appears; scoping it to a repository would claim something the signature
does not establish.

Kind 29999 is in the ephemeral range, which relays are specified not to store.
Symbol Gate has no network code, no relay configuration, and no networking
dependency in its lockfile — but an approval that did leak cannot quietly become
part of someone's feed.

`created_at` is envelope metadata. It never enters a comparison, so a wrong clock
makes no signature more or less valid.

The filename is three ordinary words. Nothing is derived from it: a symbol path can
contain anything Rust or TypeScript permits — `From<SimpleGroupStateEventKind>`,
`&'a Vec<u8>` — so a filename encoding one would have been impossible to write,
impossible to read, and wrong somewhere.

**Nothing checks an event when it is written.** Not the signature, not the key, not
whether the content matches any declaration. That is not laxity: an event whose
content matches no current declaration is inert — it approves nothing — so refusing
it at write time buys nothing, and a check there would be one whose result a reader
has to take on faith. `verify` decides, from the files alone.

The policy is signed the same way, with a `policy` tag carrying the policy digest
and the canonical policy document as the content.

### `.symbol-gate/approved/index.json`

```json
{
  "schema_version": 1,
  "approvals": { "nmp_nip29::RelayUrl": ["quiet-brass-lantern.json"] },
  "notes": { "nmp_nip29::RelayUrl": "amber-still-harbor.md" },
  "questions": {
    "nmp_nip29::RelayUrl": {
      "text": "why is this carried by value?",
      "asked_at": 1735689600
    }
  }
}
```

A lookup, never an authority. The events are the evidence; this says which file to
open for a symbol, which note file answers it, and what the reviewer asked. It is
rebuilt whenever it disagrees with the events on disk.

`questions` is the whole feedback model. A question has no status field, no
resolution state, and no command to clear it: it is answered when the note file
exists and is newer than `asked_at`, which is a fact about the filesystem rather
than a fact somebody has to remember to record. `symbol-gate feedback` prints what
is still open and where to answer it.

### `.symbol-gate/notes/<three-words>.md`

One Markdown note per symbol, named by `index.json` rather than by any derivation
from the symbol. Plain Markdown with no front matter: the file is the answer, an
agent writes it with an ordinary file write, and nothing in this codebase mediates
that.

```markdown
Kept as a value type so a relay set is a plain `Vec<RelayUrl>`.
```

**Answering never invalidates a signature.** A note is documentation, and a
declaration contains no documentation, so an agent writing an answer can never undo
the approval the answer was meant to help earn. That is what lets the ask-answer
loop terminate.

Notes are not signed, are not part of the surface, and are not approval evidence.
Promoting a note's content into the surface means writing it into source
documentation, where it becomes a summary.

## Coverage documents

`scan` and `verify` classify every in-scope source file. The report pairs each file
with the extractor that claims it and whether that extractor reported processing
it:

```json
{
  "files": [
    { "path": "crates/nmp-nip29/src/relay.rs", "extractor_id": "rust", "indexed": true }
  ],
  "issues": [
    { "kind": "uncovered", "path": "scripts/tool.py" },
    { "kind": "duplicate_claim", "path": "src/a.ts", "extractors": ["ts", "tsx"] },
    { "kind": "unindexed", "path": "crates/a/src/gen.rs", "extractor_id": "rust" }
  ]
}
```

Any issue fails the command: `uncovered` is `coverage_uncovered`,
`duplicate_claim` is `coverage_duplicate_claim`, `unindexed` is
`coverage_unindexed`. The message always names a file, and up to 50 files are
attached as structured details with a count of any remainder.

Symlinks are never treated as source: following one leaves the repository's own
file set, and the target is either already walked or outside scope.

A scan also reports non-fatal `diagnostics`. On a Rust repository these are mostly
body-local bindings the adapter declined to treat as parameters — visible on
purpose, because "this local was dropped" is information about what the surface
does not contain.

## The programmatic entry point

A client that is not the CLI — the review web application, an editor plugin, a
build tool — drives Symbol Gate through `symbol_gate_core::workspace::Workspace`
rather than by wiring scan, rendering, signing, and verification together itself.
`Workspace::open` finds the nearest initialized repository at or above a path;
`open_at` takes an exact root; `with_user` overrides the user-local state root.

| Method | Returns |
| --- | --- |
| `scan()` | `ScanResult` — the freshly built surface, its digest, coverage, locations, diagnostics |
| `declarations(&scan)` | `Vec<SymbolDeclaration>` — every reviewable symbol and the exact text a signature must cover |
| `status()` | `Status` — how many declarations some **stored** event covers, and which do not |
| `policy_document()` | the canonical policy projection, which is what a policy event signs |
| `unsigned_symbol_event(&entry)` / `unsigned_policy_event()` | the `UnsignedEvent` a reviewer's key would sign |
| `store_approval(&event)` | write one signed event into the repository |
| `sign(signer)` | `SignOutcome` — sign everything not already covered, with a signer this process can call |
| `verify(trusted)` | `VerificationOutcome` |
| `approvals()` | `ApprovalStore` — the stored events, read back |

There is no `refresh_session`, no `approve`, no `unapprove`, no revision and no
`expect_revision`. There is nothing to be stale against: a client reads the current
declarations, the reviewer signs some of them, and the next read reflects what is
now on disk.

Three properties a client must build on rather than around:

**Two write paths, for two kinds of signer.** `sign(signer)` is the headless path:
it runs an external command that can be waited on. `store_approval(event)` is the
browser's: there the signer is a person with a hardware key who may take minutes,
and nothing in this process can wait on them, so the browser composes the events,
gets them signed, and posts them back.

**Nothing here weakens the trust model.** `verify` still requires a trusted key,
and it never infers one from the policy or from any other repository field. Where
that key file sits is not constrained — `.symbol-gate/trusted_keys`, committed with
the code, is the ordinary case. A client cannot supply a trusted key by another
route, and should not try to offer one.

**`status()` is not verification.** It counts declarations that some stored event
covers and never checks a signature or consults a key. A coding agent that controls
the repository can write any event it likes. A client that renders "approved" from
`Status::signed` is making a claim the value does not support — which is why the
`Status` doc comment, the CLI's `note` field, and the web API's `SignResult.note`
all say so in their own output rather than leaving it to the reader.

## Determinism guarantees

Given the same source tree, the same policy, the same pinned extractor versions,
and the same normalization version:

- Two scans on the same machine produce byte-identical surfaces and byte-identical
  declarations.
- Two scans on different machines and operating systems do too. In particular the
  declarations do not depend on the checkout path, which they must not: a
  signature specific to one machine's directory layout would be worthless.
- Reformatting code, moving lines, renaming files, rebasing, and editing
  implementation bodies change no declaration, so every signature still holds.
- Rewriting a doc comment changes no declaration either. That is the one an agent
  relies on: answering a question cannot cost the approval the answer was meant to
  earn.
- Renaming or retyping a parameter changes exactly one declaration — the callable's
  — so exactly one symbol loses its approval and `verify` names it.
- Insertion order, map iteration order, absolute checkout path, locale, and
  timestamps have no effect on any declaration or digest.

`crates/symbol-gate-core/tests/e2e_languages.rs` asserts each of these against
`rust-analyzer` and `scip-typescript` on `fixtures/rust-basic` and
`fixtures/ts-basic`; `approval_lifecycle.rs` asserts the same rules in
milliseconds against a scripted extractor.

What Symbol Gate cannot guarantee is that the *indexer* reported every declaration.
That limit, and what mitigates it, is in
[trust-model.md](trust-model.md#limitations).

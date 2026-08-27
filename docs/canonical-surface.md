# The canonical surface

The canonical surface is the only thing Symbol Gate ever hashes, signs, diffs, or
compares. It is a deterministic document listing every reviewable declaration in a
repository under one signed policy. Identical source, policy, extractor versions,
and normalization version produce byte-identical surfaces on any machine.

This document is the contract the future web application consumes. Field names,
enum wire strings, the key grammar, and the canonicalization rules are stable
within a schema version; adding a schema version is how they change.

Everything here is taken from `crates/symbol-gate-core/src/`: `symbol.rs` for the
node model, `surface.rs` for the surface document, `canonical.rs` for
canonicalization, `policy.rs` for policy, `approval.rs` for the statement,
`review.rs` for sessions, `feedback.rs` for the export, and `notes.rs` for notes.

## The canonical node

One reviewable name is one `CanonicalNode`. A node carries only information owned
by that symbol.

| Field | Type | Meaning |
| --- | --- | --- |
| `language` | string | Language identifier the symbol belongs to, matching the key prefix and the extractor's configured `language`. |
| `key` | string | Canonical identity. See [the key grammar](#the-canonical-key-grammar). |
| `parent_key` | string, optional | The nearest ancestor of this key that is itself a node in this surface. Always a real ancestor of the key — an extractor that reports an unrelated parent is rejected with `extraction_incomplete` — and re-pointed upward by `scan` when policy filtering removed the original parent. Absent for a root node, and absent whenever the extractor reported no parent and none could be recovered, so **absent does not by itself mean top level**. Derive the full path from the key; use a review item's `ancestors`, or `Surface::ancestors_of`, for the ancestors that exist as nodes. |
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

`Shape` deliberately carries no parameter count. It used to: callables had an
`arity`, and because that number is derived from the parameter list, adding one
parameter moved the parent as well as adding the child — two review items for one
change, and a parent reopened for something a child did. The field was removed
rather than special-cased in the diff. The parameter nodes are the record of how
many parameters there are, and any field on a parent computed from its children
would reintroduce the same problem.

So adding a parameter produces exactly one review item: the parameter. The
callable stays unchanged context. The same holds for an enum gaining a variant, a
struct gaining a field, and a type gaining a method.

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

Because these three fields are ordinary members of `CanonicalNode`, they are
part of the surface digest exactly as `summary` already is: editing an
example, adding a paragraph, or changing a doc link reopens approval for that
symbol, naming the changed field in the review item (see
[diff semantics](#diff-semantics)). Source line and column are never part of
this or any canonical content — moving a doc comment to a different line or
file, without changing its text, changes nothing here.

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
than guessing — a normal, signed, reviewable state. Both mutations reopen
only `struct:ReadRequest` — the review item names `examples`, or
`extended_documentation` and `doc_links` together, and nothing else in the
surface moves.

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

The single design decision that keeps review noise proportional to real change:
**a node's canonical content never mentions its children.**

Adding an enum variant produces exactly one review item — the variant. The enum's
own node is unchanged, so it appears in the session as *ancestor context*, not as a
second thing to approve. Adding a field to a struct behaves the same way. Adding a
method to a trait behaves the same way.

Without this, every added leaf would mark its parent, grandparent, and package
changed, and a reviewer approving a package would be approving a diff they did not
read. The rule also forecloses inherited approval by construction: approving a
container cannot approve a child, because the container's item digest never
contained the child.

A child change never touches its parent. There is no field on a parent derived
from its children, which is what makes that hold rather than being a rule the diff
has to enforce: adding a parameter, a variant, a field, or a method produces
exactly one item, the child's.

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
in the surface. Because
the kind is in the key, a declaration that changes kind changes key, and the diff
reports a removal plus an addition rather than a change.

The same is true of renames and moves. **V1 does not attempt semantic rename
detection.** A rename is one removal and one addition, and the reviewer decides
whether that is what happened. `symbol-gate` offers an explicit note-migration
operation for carrying a symbol's note across; it never infers the link.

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

## Diff semantics

`SurfaceDiff::compute(signed, current)` produces one item per differing key:

- `added` — a current key absent from the signed surface. `before` is absent.
- `removed` — a signed key absent from the current surface. `after` is absent.
- `changed` — the same key with different canonical content. Both sides present.

Items are sorted by symbol key, then by operation. A move or rename is a `removed`
plus an `added`, never a `changed`.

Each item carries a `digest`: the SHA-256 of the canonical JSON of exactly

```json
{"after":…,"before":…,"operation":"changed","symbol_key":"…"}
```

The item `id` is `item-` followed by the first 32 hex characters of that digest.
**An approval decision binds to that digest and nothing else.** Change the `after`
node, change the `before` node, or change the operation, and the digest moves — so
the prior decision no longer applies and the item returns to pending.

`changed_fields` names the canonical fields that differ, sorted. When `shape`
differs it lists both `shape` and the dotted sub-field names, so a reviewer sees
what moved:

```json
["resolved_type_references", "shape", "shape.declared_type"]
```

The field names a diff can report are exactly the node's canonical fields:
`language`, `parent_key`, `name`, `kind`, `disambiguator`,
`position_within_parent`, `visibility`, `summary`, `extended_documentation`,
`examples`, `doc_links`, `shape`, `resolved_type_references`, `labels`,
`origin`, plus `shape.form`, `shape.declared_type`, `shape.return_type`,
`shape.payload`, `shape.default_value`, `shape.modifiers`, and `shape.bounds`.
`key` is never reported, because items are matched by key and therefore cannot
differ on it.

What changes the surface: names, hierarchy, kinds, visibility, summaries, a
Rust symbol's extended documentation, examples, and intra-doc links, labels,
parameter order, declared types, return types, generic declaration shape,
modifiers, bounds, and origin. What does not: implementation bodies,
whitespace-only reflow of a doc comment (including a rewrapped paragraph),
line and column positions, file paths, file names, and Git history. For a
non-Rust symbol, a doc comment beyond its first paragraph is not extracted at
all today and so cannot change the surface either way.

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
`package.json`. A package with no description has no summary, and being
context-bearing it is then unapprovable outside a baseline.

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
member changing visibility is a review item rather than an invisible edit.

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

### `.symbol-gate/approved/surface.json`

Canonical JSON. Schema version 1. Six of the 68 nodes from a scan of
`fixtures/rust-basic`, shown indented:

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

On disk it is one line with no insignificant whitespace; the indented form has a
different digest and would not verify. The full 68-node surface this excerpt comes
from digests to

```
f7d901067c47050def386b88c481226a314c9051f32cc92895945ee894c24e02
```

Things to read out of it:

The package node's summary is its `Cargo.toml` description — a package has no doc
comment to take one from, so a manifest description is the source. Its visibility
is `unspecified` because a crate does not declare one, which is not the same as
private.

The parameter is a first-class node with its own key, its own declared slot, and
its own type text. It has no summary, and that is correct — parameters are not
context-bearing, and their callable and type supply the context. Its
`position_within_parent` is `1` because the receiver `self` holds slot `0`.

`route` does **not** list its parameters, and carries no count of them either.
Its canonical content is independent of what hangs beneath it, so adding a fourth
parameter leaves this node byte-identical and produces exactly one review item:
the new parameter.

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
| `symbol_kinds.included` | Reviewable declaration classes, sorted by wire name. |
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

### `.symbol-gate/approved/statement.json`

The exact bytes the secret key signs, carried verbatim as the signing event's
`content`. Canonical JSON, format version 1 — and, alone among Symbol Gate's
canonical artifacts, **indented**, because this is the one document a person
reads before committing a key to it.

**It carries the reviewed material, not only digests of it.** One entry per
symbol the reviewer approved, with that symbol's canonical key, name, kind,
declaration shape, and description. A statement that said only
`surface_sha256: a3f2…` would ask a person to sign sixty-four characters nobody
can check by eye; the digests are still here, and still bind the whole surface,
but what they bind is now also written out in words beside them.

A change statement, with one approved symbol shown:

```json
{
  "approval_kind": "change",
  "approved": [
    {
      "key": "rust::pkg:nmp/mod:relay/struct:RelayUrl",
      "kind": "struct",
      "name": "RelayUrl",
      "operation": "changed",
      "shape": {
        "form": "type_decl"
      },
      "summary": "A validated relay endpoint."
    }
  ],
  "format_version": 1,
  "policy_sha256": "ddd6b8f3ec52a6167ce46d820fb420952991b3e5e40677df9d3f33ac25066670",
  "previous_surface_sha256": "f7d901067c47050def386b88c481226a314c9051f32cc92895945ee894c24e02",
  "repository_id": "sg-5e84dd416d245ebd6ced0448452f0136",
  "sequence": 2,
  "surface_sha256": "348653072eea3c22b168bf957aa948c34f0e346aa63613c13625bd8fdac11e11"
}
```

A baseline is the same document with `approval_kind: "baseline"`, `sequence: 1`,
no `previous_surface_sha256`, and one `approved` entry per symbol in the
repository — which for a repository of any size is the bulk of the file. That is
the intended cost: hundreds of kilobytes of readable JSON is acceptable, and
blind signing is not.

| Field | Meaning |
| --- | --- |
| `format_version` | `1`. Any other value is `approval_evidence_invalid`. |
| `repository_id` | Which repository this approval belongs to. Evidence signed for one repository does not satisfy another. |
| `approval_kind` | `baseline` or `change`. |
| `policy_sha256` | Digest of the canonical policy projection. |
| `surface_sha256` | Digest of the canonical surface being approved. |
| `previous_surface_sha256` | Digest of the surface this one succeeds. Absent for a baseline, required for a change — a baseline carrying one, or a change missing one, is `approval_evidence_invalid`. |
| `sequence` | Monotonic, starting at 1 for the baseline. Informational for a plain verify; `verify --min-sequence` uses it to refuse a rollback to an older, still validly signed surface. |
| `signer_hint` | Informational signer identity, absent unless the signing client set one. **Carries no authority.** Verification consults the trusted key set, never this field. |
| `approved` | The reviewed material: one entry per approved symbol, sorted by canonical key, strictly ascending. Each entry is `{key, name, kind, operation, shape, summary?}`, with `operation` one of `added`, `removed`, `changed`. |

Digest fields must be exactly 64 lowercase hex characters. An uppercase digest is
rejected rather than case-folded, because a digest that compares unequal to every
digest Symbol Gate computes would turn a mismatch into a skipped check.

`approved` must agree with the surface the statement approves: an added or
changed entry must be declared in it, field for field, and a removed entry must
be absent from it. Loading stored evidence checks this, so the words a person
reads and the digest `verify` compares can never come apart. A statement whose
entries describe declarations the surface does not contain is
`approval_evidence_invalid`, naming the symbols.

The bytes on disk must be *exactly* the canonical serialization of the value they
decode to. A signature covers bytes, not a parsed structure: a file that
re-serializes differently has been rewritten since signing, and is rejected. The
same round trip rejects unknown members, which a permissive parser would otherwise
drop silently.

There is no Git commit anywhere in the statement, by design.

### `.symbol-gate/approved/statement.event.json`

A NIP-01 Nostr event whose `content` is the canonical statement above, verbatim:

```json
{
  "id": "4c1f0b8e93a2d7615ac8f0d7f347d5f388c217b96467de4a24ddf04bc3009d57",
  "pubkey": "c01d16a85cb1b85a40f1091a5707612e61383e22ae0f78607832b9647e88288c",
  "created_at": 1735689600,
  "kind": 29999,
  "tags": [["d", "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9"], ["symbol-gate", "v1"]],
  "content": "{\"approval_kind\":\"baseline\",\"format_version\":1,…}",
  "sig": "0fa266eca0bc10ebebd2421c1deebde4e363c350dfdb7dbeefbbcb6fcd8b81cb…"
}
```

| Member | Meaning |
| --- | --- |
| `id` | SHA-256 of the NIP-01 serialization. **Always recomputed, never trusted.** |
| `pubkey` | The signing key, 64 lowercase hex, x-only. |
| `created_at` | Envelope metadata. Never enters a digest, the surface, or the statement. |
| `kind` | `29999`. An event of any other kind is not an approval. |
| `tags` | `d` is the `repository_id`; `["symbol-gate", "v1"]` marks the event as approval evidence. |
| `content` | The canonical statement bytes, verbatim. |
| `sig` | BIP-340 Schnorr signature over the 32-byte id, 128 lowercase hex. |

The id is computed over `[0, pubkey, created_at, kind, tags, content]` serialized
by NIP-01's rules: no whitespace, and the escape set `\n \" \\ \r \t \b \f`
with everything else literal UTF-8. That is a positional array, so it deliberately
does not reuse Symbol Gate's canonical JSON, which sorts object members.

**The stored `id` is attacker-controlled data and verification recomputes it.** The
signature covers the id, not the content, so a verifier that trusted the stored id
could be handed arbitrary content paired with a signature over some other id. This
is the single most load-bearing check in the scheme.

`kind` and the marker tag together are what stop a Nostr note the key signed for
any other purpose from verifying here; see
[trust-model.md](trust-model.md#what-the-event-kind-and-marker-tag-prevent).
`created_at` lives in the envelope and never in the statement, so a clock cannot
move a digest.

Nothing is ever published. Kind `29999` is in the ephemeral range that relays are
specified not to store, and Symbol Gate has no network code, no relay
configuration, and no networking dependency in its lockfile. The event is a signing
envelope, chosen so that a standard Nostr signer can produce the signature.

The three approved files are written together: all of them land or none do. A
partial set is `approval_evidence_invalid`, never "no baseline" — otherwise
deleting a single file would downgrade an approved repository to an unapproved one.

### The review session (user-local)

`$SYMBOL_GATE_HOME/repos/<id-hash>/session.json`, or the platform data directory
plus `symbol-gate/` when `SYMBOL_GATE_HOME` is unset. `<id-hash>` is the first 32
hex characters of the SHA-256 of the `repository_id`, so the directory name is a
safe path component on every platform. Schema version 1.

**User-local and never authority.** Verification does not read it. It exists so a
reviewer can work across several sittings.

This is a real session: the fixture's `RelayUrl` had its doc comment edited, a
reviewer left feedback on the result, and then the comment was edited again — so
the item that carries the feedback has been superseded, and the feedback comes
forward as context.

```json
{
  "schema_version": 1,
  "repository_id": "sg-5e84dd416d245ebd6ced0448452f0136",
  "approval_kind": "change",
  "previous_surface_digest": "f7d901067c47050def386b88c481226a314c9051f32cc92895945ee894c24e02",
  "current_surface_digest": "45a3645662db840880fe59c13b972b00e4ec94d09a23f7a6dbba97964ffcefe6",
  "policy_digest": "ddd6b8f3ec52a6167ce46d820fb420952991b3e5e40677df9d3f33ac25066670",
  "revision": 75,
  "items": [
    {
      "id": "item-c6aad8058396f1f0fc145eec55cdb132",
      "operation": "changed",
      "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
      "before": {
        "language": "rust",
        "key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
        "parent_key": "rust::pkg:nmp-nip29/mod:relay",
        "name": "RelayUrl",
        "kind": "struct",
        "visibility": "public",
        "summary": "A validated relay websocket address.",
        "shape": { "form": "type_decl" },
        "origin": { "kind": "source_authored" }
      },
      "after": {
        "language": "rust",
        "key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
        "parent_key": "rust::pkg:nmp-nip29/mod:relay",
        "name": "RelayUrl",
        "kind": "struct",
        "visibility": "public",
        "summary": "A relay websocket address in normalized form.",
        "shape": { "form": "type_decl" },
        "origin": { "kind": "source_authored" }
      },
      "changed_fields": ["summary"],
      "ancestors": [
        {
          "key": "rust::pkg:nmp-nip29/mod:relay",
          "name": "relay",
          "kind": "module",
          "summary": "Relay addresses."
        },
        {
          "key": "rust::pkg:nmp-nip29",
          "name": "nmp-nip29",
          "kind": "package",
          "summary": "Relay addressing and NIP-29 group vocabulary shared across the fixture workspace."
        }
      ],
      "digest": "c6aad8058396f1f0fc145eec55cdb132c3ac5ec116a454809c9ac93a7fb093dd",
      "completeness": { "state": "complete" },
      "decision": "pending",
      "carried_feedback": [
        {
          "message": "Say what it is, not what was done to it.",
          "item_digest": "883d467b59fcb6e793113163c04bc7efed6ad144d47914bb7ccadb7fb2f5b6bb"
        }
      ],
      "note_path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
      "location": {
        "path": "crates/nmp-nip29/src/relay.rs",
        "start_line": 6,
        "start_column": 11
      }
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `revision` | Monotonic counter on the session document, incremented on every mutation and on every re-derivation. A client passes the revision it last saw so a concurrent change is refused with `session_stale` rather than silently overwritten. It orders writes within one session and carries no authority over approval, which binds to an exact item digest. |
| `ancestors` | The item's actual ancestors **that exist as nodes**, nearest first. Context never becomes a review item. |
| `completeness` | `{"state":"complete"}`, or `{"state":"missing_summary","symbol_key":"…"}` when a new or changed context-bearing symbol has no source-owned summary. An incomplete item cannot be approved until source supplies the summary. |
| `decision` | `pending`, `approved`, or `feedback_requested`. |
| `feedback` | The current reviewer feedback, present when the decision is `feedback_requested`. |
| `carried_feedback` | Feedback from a superseded item whose digest no longer matches, kept as context. **Carried context is never a decision** — note that this item is `pending`, not `feedback_requested`, and nothing blocks signing it. |
| `note_path` | Repository-relative path of this symbol's Markdown note. |
| `location` | Inspection-only source position. Zero-based line and column. Never part of any digest. |

The `item_digest` inside a carried entry is the digest of the item the reviewer
actually commented on, which is how a client can show what they were looking at.

### `.symbol-gate/feedback/current.json`

The collaborative export for coding agents. Canonical JSON, schema version 1. A
real export, taken while the feedback above was still live:

```json
{
  "records": [
    {
      "ancestors": [
        "rust::pkg:nmp-nip29/mod:relay",
        "rust::pkg:nmp-nip29"
      ],
      "current": true,
      "item_digest": "883d467b59fcb6e793113163c04bc7efed6ad144d47914bb7ccadb7fb2f5b6bb",
      "item_id": "item-883d467b59fcb6e793113163c04bc7ef",
      "message": "Say what it is, not what was done to it.",
      "note_path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
      "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl"
    }
  ],
  "repository_id": "sg-5e84dd416d245ebd6ced0448452f0136",
  "schema_version": 1,
  "surface_digest": "0492e57c7a625a27b228afe5630b0f1cd2ece13cf301da60c587ab50ee770dc0"
}
```

`ancestors` is the item's surviving ancestor node keys, nearest first — not the
full textual chain, and not necessarily reaching the language root.

`current` says whether the feedback still applies to the current item digest. It is
computed rather than assumed: feedback only survives re-derivation on a
byte-identical item, so every record this API produces is `current: true`, and a
hand-edited session reports itself honestly rather than lying.

A record appears only while its item's decision is `feedback_requested`. Once the
source changes and the item is superseded, the concern leaves the export and
reappears as `carried_feedback` on the new item — so an empty export means nothing
is currently blocking signing, not that nobody ever objected.

The export is a copy for agents, not reviewer state. Editing or deleting it changes
nothing about the reviewer's authoritative feedback, and creates no approval. A
malformed or future-schema export reads as "no export", never as "no feedback" — a
repository-controlled file has no authority to make a claim about reviewer state.

### `.symbol-gate/notes/<32-hex>.md`

One Markdown note per canonical symbol key. The filename stem is the first 32 hex
characters of the SHA-256 of the key string, so paths are portable across
case-insensitive and Unicode-normalizing filesystems and never contain a symbol's
own characters. `rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl` hashes to
`a0cf17473376af04db3acf51aeed3b9f`, which is the stem in every `note_path` above.

```markdown
---
schema_version: 1
symbol_key: "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl"
key_hash: "a0cf17473376af04db3acf51aeed3b9f"
---

Kept as a value type so a relay set is a plain `Vec<RelayUrl>`.
```

The front matter is exactly three entries in exactly that order, opened and closed
by `---`, followed by one blank line. Everything after that blank line is the body,
byte for byte — including blank lines, non-ASCII text, and any `---` the body
happens to contain. `symbol_key` and `key_hash` are JSON-quoted strings.

The parser rejects anything it cannot read exactly: a missing or garbled block,
keys out of order, extra keys, an unsupported schema version, or a `key_hash` that
disagrees with `symbol_key`. It also rejects a well-formed note filed under another
symbol's stem. A note that lied about which symbol it belongs to would attach one
symbol's review context to another.

Writing a note rewrites the front matter from the key rather than from the file, so
a header an agent mangled is repaired rather than propagated.

A note's location record carries `content_digest`, the SHA-256 of the file's exact
bytes. Clients use it as an ETag: a conditional write that names the digest it read
fails with `note_stale` if the file moved underneath it, so a reviewer and an agent
editing the same note cannot silently overwrite each other.

Notes are not signed, are not part of the surface, and are not approval evidence.
Promoting a note's content into the surface means writing it into source
documentation, where it becomes a summary, or attaching it as a signed label.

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
rather than by wiring scan, diff, session, signing, and verification together
itself. `Workspace::open` finds the nearest initialized repository at or above a
path; `open_at` takes an exact root; `with_user` overrides the user-local state
root.

Every mutator persists the session and returns the new one, so a client can render
the result directly instead of refetching:

| Method | Returns |
| --- | --- |
| `scan()` | `ScanResult` — the freshly built surface, its digest, coverage, locations, diagnostics |
| `status()` | `Status` — approved-or-not against **stored** evidence, digests, diff counts, readiness |
| `refresh_session()` | `ReviewSession` — rescan, re-derive, persist |
| `session()` | the persisted `ReviewSession` without scanning |
| `approve` / `unapprove` / `request_feedback` / `clear_feedback` | the new `ReviewSession` |
| `set_labels(key, values)` | the new `ReviewSession`, after rewriting the policy |
| `feedback_records()` / `export_feedback()` | `Vec<FeedbackRecord>` / `FeedbackExport` |
| `note(key)` / `write_note(key, body, expect_digest)` | `NoteLocation` |
| `policy_change()` | `Option<PolicyChange>` — a signed-policy drift no review item covers |
| `sign(signer, options)` | `SignOutcome` |
| `verify(trusted, options)` | `VerificationOutcome` |

Three properties a client must build on rather than around:

**`revision` is the concurrency token.** Every mutator takes an
`expect_revision: Option<u64>`. Pass the revision you last saw and a concurrent
change fails with `session_stale` instead of silently overwriting. Pass `None` to
mutate unconditionally. The revision orders writes within one session; it is not
authority over approval, which binds to an exact item digest.

**Nothing here weakens the trust model.** The session is user-local and carries no
authority. `verify` still requires an externally supplied key, and still refuses
one that resolves inside the repository. A client cannot supply a trusted key by
another route, and should not try to offer one.

**`status()` is not verification.** It compares source against evidence already in
the repository and never checks a signature. A client that renders "approved" from
`Status::approved` without saying so is making a claim the value does not support.

Mutators deliberately do **not** rescan — a decision is cheap and frequent, a scan
is neither. `refresh_session` is the rescan, and it reads the persisted session
*before* running extractors, so an extractor cannot approve the run it is part of.
See [trust-model.md](trust-model.md#limitations) for the half of that window which
stays open.

## Determinism guarantees

Given the same source tree, the same policy, the same pinned extractor versions,
and the same normalization version:

- Two scans on the same machine produce byte-identical surfaces.
- Two scans on different machines and operating systems produce byte-identical
  surfaces.
- Reformatting code, moving lines, renaming files, rebasing, and editing
  implementation bodies produce no diff at all. Verified on the fixture: adding
  statements to a method body left the surface digest unchanged and `verify`
  passed.
- Renaming a field produces exactly one removal and one addition, and `verify`
  fails with `surface_mismatch`, naming both keys.
- Insertion order, map iteration order, absolute checkout path, locale, and
  timestamps have no effect on any digest.

What Symbol Gate cannot guarantee is that the *indexer* reported every declaration.
That limit, and what mitigates it, is in
[trust-model.md](trust-model.md#limitations).

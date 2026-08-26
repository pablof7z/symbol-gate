## Why

Rust symbols already carry a normalized one-line `summary`, sourced generically
from whatever a SCIP indexer reports as `documentation`. That throws away
everything else `rustdoc` gives an item for free: the rest of the doc comment,
`# Examples` code, and intra-doc links. Today the only way to attach richer
context to a Rust symbol is to invent Symbol Gate-specific metadata — which
this project's own design principles reject (no AI-generated or tool-invented
description schema; descriptions are source-owned). Rust already has a
first-class, deterministic place for this: the doc comment. Symbol Gate should
read it properly instead of asking authors to duplicate it somewhere else.

## What Changes

- Extend Rust extraction to parse full `///`/`//!` doc comments (already
  available as SCIP `documentation` chunks from `rust-analyzer scip`) into a
  structured, language-neutral `documentation` shape on `CanonicalNode`:
  - `summary` (existing field, unchanged semantics: first non-empty paragraph).
  - `extended` — remaining Markdown body, normalized deterministically,
    excluding the `# Examples` section.
  - `examples` — fenced code blocks found under a `# Examples` heading,
    preserved verbatim as valid Rustdoc/doctest content (not rewritten).
  - `links` — intra-doc link targets (e.g. `` [`RelayUrl`] ``) recorded as
    written, plus a best-effort resolution to a Symbol Gate `SymbolKey` when
    the target is present in the same surface.
- Apply the same attachment rule already used for `summary`: parameters,
  fields, and enum variants get documentation from their own doc comments
  (already modeled as their own `CanonicalNode`s), never inherited from a
  parent.
- A symbol with no doc comment gets an explicit empty/absent `documentation`
  shape; it is extracted and reviewable exactly as before. **BREAKING**: none
  — this is additive to the canonical schema (new optional fields), but every
  Rust node's serialized shape changes, which reruns extraction and produces
  diff items wherever a doc comment already exists on disk (see Impact).
- `extended`, `examples`, and `links` participate in the surface digest the
  same way `summary` already does, so editing them reopens approval for that
  symbol; whitespace/Markdown-only reflow is normalized away first so it does
  not.
- Source line/column of a doc comment is never part of the signed content;
  only the normalized documentation text is signed, consistent with
  `SourceLocation` already being excluded from canonical digests.
- No AI-authored explanation, no separate Symbol Gate description schema for
  Rust: every field is copied and normalized from what `rustdoc` already
  attaches to the item in source.

## Capabilities

### New Capabilities
- `rustdoc-extraction`: extracting structured documentation (summary,
  extended body, examples, intra-doc links) from Rust doc comments into the
  canonical surface, with deterministic normalization and no invented schema.

### Modified Capabilities
(none — no existing `openspec/specs/` capabilities are recorded yet for this
project; the canonical surface's documentation model is being defined for the
first time by the new capability above)

## Impact

- `crates/symbol-gate-core/src/symbol.rs`: `CanonicalNode` gains a
  `documentation` field (or equivalent structured fields) alongside `summary`;
  normalization and key-agreement logic updated accordingly.
- `crates/symbol-gate-core/src/extractor/scip_adapter.rs`: doc-comment
  extraction extended from one-line `summary_from_documentation` to full
  Markdown parsing (extended body, `# Examples` fenced blocks, intra-doc
  links), scoped to the Rust language identifier so other SCIP-backed
  languages keep today's one-line-summary behavior.
- `crates/symbol-gate-core/src/canonical.rs`: digest/normalization coverage
  extended to the new fields; deterministic Markdown/whitespace normalization
  added.
- `crates/symbol-gate-core/src/diff.rs`: `changed_fields` reports which of
  `summary` / `extended` / `examples` / `links` changed, so review items name
  the right thing.
- `docs/canonical-surface.md`: documents the new `documentation` shape and its
  digest/approval semantics.
- New fixtures under `fixtures/rust-basic/` (or a new Rust doc fixture) and
  tests covering crate docs, module docs, structs, enums, variants, fields,
  traits, methods, parameters (where SCIP attaches them), intra-doc links,
  multi-paragraph docs, and doctest examples.
- Existing Rust fixtures/tests that assert on `summary` alone are unaffected;
  any fixture whose doc comments already contain more than one paragraph or an
  `# Examples` section will show new fields populated and must be re-baselined
  in tests.

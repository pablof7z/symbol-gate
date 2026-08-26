## Context

See `proposal.md` - Why. Constraints already established by the existing
codebase that this design must respect:

- Rust is indexed via `rust-analyzer scip` (`crates/symbol-gate-core/src/extractor/presets.rs`,
  `RUST_PRESET`). `SymbolInformation.documentation` is a `Vec<String>` of Markdown
  chunks; today `scip_adapter::summary_from_documentation` skips any chunk that is
  itself a fenced code block (the hover-rendered signature) and takes the first
  non-empty paragraph of the first remaining chunk as `CanonicalNode.summary`.
- `CanonicalNode` (`symbol.rs`) is the entire signed unit: whatever fields it
  carries are part of `canonical::digest_of` and therefore part of approval.
  `SourceLocation` is deliberately a separate, non-canonical struct so raw
  source position never enters a digest - the same separation applies here.
- Fields/variants/parameters/methods are already separately-keyed
  `CanonicalNode`s with their own SCIP definition occurrence, so a doc comment
  attached to a struct field already flows through the *existing* per-node
  `summary` mechanism (`doc_comment_above`, `own_constructor_summary` guards
  against a parent's doc leaking onto a child). This design does not change
  which node a doc comment attaches to, only how much of that node's own
  documentation is captured.
- `docs/scope.md` already commits to "no AI-generated explanation" and
  source-owned summaries; this design only extends what "source-owned" means
  for Rust from one line to the full doc comment.

## Goals / Non-Goals

**Goals:**
- Capture a Rust item's full doc comment as structured, normalized data on
  `CanonicalNode`, split into short summary / extended body / examples /
  intra-doc links.
- Make the split deterministic from the same SCIP `documentation` chunks
  already collected today - no new indexer, no new extractor process.
- Scope the richer parsing to the Rust language identifier; other SCIP-backed
  presets (TypeScript) keep exactly today's one-line-summary behavior.
- Preserve example code byte-for-byte (modulo a single trailing-newline
  normalization) so it stays valid Rustdoc/doctest input.

**Non-Goals:**
- Full rustdoc path resolution for intra-doc links (rustc's name resolution,
  disambiguator precedence, re-export tracking). Link resolution here is
  best-effort name/path matching against symbols already in the surface, as
  the proposal specifies ("when possible").
- Running doctests, checking example code compiles, or rewriting example code
  in any way.
- Deterministic Markdown reflow/rewrapping of prose. Only whitespace/line-ending
  normalization is applied; a paragraph rewrapped at a different column width
  still changes `extended` and reopens approval. This is the "where practical"
  limit the proposal already calls out.
- Changing which node a doc comment attaches to, or inventing documentation
  for undocumented parameters (Rust has no stable syntax for per-parameter doc
  comments; parameter nodes are expected to stay undocumented in practice).

## Decisions

### 1. Add sibling fields to `CanonicalNode`, not a nested `Documentation` struct

Add `extended_documentation: Option<String>`, `examples: Vec<DocExample>`, and
`doc_links: Vec<DocLink>` directly on `CanonicalNode`, alongside the existing
`summary: Option<String>` field, rather than introducing a wrapping
`documentation: Documentation` struct that would replace `summary`.

- Alternative considered: a nested `Documentation { summary, extended,
  examples, links }` struct. Rejected because it is a breaking rename of the
  most-used field in the codebase (`node.summary` -> `node.documentation.summary`
  everywhere) for no behavioral benefit - `Shape` groups fields because they
  are all read together to render one declaration shape; documentation fields
  are read independently (a UI may show summary without ever touching
  examples). Flat fields keep the change additive, matching the proposal's
  "no BREAKING" framing.

### 2. New types live beside `Shape`/`TypeReference` in `symbol.rs`

```rust
/// One fenced code block from a symbol's `# Examples` doc section.
pub struct DocExample {
    /// The fence info string exactly as written (e.g. `rust`, `no_run`, `ignore`).
    pub info_string: String,
    /// Fenced block contents, preserved verbatim for doctest use.
    pub code: String,
}

/// One intra-doc link written in a symbol's documentation.
pub struct DocLink {
    /// The link text as written, e.g. "RelayUrl" from `` [`RelayUrl`] ``.
    pub text: String,
    /// What the link resolves to.
    pub target: DocLinkTarget,
}

pub enum DocLinkTarget {
    Resolved { symbol_key: SymbolKey },
    Unresolved,
}
```

`DocLinkTarget` deliberately mirrors `TypeRefTarget`'s two-case shape used for
type references (`Resolved`/`Unresolved`, dropping `External` - a doc link
outside the repository has no moniker to record and just stays
`Unresolved`). `examples` stays an ordered `Vec` (source order is narrative
order and is part of what changed if the author reorders examples);
`doc_links` is dedup-sorted like `labels`/`bounds` since a link's target set,
not its position, is what a reviewer cares about.

### 3. Parsing pipeline: reuse the collected chunks, add a Rust-only pass

`scip_adapter.rs` already assembles the per-symbol documentation chunks before
calling `summary_from_documentation`. Add a new `rustdoc` parsing path,
invoked only when `language == "rust"`, that:

1. Joins the non-code-fence chunks (same `is_code_fence` filter already used)
   into one Markdown source, in chunk order.
2. Splits it into the first paragraph (-> `summary`, using the existing
   `strip_markdown` + `normalize_one_line` path unchanged) and the remainder.
3. Scans the remainder for an ATX heading matching `# Examples` (case-sensitive,
   matching rustdoc convention) at any heading level rustdoc recognizes;
   extracts every fenced code block under it (up to the next heading of equal
   or higher level, or end of input) into `examples`, preserving fence info
   string and body verbatim except for a single trailing-newline trim.
4. Everything else (excluding the `# Examples` heading and its extracted
   blocks) becomes `extended`, after the whitespace normalization in Decision 4.
5. Scans the *original* joined Markdown (summary + extended + example
   surrounding prose, not inside code fences) for intra-doc link syntax
   `` [`Name`] ``, `[Name]`, and `[path::Name]`, optionally prefixed with a
   rustdoc disambiguator (`struct@`, `trait@`, `fn@`, ...), and records one
   `DocLink` per distinct link text found, in first-seen order before
   dedup-sort.

Other presets (TypeScript) keep calling `summary_from_documentation` exactly
as today; `extended_documentation`, `examples`, and `doc_links` stay empty for
every non-Rust node. This keeps the richer model language-neutral in schema
(any adapter *could* populate it) while only Rust populates it in this change,
matching the proposal's "keep the design language-native" instruction without
forking the canonical schema per language.

### 4. Deterministic normalization for `extended`

Applied before the value is stored (and applied again by
`CanonicalNode::normalized()`, the same place `summary` and `shape` are
normalized today, so a hand-built node is normalized on the same path a
parsed one is):

- Normalize line endings to `\n`.
- Trim trailing whitespace from every line.
- Collapse runs of 2+ consecutive blank lines to exactly one.
- Trim leading and trailing blank lines from the whole block.
- Empty result after normalization becomes `None`, matching how `summary`
  already collapses an empty string to `None`.

No paragraph rewrapping, no heading-level rewriting, no link-reference-style
resolution. This is intentionally the same class of normalization
`normalize_one_line` already does for one-line fields, generalized to a
multi-line block; it is not attempting full Markdown canonicalization.

### 5. Digest and diff integration

No new digest machinery: `CanonicalNode` is already serialized whole into
`canonical::digest_of`, so adding the three fields makes them part of every
node's digest automatically, the same way `summary` already is. The only code
change needed is in `diff::changed_fields`, which today does
`if before.summary != after.summary { names.push("summary") }` - add the same
pattern for `extended_documentation`, `examples`, and `doc_links` so a review
item names precisely which documentation part changed instead of leaving the
reviewer to diff the whole node by eye.

`CanonicalNode::requires_summary`/`has_required_summary` (the completeness
gate) are unchanged: only the one-line `summary` is a required field for
context-bearing kinds. Extended docs, examples, and links stay optional -
missing them never blocks extraction or approval, matching the proposal's
"missing docs must never hide a symbol" requirement.

### 6. Intra-doc link resolution is a lookup against the surface being built, not SCIP

rust-analyzer's SCIP output does not encode intra-doc links as occurrences -
they are plain text in the doc comment. Resolution happens entirely in
Symbol Gate: after all candidate nodes for the file/crate are collected,
match each link's text (last path segment, case-sensitive) against known
node names in the same surface; on a unique match, record `Resolved` with
that node's `SymbolKey`; on zero or ambiguous matches, record `Unresolved`.
This is explicitly best-effort (Non-Goal 1) and never blocks extraction.

## Risks / Trade-offs

- **[Risk]** Joining SCIP documentation chunks assumes rust-analyzer's chunk
  boundaries are stable enough to reconstruct the original Markdown reliably.
  → **Mitigation**: existing `is_code_fence`-skip logic already depends on
  this; add fixture coverage (multi-paragraph docs, docs with an internal
  code fence unrelated to `# Examples`) to catch a boundary change early
  rather than assume it.
- **[Risk]** Best-effort intra-doc link resolution can produce false
  positives (a link text that happens to match an unrelated symbol name
  elsewhere in the surface). → **Mitigation**: only resolve on a unique name
  match; ambiguous or missing matches stay `Unresolved` rather than guessing,
  and `Unresolved` is a normal, signed, reviewable state, not an error.
- **[Risk]** Every Rust node whose doc comment already has more than one
  paragraph or an `# Examples` section will show new populated fields the
  first time this ships, reopening approval for those symbols even though
  the source did not change. → **Mitigation**: this is called out in
  `proposal.md` - Impact as expected, one-time churn; it is the correct
  behavior (the surface's documentation model changed), not a bug.
- **[Trade-off]** Normalizing `extended` only at the whitespace/blank-line
  level (Decision 4) means some formatting-only edits (e.g. rewrapping a
  paragraph) still reopen approval. Accepted per the proposal's "where
  practical" framing; full Markdown-semantic diffing is out of scope.

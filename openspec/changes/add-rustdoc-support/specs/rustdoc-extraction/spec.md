## Purpose

Brings a Rust symbol's own doc comment - its short description, extended
Markdown, `# Examples` code, and intra-doc links - into the canonical surface
as source-owned, signed data, so descriptions and examples live beside the
symbol in ordinary Rust documentation instead of in Symbol Gate-specific
metadata.

## ADDED Requirements

### Requirement: Short description from the first doc paragraph
Every extracted Rust symbol SHALL derive its one-line summary from the first
non-empty prose paragraph of its own `///` or `//!` documentation, unaffected
by this change's additional fields.

#### Scenario: Single-paragraph doc comment
- **WHEN** a Rust item has a doc comment consisting of one paragraph
- **THEN** the symbol's `summary` is that paragraph, normalized to one line,
  and no extended documentation, examples, or links are present

#### Scenario: Multi-paragraph doc comment
- **WHEN** a Rust item has a doc comment with more than one paragraph
- **THEN** the symbol's `summary` is only the first paragraph, and the
  remaining paragraphs appear in extended documentation, not in `summary`

### Requirement: Extended documentation preserved as Markdown
Every extracted Rust symbol SHALL expose the Markdown that follows its short
description - excluding any `# Examples` section - as extended documentation,
normalized deterministically for whitespace and blank lines only.

#### Scenario: Extended body after the summary
- **WHEN** a Rust item's doc comment has prose beyond its first paragraph
- **THEN** that remaining Markdown, minus any `# Examples` section, is
  recorded as the symbol's extended documentation with its Markdown syntax
  intact

#### Scenario: Whitespace-only formatting does not change extended documentation
- **WHEN** a doc comment's extended body is re-indented, its line endings
  are changed, or its blank lines are collapsed or expanded, without
  changing any word or Markdown syntax
- **THEN** the normalized extended documentation is unchanged

#### Scenario: No extended documentation beyond the summary
- **WHEN** a Rust item's doc comment has only a first paragraph and no
  further prose
- **THEN** the symbol's extended documentation is absent, not an empty string

### Requirement: Examples exposed as their own fenced code blocks
Every extracted Rust symbol SHALL expose the fenced code blocks under its
doc comment's `# Examples` heading as a separate, ordered list of examples,
each preserving its fence info string and code verbatim.

#### Scenario: Single example under `# Examples`
- **WHEN** a Rust item's doc comment has a `# Examples` heading followed by
  one fenced code block
- **THEN** the symbol has exactly one example whose code matches the fenced
  block's contents and whose fence info string matches what was written
  (e.g. `rust`, `no_run`, `ignore`, `should_panic`, `compile_fail`, or empty)

#### Scenario: Multiple examples in one Examples section
- **WHEN** a Rust item's doc comment has a `# Examples` heading followed by
  more than one fenced code block, with prose between them
- **THEN** the symbol has one example per fenced code block, in the order
  they appear in the doc comment

#### Scenario: No Examples section
- **WHEN** a Rust item's doc comment has no `# Examples` heading
- **THEN** the symbol's example list is empty, and no prose is misread as
  an example

#### Scenario: Example content is not rewritten
- **WHEN** an example fenced code block is extracted
- **THEN** its code content is byte-for-byte the content the source wrote
  (aside from a single trailing newline), so it remains valid input to
  `cargo test --doc` or `rustdoc`

### Requirement: Intra-doc links recorded and best-effort resolved
Every extracted Rust symbol SHALL record each intra-doc link written in its
documentation, together with the outcome of attempting to resolve it to
another symbol already present in the surface.

#### Scenario: Link resolves to a known symbol
- **WHEN** a doc comment contains an intra-doc link (for example `` [`RelayUrl`] ``)
  whose text uniquely matches the name of another symbol in the same surface
- **THEN** the symbol records that link with its written text and a resolved
  reference to the matching symbol's canonical key

#### Scenario: Link does not resolve
- **WHEN** a doc comment contains an intra-doc link whose text matches no
  symbol, or matches more than one symbol, in the same surface
- **THEN** the symbol records that link with its written text and an
  unresolved outcome, rather than failing extraction or guessing a target

### Requirement: Own documentation only, never inherited
Parameters, fields, and enum variants SHALL derive their documentation only
from doc comments attached directly to themselves, never from a parent,
sibling, or containing declaration's documentation.

#### Scenario: Field has its own doc comment
- **WHEN** a struct field has its own `///` doc comment distinct from the
  struct's
- **THEN** the field's summary, extended documentation, examples, and links
  come from the field's own doc comment, not the struct's

#### Scenario: Undocumented parameter stays undocumented
- **WHEN** a function parameter has no doc comment of its own
- **THEN** the parameter's summary, extended documentation, examples, and
  links are all absent or empty, and the parameter is still extracted and
  reviewable

### Requirement: Missing documentation never blocks extraction
A Rust symbol with no doc comment at all SHALL be extracted and reviewable
exactly as one with a doc comment, with every documentation field explicitly
absent or empty rather than causing extraction to skip or fail the symbol.

#### Scenario: Completely undocumented item
- **WHEN** a Rust struct, enum, trait, method, or module has no `///` or
  `//!` documentation at all
- **THEN** the symbol is present in the extracted surface with an absent
  summary, absent extended documentation, an empty example list, and an
  empty link list

### Requirement: Documentation changes reopen approval
A change to any part of a symbol's documentation - summary, extended body,
examples, or links - other than a normalized-away formatting difference,
SHALL be treated as a change to the symbol surface, producing a diff item
that requires approval.

#### Scenario: Editing an example reopens approval
- **WHEN** a previously approved symbol's `# Examples` code is edited between
  scans
- **THEN** the next diff reports that symbol as changed, naming its examples
  as a changed field, and it is not considered approved until reviewed again

#### Scenario: Editing extended prose reopens approval
- **WHEN** a previously approved symbol's extended documentation gains,
  loses, or rewords a sentence between scans
- **THEN** the next diff reports that symbol as changed, naming its extended
  documentation as a changed field

#### Scenario: Reflowing whitespace does not reopen approval
- **WHEN** a previously approved symbol's doc comment is reformatted only in
  ways the deterministic normalization removes (line endings, trailing
  whitespace, blank-line runs)
- **THEN** the next diff reports no change for that symbol

### Requirement: No invented documentation or Rust-specific schema
Symbol Gate SHALL NOT generate, infer, or substitute documentation content
for a Rust symbol, and SHALL NOT require authors to record descriptions or
examples anywhere other than ordinary Rust documentation comments.

#### Scenario: No AI-authored summary
- **WHEN** a Rust symbol has no doc comment
- **THEN** extraction records the absence explicitly and never fills it with
  a generated or inferred description

#### Scenario: No parallel metadata source
- **WHEN** a Rust symbol has a doc comment
- **THEN** its summary, extended documentation, and examples come only from
  that doc comment, and no separate Symbol Gate-specific description file or
  field is consulted or required

### Requirement: Raw source location excluded from signed documentation
The signed canonical surface SHALL contain only normalized documentation
content for a symbol, never the source file, line, or column at which its
doc comment appears.

#### Scenario: Moving a doc comment does not change signed content
- **WHEN** a Rust item and its doc comment are moved to a different line or
  file without changing the documentation's text
- **THEN** the symbol's signed documentation fields are unchanged

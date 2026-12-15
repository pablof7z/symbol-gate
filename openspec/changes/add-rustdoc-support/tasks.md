## 1. Canonical data model

- [x] 1.1 Add `DocExample`, `DocLink`, and `DocLinkTarget` types to
      `crates/symbol-gate-core/src/symbol.rs` per design.md Decision 2, and
      add `extended_documentation: Option<String>`, `examples: Vec<DocExample>`,
      `doc_links: Vec<DocLink>` fields to `CanonicalNode`; verify the crate
      builds and existing `symbol.rs`/`canonical.rs` unit tests still pass
      with the new fields defaulting to absent/empty.
- [x] 1.2 Extend `CanonicalNode::normalized()` to normalize the three new
      fields (whitespace/blank-line normalization from design.md Decision 4
      for `extended_documentation`; dedup-sort for `doc_links`; verbatim
      pass-through except a single trailing-newline trim for `examples`);
      verify with unit tests that an empty/whitespace-only extended body
      normalizes to `None` and that duplicate doc links collapse.
- [x] 1.3 Update JSON (de)serialization expectations (`skip_serializing_if`
      on the new optional/empty fields) so an undocumented node's serialized
      form is unchanged from before this change; verify via a golden-file or
      snapshot test asserting no new keys appear for a node with no doc
      comment.

## 2. Rustdoc parsing

- [x] 2.1 Add a Rust-only Markdown parsing pass (e.g.
      `crates/symbol-gate-core/src/extractor/rustdoc.rs`) implementing
      design.md Decision 3 steps 1-4: join non-code-fence SCIP documentation
      chunks, split first paragraph from the remainder, extract an
      `# Examples` section's fenced code blocks, and normalize the rest into
      `extended_documentation`; verify with unit tests covering: single
      paragraph only, multi-paragraph body, an `# Examples` section with one
      block, an `# Examples` section with multiple blocks and interleaved
      prose, no `# Examples` section, and a doc comment with a fenced code
      block outside `# Examples` (must not be misread as an example).
- [x] 2.2 Implement intra-doc link scanning (design.md Decision 3 step 5):
      recognize `` [`Name`] ``, `[Name]`, `[path::Name]`, and rustdoc
      disambiguator prefixes (`struct@`, `trait@`, `fn@`, ...) in the doc
      text outside code fences, recording one `DocLink` per distinct link
      text in first-seen order; verify with unit tests covering each link
      form and a link found inside a code fence (must be ignored).
- [x] 2.3 Implement best-effort link resolution (design.md Decision 6):
      after all candidate nodes for a scan are collected, resolve each
      `DocLink`'s text against node names in the same surface, recording
      `Resolved { symbol_key }` on a unique match and `Unresolved` otherwise;
      verify with unit tests covering a unique match, zero matches, and an
      ambiguous (multiple-match) case all producing the expected outcome.
- [x] 2.4 Wire the new parsing path into `scip_adapter.rs` so it runs only
      when `language == "rust"`, populating `summary` via the existing
      `summary_from_documentation` logic unchanged and the three new fields
      via the new pass; verify TypeScript extraction is unaffected (existing
      TypeScript fixture tests pass unchanged, with the new fields staying
      empty for every TypeScript node).
- [x] 2.5 Verify parameters, fields, and enum variants each derive
      documentation only from their own doc comment and never from a
      parent/sibling, reusing the existing per-node attachment mechanism
      (`doc_comment_above`, `own_constructor_summary`); add a unit or
      fixture test with a field/variant doc comment that differs from its
      parent's and assert the field/variant's fields, not the parent's,
      appear on it.

## 3. Diff, approval, and completeness

- [x] 3.1 Extend `diff::changed_fields` to report `extended_documentation`,
      `examples`, and `doc_links` changes by name, mirroring the existing
      `summary` comparison; verify with unit tests analogous to the existing
      `changed_fields_names_a_summary_change` test, one per new field.
- [x] 3.2 Verify end-to-end that editing only an example, only extended
      prose, or only a doc link between two scans produces a diff item
      naming that field and requiring re-approval, while a whitespace-only
      reformat of the same doc comment produces no diff item; cover both
      with integration tests under `crates/symbol-gate-core/tests/`.
- [x] 3.3 Confirm `requires_summary`/`has_required_summary` completeness
      behavior is unchanged (extended docs/examples/links stay optional);
      verify with a test that a context-bearing symbol with extended docs
      but no `summary` still reports `missing_summary`, and a symbol with
      only a `summary` and nothing else is complete.

## 4. Fixtures and tests

- [x] 4.1 Add or extend a Rust fixture (under `fixtures/rust-basic/` or a
      new dedicated fixture) with: crate-level `//!` docs, module-level
      `//!` docs, a struct with multi-paragraph docs, an enum with per-variant
      docs, a struct with per-field docs, a trait, a method with an
      `# Examples` section containing multiple fenced blocks (including a
      `no_run` block), a doc comment containing an intra-doc link that
      resolves and one that does not, and an item with no doc comment at
      all; verify `symbol-gate scan` on the fixture succeeds and produces
      the expected canonical nodes.
- [ ] 4.2 Add golden/snapshot coverage (extending
      `crates/symbol-gate-core/tests/canonical_golden.rs` or equivalent)
      asserting the exact serialized `documentation`-related fields for the
      new fixture symbols, so a future unintended change to normalization or
      parsing is caught by a diff in the golden file. Owned by a concurrent
      session (`symbol-gate-d0`) doing the golden re-pin once every
      in-flight `CanonicalNode` change in the tree settles; not done by this
      session by agreement.
- [x] 4.3 Add a test asserting an extracted example's code is byte-for-byte
      (minus one trailing newline) what the fixture's fenced block
      contains, confirming examples are consumed, not rewritten.
- [ ] 4.4 Run `tools/bazelw test //...` and confirm the full suite passes,
      including the adversarial/e2e/preset-conformance suites already
      present under `crates/symbol-gate-core/tests/`. Done for every target
      in this session's scope (`--lib`, `adversarial`, `e2e_languages`,
      `preset_conformance`: all green). Blocked workspace-wide on a
      concurrent session's in-progress fix to `canonical_golden.rs` and
      `lifecycle_native.rs` (unrelated `CanonicalNode` field additions,
      being reconciled together with the golden re-pin in 4.2) — re-run once
      that lands.

## 5. Documentation

- [x] 5.1 Update `docs/canonical-surface.md` with the new
      `extended_documentation`, `examples`, and `doc_links` fields: their
      shape, normalization rules, when they are present/absent, and their
      participation in the digest/diff/approval flow, following the same
      documentation style already used there for `summary`; verify by
      re-reading the updated section against `symbol.rs` for field-name and
      behavior accuracy.
- [x] 5.2 Add a worked example to `docs/canonical-surface.md` (in the style
      of its existing "real session" walkthrough) showing a Rust doc comment
      with an `# Examples` section and an intra-doc link, and the resulting
      canonical JSON.

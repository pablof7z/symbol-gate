# Archived — the item-generation model it targets no longer exists

Archived 2026-08-28. **Superseded, not completed, and not relocated.** Read this
before reading the ticked boxes in `tasks.md`, which point at code that has been
deleted.

## What survived

**The policy axis did.** `ReviewablePolicy` is alive and load-bearing:
`crates/symbol-gate-core/src/policy.rs`, reached through `Policy.reviewable`, and
consumed by `verify::reviewable()` and by the web crate's projection. Its
defaults are still `excluded_kinds: [parameter, enum_variant]` and
`exclude_non_public: true`, and it is still signed, so widening it is still
something a human approves.

So tasks **1.1** and **1.2** describe code that is still there and still running.
That is the reason this file exists rather than a bare `git rm`: the record of
*why* the `reviewable` axis is separate from `symbol_kinds` is worth keeping, and
deleting the change would have deleted it.

## What did not

**Everything in section 2, and section 3 with it.** Symbol Gate no longer
generates review items, because it no longer has review items. There is no
`diff.rs`, no `SurfaceDiff`, no `compute_reviewable`, no `nearest_reviewable`, no
`MemberChange`, and no item digest for a non-reviewable descendant to be folded
into.

What replaced them is not a smaller version of the same design. A signature now
covers one symbol's **declaration** — the text of the name, kind, visibility and
members as a reader sees them written — and approval is *derived* by asking, per
symbol, whether a trusted key signed exactly the declaration the source now has.
Nothing is recorded, so there is nothing to attribute, aggregate, or supersede.

The change's own goal is met, by different means and more completely:

| The change wanted | What happens now |
| --- | --- |
| 2.1 no item for a non-reviewable symbol | it has no declaration of its own to sign |
| 2.2 attribute to the nearest reviewable ancestor | it is rendered *inside* that ancestor's declaration |
| 2.3 fold descendants into the ancestor's digest | its text is literally in the ancestor's signed bytes |
| 3.1 renaming a parameter yields one item | renaming a parameter changes one declaration, the callable's |
| 3.2 adding a variant yields one item | adding a variant changes one declaration, the enum's |
| 3.3 a prior approval does not survive a member change | the declaration's bytes moved, so no stored signature matches it |

The mechanism is simpler and the guarantee is stronger: 2.3 had to be *arranged*
by a digest that reached down into children, and could be got wrong. Now the
member is inside the text, so there is nothing to arrange.

## What changed since, that this change did not anticipate

**Fields fold too.** The change scoped folding to parameters and enum variants.
Fields, properties, a variant's own fields, and generic parameters now fold as
well — see `hosts_member` in `crates/symbol-gate-core/src/declaration.rs`. The
rule is stated once rather than per kind: *nothing that appears inside another
symbol's rendered declaration is separately signable.*

Task **3.5** — a public symbol inside a private module stays reviewable — was
never ticked and is now covered by `exclude_non_public` judging a symbol's *own*
declared visibility and never inheriting it, which
`crates/symbol-gate-core/src/verify.rs` documents and tests.

Task **3.7** — measuring approval load on the reference workspace — was never
done and is not carried forward here. The number it would have produced is about
a review-item model that no longer exists.

## Where the current design is written down

- `docs/canonical-surface.md` § The declaration
- `crates/symbol-gate-core/src/declaration.rs`
- `crates/symbol-gate-core/tests/e2e_languages.rs` (both languages, real indexers)
- `crates/symbol-gate-core/tests/approval_lifecycle.rs` (the same rules, scripted)

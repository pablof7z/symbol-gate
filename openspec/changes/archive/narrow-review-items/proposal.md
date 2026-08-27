## Why

53% of the approval load on a real 40-crate workspace is symbols nobody wants to
approve one at a time: 2,412 of 4,559 items are parameters, enum variants, and
declarations that are not public API. A reviewer scrolling past 1,397 parameter
rows to reach the callables they change is not reviewing more carefully; they are
reviewing less carefully, on more rows.

The product owner has ruled that these stop being review items. They must not
stop being *known*: a parameter's name, type, and description are exactly what a
reviewer needs in order to judge the callable, and an enum's variants are what
make the enum judgeable. The requirement is that they move from the list into the
thing they belong to, not that they disappear.

`symbol_kinds.included` cannot express this. It prunes at surface construction
(`scan.rs:234`), so a kind removed from it never becomes a `CanonicalNode` at
all — deleting the very data the callable's detail view needs, and removing it
from the signed surface. The policy conflates two questions this change
separates: **is this symbol in the surface**, and **is this symbol something a
human approves**.

## What Changes

A second signed policy axis, `reviewable`, independent of `symbol_kinds`.

- Every symbol stays a `CanonicalNode`. The canonical format does not change, no
  `normalization_version` bump is needed, and the signed surface still covers
  every parameter and variant byte-for-byte. Nothing leaves the cryptographic
  gate; only the human approval load changes.
- A non-reviewable symbol generates no review item. Its addition, removal, or
  change is attributed to its nearest reviewable ancestor, which becomes a
  changed item.
- A reviewable symbol's **review-item digest** incorporates its non-reviewable
  descendants. Renaming a parameter or retyping it therefore marks the callable
  changed, and approving the callable approves the signature it now has.
- Default non-reviewable: `parameter`, `enum_variant`, and any symbol whose
  declared visibility is known to be private.

The aggregation lives in the review-item digest, not in `CanonicalNode`. The
canonical surface stays byte-identical to what it is today, so this change
invalidates no existing baseline on its own.

### Visibility

Filtering applies only to **known** non-public. `Visibility::Unspecified` stays
reviewable. scip-typescript reports `unspecified` for every symbol, so filtering
on absence of information would silently stop reviewing an entire language;
degrading to today's behaviour keeps the failure in the direction that reviews
more, not less.

Declared visibility is not reachability. On the reference workspace 980 of 1,516
`public` nodes sit inside a private module, and a private module can re-export
public API (`pub use builder::{BuildError, FavaBuilder}`). An ancestor walk would
therefore hide real public API. This change filters on a symbol's own declared
`private` and nothing more; export-closure reachability is deliberately out of
scope until the SCIP index is shown to carry `pub use` edges.

A private symbol becoming public produces one `added` item with no prior history.
That is the intended outcome: the reviewer is shown "this is now public API",
which is the vocabulary change worth a signature.

## Supersedes

This change overrules three existing statements. The product owner has ruled
explicitly on the first.

- `openspec/config.yaml`, spec rules: *"Treat parameters as reviewable names, not
  merely text inside a callable signature."* Parameters remain first-class
  canonical symbols with their own key, type, position, and description; they
  cease to be separately approvable.
- `design.md`, Canonical symbol tree: *"Adding a parameter creates a parameter
  review item; the callable changes only if its own canonical fields also
  change."* A parameter change now marks its callable changed.
- `crates/symbol-gate-core/src/symbol.rs`, the note refusing any parent field
  derived from its children. That rule existed because a callable carrying its
  own arity produced two review items for one edit. With parameters
  non-reviewable it produces exactly one, which is the stated goal.

## Impact

- Approval load drops by roughly half on the reference workspace.
- Existing sessions are unaffected in the surface; the first scan after this
  lands regenerates items and yields a smaller set.
- Clients must render a callable's parameters and an enum's variants from the
  surface, since they no longer arrive as rows.

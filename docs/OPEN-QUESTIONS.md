# Open questions

What these documents do not settle, and what would settle it. Written against a
build in which `cargo check -p symbol-gate-core` is clean, after running the full
walkthrough on a copy of `fixtures/rust-basic` with `rust-analyzer 1.96.0` on
macOS.

## What has been verified by running it

`init`, `scan`, `status`, `review start / list / approve / unapprove / feedback /
clear-feedback / sign --baseline`, `feedback list / export`, `notes path / show /
edit`, `label set / list`, `trust add / list`, `signer set`, `serve`, and `verify`
were all run against the Rust fixture. Every JSON shape in [cli.md](cli.md) and
[agents.md](agents.md) comes from that run or from the `Serialize` type behind it,
and every canonical document and digest in
[canonical-surface.md](canonical-surface.md) is a real artifact of it.

Behaviors exercised rather than asserted: a body-only edit left the surface digest
unchanged and `verify` passed; renaming a field produced one removal plus one
addition and `verify` failed `surface_mismatch`, exit `2`, naming both keys;
feedback on a superseded item came forward as `carried_feedback` without blocking;
a first signature without `--baseline` failed `no_baseline`, exit `4`;
`notes edit --if-unchanged` with a stale digest failed `note_stale`, exit `2`;
`label set` moved the policy digest and reopened exactly one item; `serve` failed
with the built-without-`web` message.

Not exercised: the TypeScript preset, Windows and Linux, the external signer
command path, hardware-backed keys, `--min-sequence`, `--expect-surface`,
`--trusted-store`, the in-repository trust-source refusal, `--policy-change`, and
`notes migrate`.

## 1. The TypeScript path is documented from the adapter, not from a run

Everything here about `scip-typescript` comes from the adapter's recorded
observations against version 0.4.0. No TypeScript scan was performed while writing
this, so the key shapes, the `unspecified` visibility, and the `implements`
relationship path are unverified in the field. The `pinned_version` example in
[getting-started.md](getting-started.md) is illustrative; `init` writes the real
one.

**Settles it:** running the walkthrough against a TypeScript fixture.

## 2. Coverage limits beyond the ones the adapter records

[canonical-surface.md](canonical-surface.md#what-the-first-party-presets-supply)
records what each preset supplies and where the adapter reconstructs something the
indexer did not state. What nobody has measured is which declarations each indexer
silently omits: macro-generated items, `cfg`-gated code, build script output,
declaration merging, ambient declarations.

**Settles it:** the conformance fixtures from tasks 3.7 and 8.9.

## 3. Type references are attributed, not authoritative

The adapter attributes a reference to the nearest enclosing declaration whose
parsed shape names that type, because neither preset marks up its own signature.
It works — 23 of 68 nodes in the Rust fixture carry references, including
cross-package ones — but it is a positional heuristic over parsed declaration text.

Nobody has measured its false-negative rate. A missing reference is not evidence
that a type is unused, and the docs say so wherever they mention navigation. What
is not known is how often it misses.

**Settles it:** a fixture that asserts an expected reference set per declaration.

## 4. The command surface keeps moving

Between readings of `crates/symbol-gate/src/cli.rs` while these docs were written:
`notes edit --expect-digest` became `--if-unchanged`; `label`, `review unapprove`,
`serve`, and a bare `review` appeared; `notes migrate` appeared; `verify` stopped
falling back to the user trust store and gained `--trusted-store`; `review sign`
gained `--policy-change`. Rust keys stopped carrying an `other:impl/tparam:` segment
for `impl` blocks, and package nodes with manifest-derived summaries appeared,
which changed every digest in these docs.

[cli.md](cli.md) and the examples in
[canonical-surface.md](canonical-surface.md) describe the surface as of the last
reading and the last run.

**Settles it:** re-reading `cli.rs` before trusting a flag spelling, and re-running
the fixture before trusting a digest.

## 5. `symbol_kinds.included` has no editing path

Narrowing the reviewable kinds — excluding `lifetime_parameter`, say — is a policy
edit by hand followed by re-signing. Labels now have `label set/clear/list`; kinds
have nothing. That may be the intended answer, given how rarely kinds should
change, but it has not been decided, so the docs do not claim it either way.

## 6. A policy change can be signed but not shown

`review sign --policy-change` gates signing a policy edit that produced no review
item, and the CLI can say that the policy digest moved. It cannot say **which
fields** moved: Symbol Gate stores the approved policy's digest, not the document,
so nothing on disk can be diffed against. `changed_policy_fields` exists for a
caller that can obtain the previous policy from elsewhere — version control, a
backup — and neither the CLI nor the web API has one.

So the confirmation a reviewer gives is "the policy changed and I accept that",
not "these fields changed and I accept those". That is a real gap between the
prompt and the decision.

**Settles it:** storing the approved policy document alongside its digest, or
having the CLI read the previous policy from version control before prompting.

## 7. No high-water sequence is remembered anywhere

`--min-sequence` and `--expect-surface` defend against a rollback, and both require
the caller to supply the number. Nothing persists a high-water mark, so a plain
`verify` cannot notice that a repository went backwards, and a caller who forgets
the flag gets no warning.

A user-local high-water record would be a tripwire rather than a control — that
store is writable by any extractor — but a tripwire that fires is worth more than
silence. Not built, not decided.

## 8. Extractor sandboxing

The largest limitation in [trust-model.md](trust-model.md#limitations) — scanning a
repository runs its code as you — has one real fix, and V1 does not have it. Until
it does, the cross-invocation half of the pre-approved-session problem stays open
and the trust store stays writable by anything you scan.

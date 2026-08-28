# Open questions

What these documents do not settle, and what would settle it.

Entries are kept after they are answered, marked **Closed** with the reason. A
question that is deleted the moment it is decided gets asked again in three months
by someone who cannot tell the difference between "nobody thought of this" and
"somebody decided against it".

## What has been verified by running it

The full walkthrough — `init`, `scan`, `status`, `review list`, `review sign`,
`feedback`, `signer set`, `serve`, `verify` — has been run against copies of both
`fixtures/rust-basic` (real `rust-analyzer scip`) and `fixtures/ts-basic` (real
`scip-typescript`). Every JSON shape in [cli.md](cli.md)
and [agents.md](agents.md) comes from that run or from the `Serialize` type behind
it, and every document and digest in
[canonical-surface.md](canonical-surface.md) is a real artifact of it.

Behaviours exercised rather than asserted: signing 33 Rust and 31 TypeScript
declarations, then `verify` exit 0 from a fresh copy; moving a declaration between modules reopened exactly it, `surface_mismatch`,
exit 2; renaming a parameter reopened its method and not the parameter; rewriting
extended documentation reopened nothing; reverting a mutation restored its earlier
signature; adding a label moved the policy digest and reopened nothing; an
approval event copied between two repositories with different `repository_id`
verified in both.

Not exercised: Windows and Linux, hardware-backed keys, and NIP-07 signing against
a real browser extension.

Also not exercised as it now stands: `verify` reading `.symbol-gate/trusted_keys`.
The run above supplied its key by a route that no longer exists, so what it
establishes about extraction, signing and reopening still holds, and what it
establishes about loading the trust source does not. Re-running the walkthrough is
what would fix that.

## 1. The TypeScript path is documented from the adapter, not from a run

**Closed — it has now been run.** The walkthrough was performed end to end against
`fixtures/ts-basic` with real `scip-typescript`: 31 declarations signed, `verify`
exit 0, symbol paths of the documented `@nmp/nip29::src::relay.ts::RelayEndpoint`
shape. `preset_conformance.rs` runs the same indexer in CI and asserts the
declaration classes it reports, so the path stays exercised rather than
re-drifting.

## 2. Coverage limits beyond the ones the adapter records

**Still open, and narrower than it was.**
`crates/symbol-gate-core/tests/preset_conformance.rs` now indexes both fixtures
with the real preset command and asserts, symbol by symbol, that every declaration
class in a hand-known census is reported. That closes the part about *classes the
adapter mishandles*.

What is still unmeasured is what each indexer silently omits on code the fixtures
do not contain: macro-generated items, `cfg`-gated code, build script output,
declaration merging, ambient declarations. Nothing in SCIP says "these are all of
them", so no internal check can find this.

**Settles it:** fixtures containing each of those constructs, with a census.

## 3. Type references are attributed, not authoritative

**Still open.** The adapter attributes a reference to the nearest enclosing
declaration whose parsed shape names that type, because neither preset marks up its
own signature. It is a positional heuristic over parsed declaration text.

`preset_conformance.rs` now asserts that every `Resolved` target names a node that
exists in the surface, which rules out dangling attribution. It does not measure
how many references are missed. A missing reference is still not evidence that a
type is unused, and the docs say so wherever they mention navigation.

**Settles it:** a fixture that asserts an expected reference set per declaration.

## 4. The command surface keeps moving

**Closed by the surface settling, and by a test rather than by vigilance.**

It moved much further than this entry anticipated: the entire review-session model
— `review start / approve / unapprove / feedback / clear-feedback`, `--baseline`,
`label set/list/clear`, `notes path/show/edit/migrate`, `feedback list/export`, and
nine error codes — was deleted when approval became derived per symbol. Six
documents went on describing it, and the README quickstart's third command did not
exist for some time before anyone noticed.

Re-reading `cli.rs` was the old answer and it did not work, because nothing failed
when someone skipped it. What is in place now:

- `init_only_suggests_commands_that_exist` in `crates/symbol-gate/tests/cli_args.rs`
  parses every command `init` suggests and fails if the grammar rejects one.
- `crates/symbol-gate-web/tests/contract.rs` reads the TypeScript error-code list
  out of `frontend/src/api/types.ts` and asserts it matches `ErrorCode::all()`
  exactly, in order.

Neither covers prose in a Markdown file. That is the residue of this entry, and it
is worth stating plainly: **there is no test that a command named in the docs
exists.** Every fix so far has been someone reading and checking by hand.

**Settles it:** extracting fenced `sh` blocks from `docs/` and asserting the CLI
parses each one.

## 5. `symbol_kinds.included` has no editing path

**Closed — the inconsistency that prompted it is gone.** The question was really
"why do labels have commands when kinds do not". Labels lost theirs in the same
rewrite. Both are now hand edits to the signed policy, which is the consistent
answer: the policy is a file you edit and sign, and it has no command surface at
all.

Documented for labels in
[getting-started.md](getting-started.md#labels), including the detail that `init`
writes `labels = []` so the inline-table form is the one that parses.

## 6. A policy change can be signed but not shown

**Closed on the storage half, open on the display half.**

The question asked for "storing the approved policy document alongside its digest,
or having the CLI read the previous policy from version control". The first is now
simply how it works: the policy's approval event has the entire canonical policy
document as its `content`, so the previously approved policy is on disk, in full,
signed. There is nothing left to reconstruct.

`changed_policy_fields` no longer exists. Nothing in the CLI or the web API diffs
the stored policy document against the current one, so a reviewer signing a policy
change still confirms "the policy changed and I accept that" rather than "these
fields changed". The gap between the prompt and the decision is unchanged; what
changed is that closing it is now a display problem rather than a storage one.

**Settles it:** diffing the stored event's `content` against the current policy
document and showing the changed fields before signing.

## 7. No high-water sequence is remembered anywhere

**Closed: no defence, by decision.**

There is no rollback defence and none is planned. Reverting a declaration to a
previously signed form makes the older signature valid again, and `verify` passes.

This is not an unbuilt feature. Approval is per symbol and derived from the
declaration text — there is no sequence number, no statement chain, and no record
of a newest approved state, so there is nowhere in the model to put a "this is
older than what you had" comparison. Adding one means reintroducing the global
ordering that the per-symbol model removed on purpose, and that ordering is what
made a change to one symbol invalidate every other symbol's approval. The trade was
made knowingly and in that direction.

The exposure is bounded: a rollback can only restore a declaration a trusted
reviewer did approve, so it cannot introduce an unreviewed API. It can restore an
API that was deliberately retired.

`reverting_a_declaration_restores_its_earlier_approval` in
`crates/symbol-gate-core/tests/approval_lifecycle.rs` pins the behaviour, `verify`
says it in its own success output, and
[trust-model.md](trust-model.md#it-accepts-a-revert-to-any-previously-signed-declaration)
explains it. Reopen this only with an argument about the ordering, not about the
symptom.

## 8. Extractor sandboxing

**Still open, and half of what it covered has gone away.**

Scanning a repository runs its code as you, unsandboxed. That is unchanged and is
the largest limitation in [trust-model.md](trust-model.md#limitations).

The half that disappeared: this entry used to also cover the poisoned review
session, where an extractor wrote user-local decisions that were carried forward on
a later run. There is no session, no review item, and no recorded decision any
more, so there is nothing there to poison.

What an extractor can still do, unmitigated: write `signer.json`, redirecting which
key a signing attempt reaches; and write any file in any checkout on the disk,
including another repository's `.symbol-gate/trusted_keys`. The second is a
modification to a working tree rather than a change to shared machine-wide state —
there is no shared trust store to poison — but nothing stops it.

**Settles it:** running extractors under a sandbox with no write access to
user-local state.

## 9. An approval is not bound to a repository

**Open, newly observed.** An approval event's only tag is the symbol path; nothing
in it names a repository. So an event signed in one repository verifies in another
whenever the same key is trusted, the symbol path is identical, and the declaration
text matches byte for byte. Confirmed by transplanting one event between two
repositories with different `repository_id` values and watching `verify` accept it.

Unrelated projects rarely satisfy all three conditions. A repository and its fork
satisfy them routinely, which means an upstream review can silently count as a
downstream one.

Whether that is a bug or a feature has not been decided. It is a feature if you
consider a fork's unchanged declarations already reviewed; it is a bug if you
expect each repository's approvals to be its own. The workaround today is a
separate trusted key per repository.

**Settles it:** deciding whether the symbol tag should be scoped by
`repository_id`, and if so, accepting that every existing event becomes invalid.

## 10. Where the trusted keys come from

**Closed: `.symbol-gate/trusted_keys`, in the repository, by decision.**

`verify` reads the keys whose signatures count from `.symbol-gate/trusted_keys` in
the repository under review, and from nowhere else. There is no flag, no
environment variable, no user-local store, and no command that manages one.

The reason is that a trust source anyone has to supply is a trust source most
people do not supply. A key that has to be obtained out of band, provisioned as a
CI secret, and kept in step across every machine that verifies is a setup step
between someone and running the check at all — and when two machines have it
configured differently, they answer the same commit differently without either one
noticing. Committing the key makes `symbol-gate verify` a command that works on a
clone, identically everywhere, with nothing to configure.

The exposure is exact and is not a defect to be fixed later: **anyone who can write
to the repository can add a key to that file, and signatures from that key then
count.** A signature therefore proves that a key the repository lists signed one
exact declaration; it does not prove the repository lists the keys you meant. What
the model gives back is that the key set is an ordinary committed file, so a change
to it is a diff, in the history, next to the approvals it authorizes.

The trade was made knowingly and in that direction: a smaller guarantee that is
actually checked everywhere, over a larger one that depends on out-of-band setup
being right. [trust-model.md](trust-model.md#where-the-trusted-key-comes-from)
states what a signature proves under it.

Reopen this only with an argument about that trade, not about the exposure, which
is known.

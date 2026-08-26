# CI enforcement examples

These run `symbol-gate verify` in a build and make its result readable. They are
not the gate.

The gate is a private key you do not have in CI. Approval evidence is a detached
OpenSSH signature over the exact canonical surface and policy, verified against a
public key that arrives from outside the repository — a CI secret, a mounted
volume, an organization-level file. An agent that controls the whole repository
can delete every file in this directory and the workflow that calls them, and
enforcement stops in that one place; it still cannot produce evidence that
verifies, because it cannot sign. That asymmetry is the design. CI is a place the
check runs, chosen for visibility, and any other place gets the same answer.

That is why every example here refuses a `--trusted-key` path inside the
checkout, and says so at the point of refusal rather than in a comment nobody
reads. A key the repository supplies approves whatever the repository says.

## Files

`verify.sh` is the one to copy. POSIX shell, resolves the key from
`SYMBOL_GATE_TRUSTED_KEY`, refuses it if it resolves inside the repository, runs
`verify --json`, and prints the structured error — code, message, and the
symbols or files behind it — so a failed build names what changed instead of
reporting that two digests differ. It parses with `jq` when present and falls
back to `sed` when not, since runners vary.

`verify-strict.sh` adds `--min-sequence`. Without it, resetting the repository to
any earlier signed state verifies cleanly, because that state really was
approved; a floor on the accepted approval sequence closes the replay. The floor
belongs in CI configuration for the same reason the key does.

`.github/workflows/symbol-gate.yml` and `verify-gitlab.yml` are the same check on
two CI systems, present to show there is no dependency on either.
`verify-generic.md` is the version with no CI system at all: a laptop, the
binary, and the public key.

## What a green build proves

That an authorized key signed this exact canonical surface and policy, and that
a fresh extraction of this working tree still produces them. Every declared
symbol in scope was reviewed by someone holding the key.

## What it does not prove

That the code is correct, that the implementations match the declarations, or
that the approver read carefully. It says nothing about anything outside the
policy's scope, and nothing about a language with no configured extractor —
though a source file in scope that no extractor claims fails as
`coverage_uncovered` rather than disappearing.

It also does not prove the check ran. A green build proves the surface matched;
a missing build proves nothing at all. Enforce the presence of the job through
whatever mechanism your CI system offers — required checks, protected pipelines —
and understand that this mechanism, unlike the signature, is one your CI provider
and your repository administrators control.

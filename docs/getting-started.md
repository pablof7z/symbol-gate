# Getting started

A linear walkthrough: install, initialize, configure extractors, scan, review,
sign a baseline, and verify independently. Roughly twenty minutes on a repository
you already have an indexer for.

Read [trust-model.md](trust-model.md) before you put this in front of anyone. The
guarantees are specific, and the ones people assume are not the ones it makes.

## 1. Install

```sh
cargo install --locked --path crates/symbol-gate
symbol-gate --version
```

## 2. Install a language indexer

Symbol Gate does not parse source. It consumes a language indexer's SCIP output,
which means the indexer decides what is visible for review.

**Rust:**

```sh
rustup component add rust-analyzer
rust-analyzer --version
```

**TypeScript and JavaScript:**

```sh
npm install --save-dev @sourcegraph/scip-typescript
npx @sourcegraph/scip-typescript --version
```

The preset invokes it through `npx --yes`, which runs a copy already in
`node_modules/.bin` and fetches one otherwise. Installing it as a dev dependency
avoids a network fetch on every scan and pins the version in your lockfile.

`init` observes whatever version these commands print and writes it into the policy
as `pinned_version`. An upgrade later is a policy change requiring reapproval —
deliberately, so that "the indexer now sees different things" is a decision rather
than a silent shift.

## 3. Initialize

From the repository root:

```sh
symbol-gate init
```

This creates `.symbol-gate/policy.toml` with a fresh repository identity, detected
source roots, and detected extractors. **It creates no approval.** Adopting an
existing repository is a separate, explicit baseline signature — step 8.

`init` refuses to overwrite an existing configuration and reports the existing
`repository_id` instead.

Read what it says needs confirmation. A detected language with no usable indexer,
or an ambiguous source root, is a decision it will not make for you.

## 4. Configure extractors

Open `.symbol-gate/policy.toml` and confirm the extraction scope. This file is
signed — every field in it is covered by the approval statement.

```toml
format_version = 1
repository_id = "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9"
normalization_version = 1
roots = ["crates", "web/src"]
exclude = [
    "**/.git/**",
    "**/.symbol-gate/**",
    "**/dist/**",
    "**/node_modules/**",
    "**/target/**",
    "**/vendor/**",
]
generated_code = "exclude"

[[extractors]]
id = "rust"
language = "rust"
preset = "rust-analyzer-scip"
protocol = "scip"
command = ["rust-analyzer", "scip", ".", "--output", ".symbol-gate/work/rust.scip"]
version_command = ["rust-analyzer", "--version"]
pinned_version = "rust-analyzer 1.96.0"
output_path = ".symbol-gate/work/rust.scip"
claims = ["**/*.rs"]
timeout_secs = 900
unindexed_files = "fail"

[[extractors]]
id = "typescript"
language = "typescript"
preset = "scip-typescript"
protocol = "scip"
command = [
    "npx", "--yes", "@sourcegraph/scip-typescript", "index",
    "--infer-tsconfig", "--no-progress-bar",
    "--output", ".symbol-gate/work/typescript.scip",
]
version_command = ["npx", "--yes", "@sourcegraph/scip-typescript", "--version"]
pinned_version = "scip-typescript 0.4.0"
output_path = ".symbol-gate/work/typescript.scip"
claims = ["**/*.js", "**/*.jsx", "**/*.mjs", "**/*.ts", "**/*.tsx"]
timeout_secs = 900
unindexed_files = "fail"
```

Four rules govern this file:

**`output_path` must name the file the command actually writes.** Symbol Gate
deletes that path before each run and reads it after, so a stale or committed index
can never be consumed as evidence. The presets point each extractor at its own file
under `.symbol-gate/work/`, which is scratch, excluded from scope, and never
signed — so indexing leaves no stray artifact in the repository.

**`pinned_version` must equal the first non-empty line of `version_command`'s
output, exactly.** `init` fills it in from the local toolchain. A later drift fails
with `policy_changed`, not with a warning; run the version command yourself and
paste the new line when you mean to upgrade.

**`claims` must partition the in-scope source files.** Every file under a root that
matches a source glob must be claimed by exactly one extractor. A file no extractor
claims fails as `coverage_uncovered`; a file two extractors claim fails as
`coverage_duplicate_claim`. Broad claims like `**/*.rs` are fine when one extractor
handles the whole language; scope them per root when several do.

**Anything you do not want reviewed must be excluded explicitly.** `source_globs`
is deliberately broad so that a language with no configured extractor fails loudly
rather than disappearing from scope. If your repository has a Python script
directory nobody reviews, add it to `exclude` and sign that decision. Silence is
never the default.

Full field reference:
[canonical-surface.md](canonical-surface.md#symbol-gatepolicytoml).

## 5. First scan

```sh
symbol-gate scan
```

The first run is the slow one — a cold `rust-analyzer scip` on a large workspace
takes minutes. Subsequent runs reuse the indexer's own caches.

Expect to iterate here. Coverage failures are the common outcome, and each names a
file:

- `coverage_uncovered` — add an extractor that claims it, or exclude it explicitly.
- `coverage_duplicate_claim` — narrow one extractor's `claims`.
- `coverage_unindexed` — the extractor claimed the file but never reported
  processing it. Usually the file is outside the indexer's project configuration:
  a crate missing from the workspace, a `.ts` file outside `tsconfig.json`. Fix the
  project configuration rather than loosening the policy.
- `extraction_failed` — the indexer itself failed. Its stderr is in the message.

When the scan succeeds it prints a surface digest and a coverage count. That digest
is what you are about to review.

It may also print non-fatal diagnostics. On a Rust repository most of them read
`local N … matches no declared parameter and is treated as a body-local binding` —
rust-analyzer reports closure bindings the same way it reports parameters, so the
adapter admits only names that appear in the declaration's own parameter list and
says out loud what it dropped.

Before you rely on the surface, read [what the first-party presets actually
supply](canonical-surface.md#what-the-first-party-presets-supply). One limit
matters in practice: neither preset reports generated-declaration origin, so
`generated_code = "require"` fails closed with `coverage_unsupported` against
both. Two others are narrow — rust-analyzer does not report a tuple struct's
positional fields, so `struct QueryId(pub u64)` yields the struct and nothing
under it; and a TypeScript module node has no parent, because the directory
segment between a package and its files is not itself a symbol.

## 6. Set up a signing key

Approval is a signature by a Nostr key. **Symbol Gate never reads, stores, or
transmits a secret key**, so there is no key file to point it at and no command
that takes one. Something else holds the key and signs on request.

There are two ways to arrange that, and **only one of them works in this build.**

**An external signer command — the only path available today.** Record it once; it
is stored in user-local state, never in the repository, because nothing in a
repository may choose how its own approval is signed:

```sh
symbol-gate signer set --command /usr/local/bin/approve-sign --profile release
```

`--command` consumes the rest of the line, so put it last. The command receives the
**unsigned** Nostr event as JSON on stdin with `SYMBOL_GATE_SIGNER_CONTRACT=1` in
its environment, and writes the signed event as JSON to stdout. It must not alter
`content`, `tags`, `kind`, or `created_at` — the signature binds an id computed from
all four, so re-serializing any of them invalidates it. Symbol Gate verifies the
returned event before storing it: recomputed id, kind, marker tag, and signature
against the returned key. A signer that returns something unverifiable fails with
`signer_failed`.

That contract is what a NIP-46 bunker or a CI signer holding an `nsec` plugs into,
without Symbol Gate ever handling the key itself.

**Through NIP-07 in the review web application — designed, not yet built.** The
intended primary path is a browser extension (Alby, nos2x, or another NIP-07
signer) holding the key: the review page builds the unsigned event, hands it to the
extension, and gets the signed event back, so the key never reaches the page or
Symbol Gate. That application is a separate change and is not in this build —
`symbol-gate serve` exists as a reserved entry point behind a `web` feature that is
not wired to a crate here, and fails if you run it. See
[scope.md](scope.md#no-browser-ui-in-this-change). Until it lands, the signer
command above is how approvals get signed.

Without `SYMBOL_GATE_HOME`, user-local state lives in the platform data directory
plus `symbol-gate/`: `~/.local/share/symbol-gate` on Linux,
`~/Library/Application Support/symbol-gate` on macOS, and `%APPDATA%\symbol-gate`
on Windows.

`review sign --signer-command ARGV...` overrides the recorded configuration for one
invocation.

### Where the human checkpoint actually is

Worth being precise about, because it is easy to build the wrong mental model.

Whatever holds the key shows you something before it signs — a NIP-07 extension
shows the event, a bunker shows a prompt. What is in that event is a repository id,
two 64-character hex digests, and a sequence number. Nobody can look at `a3f2c1…`
and tell whether it matches the change they just reviewed. The prompt confirms that
*something* asked for a signature; it cannot confirm *what*.

So the meaningful human checkpoint is the review itself, and the last screen that
lists the changed symbols in a form a person can actually read. The signing prompt
is the last chance to say no, not the place the decision is made. Design around
that, and do not treat a signing prompt as review — it is the single easiest thing
to get wrong when the web application arrives.

A hardware signer helps with a different problem: it makes each signature cost a
deliberate physical act, which is the one step an autonomous process cannot perform
on its own. It still cannot tell you what you are signing.

## 7. Populate the trust store

The verifier needs the **public** key — the `npub` — from somewhere the repository
cannot reach. Get it from whatever holds the secret key: a NIP-07 extension shows
its public key in its own UI, and a signer command reports the `pubkey` in every
event it returns. Put it in a file, one key per line:

```sh
printf '%s\n' npub1cqw3d2zukxu95s83pyd9wpmp9esns03z4c8hscrcx2ukgl5g9zxq82rgyk > approver.npub
symbol-gate trust add ./approver.npub
symbol-gate trust list
```

The file is one key per line, `npub1…` or 64 lowercase hex, with `#` comments and
blank lines allowed. `trust add` appends anything not already there and leaves
existing lines alone. A line it cannot parse fails the whole read — a trust store
nobody can fully parse must not be believed.

**Never put an `nsec` in that file.** Symbol Gate refuses one and tells you to
rotate the key rather than just to correct the argument, and it means it: an `nsec`
is a bearer secret in plain text, so anyone who reads it *is* you. By the time
Symbol Gate sees it, it has already been in your shell history, your editor's undo
buffer, and whatever backs up your home directory. Fixing the command does not undo
any of that. Generate a new key and replace the old one everywhere it is trusted.

For CI, put the same public key wherever that system stores configuration it
controls — a mounted secret, an image layer, a checked-out configuration repository
that is not the repository under test. Anywhere except the repository being
verified. A key a repository names has no authority, which is what stops an agent
from approving its own work by writing a public key into the tree.

## 8. Review and sign the baseline

```sh
symbol-gate review start
symbol-gate review list
```

The session contains one item per symbol in the surface — a first baseline is all
additions. Each item carries the canonical node, its actual ancestor chain as
context, and a digest.

Approve items one at a time:

```sh
symbol-gate review approve item-c6aad8058396f1f0fc145eec55cdb132
```

Approval binds to that exact item digest and nothing else. Approving a package does
not approve its modules; approving a struct does not approve its fields; approving
a method does not approve its parameters. There is no inherited approval anywhere.

Where a name is wrong, ask for a change instead of rejecting:

```sh
symbol-gate review feedback item-883d467b59fcb6e793113163c04bc7ef \
  "Say what it is, not what was done to it."
```

The message needs no quoting — the remaining words are joined with single spaces.
Feedback blocks signing until it is resolved, and the agent working the repository
can read it; see [agents.md](agents.md).

A new or changed context-bearing symbol — package, module, type, trait, interface —
with no source-owned summary is **not approvable**. Its completeness reads
`missing_summary` and approval fails with `summary_missing`. Write a doc comment in
the source, rescan, and the item becomes approvable. The one exception is the
initial baseline, which may grandfather omissions that already existed; changes to
those symbols afterwards are subject to the normal requirement.

When every item is approved and nothing carries unresolved feedback:

```sh
symbol-gate review sign --baseline
```

`--baseline` is required for a repository's **first** signature — without it,
signing fails with `no_baseline` — and refused with `invalid_argument` once one
exists. Adopting an existing surface is never implicit in either direction. Every
signature after this is a plain `symbol-gate review sign`.

This rescans, refuses to sign if the item set moved underneath you, and otherwise
signs. Approve the signature when your signer asks. Three files appear together:

```
.symbol-gate/approved/surface.json
.symbol-gate/approved/statement.json
.symbol-gate/approved/statement.event.json
```

Commit them. They are the evidence, and they are meant to be public. The event is
never published anywhere — Symbol Gate has no network code at all. It is a signing
envelope that happens to be a well-formed Nostr event, so a standard signer can
produce it.

## 9. Verify

```sh
symbol-gate verify --trusted-key ./approver.npub
```

**A trust source must be named on every run.** `--trusted-key <path>` names a file;
`--trusted-store` says you mean the user-local store from step 7. There is no
fallback, because that store is shared by every repository on this machine and an
extractor is a repository-configured command that runs unsandboxed as you.

A trust source that resolves inside the repository under review is refused
outright, whichever flag named it.

Verification reruns the extractors, rebuilds the surface from scratch, and compares
it byte-for-byte with the signed one. It never trusts a cached surface and never
accepts a key the repository names. It needs no network access and no GitHub API.

Prove it to yourself:

```sh
git clone <repo> /tmp/check && cd /tmp/check
symbol-gate verify --trusted-key ./approver.npub
echo "exit $?"
```

Same result, different machine, no CI involved. That is the property that makes CI
an enforcement point rather than a trust root.

## 10. The ongoing loop

Someone changes the code. Then:

```sh
symbol-gate status          # what moved (compares stored evidence; does not check a signature)
symbol-gate review start    # one item per changed symbol
symbol-gate review list
symbol-gate review approve <item-id>   # …for each
symbol-gate review sign
```

Every command takes `--json` for one machine-readable value on stdout, and
`-C <path>` to run as if from another directory.

Approved something by mistake? `symbol-gate review unapprove <item-id>` returns
that one item to pending. It is not a general undo — it touches exactly the item
named.

## Labels

A label is a short signed annotation on one exact symbol, for cross-cutting
vocabulary a reviewer wants to filter or track:

```sh
symbol-gate label set 'rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl' public-api wire-format
symbol-gate label list
symbol-gate label clear 'rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl'
```

Two things happen at once, and the output says both. The policy digest moves, so
`verify` answers `policy_changed` until you sign; and the labelled symbol reopens
for review, because a label is part of that symbol's canonical content. One
signature covers both.

A label never creates a parent, a grouping, or a node. Labelling three packages
`groups` gives you a filter, not a layer.

## Notes across a rename

A rename is a removal plus an addition, and Symbol Gate never guesses that the two
are the same declaration. To carry a symbol's note across, say so:

```sh
symbol-gate notes migrate 'rust::…/struct:RelayUrl' 'rust::…/struct:RelayAddress'
```

The original stays on disk as history, and an existing destination note is refused
rather than overwritten. Running this records your assertion that the two symbols
are connected; it changes no decision and approves nothing.

Implementation-body edits, reformatting, and rebases produce an empty diff and need
no signature at all. Names, hierarchy, kinds, visibility, summaries, labels,
parameter order, and declared types produce exactly one item each.

Decisions survive a rescan only where the item digest is unchanged. Edit the symbol
again after approving it and it returns to pending — the thing you approved is no
longer the thing that is there.

## Wiring CI

**CI is an enforcement location, not the trust root.** The workflow below decides
where verification runs, nothing more. An agent that deletes it stops it from
running; it does not gain the ability to produce valid approval evidence, and the
repository stays verifiable by anyone holding the public key.

Read the failure modes accordingly. A missing workflow is a process problem you can
see in configuration history. A forged approval is not possible.

### GitHub Actions

```yaml
name: symbol-gate
on: [push, pull_request]

jobs:
  verify:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - name: Install the pinned indexer
        run: rustup component add rust-analyzer

      - name: Install symbol-gate
        run: cargo install --locked --git https://github.com/<owner>/symbol-gate --tag v0.1.0 symbol-gate

      # The trusted key comes from CI configuration, never from the repository.
      # A key the repository names has no authority, so writing one into the tree
      # cannot influence this step.
      - name: Materialize the trusted key
        env:
          SYMBOL_GATE_TRUSTED_KEY: ${{ secrets.SYMBOL_GATE_TRUSTED_KEY }}
        run: |
          mkdir -p "$RUNNER_TEMP/symbol-gate"
          printf '%s\n' "$SYMBOL_GATE_TRUSTED_KEY" > "$RUNNER_TEMP/symbol-gate/trusted_keys"

      - name: Verify the declared surface
        run: symbol-gate verify --trusted-key "$RUNNER_TEMP/symbol-gate/trusted_keys" --json
```

Storing the public key as a secret is not about confidentiality — it is public.
It is about provenance: a secret is configuration the repository cannot edit, which
is exactly the property required.

Exit codes are the CI contract: `0` passes, `2` means the surface and the approval
disagree and someone must review, `3` means the toolchain could not see the
repository, `4` means the evidence is not acceptable, `5` means the setup is wrong.
Full table in [cli.md](cli.md#exit-codes).

### Plain shell

Nothing above is GitHub-specific. The same check runs anywhere:

```sh
#!/bin/sh
# Verify a checkout against a trusted key. No network, no hosted service.
set -u

REPO="${1:?usage: verify.sh <repo-path> <trusted-key-path>}"
KEY="${2:?usage: verify.sh <repo-path> <trusted-key-path>}"

cd "$REPO" || exit 1

status=0
symbol-gate verify --trusted-key "$KEY" --json > result.json || status=$?

if [ "$status" -eq 0 ]; then
    echo "approved surface verified"
    exit 0
fi

code=$(jq -r '.error.code' result.json)

case "$status" in
    2) echo "unapproved change ($code): a reviewer must sign this" ;;
    3) echo "extraction or coverage failure ($code): the indexer could not see the repository" ;;
    4) echo "approval evidence rejected ($code)" ;;
    5) echo "configuration failure ($code)" ;;
    *) echo "verification failed ($code)" ;;
esac
exit "$status"
```

`jq` is a convenience for the message; the exit code alone is enough to gate on.

Run it from a cron job, a pre-receive hook, a release pipeline, or a laptop with the
network unplugged. The result is identical because the inputs are: the source, the
policy, the evidence, and a public key.

### Guarding against rollback

By default, `verify` accepts any surface a trusted key validly signed for this
repository — including an older one, because it really was approved. To refuse a
rewind, pass the minimum acceptable statement sequence, held outside the
repository:

```sh
symbol-gate verify --trusted-key "$KEY" --min-sequence "$EXPECTED_SEQUENCE"
```

`--expect-surface <digest>` is the stricter form: accept exactly one known surface
digest and nothing else.

A rollback then fails with `approval_stale`. Keep `EXPECTED_SEQUENCE` in CI
configuration or a deployment record. A number read from the repository is a number
an agent can lower.

## Troubleshooting

**`not_initialized`** — no `.symbol-gate/policy.toml` here or in any parent. Run
`init` from the repository root.

**`policy_changed` after an indexer upgrade** — expected. Update `pinned_version`
to the new version line and re-sign; the reapproval is the point.

**`coverage_unindexed` for a file that clearly exists** — the indexer's project
configuration does not include it. Add the crate to the workspace, or the file to
`tsconfig.json`. Loosening `unindexed_files` to `allow_unreported` hides the problem
and should be reserved for an indexer known to omit symbol-free documents.

**`summary_missing`** — a new or changed context-bearing symbol has no doc comment.
Write one in the source and rescan. This cannot be waived outside an initial
baseline.

**`signer_untrusted`** — the signature is valid but the key is not in the trusted
set. Check which key signed and which key the verifier loaded; `verify` reports
both the fingerprint and where the trusted key came from, as `<path>:<line>`.

**`trusted_key_missing` when a key clearly exists** — either no trust source was
named (pass `--trusted-key` or `--trusted-store`), or the one you named resolves
inside the repository being verified, which carries no authority.

**`policy_changed` when signing** — you edited the extraction policy and no review
item covers it, because the diff compares surfaces. Re-run with
`symbol-gate review sign --policy-change` once you have looked at what changed.

**`approval_evidence_invalid` with "incomplete"** — one of the three files under
`approved/` is missing. A partial set is never treated as "no baseline", because
deleting one file would otherwise downgrade an approved repository to an unapproved
one.

**`session_stale` or `note_stale`** — something else changed the session or the
note between your read and your write. Re-read it and retry. Both are concurrency
guards, not failures of the review itself.

**An empty diff after a large refactor** — correct, if you only moved
implementation code. The surface holds declarations, not bodies.

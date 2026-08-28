# Getting started

A linear walkthrough: install, initialize, configure extractors, scan, review,
sign, and verify independently. Roughly twenty minutes on a repository you
already have an indexer for.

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
source roots, and detected extractors. **It creates no approval.** Every
declaration in an existing repository starts unsigned — step 8.

`init` refuses to overwrite an existing configuration and reports the existing
`repository_id` instead.

Read what it says needs confirmation. A detected language with no usable indexer,
or an ambiguous source root, is a decision it will not make for you.

## 4. Configure extractors

Open `.symbol-gate/policy.toml` and confirm the extraction scope. This file is
signed — every field in it is covered by an event of its own, separate from every
declaration's.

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

There are two ways to arrange that. Use the first unless you are automating.

**Through NIP-07 in the review application — the primary path.** A browser
extension (Alby, nos2x, or another NIP-07 signer) holds the key. `symbol-gate serve`
opens a page that shows each declaration, hands the unsigned event to the extension
when you sign, and stores what comes back. The key never reaches the page or Symbol
Gate. Nothing to configure: if the extension is installed, the page finds it.

**An external signer command — the headless path.** For CI, or for a NIP-46 bunker.
Record it once; it is stored in user-local state, never in the repository, because
nothing in a repository may choose how its own approval is signed:

```sh
symbol-gate signer set --command /usr/local/bin/approve-sign
```

`--command` consumes the rest of the line, so put it last. The command receives the
**unsigned** Nostr event as JSON on stdin with `SYMBOL_GATE_SIGNER_CONTRACT=1` in
its environment, and writes the signed event as JSON to stdout. It must not alter
`content`, `tags`, `kind`, or `created_at` — the signature binds an id computed from
all four, so re-serializing any of them invalidates it. Symbol Gate verifies the
returned event before storing it: recomputed id, kind, and signature against the
returned key. A signer that returns something unverifiable fails with
`signer_failed`.

Without `SYMBOL_GATE_HOME`, user-local state lives in the platform data directory
plus `symbol-gate/`: `~/.local/share/symbol-gate` on Linux,
`~/Library/Application Support/symbol-gate` on macOS, and `%APPDATA%\symbol-gate`
on Windows.

`review sign --signer-command ARGV...` overrides the recorded configuration for one
invocation.

### What you are signing when the prompt appears

Worth being precise about, because the answer used to be "nobody can tell" and is
now the opposite.

The event's `content` is the declaration itself, as text:

```
pub enum Scope {
    Author { pubkey: String, relay: RelayUrl },
    Everything,
    Relays(Vec<RelayUrl>),
}
```

Its only tag names the symbol: `["symbol", "nmp_query::query::filters::Scope"]`.
There is no digest in it, and nothing to cross-reference. Whatever holds the key
shows you the event before it signs, and what it shows you is the declaration you
just read — so the signing prompt is a real second look rather than a hex string
you have to take on faith.

Two things still follow from that, and they cut in opposite directions.

**The prompt is a genuine checkpoint.** A signer that displays event content is
displaying the reviewed text, so an event you did not expect is one you can
actually recognize as wrong.

**It is a signature over the declaration, not over your understanding of it.** The
signature proves a trusted key signed exactly that text. It does not prove anyone
read it carefully, and Symbol Gate says so in its own output rather than letting
the cryptography imply otherwise.

A hardware signer helps with a third problem: it makes each signature cost a
deliberate physical act, which is the one step an autonomous process cannot perform
on its own.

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

## 8. Review and sign

See what has no signature yet, and read the exact text a signature would cover:

```sh
symbol-gate review list
```

**In the browser — the normal path:**

```sh
symbol-gate serve
```

This opens a page listing the surface. Selecting a symbol shows its declaration;
signing hands that declaration to your NIP-07 extension and stores the event that
comes back. Sign as many as you like in a sitting, and stop whenever — there is no
session to finish and nothing to submit at the end. A symbol you did not get to is
simply one with no signature yet.

**Headless:**

```sh
symbol-gate review sign
```

This rescans first, then signs every declaration not already covered, using the
signer command from step 6. Running it twice is not running it twice.

There is no baseline flag and no separate adoption step. A first run signs
everything because nothing is signed yet; a later run signs whatever changed. The
two are the same operation.

**What is signed is the declaration.** One event per symbol, whose `content` is the
declaration text and whose only tag is the symbol's path. The extraction policy is
signed too, as its own event — it decides which symbols are reviewable at all, so
leaving it unsigned would let an edit quietly remove symbols from review while CI
still passed. Keeping it in a separate event is what stops a policy change from
invalidating a declaration nobody touched.

Approval is per symbol and nothing inherits it. Signing a package does not sign its
modules; signing a struct does not sign its fields. A field, a parameter and a
variant have no signature of their own at all — they are part of the declaration
that contains them, so changing a field reopens its struct and reopens nothing else.

The events land under `.symbol-gate/approved/`:

```
.symbol-gate/approved/index.json                     symbol path -> event files
.symbol-gate/approved/events/brave-indigo-ladder.json
.symbol-gate/approved/events/steady-olive-kettle.json
…
```

Commit them. They are the evidence, and they are meant to be public. The store is
append-only and the file names carry no structure — nothing is derived from the
symbol, so a rename never has to move a file. Events are never published anywhere;
Symbol Gate has no network code at all. Each is a signing envelope that happens to
be a well-formed Nostr event, so a standard signer can produce it.

A symbol with no doc comment is marked undocumented in the review application, and
you can sign it anyway. Documentation is not signed and never blocks a signature —
which is the same fact from the other side: an agent writing a doc comment can
never invalidate one.

### Answering a reviewer's question

A reviewer who cannot tell what a declaration is for asks in the application
instead of guessing. The agent working the repository reads the question with:

```sh
symbol-gate feedback
```

It prints what was asked and the note file to write the answer into, and prints
nothing when nothing was asked. Asking changes no signature and blocks nothing;
see [agents.md](agents.md).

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
symbol-gate status          # what is covered (compares stored events; checks no signature)
symbol-gate review list     # the declarations with no signature, and their text
symbol-gate serve           # …or sign them in the browser
```

Every command takes `--json` for one machine-readable value on stdout, and
`-C <path>` to run as if from another directory.

There is nothing to undo. Approval is derived per symbol on every run, never
recorded, so there is no decision sitting somewhere to reverse. A signature you
regret is answered by changing the declaration, not by retracting anything.

Implementation-body edits, reformatting, and rebases change no declaration and need
no signature at all. Names, hierarchy, kinds, visibility, parameter order, and
declared types each reopen exactly the symbol whose text they changed.

**Reverting a declaration restores its earlier signature.** Change a struct, sign
the new form, change it back, and the original signature covers it again — it
always did, because a signature covers a text rather than a point in time. This is
deliberate, and `reverting_a_declaration_restores_its_earlier_approval` in
`crates/symbol-gate-core/tests/approval_lifecycle.rs` pins it so it cannot change
by accident. It also means Symbol Gate offers no defence against a rollback to an
older approved surface; see [OPEN-QUESTIONS.md](OPEN-QUESTIONS.md).

## Labels

A label is a short annotation on one exact symbol, for cross-cutting vocabulary a
reviewer wants to filter or track. There is no `label` command — labels live in the
signed policy, and you add them by editing it. `init` writes `labels = []`, so fill
that key in rather than adding a `[[labels]]` table, which TOML rejects as a
duplicate:

```toml
labels = [
    { symbol_key = "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl", values = ["public-api", "wire-format"] },
]
```

`symbol_key` is the full canonical key, not the readable symbol path that events
and `status` use. No CLI command prints it today; read it from the review
application's session, where each node carries `key` beside `symbol`, or build it
from the grammar in
[canonical-surface.md](canonical-surface.md#the-canonical-key-grammar). A key that
matches no symbol is not an error — the label simply attaches to nothing.

Editing the policy moves its digest, so `verify` answers `policy_changed` until the
policy is signed again. Signing it reopens no declaration: adding a label to a
signed repository re-signs the policy and reports `signed 0 declarations`, because
a label is policy, not declaration.

A label never creates a parent, a grouping, or a node. Labelling three packages
`groups` gives you a filter, not a layer.

## Notes across a rename

A rename is a removal plus an addition, and Symbol Gate never guesses that the two
are the same declaration. A note written against the old symbol stays under
`.symbol-gate/notes/`, and the new symbol starts with none.

There is no migrate command. If the answer still applies, copy the file's contents
into the note the reviewer's next question opens against the new symbol. Nothing
about a note affects a signature in either direction.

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

### Rollback is not defended against

`verify` accepts any declaration a trusted key signed, including one signed long
ago. Revert a declaration to an earlier approved form and its original signature
covers it again, so CI passes.

**There is no flag for this and no plan for one.** Approval is per symbol and
derived from the text, with no sequence number, no statement chain, and no notion
of a newest approved state to compare against — the model has nowhere to put a
"this is older than what you had" check. Adding one would mean reintroducing the
ordering the per-symbol model deleted on purpose.

What this does and does not expose: a rollback restores a declaration a trusted
reviewer really did approve, so it cannot introduce an unreviewed API. It can
restore an API that was deliberately changed — a widened permission, a removed
deprecation. If that matters for your repository, detect it where rollbacks are
visible as rollbacks, in the version-control history, rather than expecting
`verify` to notice.

The behaviour is pinned by `reverting_a_declaration_restores_its_earlier_approval`
so it cannot drift silently, and recorded as a closed question in
[OPEN-QUESTIONS.md](OPEN-QUESTIONS.md).

## Troubleshooting

**`not_initialized`** — no `.symbol-gate/policy.toml` here or in any parent. Run
`init` from the repository root.

**`policy_changed` after an indexer upgrade** — expected. Update `pinned_version`
to the new version line and re-sign; the reapproval is the point.

**`coverage_unindexed` for a file that clearly exists** — the indexer's project
configuration does not include it. Add the crate to the workspace, or the file to
`tsconfig.json`. Loosening `unindexed_files` to `allow_unreported` hides the problem
and should be reserved for an indexer known to omit symbol-free documents.

**`surface_mismatch`** — the ordinary outcome when someone changed a declaration.
The message names each symbol and says which of the two cases it is: `never signed`
for a declaration that is new, or `the declaration changed since it was signed` for
one that moved. Review those symbols and sign them. This is exit code 2, and it is
what CI is for.

**`signer_untrusted`** — the signature is valid but the key is not in the trusted
set. Check which key signed and which key the verifier loaded; `verify` reports
both the fingerprint and where the trusted key came from, as `<path>:<line>`.

**`trusted_key_missing` when a key clearly exists** — either no trust source was
named (pass `--trusted-key` or `--trusted-store`), or the one you named resolves
inside the repository being verified, which carries no authority.

**`policy_changed`** — the extraction policy is not covered by any stored event.
Every `review sign` signs the policy alongside the declarations, so this normally
means you edited the policy and have not signed since. Look at what changed, then
sign. There is no separate flag for it.

**A symbol you did not touch is listed as unsigned** — check the end of the
message for `stored event file(s) could not be read`. A damaged file under
`approved/events/` is reported rather than skipped, and one unreadable event does
not make the other symbols unverifiable.

**An empty result after a large refactor** — correct, if you only moved
implementation code. The surface holds declarations, not bodies.

**Nothing reopened after rewriting the documentation** — also correct, and
deliberate. Documentation is never signed, so no amount of it changes a signature.

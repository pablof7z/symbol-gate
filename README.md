# Symbol Gate

Architectural drift shows up in a codebase's declared vocabulary long before it
shows up in a failing test. The code compiles, the tests pass, and meanwhile the
implementation has been quietly inventing names for concepts, distinctions, and
abstractions nobody deliberately accepted.

Reading every diff is an expensive way to catch that. The declared symbol
hierarchy — packages, modules, types, traits, functions, methods, fields,
variants, and parameters — is a much smaller projection of the design, and a
suspicious name in it is usually enough to find where the implementation started
inventing architecture.

Symbol Gate extracts that vocabulary into a deterministic canonical surface and
asks one question per symbol: **is there a signature by a trusted key over exactly
this declaration as it now stands?** Approval is derived from that
question on every run, never recorded, so a declaration nobody touched keeps its
approval indefinitely and a declaration that changed by one character loses its
own and nothing else's.

It exists because repository approvals stopped being sufficient. A coding agent may
hold the human's GitHub account, may edit CI, and may write any file in the tree.
Approval has to be attributable to possession of a private key that agents cannot
use.

## Sixty seconds

```sh
git clone https://github.com/pablof7z/symbol-gate.git
cd symbol-gate
tools/bazelw build --compilation_mode=opt //crates/symbol-gate:symbol-gate
install -m 755 bazel-bin/crates/symbol-gate/symbol-gate "$HOME/.local/bin/symbol-gate"
rustup component add rust-analyzer

cd your-repo
symbol-gate init                       # identity + policy scaffold; no approval
symbol-gate scan                       # run the indexer, build the surface

symbol-gate review list                # every unsigned declaration, and its text
symbol-gate serve                      # review and sign them in a browser
```

Approval is a Nostr signature, and **Symbol Gate never reads, stores, or transmits
a secret key** — there is no key file to point it at. In the review application a
NIP-07 browser extension holds the key and signs; what it signs is the declaration
text itself, so the signing prompt shows you what you read rather than a digest.
Headless, `symbol-gate signer set --command …` records an external signer — a
NIP-46 bunker, or a CI signer holding an `nsec` — and `symbol-gate review sign`
signs from the terminal. There is no baseline step: the first run signs everything
because nothing is signed yet.

List the reviewer's public key in the repository, then verify:

```sh
printf '%s\n' npub1… > .symbol-gate/trusted_keys   # the key the app reported
symbol-gate verify
```

Commit `.symbol-gate/`. From then on, `verify` in CI — or on any machine with a
clone and no network — accepts the repository only when every declaration in it
carries a signature, by a key that file lists, over its current text. There is
nothing to supply: the keys came with the checkout.

Adding an enum variant reopens the enum, because the variant is written inside the
enum's declaration and is not separately signable. Rewriting an approved function's
body reopens nothing at all: the surface holds declarations, not bodies. Neither
does writing documentation — **what is signed is the declaration, never the
prose** — which is what lets an agent answer a reviewer's question without undoing
the approval the answer was meant to earn.

## The trust model, in three sentences

A valid signature proves a private key signed one exact declaration — key
possession, not that any particular human read anything, and not the identity of
any GitHub account. The keys whose signatures count are the ones listed in
`.symbol-gate/trusted_keys`, committed with the code, so anyone who can write to
the repository can add one. CI is where verification runs, not what makes it true:
an agent that deletes a workflow stops that workflow, and the repository stays
verifiable by anyone with a clone.

The honest limits — Symbol Gate cannot prove an indexer emitted every declaration,
cannot prove review attention, accepts a revert to any previously signed
declaration with no defence offered, and does not bind an approval to the
repository it was made in — are in [docs/trust-model.md](docs/trust-model.md). Read
them before you rely on this.

## Documentation

- [docs/trust-model.md](docs/trust-model.md) — what a signature proves, where the
  trusted keys come from, what repository identity is for, why CI is an
  enforcement location, and the limitations.
- [docs/getting-started.md](docs/getting-started.md) — the full walkthrough:
  extractor configuration, scanning, review, signing, CI wiring.
- [docs/canonical-surface.md](docs/canonical-surface.md) — the canonical node
  schema field by field, the key grammar, the canonicalization rules, the diff
  semantics, and a worked example of every document.
- [docs/cli.md](docs/cli.md) — every command, flag, JSON result, error code, and
  exit code.
- [docs/agents.md](docs/agents.md) — written for coding agents: answer a reviewer's
  question, know what reopens a declaration, confirm a change landed.
- [docs/scope.md](docs/scope.md) — what V1 deliberately does not do.
- [docs/OPEN-QUESTIONS.md](docs/OPEN-QUESTIONS.md) — what has been verified by
  running it, and what is still undecided.

## Layout

```
crates/symbol-gate-core/   the library: policy, extraction, canonicalization,
                           declaration rendering, notes, signing, verification
crates/symbol-gate-web/    the review server the CLI's `serve` command runs
crates/symbol-gate/        the CLI
frontend/                  the review application, served by symbol-gate-web
fixtures/                  Rust and TypeScript conformance fixtures
docs/                      this documentation
```

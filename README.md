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

Symbol Gate extracts that vocabulary into a deterministic canonical surface, diffs
it against the last approved one, makes **one review item per changed symbol**, and
accepts the result only when an externally trusted public key verifies a signature
over the exact surface and extraction policy.

It exists because repository approvals stopped being sufficient. A coding agent may
hold the human's GitHub account, may edit CI, and may write any file in the tree.
Approval has to be attributable to possession of a private key that agents cannot
use.

## Sixty seconds

```sh
cargo install --locked --path crates/symbol-gate
rustup component add rust-analyzer

cd your-repo
symbol-gate init                       # identity + policy scaffold; no approval
symbol-gate scan                       # run the indexer, build the surface

symbol-gate review start               # one item per changed symbol
symbol-gate review list
symbol-gate review approve <item-id>   # …once per item
symbol-gate review                     # open the review application in a browser
```

Approval is a Nostr signature, and **Symbol Gate never reads, stores, or transmits
a secret key** — there is no key file to point it at. In the review application a
NIP-07 browser extension holds the key and signs; the first signature adopts the
repository's baseline, which the application asks you to confirm, and it reports
the `npub` that signed. Headless, `symbol-gate signer set --command …` records an
external signer — a NIP-46 bunker, or a CI signer holding an `nsec` — and
`symbol-gate review sign --baseline` signs from the terminal.

Give the verifier that public key from somewhere the repository cannot reach:

```sh
printf '%s\n' npub1… > approver.npub   # the key the review application reported
symbol-gate verify --trusted-key ./approver.npub
```

Commit `.symbol-gate/`. From then on, `verify` in CI — or on any machine with the
public key and no network — accepts the repository only when the current source
rebuilds to the exact surface someone signed.

Adding an enum variant is one review item: the variant. The enum is context, not a
second thing to approve. Rewriting an approved function's body is no review item at
all, because the surface holds declarations, not bodies.

## The trust model, in three sentences

A valid signature proves the authorized private key signed one exact canonical
surface and policy — key possession, not that any particular human read anything,
and not the identity of any GitHub account. The trusted public key must come from
outside repository authority, because a repository that could name its own trust
root could approve itself. CI is where verification runs, not what makes it true:
an agent that deletes a workflow stops that workflow, and still cannot manufacture
valid approval evidence.

The honest limits — Symbol Gate cannot prove an indexer emitted every declaration,
cannot prove review attention, and by default accepts a revert to any previously
signed surface — are in [docs/trust-model.md](docs/trust-model.md). Read them
before you rely on this.

## Documentation

- [docs/trust-model.md](docs/trust-model.md) — what a signature proves, what
  repository identity is for, why CI is an enforcement location, and the
  limitations.
- [docs/getting-started.md](docs/getting-started.md) — the full walkthrough:
  extractor configuration, baseline, review, signing, CI wiring.
- [docs/canonical-surface.md](docs/canonical-surface.md) — the canonical node
  schema field by field, the key grammar, the canonicalization rules, the diff
  semantics, and a worked example of every document.
- [docs/cli.md](docs/cli.md) — every command, flag, JSON result, error code, and
  exit code.
- [docs/agents.md](docs/agents.md) — written for coding agents: read feedback, edit
  symbol notes, confirm a change landed.
- [docs/scope.md](docs/scope.md) — what V1 deliberately does not do.
- [docs/OPEN-QUESTIONS.md](docs/OPEN-QUESTIONS.md) — what has been verified by
  running it, and what is still undecided.

## Layout

```
crates/symbol-gate-core/   the library: policy, extraction, canonicalization,
                           diff, review, notes, signing, verification
crates/symbol-gate/        the CLI
fixtures/                  Rust and TypeScript conformance fixtures
docs/                      this documentation
```

The browser review application is a separate product specification. This repository
is the engine and the stable JSON contracts it will consume.

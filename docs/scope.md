# V1 scope

What Symbol Gate does: extracts a repository's declared vocabulary into a
deterministic canonical surface, makes one review item per changed symbol, and
accepts the result only when an externally trusted public key verifies a detached
signature over that exact surface and policy.

Everything below is deliberately outside V1. Each is a decision, not an oversight,
and each has a reason worth stating — a tool whose boundaries are vague gets used
for things it cannot do.

## No browser UI in this change

This change is a library and a CLI. It ships no web application, no server, no
desktop client, and no daemon. A default build of `symbol-gate` contains no HTTP
code at all.

The approval web application is a separate product specification. What this change
provides is the engine and the stable JSON contracts that application will consume:
canonical surface, policy, statement, review session, feedback export, and note
format, all documented in [canonical-surface.md](canonical-surface.md), plus the
`Workspace` façade the application can link against.

The CLI does reserve the entry points — `symbol-gate serve`, and `symbol-gate
review` with no subcommand — behind an optional `web` feature. That feature is not
wired to a crate here, so in a default build both commands fail and say to rebuild
with the feature or drive the review from the command line. The reservation is
deliberate: the command a user will eventually type should not change when the
application arrives.

Browser-specific behavior stays out of the core, so the same library serves a web
client, a terminal, and a CI job without any of them being privileged.

## No local variables or closure-local bindings

The default policy excludes `local`. A variable inside a function body, a closure
parameter, or a block-scoped binding is not review work.

Local names are implementation detail. Including them would multiply review volume
by an order of magnitude while adding nothing about architecture, and a gate whose
volume is unbearable is a gate that gets bypassed.

The `SymbolKind::Local` variant exists so a future policy can opt in explicitly.
Nothing about that is retrofitted; it is a policy edit, and a policy edit requires
reapproval.

## No arbitrary string literals, database names, routes, or config keys

Symbol Gate reviews declarations reported by a language indexer. It does not scan
for strings.

Table names, HTTP routes, environment variable names, feature flag keys, and
message topics are vocabulary too, and drift in them matters. They are also
unbounded, unstructured, and language-model-free: no indexer reports them as
declarations, so extracting them would mean pattern-matching source text, which is
neither deterministic nor complete. Symbol Gate would then be making claims about
completeness it cannot support.

Where such a name is declared as a constant, it is already in the surface as a
`constant` or `static` with its declared value in `shape.default_value`. That is
the supported path: name the string, and it becomes reviewable.

## No AI judgment of whether a name is good

Symbol Gate is a review gate, not a code-quality analyzer. It never decides whether
a name is good, whether an abstraction is warranted, or whether a design is sound.
It shows a human what changed and records what they decided.

Summaries are source-owned: the first non-empty prose paragraph of attached
documentation, or a package manifest description. **No AI-generated explanation is
part of extraction or approval**, and none ever will be within this schema version —
a generated summary would put a model's words inside signed evidence, and a
reviewer would be approving text nobody wrote.

Item ordering is mechanical: canonical key order. No ranking model chooses what you
see first, and nothing is hidden as low-priority. The session contains every diff
item, or it is not a session.

## No implementation-body approval

The surface holds declarations. A function's body is not in it, is not hashed, and
is not signed.

This is what makes approval durable: rewriting an approved function's body,
reformatting a file, or rebasing a branch leaves the surface identical and the
approval valid. A gate that fired on every implementation edit would be a gate
someone disables in week two.

The trade is explicit. Symbol Gate does not tell you a function still does what its
name says. It tells you the name, its parents, its parameters, its types, and its
documented summary have not changed without someone signing for it. Body review is
what code review is for, and the two compose.

## No dependency-graph or formal-architecture approval

There is no layering model, no allowed-dependency matrix, no module boundary
enforcement, and no architecture description language.

The canonical model carries type references so a client can navigate from a
parameter or field type to that type's node, including across packages. Those
references are navigation, not hierarchy and not policy: Symbol Gate records that
`RelayUrl` is named here, and takes no position on whether it should be. They are
also attributed positionally rather than read from a compiler, so a missing
reference is not evidence that a type is unused — see
[canonical-surface.md](canonical-surface.md#what-the-first-party-presets-supply).
Nothing derives a layer, a boundary, or a rule from them.

Labels are the nearest thing, and they are deliberately weak. A label attaches to
an exact symbol key, is signed, reopens review when it changes, and can be queried
across the tree with `symbol-gate label list`. It never creates a parent, a group
node, or a synthetic container — labelling three packages `groups` does not create
a `groups` layer, and Symbol Gate will not pretend it did.

## No semantic rename detection

A key is derived from language, real parent, kind, name, and disambiguator. Change
any of those and the key changes, which the diff reports as one removal plus one
addition.

Symbol Gate will not guess that a removal and an addition are the same declaration.
A heuristic that guesses right most of the time is worse than no heuristic here: it
would silently carry approval across a rename that was actually a replacement,
which is the exact failure the tool exists to prevent.

The reviewer sees both items and decides. `symbol-gate notes migrate <from> <to>`
carries a symbol's Markdown note across explicitly: it refuses to overwrite an
existing note, and the old one stays on disk as history. Running it records the
reviewer's assertion that two symbols are connected. It is not Symbol Gate claiming
they are the same declaration.

## No hosted service or daemon

No backend, no account system, no database, no background process, and no required
network access. `verify` works on a laptop with the network unplugged.

Everything Symbol Gate needs is the working tree, the policy, the evidence in
`.symbol-gate/approved/`, and a public key from outside the repository. That is the
whole input set, and it is why the same check produces the same result in CI, on a
reviewer's machine, and in an audit three years from now.

## No GitHub identity dependency

Symbol Gate never calls the GitHub API, never reads a GitHub identity, and never
treats repository write access, a commit author, a PR approval, or a CODEOWNERS
entry as evidence of anything.

The premise is that a coding agent may act through the human's GitHub account. Any
gate resting on that account is a gate the agent already holds the key to.

What replaces it is a private key the agent cannot use and a public key the
repository cannot name. `verify` reports the signing key's fingerprint, and does
**not** claim that a particular account or named human performed the review. See
[trust-model.md](trust-model.md).

CI is where verification runs, not what makes it true. Deleting a workflow stops
that workflow; it does not manufacture approval.

## What V1 does ship

For contrast, and because the boundary is easier to see from both sides:

- Packages, modules, namespaces, named types, traits and interfaces, functions,
  methods, constructors, fields, properties, constants, statics, enum variants,
  macros, **named callable parameters**, and named generic and lifetime parameters
  — each as its own review item, in its real source hierarchy.
- Source-owned one-line summaries, required for new or changed context-bearing
  symbols.
- Type references linking declaration types to symbol nodes across packages, with
  external and unresolved occurrences kept visible rather than discarded.
- Deterministic canonicalization: identical source and policy produce byte-identical
  surfaces on any machine.
- Exact per-item digests, so approval binds to one item's exact content and nothing
  inherits it.
- Approval signed as a Nostr event (BIP-340 Schnorr, kind `29999`, tagged
  `["symbol-gate", "v1"]`) — through NIP-07 in the review web application, or
  through a generic external-signer command for headless use. Symbol Gate never
  reads, stores, or transmits a secret key.
- Independent verification against an externally supplied `npub`, with no network
  access: the workspace has no networking dependency and the event is never
  published.
- Stable JSON for every command, for coding agents and for the web application to
  come.
- First-party presets for Rust (`rust-analyzer scip`) and TypeScript/JavaScript
  (`scip-typescript`), with conformance fixtures.

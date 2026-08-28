# Trust model

Symbol Gate assumes a coding agent controls the entire repository: every commit,
every file under `.symbol-gate/`, the CI configuration, and the human's GitHub
account. It does not control the secret signing key or the path the verifier reads
its trusted key from. Everything below follows from that one asymmetry.

Three things get conflated in review tooling. Keeping them apart is the whole
design.

## Private-key proof

A valid signature proves that the authorized secret key signed one exact
declaration — as a Nostr event of kind `29999` whose `content` is the declaration
text and whose only tag names the symbol. One event per symbol, plus one for the
extraction policy.

That is a statement about key possession. It is not a statement about a person.

It does **not** prove that a particular human read the diff, understood it, or
thought about it for more than a second. It does **not** identify a GitHub account,
a commit author, an email address, or a name. `verify` reports the signer's `npub`
and where the trusted key was read from, and says nothing else about who signed.

An `npub` makes this hard to keep straight. It is a
Nostr identity: it may have a profile, a display name, and a history of notes, and
people will recognize it and say "Alice signed this." What the signature establishes
is narrower than that sentence. It establishes that whatever holds that secret key
produced this signature — a browser extension on an unlocked laptop, a CI runner
holding an `nsec`, a bunker someone else can reach. The key is an identifier for a
key. Read "signed by npub1abc…" as naming that key and nothing more, and resist
the extra sentence the `npub` invites you to write.

Nothing in a stored event names a person, and verification consults no identity
field. The trusted key set is the only thing that decides whether a signature
counts.

What the proof buys is narrow and worth having: a declaration cannot enter an
approved state unless something holding the secret key signed that exact text. An
agent that edits an event's `content` breaks its recomputed id. An agent that signs
with its own key produces evidence from an untrusted signer. An agent that deletes
events makes symbols unapproved rather than approved. None of those verify.

The review product exists to make the human action behind the signature fast,
complete, and explicit — the exact declaration on screen, nothing ranked, nothing
hidden. That is a product answer to the attention problem. It is not a
cryptographic one, and Symbol Gate does not claim otherwise.

## Repository identity

`repository_id` in the policy is `sg-` plus 32 hex characters, generated once at
`init` from system randomness. It is never derived from a path or a remote URL, so
cloning, moving, or renaming a repository preserves it.

It is not authority by itself. It lives in `policy.toml`, which a coding agent can
edit freely. An agent can change it to any value it likes.

That is why the signature covers it. `repository_id` is a field of the policy, and
the policy is signed as its own event; changing it changes the policy digest, no
stored event covers the new one, and verification fails with `policy_changed`
before any extractor runs. The identity is trustworthy not because the file is
protected but because tampering with it is detectable.

### What it does not bind

**An approval event names no repository.** Its only tag is the symbol path, and its
content is the declaration. `repository_id` binds the *policy* and nothing else.

So a per-symbol approval is portable between repositories, and this is observable
rather than theoretical. Signing `nmp_query::query::filters::Scope` in a repository
with `repository_id` `sg-b471f5…`, then copying that one event file into a
different repository with `repository_id` `sg-07df75…`, makes the symbol verify
there. Nothing was forged: the same trusted key really did sign that exact
declaration.

Three conditions all have to hold for it to matter, which is what keeps it narrow:
the same key must be trusted for both repositories, the symbol path must be
identical — which means the same package and module names — and the declaration
text must match byte for byte. Two unrelated projects rarely satisfy all three;
a repository and its fork satisfy all three routinely.

What this costs: in the fork case, a declaration reviewed in the upstream counts as
reviewed downstream without anyone downstream looking at it. Whether that is a
problem or a convenience depends on whether you meant the two repositories to share
a review. Symbol Gate does not decide for you, and it does not currently give you a
way to say. If you need them separate, use a different trusted key for each.

The earlier statement model bound every approval to a `repository_id` inside the
signed payload, and this document used to describe that. It went away with the
per-symbol rewrite, and the property is stated here rather than left implied.

## CI enforcement

CI is where verification runs. It is not the trust root.

An agent that can delete a workflow file can stop that workflow from running. It
cannot manufacture valid approval evidence, because that needs the secret key.
Those are different failures with different remedies: the first is visible in the
repository's own configuration history and is a process problem; the second is
cryptographically prevented.

The consequence is that enforcement is portable. Anyone holding the public key can
check out the repository anywhere — a laptop, a different CI system, a machine with
no network access and no GitHub API — run `symbol-gate verify --trusted-key`, and
get exactly the same cryptographic and surface result the CI job would have got.
Verification needs no network, no hosted service, no daemon, and no account.

So a repository whose workflow was quietly removed is not a repository whose
approval state is unknown. It is a repository someone can still verify, using
nothing but the public key and the source.

## Why the trusted key must come from outside repository authority

Verification loads its trusted key from a source the operator names on every
invocation: `--trusted-key <path>`, or `--trusted-store` for the user-local store.
Never from repository contents, and never by falling back to anything.

If a repository could choose its own trust root, the gate would be circular. An
agent that controls the repository would generate a keypair, put the public half
where the verifier reads trusted keys, sign whatever surface it liked, and produce
evidence that verifies perfectly. Every check would pass and nothing would have
been reviewed.

So a key named by repository files has no authority. If `policy.toml`, a workflow,
a config file, or anything else in the tree points at a signer key, verification
ignores the pointer.

**That alone was not enough, and saying only that was the mistake.** A repository
never had to *name* a key — it only had to name the directory a key is read from,
which is the same circularity one level up. `SYMBOL_GATE_HOME` is an ordinary
environment variable, and whoever writes the CI configuration sets it. A checkout
could carry its own `trusted_keys`, a workflow could point `SYMBOL_GATE_HOME` at
that directory, and `verify` would have accepted the repository's own key without
the repository ever mentioning a key.

The check is therefore on the resolved path, not on where the path came from:
**verification refuses any trust source that resolves inside the repository under
review**, whichever flag named it. Both sides are canonicalized first, so a symlink
from outside the tree into it does not walk past the check. It also catches an
honest `--trusted-key .symbol-gate/reviewer.npub` mistake.

`SYMBOL_GATE_HOME` is a trust-relevant variable for this reason, and is documented
as one in [cli.md](cli.md#environment) rather than as a convenience knob.

A cryptographically valid signature from a key outside that set fails as
`signer_untrusted`, distinct from `signature_invalid`. The distinction is
deliberate: "someone signed this, but not someone you trust" and "this signature is
broken" are different situations and should be reported differently.

## Why nothing signed contains a Git commit

A declaration's event binds one symbol path and one declaration text. The policy's
event binds the policy. There is no commit hash, no tree hash, and no branch name
in either.

This is the decision that makes approval usable. What the reviewer looked at was the
declared vocabulary. Rebasing does not change it. Cherry-picking does not change
it. Squashing does not change it. Reformatting does not change it. Rewriting the
body of an approved function does not change it. Binding a commit would invalidate
approval for all of those, and a gate that fires on every rebase gets switched off.

The trade is explicit and worth stating plainly: Symbol Gate approves a
**vocabulary**, not a **commit**. Two different commits with the same canonical
surface and policy are equally approved, and Symbol Gate cannot tell them apart. If
you need commit-level provenance, sign your commits — that is a different tool
solving a different problem, and the two compose.

## What the event kind prevents

A Nostr key signs everything its owner does on Nostr. The same key that approves a
declaration also signs notes, reactions, and profile updates, and a signature is a
signature. Nothing about BIP-340 says what a signed payload *meant*.

So the envelope carries the meaning. An approval is kind `29999`; verification
enforces that before it looks at the signature, and signing enforces it before
handing anything to a signer. **A Nostr note the key signed for any other purpose
cannot verify as an approval**, whatever its content happens to be. It verifies as
a signature and fails as approval evidence with `signature_invalid`.

It works in the other direction too. An approval event is not a note: handing
someone approval evidence does not hand them a signature that says something on
their behalf elsewhere.

There is no protocol marker tag beyond the kind. An earlier design carried
`["symbol-gate", "v1"]`, and it was removed with the statement model: the event's
only tag now names the symbol, and its content is the declaration. What a signature
means is therefore the declaration text itself, which needs no version to
interpret — a reviewer signs what they read, and `verify` re-renders the same text
and compares. There is nothing left for a version marker to disambiguate, and a
changed rendering shows up as an unapproved symbol rather than as a signature
silently reinterpreted under new rules.

### Nothing is ever published

Kind `29999` sits in Nostr's ephemeral range (20000–29999), which relays are
specified not to store. That is the reason it was chosen. Symbol Gate has no
network code, no relay configuration, and no networking dependency — `Cargo.lock`
contains no HTTP, TLS, or socket crate, and no source file opens a socket. The
event never leaves the repository.

The Nostr event is a signing envelope, chosen because a standard, widely deployed
signer can produce it. The artifact is the signature over one exact canonical
surface. If an approval event ever does leak — pasted into a chat, committed to a
public repository, which it always is — the kind means a relay that receives it is
specified to drop it rather than fold it into someone's feed.

## Limitations

Symbol Gate makes some things impossible and some things merely detectable. These
are the ones it cannot do at all.

### Scanning a repository runs that repository's code

This is the largest limit, and it is structural rather than a defect.

A configured extractor is an arbitrary command taken from `policy.toml` and run as
you, in your session, with your privileges and no sandbox. Symbol Gate does not
isolate it, and V1 does not attempt to. So `symbol-gate scan` — and every command
that scans, which is `status`, `review list`, `review sign`, `serve`, and
`verify` — is equivalent to running the repository under review.

`feedback` is the exception: it reads the approval index and the note files and
never runs an extractor, which is what makes it safe for an agent to call in a
loop.

What that reaches is everything you can reach, and specifically all of your
user-local Symbol Gate state: the signer configuration and the trust store. The
consequences worth stating plainly:

**Reviewing one hostile repository can poison verifications of other repositories.**
The trust store is shared across every repository on the machine. An extractor that
appends a key to it has authorized approvals signed by that key everywhere, and the
compromise outlives the repository that caused it.

That is why `verify` requires a trust source to be named on every invocation and
never falls back to the user store: `--trusted-key <path>` names a file, or
`--trusted-store` says you deliberately mean the shared store. The flag is not
ceremony. A silent fallback would consult, in the check that matters most, exactly
the artifact a scanned repository can rewrite.

**`signer.json` is writable the same way**, so an extractor can redirect which key
a signing attempt uses — including redirecting a hardware-key touch you were about
to give to something else.

The real fix is to sandbox the extractor, and it is not in V1. Until it is, treat
`scan` on an untrusted repository the way you would treat running its build:
somewhere you can afford it, with a user whose state you can discard, and not on
the machine holding the key that approves everything else.

### There is no decision state left to poison

This section used to describe an attack on the review session: an extractor could
write user-local decisions, and a decision poisoned during one run was the
legitimate previous session at the next.

**That attack no longer has a target.** There is no session, no review item, and no
persisted decision anywhere. Approval is recomputed on every run from two things —
the declaration as it stands now, and the stored signatures — and neither is a
decision somebody recorded. An extractor that writes user-local state can still do
real damage, described above under the trust store; what it can no longer do is
approve something by writing down that it was approved.

The remaining recorded state under `.symbol-gate/` is the events themselves, which
are signed, and the notes and questions, which approve nothing. An agent that
writes an event it cannot sign with a trusted key has produced a file that fails
verification.

### It cannot prove an indexer emitted every declaration

Symbol Gate consumes a language indexer's output. If `rust-analyzer` or
`scip-typescript` fails to report a declaration, that declaration is not in the
surface, is not reviewed, and its absence is invisible in the signature. No
cryptography fixes this: the signature covers what the indexer said, and the
indexer is a program with bugs and blind spots — macro-generated code, conditional
compilation, and unusual project layouts are the usual offenders.

Four things narrow the gap, and none of them closes it:

- **Pinned versions.** The exact indexer identity is part of the signed policy. An
  upgrade changes the policy digest and requires explicit reapproval, so what
  changed is a decision rather than a silent shift in what is visible.
- **Coverage reports.** Every in-scope source file must be claimed by exactly one
  configured extractor and reported as processed by it. A file no extractor claims
  fails as `coverage_uncovered`; a file claimed twice fails as
  `coverage_duplicate_claim`; a claimed file the indexer never reported fails as
  `coverage_unindexed`. This catches whole files falling out of scope. It does not
  catch a declaration missing from a file that was indexed.
- **Conformance fixtures.** Each first-party preset is tested against fixture
  repositories asserting that modules, types, members, variants, methods, and
  parameters actually come through. This catches categorical omissions, not
  individual ones.
- **Honest policy boundaries.** `source_globs` is deliberately broad, so a language
  with no configured extractor fails as uncovered rather than vanishing from scope.
  And `generated_code = "require"` fails with `coverage_unsupported` when an
  extractor cannot report generated origin, rather than reporting a completeness it
  cannot deliver.

What each shipped preset actually supplies, and where the adapter reconstructs
something the indexer did not state, is documented in
[canonical-surface.md](canonical-surface.md#what-the-first-party-presets-supply).
Two limits there bear on trust: type references are attributed positionally rather
than read from the indexer, so a missing one is not evidence a type is unused; and
neither preset reports generated-declaration origin, so `generated_code =
"require"` fails closed rather than certifying coverage nothing can deliver.

Beyond those, treat an unusual language feature — macro-generated declarations,
`cfg`-gated code, build script output — as possibly unindexed rather than assumed
present. Nobody has measured them.

### It cannot prove review attention

Covered above. A signature is key possession. Reviewer attention is a product
concern that Symbol Gate addresses by making the work small and complete, not a
property the evidence establishes.

### It accepts a revert to any previously signed declaration

`verify` accepts any declaration a trusted key validly signed. A declaration that
was approved once really was approved, so reverting to it verifies — the signature
covers that text, and the text is back.

That matters when the older form predates a security-relevant change. An agent with
repository write access can restore an old declaration along with its stored event
and the check passes. Nothing was forged; something was rewound.

**There is no defence against this, and none is planned.** It is a decision rather
than a gap. Approval is per symbol and derived from the declaration text: there is
no sequence number, no statement chain, and no record of a newest approved state,
so the model has nowhere to put a "this is older than what you had" comparison.
Adding one means reintroducing the global ordering the per-symbol model removed on
purpose — and that ordering is what made a change to one symbol invalidate every
other symbol's approval.

What the exposure actually is, stated precisely: a rollback can only restore a
declaration some trusted reviewer approved, so it cannot introduce an API nobody
reviewed. It can restore an API that was deliberately retired — a widened
permission, a removed deprecation, a type that was narrowed for a reason.

Detect it where a rollback is legible as a rollback: version-control history, a
deployment record, a released artifact's manifest. Those hold what the repository
cannot rewrite. `verify` answers a different question, and answering it honestly
means not pretending to answer this one.

The behaviour is pinned by `reverting_a_declaration_restores_its_earlier_approval`
in `crates/symbol-gate-core/tests/approval_lifecycle.rs`, so it cannot change
without someone deciding to change it.

## What fails closed

Everything uncertain. There is no partial success anywhere in the verification
path:

| Condition | Result |
| --- | --- |
| No trust source named, or the named one is empty | `trusted_key_missing` |
| Trust source resolves inside the repository under review | `trusted_key_missing` |
| Event malformed, or its stored `id` does not match its recomputed one | `signature_invalid` |
| Event is not kind `29999` | `signature_invalid` |
| Signature does not verify over the recomputed event id | `signature_invalid` |
| Signature valid, key outside the trusted set | `signer_untrusted` |
| Surface document malformed, non-canonical, or self-inconsistent | `approval_evidence_invalid` |
| No trusted signature over the current extraction policy | `policy_changed` |
| Two reviewable symbols share one symbol path | `malformed` |
| An in-scope file is uncovered, doubly claimed, or unindexed | `coverage_uncovered`, `coverage_duplicate_claim`, `coverage_unindexed` |
| Policy requires coverage the extractor cannot supply | `coverage_unsupported` |
| Extractor fails, times out, or emits malformed output | `extraction_failed` |
| Required canonical metadata absent from a candidate | `extraction_incomplete` |
| Any reviewable symbol has no trusted signature over its current declaration | `surface_mismatch` |

An event's `content` is the declaration, so "the signature does not cover this
text" is not a separate failure — an event whose content differs simply is not a
signature over the declaration being checked, and the symbol reports as unapproved
with the reason `the declaration changed since it was signed`.

There is no repository-mismatch check on an event, because an event names no
repository: its only tag is the symbol path. What binds evidence to a repository is
the policy signature, which covers the `repository_id` along with everything else
that decides what is reviewable.

A missing symbol is never an empty valid surface. A killed extractor is never a
smaller repository. Exit codes for each are in [cli.md](cli.md#exit-codes).

## What verification actually does

In this order, every time. Each step fails closed, and the order matters: nothing
expensive runs until the cheap checks that decide authority have passed.

1. Refuse outright if no trusted key was supplied. Nothing else runs, so a
   repository can never spend our time on work whose result we would have no
   authority to believe.
2. Require the operator to have *named* the trust source, and require that source
   to resolve outside the repository under review. Both are checked before the
   policy is read, so they cost nothing.
3. Read the policy. An absent one is `not_initialized`, not an I/O error.
4. Load the stored events. Reading them checks nothing, so a repository full of
   garbage costs a directory read and decides nothing. A file that will not parse
   is recorded and reported; it never makes the other symbols unverifiable.
5. **Require a trusted signature over the current policy, before any extractor
   runs.** The policy decides which symbols are reviewable at all: unsigned, an
   attacker edits it, symbols vanish from review, and the rest of this function
   would happily report that everything left is approved.
6. Rerun every configured extractor and rebuild the canonical surface from scratch.
7. Refuse with `malformed` if two reviewable symbols share one symbol path. It
   should never fire; a collision would mean one signature silently covering two
   declarations, so the run fails rather than answering confidently and wrongly.
8. For each reviewable symbol, render its declaration and ask whether any stored
   event for that symbol path has exactly this content **and** a valid signature
   from a trusted key. Recompute each event's NIP-01 id from its own fields, require
   kind `29999`, verify the BIP-340 signature over the recomputed id, and require
   the signing key to be in the trusted set.

Recomputing the id in step 8 is the load-bearing part. The `id` in the file is
attacker-controlled data, and the signature covers the id rather than the content.
A verifier that trusted the stored `id` could be handed any content paired with a
signature over any id, and the whole scheme would collapse to nothing.

Step 8 is one question — "is there a trusted signature over exactly this text?" —
asked once per symbol, with no comparison against a previously stored surface. That
is what makes approval derived rather than recorded, and what makes one symbol's
change leave every other symbol's answer untouched.

Ordering steps 5 and 6 that way is deliberate. Verifying the policy first means a
repository whose policy nobody signed never gets an extractor run on its behalf.

It never trusts a cached current surface. A repository containing a scan sidecar
that claims to match approval is ignored, and the extractors run again. It never
accepts a replacement trust key named by repository contents.

On success it reports the repository id, the policy digest, how many symbols are
approved, each signer's `npub` and where that key came from, the number of covered
files, and this note:

> A trusted private key signed each of these declarations exactly as it now stands.
> This proves key possession, not that any particular person or account read them
> carefully. Reverting a declaration to a previously signed form makes that older
> signature valid again.

That sentence ships in the output on purpose, third clause included. The honest
claim is the one that survives contact with an incident review, and the rollback
property is easier to defend when the tool said it first.

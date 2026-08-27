# Trust model

Symbol Gate assumes a coding agent controls the entire repository: every commit,
every file under `.symbol-gate/`, the CI configuration, and the human's GitHub
account. It does not control the secret signing key or the path the verifier reads
its trusted key from. Everything below follows from that one asymmetry.

Three things get conflated in review tooling. Keeping them apart is the whole
design.

## Private-key proof

A valid signature proves that the authorized secret key signed one exact canonical
surface and one exact policy, as a Nostr event of kind `29999` carrying the tag
`["symbol-gate", "v1"]`.

That is a statement about key possession. It is not a statement about a person.

It does **not** prove that a particular human read the diff, understood it, or
thought about it for more than a second. It does **not** identify a GitHub account,
a commit author, an email address, or a name. `verify` reports the signer's `npub`
and the surface digest, and says nothing else about who signed.

An `npub` makes this harder to keep straight than an SSH fingerprint did. It is a
Nostr identity: it may have a profile, a display name, and a history of notes, and
people will recognize it and say "Alice signed this." What the signature establishes
is narrower than that sentence. It establishes that whatever holds that secret key
produced this signature — a browser extension on an unlocked laptop, a CI runner
holding an `nsec`, a bunker someone else can reach. The key is an identifier for a
key. Treat "signed by npub1abc…" the way you would treat "signed by SSH key
SHA256:…", and resist the extra sentence the `npub` invites you to write.

The statement's `signer_hint` field looks like an identity and is not one. It is
informational, it lives in a repository file an agent can edit, and verification
never consults it. The trusted key set is the only thing that decides whether a
signature counts.

What the proof buys is narrow and worth having: a change to the declared vocabulary
cannot enter an approved state unless something holding the secret key signed
those exact bytes. An agent that rewrites `surface.json` invalidates the digest. An
agent that rewrites `statement.json` splits it from the event that signs it. An agent that signs
with its own key produces evidence from an untrusted signer. None of those
verify.

The review product exists to make the human action behind the signature fast,
complete, and explicit — one item per changed symbol, no ranking, nothing hidden.
That is a product answer to the attention problem. It is not a cryptographic one,
and Symbol Gate does not claim otherwise.

## Repository identity

`repository_id` in the policy is `sg-` plus 32 hex characters, generated once at
`init` from system randomness. It is never derived from a path or a remote URL, so
cloning, moving, or renaming a repository preserves it.

Its job is narrow: it stops evidence signed for repository A from satisfying
repository B. Without it, an attacker could copy a validly signed
`approved/` directory from a repository the trusted key approved into one it never
saw, and verification would pass on a surface the signer did sign — for a different
repository.

It is not authority by itself. It lives in `policy.toml`, which a coding agent can
edit freely. An agent can change it to any value it likes.

That is exactly why the signature covers it. The `repository_id` in the signed
statement is fixed at signing time; changing the policy's `repository_id` changes
the policy digest, which no longer matches `policy_sha256` in the statement, and
verification fails with `policy_changed`. The identity is trustworthy not because
the file is protected but because tampering with it is detectable.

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

## Why the signed statement contains no Git commit

The statement binds a repository identity, a policy digest, a surface digest, a
previous surface digest, and a sequence number. There is no commit hash, no tree
hash, and no branch name.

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

## What the event kind and marker tag prevent

A Nostr key signs everything its owner does on Nostr. The same key that approves a
surface also signs notes, reactions, and profile updates, and a signature is a
signature. Nothing about BIP-340 says what a signed payload *meant*.

So the envelope carries the meaning. An approval is kind `29999` and must carry the
tag `["symbol-gate", "v1"]`; verification enforces both before it looks at the
signature, and signing enforces both before it hands anything to a signer. **A Nostr
note the key signed for any other purpose cannot verify as an approval**, whatever
its content happens to be — a reply, a long-form post, another tool's event that
happens to embed the same JSON. It verifies as a signature and fails as approval
evidence with `signature_invalid`.

It works in the other direction too. An approval event is not a note: handing
someone approval evidence does not hand them a signature that says something on
their behalf elsewhere.

The `v1` in the tag reserves room to change what the statement means without a
signature made under the old meaning silently satisfying the new one. The kind is
the coarse filter and the tag is the specific one; an event needs both.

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
that scans, which is `status`, `review start`, `review sign`, `label set`, and
`verify` — is equivalent to running the repository under review.

What that reaches is everything you can reach, and specifically all of your
user-local Symbol Gate state: the review session, the signer configuration, and the
trust store. The consequences worth stating plainly:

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

### A carried-over approval is not a fresh one

A review session persists your decisions so you can approve across several
sittings. That is a convenience cache, and it is user-local state an extractor can
write.

`refresh_session` now reads the persisted session **before** running any extractor,
which closes the same-invocation attack: an extractor can no longer approve the
very items it is about to produce, in the run that spawns it. The digests were
predictable — `before` comes from the repository's own `approved/surface.json` and
`after` is what the extractor itself emits — so this mattered.

**The cross-invocation window stays open.** A session poisoned during one run is the
legitimate previous session at the next, and its decisions are carried forward onto
any item whose digest is unchanged. Closing that needs extractor sandboxing, which
V1 does not have.

So an approval you are looking at is not evidence that a person made it. This is
one of the concrete reasons the user-local session has no authority over
verification: the signature is the authority, the session is a note to yourself,
and a client that shows you a screen of approvals should distinguish the ones made
in front of you from the ones it found on disk.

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

### It accepts a revert to any previously signed surface

By default, `verify` accepts any surface that a trusted key validly signed for this
repository. A previously signed surface really was approved, so reverting to it
verifies.

That matters when the older surface was approved before a security-relevant change.
An agent with repository write access can restore an old `approved/` directory
along with the matching source, and both the signature and the surface comparison
will pass. Nothing was forged; something was rewound.

The opt-in defense is `verify --min-sequence <n>`. Every statement carries a
monotonic `sequence`, starting at 1 for the baseline. A verifier that knows the
repository has reached sequence 7 can refuse anything below it, and a rollback then
fails with `approval_stale`. `verify --expect-surface <digest>` is the stricter
form: accept exactly one known surface digest and nothing else.

Both depend entirely on where the number comes from, and this is easy to get
wrong. A value read from the repository is a value the agent can lower. **A CI
variable is not automatically outside the attacker's reach either** — the threat
model grants them the CI configuration, and whoever can edit a workflow can edit
the variable it passes. What survives is a value held somewhere the repository's
authors cannot write: a deployment record, a released artifact's manifest, an
operator's own notes, a secret store whose contents the workflow reads but cannot
rewrite.

Nothing outside the repository remembers the sequence on its own. Symbol Gate
persists no high-water mark, so a plain `verify` has no way to notice that a
repository went backwards. Supplying the number is the whole of the defense.

## What fails closed

Everything uncertain. There is no partial success anywhere in the verification
path:

| Condition | Result |
| --- | --- |
| No trust source named, or the named one is empty | `trusted_key_missing` |
| Trust source resolves inside the repository under review | `trusted_key_missing` |
| Event malformed, or its stored `id` does not match its recomputed one | `signature_invalid` |
| Event is not kind `29999`, or carries no `["symbol-gate", "v1"]` tag | `signature_invalid` |
| Signature does not verify over the recomputed event id | `signature_invalid` |
| Signature valid, key outside the trusted set | `signer_untrusted` |
| Event `content` is not the stored statement bytes | `approval_evidence_invalid` |
| Event `d` tag names a different repository | `repository_mismatch` |
| Statement, surface, or signature missing, partial, malformed, non-canonical, or self-inconsistent | `approval_evidence_invalid` |
| Evidence signed for a different `repository_id` | `repository_mismatch` |
| Approval older than `--min-sequence` | `approval_stale` |
| Current policy digest differs from the signed one | `policy_changed` |
| Signing a policy change no review item covers, without `--policy-change` | `policy_changed` |
| An in-scope file is uncovered, doubly claimed, or unindexed | `coverage_uncovered`, `coverage_duplicate_claim`, `coverage_unindexed` |
| Policy requires coverage the extractor cannot supply | `coverage_unsupported` |
| Extractor fails, times out, or emits malformed output | `extraction_failed` |
| Required canonical metadata absent from a candidate | `extraction_incomplete` |
| Freshly built surface differs from the signed surface | `surface_mismatch` |
| No signed baseline exists | `no_baseline` |

A missing symbol is never an empty valid surface. A killed extractor is never a
smaller repository. Exit codes for each are in [cli.md](cli.md#exit-codes).

## What verification actually does

In this order, every time. Each step fails closed, and the order matters: nothing
expensive runs until the cheap checks that decide authority have passed.

1. Load the trusted keys from the source the operator named, refusing an unnamed
   source and one that resolves inside the repository under review.
2. Read the policy. An absent one is `not_initialized`, not an I/O error.
3. Load the stored evidence — `surface.json`, `statement.json`,
   `statement.event.json` — checking that the stored surface hashes to the digest
   the statement names and that both documents are canonical. All three absent is
   `no_baseline`; some absent is `approval_evidence_invalid`.
4. Check the event: recompute its NIP-01 id from its own fields rather than
   trusting the stored `id`, require kind `29999` and the marker tag, verify the
   BIP-340 signature over the recomputed id, and require the signing key to be in
   the trusted set.
5. Check that the event's `content` is byte-identical to the stored statement, so
   the signed payload and the file the rest of verification reads are the same
   bytes.
6. Check the event's `d` tag against the policy's `repository_id`, then the
   statement's own `repository_id` against it.
7. Apply `--min-sequence` and `--expect-surface` if given.
8. Compare the current policy digest with the signed one.
9. Rerun every configured extractor and rebuild the canonical surface from scratch.
10. Compare the rebuilt surface with the signed one, by digest and then byte for
    byte.

Recomputing the id in step 4 is the load-bearing part. The `id` in the file is
attacker-controlled data, and the signature covers the id rather than the content.
A verifier that trusted the stored `id` could be handed any content paired with a
signature over any id, and the whole scheme would collapse to nothing.

Steps 5 and 6 are why cross-repository replay has to defeat two independent
comparisons: the `d` tag and the statement's `repository_id` are both inside the
signed payload and are checked separately.

It never trusts a cached current surface. A repository containing a scan sidecar
that claims to match approval is ignored, and the extractors run again. It never
accepts a replacement trust key named by repository contents.

On success it reports the repository id, the surface digest, the policy digest, the
accepted sequence, the signer's `npub`, where that key came from, the number of
covered files, and this note:

> The authorized private key signed this exact canonical surface and policy. This
> proves key possession, not that any particular person or account reviewed the
> change.

That sentence ships in the output on purpose. The honest claim is the one that
survives contact with an incident review.

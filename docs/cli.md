# CLI reference

```
symbol-gate init [--root PATH] [--preset ID]... [--source-root PATH]... [--force]
symbol-gate scan
symbol-gate status
symbol-gate review list
symbol-gate review sign [--signer-command ARGV...]
symbol-gate feedback
symbol-gate verify (--trusted-key PATH | --trusted-store)
symbol-gate trust add <pubkey-path>
symbol-gate trust list
symbol-gate signer set --command ARGV...
symbol-gate serve [--port PORT] [--no-open]
symbol-gate review                       # same as serve, with a browser
```

Ten commands, and the shape of the list is the product. There is nothing to
start, nothing to approve separately, no item id to pass, no session to be stale
against and nothing to resolve: **signing a declaration is approving it**, and
whether a symbol is approved is derived by asking whether a trusted key signed
exactly the declaration the source now has.

## Global flags

| Flag | Effect |
| --- | --- |
| `--json` | Write exactly one JSON value on stdout and nothing else. |
| `-C`, `--directory <PATH>` | Run as if started from this directory. |
| `--help`, `--version` | Print and exit `0`. |

Both global flags work anywhere on the command line.

Commands other than `init`, `trust`, and `signer` operate on the nearest
initialized repository at or above the working directory — the nearest ancestor
containing `.symbol-gate/policy.toml`. Without one, they fail with
`not_initialized`.

## The `--json` discipline

Under `--json`, **stdout carries exactly one JSON value and nothing else.**
Progress messages are suppressed entirely rather than redirected, so a caller
merging both streams still reads one value. Human renderings are not printed at
all.

Success:

```json
{"schema_version": 1, "command": "review sign", "result": { "…": "…" }}
```

Failure, on stdout, with a non-zero exit code:

```json
{
  "schema_version": 1,
  "command": "verify",
  "error": {
    "code": "coverage_uncovered",
    "message": "in-scope source file `scripts/tool.py` is claimed by no configured extractor",
    "details": [{ "file": "scripts/tool.py" }]
  }
}
```

The envelope has exactly three keys in both directions. `schema_version` is the
envelope contract version — currently `1` — and is bumped only when the envelope's
own shape changes, never when a command's `result` gains a field. `command` is the
command as typed, including its subcommand: `"review sign"`, `"trust add"`,
`"verify"`.

`code` is a stable snake_case string from the table below. **Never parse
`message`** — it is human-readable, non-localized prose that may be reworded.
`details` is an array of single-key objects, each naming one identifier the caller
can act on:

| Detail | Meaning |
| --- | --- |
| `{"file": "…"}` | A repository-relative source path implicated in the failure. |
| `{"symbol": "…"}` | A readable symbol path, as it appears on an event's `symbol` tag. |
| `{"extractor": "…"}` | A configured extractor id. |
| `{"note": "…"}` | Free-form supplementary context, such as a truncation count. |

An error attaches at most 50 file details, followed by a `note` detail counting the
remainder.

Without `--json`: success renderings go to stdout, errors and progress to stderr.
A failure prints `error [<code>]: <message>` followed by one indented line per
detail. Exit codes are identical either way.

A usage error — an unknown flag, a missing argument — is an ordinary
`invalid_argument` failure with exit code `1`, in the JSON envelope when `--json`
was given. A `--json` caller never has to parse a help screen, and no argument
mistake can be mistaken for an exit code that carries meaning in CI.

## Exit codes

The mapping is `ErrorCode::exit_code()` in `crates/symbol-gate-core/src/error.rs`
and is part of the CI contract. Exit `0` means success.

| Exit | Meaning | Codes |
| --- | --- | --- |
| `0` | Success | — |
| `1` | Operational failure | `io`, `malformed`, `invalid_argument`, `signer_failed` |
| `2` | Something is not approved | `surface_mismatch` |
| `3` | Extraction or coverage failure | `coverage_uncovered`, `coverage_duplicate_claim`, `coverage_unindexed`, `coverage_unsupported`, `extraction_failed`, `extraction_incomplete` |
| `4` | Approval evidence failure | `signature_invalid`, `signer_untrusted`, `trusted_key_missing`, `approval_evidence_invalid` |
| `5` | Configuration failure | `policy_invalid`, `policy_changed`, `not_initialized`, `already_initialized` |

The grouping is what a CI script needs: `2` means a human must read and sign
something, `3` means the toolchain could not see the repository, `4` means the
evidence is not acceptable, `5` means the setup is wrong.

Every code a command can currently produce:

| Code | Exit | Meaning |
| --- | --- | --- |
| `not_initialized` | 5 | `.symbol-gate/policy.toml` is missing here and in every parent. |
| `already_initialized` | 5 | Configuration exists and destructive replacement was refused. |
| `policy_invalid` | 5 | Policy is malformed, unsupported, or internally inconsistent. |
| `policy_changed` | 5 | No trusted key has signed the current extraction policy. The policy decides which symbols are reviewable at all, so `verify` refuses before it looks at a single symbol. |
| `coverage_uncovered` | 3 | An in-scope source file is claimed by no configured extractor. |
| `coverage_duplicate_claim` | 3 | An in-scope source file is claimed by more than one extractor. |
| `coverage_unindexed` | 3 | A claimed source file was not reported as processed by its extractor. |
| `coverage_unsupported` | 3 | Policy requires a coverage class the extractor cannot supply. |
| `extraction_failed` | 3 | Extractor process failed, timed out, or emitted malformed output. |
| `extraction_incomplete` | 3 | Required canonical metadata was absent from a candidate. |
| `signer_failed` | 1 | The external signer failed or returned an unusable result. |
| `signature_invalid` | 4 | A signature is malformed or does not verify against the event bytes. |
| `signer_untrusted` | 4 | The signature verifies but the key is outside the trusted set. |
| `trusted_key_missing` | 4 | No trusted key was supplied from outside repository authority. |
| `approval_evidence_invalid` | 4 | A stored event is malformed, non-canonical, or self-inconsistent. |
| `surface_mismatch` | 2 | One or more symbols have no trusted signature over the declaration the source now has. The failure names them. |
| `io` | 1 | Filesystem or process I/O failure. |
| `malformed` | 1 | Malformed persisted JSON or TOML not otherwise classified. |
| `invalid_argument` | 1 | Unusable argument combination, including every usage error. |

That table is the whole of `ErrorCode`. Nine variants that belonged to the
review-session model — `no_baseline`, `session_missing`, `session_stale`,
`note_stale`, `not_ready_to_sign`, `item_not_found`, `summary_missing`,
`approval_stale`, `repository_mismatch` — were removed with it. A code that
cannot occur is a promise nothing keeps, and a client writing a handler for one
is writing dead code.

`crates/symbol-gate-web/tests/contract.rs` asserts that this list and
`CORE_ERROR_CODES` in `frontend/src/api/types.ts` name the same codes in the same
order, because they are one contract written twice and had already drifted.

## Commands

### `init`

```
symbol-gate init [--root PATH] [--preset ID]... [--source-root PATH]... [--force]
```

Creates a repository identity and an extraction policy scaffold. **Never creates
approval evidence.** Refuses an existing configuration with `already_initialized`
unless `--force`.

| Flag | Effect |
| --- | --- |
| `--root <PATH>` | Repository root to initialize. Defaults to the working directory. |
| `--preset <ID>` | Extractor preset to configure: `rust-analyzer-scip` or `scip-typescript`. Repeatable. Detected when omitted. |
| `--source-root <PATH>` | Repository-relative source root to put in scope. Repeatable. Detected when omitted. |
| `--force` | Replace an existing configuration instead of refusing. |

```json
{
  "repository_id": "sg-0ecd1b6fa9d298cd11254335dc905e4d",
  "policy_path": ".symbol-gate/policy.toml",
  "roots": ["crates/nmp-nip29", "crates/nmp-query"],
  "extractors": ["rust"],
  "needs_confirmation": [
    {
      "subject": "scip-typescript",
      "reason": "a tsconfig.json was found but scip-typescript is not installed",
      "remedy": "npm install -g @sourcegraph/scip-typescript, then re-run init"
    }
  ],
  "created_approval": false
}
```

The `--preset` id names the indexer; the `extractors` id in the output names the
language it claims files for.

`created_approval` is always `false`. `needs_confirmation` lists what `init`
refused to decide alone — a detected language with no usable indexer, an ambiguous
source root — each with a `reason` and, where there is one, a `remedy`.

### `scan`

Inventories in-scope files, runs every configured extractor, filters by policy, and
builds the canonical current surface. This is the only path that builds a surface;
`verify` calls it afresh and never reads a cached result. Fails closed on any
extractor error or coverage issue.

```json
{
  "repository_id": "sg-0ecd1b6fa9d298cd11254335dc905e4d",
  "surface_digest": "c832195172f86a921c3d595881c574a1b871d40d2e8a7d82ef74c52aba7ec325",
  "policy_digest": "c65ff4395a1e494f1c8d04717917d8a147dbca1eb2061cc62c9649f76d8108b2",
  "symbols": 64,
  "files": 7,
  "resolved_versions": { "rust": "rust-analyzer 1.96.0 (ac68faa2 2026-05-25)" },
  "diagnostics": [
    "SCIP symbol `…query/impl#[ReadRequest][Planner]Plan#` has no resolvable declaration kind; recorded as `other` and left to the policy kind filter"
  ]
}
```

`symbols` counts every node the surface holds. It is larger than the number a
reviewer is asked about, which `status` reports: the policy excludes some kinds,
and a parameter, a variant or a field is part of the declaration that owns it
rather than a declaration of its own.

`resolved_versions` reports what each extractor's executable actually identified
itself as. It matched `pinned_version`, or the scan would have failed with
`policy_changed`.

Also writes an inspection-only sidecar of source locations to
`.symbol-gate/work/`. That sidecar is never authority: `verify` ignores it.

`surface_digest` is reported for diagnosis and is **not** what is signed. Nothing
signs a digest of the whole surface: each symbol's declaration is signed on its
own, which is what lets one changed declaration cost one approval.

### `status`

Rebuilds the current surface and reports which declarations some stored event
covers.

```json
{
  "repository_id": "sg-0ecd1b6fa9d298cd11254335dc905e4d",
  "policy_digest": "c65ff4395a1e494f1c8d04717917d8a147dbca1eb2061cc62c9649f76d8108b2",
  "policy_signed": false,
  "symbols": 37,
  "signed": 0,
  "unsigned": [
    "nmp_query::query::ReadRequest::route",
    "nmp_query::query::filters::Scope"
  ],
  "covered_files": 7,
  "note": "status counts declarations some stored event covers; it checks no signature and consults no key. …"
}
```

**`status` is not verification.** It counts declarations some stored event covers
and never checks a signature or consults a key. A coding agent that controls this
repository can write any event it likes, so `signed: 45` means "there are 45 files
in this repository that claim to approve these declarations". `verify` is what
establishes that a trusted key signed them. The `note` field says so in the output,
every time.

The human rendering names up to ten unsigned symbols and counts the rest.

### `review list`

Every declaration no stored event covers, with the exact text a signature would
have to cover.

```json
{
  "policy_signed": false,
  "signed": 0,
  "unsigned": [
    {
      "symbol": "nmp_nip29::RelayUrl",
      "declaration": "pub struct RelayUrl {\n    pub host: String,\n    pub secure: bool,\n}"
    },
    {
      "symbol": "nmp_query::query::filters::Scope",
      "declaration": "pub enum Scope {\n    Author,\n    Everything,\n    Relays(Vec<RelayUrl>),\n}"
    }
  ],
  "note": "this lists declarations no stored event covers; it checks no signature and consults no key. …"
}
```

The human rendering prints each symbol with its declaration indented beneath it,
which is what makes `review list` readable without `jq`.

The `declaration` is the string, byte for byte, that goes in an approval event's
`content`. It is what the review application shows and what `verify` re-renders and
compares; there is one renderer, so what is displayed, what is signed, and what is
checked cannot come apart.

Like `status`, this checks no signature and consults no key.

### `review sign`

```
symbol-gate review sign [--signer-command ARGV...]
```

Signs every declaration no stored event already covers, and the extraction policy
if it is unsigned. Signs only what is not already covered, so running it twice is
not running it twice.

```json
{ "symbols": 2, "policy": false, "signer_fingerprint": "npub1cqw3…" }
```

There is no `--baseline` and nothing to grandfather. A repository where nothing is
signed is just a repository where every declaration is waiting for its first
signature, and the first run signs them all — which is the same act as any other
run, at a different scale.

There is no `--policy-change` either. The policy is one more thing a key signs, in
the same store, by the same rule.

**Signing needs a Nostr key, and Symbol Gate never holds one.** The primary path is
NIP-07 in the review web application — run `symbol-gate serve`. From the command
line there is no signing path at all unless a signer command is configured, and
`review sign` says so:

```
no signer is configured, and there is no command-line signing path without one:
approval is signed with a Nostr key that Symbol Gate never holds. Run
`symbol-gate serve` and sign with a NIP-07 browser extension, or configure a
headless signer with `symbol-gate signer set --command <argv>...` and re-run.
```

`--signer-command` consumes the rest of the line, so put it last. It overrides the
user-local configuration for this invocation only.

### `feedback`

The whole agent-facing interface: what the reviewer asked, and which file to write
the answer into.

```
$ symbol-gate feedback
fava::builder::BuildError — "show me an example of how this works"
  write to .symbol-gate/notes/quiet-brass-lantern.md
```

```json
{
  "open": [
    {
      "symbol": "fava::builder::BuildError",
      "question": "show me an example of how this works",
      "note_path": ".symbol-gate/notes/quiet-brass-lantern.md"
    }
  ]
}
```

Exit `0` with nothing printed when there is nothing to answer, so an agent can run
it in a loop and act only on non-empty output.

An agent answers with an ordinary file write. There is no API, no protocol, and
nothing in this codebase mediates it.

**A question stops being listed when it has been answered.** There is no status
field, no resolution state, and no command to clear one: a question is answered
when the note file exists and is newer than the question, which is a fact about the
filesystem rather than a fact somebody has to remember to record.

**Answering never invalidates a signature.** What is signed is a declaration — the
name, kind, visibility, and members a reader sees written. Documentation is not
part of it. So an agent writing a note can never undo the approval the note was
meant to help earn, which is what lets this loop terminate.

### `verify`

```
symbol-gate verify (--trusted-key PATH | --trusted-store)
```

Freshly rebuilds the surface and asks, once per symbol: **is there a signature by a
trusted key over exactly this symbol's current declaration?** Requires no network
access and no GitHub API.

| Flag | Effect |
| --- | --- |
| `--trusted-key <PATH>` | A file of Nostr public keys: `npub1…` or 64 lowercase hex, one per line, `#` comments allowed. |
| `--trusted-store` | Accept approvals from the user-local trust store. Opt-in on every invocation. |

**A trust source must be named on every invocation.** Exactly one of
`--trusted-key` and `--trusted-store`: neither is `trusted_key_missing` (exit `4`),
both is `invalid_argument`. There is no fallback.

The user-local store is not a default because it is shared by every repository on
this machine, and an extractor is a repository-configured command that runs
unsandboxed as you. Scanning one hostile repository can leave a key in that store,
and a silent fallback would let that key authorize a later `verify` of an unrelated
repository. `--trusted-store` says you meant that store.

**A trust source that resolves inside the repository under review is refused**,
whichever flag named it, with both sides canonicalized so a symlink pointing from
outside the tree into it does not slip past. A repository that can supply the key
its own approval is checked against is not audited — and it never has to *name* a
key to do that, only to name the directory one is read from, which is exactly what
a relocated `SYMBOL_GATE_HOME` does. See
[trust-model.md](trust-model.md#why-the-trusted-key-must-come-from-outside-repository-authority).

```json
{
  "schema_version": 1,
  "repository_id": "sg-afcec8d7712f536c133e5010b047e772",
  "policy_digest": "12aecc20bf9a82e840b05af56305f0c1c6cf52f8f217abb909eafd59da3ca67f",
  "approved": 47,
  "signers": [
    {
      "fingerprint": "npub1cqw3d2zukxu95s83pyd9wpmp9esns03z4c8hscrcx2ukgl5g9zxq82rgyk",
      "namespace": "kind 29999",
      "trusted_key_source": "/etc/symbol-gate/trusted_keys:1"
    }
  ],
  "covered_files": 8,
  "proof_note": "A trusted private key signed each of these declarations exactly as it now stands. This proves key possession, not that any particular person or account read them carefully. Reverting a declaration to a previously signed form makes that older signature valid again."
}
```

This result carries its own `schema_version` inside the envelope's `result`,
because the verification document is a core library type that a consumer may store
independently of the CLI envelope.

`signers` lists every trusted key that signed something in this run, each with the
`<path>:<line>` it was loaded from, so an operator can see which trust root — and
which key in it — decided the outcome. It is deliberately not a name, an email, or
an account: a valid signature proves possession of a key.

`proof_note` is the honest claim, shipped in the output rather than left to the
reader — including the part nothing defends against: **reverting a declaration to a
form that was signed before makes that older signature valid again.** Symbol Gate
records what was approved, not when, so an attacker who can restore an older
declaration restores its approval with it. Git history is where that is caught.

On `surface_mismatch` (exit `2`) the failure names the symbols responsible and why
each one is unapproved:

```
2 symbol(s) have no trusted signature over their current declaration (45 do).
Review and sign them: nmp_query::query::filters::Scope (its declaration changed
since it was signed); nmp_query::query::ReadRequest::route (it has never been
signed)
```

The three reasons are distinct and none is interchangeable with another: never
signed, the declaration changed since it was signed, or it was signed by a key
nobody trusts.

### `trust add <pubkey-path>` / `trust list`

Manage the user-local trust store. Repository contents never name a trusted key.

`trust add` appends any key not already present, leaving existing lines alone:

```json
{
  "trust_store": "/home/you/.local/share/symbol-gate/trusted_keys",
  "added": ["npub1cqw3d2zukxu95s83pyd9wpmp9esns03z4c8hscrcx2ukgl5g9zxq82rgyk"],
  "already_trusted": []
}
```

A line that is not a usable public key fails the whole read rather than being
skipped: a trust store nobody can fully parse must not be believed.

`trust list` reports each key's `npub` and where it was loaded from.

### `signer set --command ARGV...`

Records how this user signs approvals headlessly, in user-local `signer.json`.
`--command` consumes the rest of the line, so put it last.

There is no key-path form. Symbol Gate never reads, stores, or transmits a secret
key, so the only thing it can record is *who to ask*.

```json
{
  "config_path": "/home/you/.local/share/symbol-gate/signer.json",
  "signer": { "kind": "command", "argv": ["/usr/local/bin/approve-sign"], "timeout_secs": 300 }
}
```

### `serve` and bare `review`

```
symbol-gate serve [--port PORT] [--no-open]
symbol-gate review
```

Both serve the review web application for this repository — `review` with no
subcommand is `serve` with a browser window. `--no-open` suppresses the browser.

`--port` defaults to `29999`, which is Symbol Gate's own Nostr approval kind: the
review URL is self-documenting and survives a restart, so it can be bookmarked
instead of hunted out of a terminal. Pass `--port 0` for an ephemeral port, which
is how a second `serve` runs alongside the first for another repository.

The application is where signing actually happens: the browser hands each
declaration to a NIP-07 extension, the extension prompts with the declaration text
itself, and the browser posts the signed events back. The CLI carries no server of
its own — the web crate is optional, and a binary built without it fails with
`invalid_argument` and says to rebuild with the feature or drive the review from
the command line.

## Environment

| Variable | Effect |
| --- | --- |
| `SYMBOL_GATE_HOME` | Root of user-local state. Unset, Symbol Gate uses the platform data directory plus `symbol-gate/`: `~/.local/share/symbol-gate` on Linux, `~/Library/Application Support/symbol-gate` on macOS, `%APPDATA%\symbol-gate` on Windows. |

`SYMBOL_GATE_HOME` is **trust-relevant, not merely a convenience.** It names the
directory the trust store and the signer configuration are read from, so whoever
sets it — including whoever writes a CI workflow — chooses where Symbol Gate looks
for its authority. `verify` refuses a trust source that resolves inside the
repository under review, which is what stops a checkout from pointing Symbol Gate
at its own committed `trusted_keys`. Read
[trust-model.md](trust-model.md#why-the-trusted-key-must-come-from-outside-repository-authority)
before setting it anywhere a repository can influence.

User-local layout:

```
$SYMBOL_GATE_HOME/
  trusted_keys                   user trust store
  signer.json                    signer configuration
```

Nothing about a review is user-local any more. There is no session, no decision
and no draft to keep: what is approved lives in the repository as signed events,
and what a reviewer has picked but not yet signed lives in one browser tab for as
long as that tab is open.

`signer.json` has one form:

```json
{"kind": "command", "argv": ["/usr/local/bin/approve-sign"], "timeout_secs": 300}
```

There is no key-path variant, because there is no path by which Symbol Gate could
use a secret key even if one were named.

A `command` signer receives the **unsigned** Nostr event as JSON on stdin, with the
contract version in `SYMBOL_GATE_SIGNER_CONTRACT` (currently `1`), and writes the
signed event as JSON to stdout. It must not alter `content`, `tags`, `kind`, or
`created_at`: the signature binds an id computed from all four, so re-serializing
any of them invalidates it.

Symbol Gate accepts only an event it can itself verify — it recomputes the id,
checks the kind, and checks the signature against the key the event reports. A
signer that returns something unverifiable fails with `signer_failed`, which is why
a substituted `signer.json` cannot forge an approval.

## Repository layout

```
.symbol-gate/
  policy.toml                          extraction policy; signed like a declaration
  approved/events/<three-words>.json   one signed approval event per file, append-only
  approved/index.json                  symbol path → its event files, note file, open question
  notes/<three-words>.md               symbol-owned Markdown, written by whoever answers
  work/                                extractor scratch; never in scope, never authority
```

Everything here is untrusted, including `approved/`. A stored event is a claim,
not an approval: anything with write access can put a file there. Only `verify`,
with a key from outside repository authority, turns one into an approval — and
only for a declaration whose current text the event's `content` matches byte for
byte.

The event store is append-only, and a filename is three ordinary words with no
structure in it. Nothing is derived from the name, so nothing has to be rewritten
when a declaration changes, two processes writing at once cannot collide, and a
name that carried a symbol path would have been impossible to write, impossible to
read, and wrong somewhere.

`index.json` is a convenience for finding files, never an authority: the events
are the evidence, and the index is rebuilt whenever it disagrees with them.

An event that matches no declaration is inert. It is not an error, it is not
cleaned up, and it approves nothing.

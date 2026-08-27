# CLI reference

```
symbol-gate init [--root PATH] [--preset ID]... [--source-root PATH]... [--force]
symbol-gate scan
symbol-gate status
symbol-gate review start
symbol-gate review list
symbol-gate review approve <item-id>
symbol-gate review unapprove <item-id>
symbol-gate review feedback <item-id> <message>...
symbol-gate review clear-feedback <item-id>
symbol-gate review sign [--baseline] [--policy-change] [--signer-command ARGV...]
symbol-gate feedback list
symbol-gate feedback export
symbol-gate notes path <symbol-key>
symbol-gate notes show <symbol-key>
symbol-gate notes edit <symbol-key> --body-file PATH [--if-unchanged SHA256]
symbol-gate notes migrate <from-symbol-key> <to-symbol-key>
symbol-gate label set <symbol-key> [value]...
symbol-gate label clear <symbol-key>
symbol-gate label list [--symbol SYMBOL_KEY]
symbol-gate verify (--trusted-key PATH | --trusted-store) [--min-sequence N] [--expect-surface DIGEST]
symbol-gate trust add <pubkey-path>
symbol-gate trust list
symbol-gate signer set --command ARGV...
symbol-gate serve [--port PORT] [--no-open]
symbol-gate review                       # same as serve, with a browser
```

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
{"schema_version": 1, "command": "review approve", "result": { "…": "…" }}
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
command as typed, including its subcommand: `"review approve"`, `"feedback list"`,
`"notes path"`, `"verify"`.

`code` is a stable snake_case string from the table below. **Never parse
`message`** — it is human-readable, non-localized prose that may be reworded.
`details` is an array of single-key objects, each naming one identifier the caller
can act on:

| Detail | Meaning |
| --- | --- |
| `{"file": "…"}` | A repository-relative source path implicated in the failure. |
| `{"symbol": "…"}` | A canonical symbol key. |
| `{"item": "…"}` | A review item id. |
| `{"extractor": "…"}` | A configured extractor id. |
| `{"note": "…"}` | Free-form supplementary context, such as a truncation count. |

An error attaches at most 50 file details, followed by a `note` detail counting the
remainder.

Without `--json`: success renderings go to stdout, errors and progress to stderr.
A failure prints `error [<code>]: <message>` followed by one indented line per
detail. Exit codes are identical either way.

A usage error — an unknown flag, a missing argument, a malformed symbol key — is an
ordinary `invalid_argument` failure with exit code `1`, in the JSON envelope when
`--json` was given. A `--json` caller never has to parse a help screen, and no
argument mistake can be mistaken for an exit code that carries meaning in CI.

## Exit codes

The mapping is `ErrorCode::exit_code()` in `crates/symbol-gate-core/src/error.rs`
and is part of the CI contract. Exit `0` means success.

| Exit | Meaning | Codes |
| --- | --- | --- |
| `0` | Success | — |
| `1` | Operational failure | `io`, `malformed`, `invalid_argument`, `session_missing`, `item_not_found`, `signer_failed` |
| `2` | Unapproved, unreviewable, or stale state | `surface_mismatch`, `not_ready_to_sign`, `summary_missing`, `session_stale`, `note_stale` |
| `3` | Extraction or coverage failure | `coverage_uncovered`, `coverage_duplicate_claim`, `coverage_unindexed`, `coverage_unsupported`, `extraction_failed`, `extraction_incomplete` |
| `4` | Approval evidence failure | `signature_invalid`, `signer_untrusted`, `trusted_key_missing`, `approval_evidence_invalid`, `repository_mismatch`, `approval_stale`, `no_baseline` |
| `5` | Configuration failure | `policy_invalid`, `policy_changed`, `not_initialized`, `already_initialized` |

The grouping is what a CI script needs: `2` means a human must act, `3` means the
toolchain could not see the repository, `4` means the evidence is not acceptable,
`5` means the setup is wrong. Only `surface_mismatch` means the source and the
approval genuinely disagree.

All 28 codes:

| Code | Exit | Meaning |
| --- | --- | --- |
| `not_initialized` | 5 | `.symbol-gate/policy.toml` is missing here and in every parent. |
| `already_initialized` | 5 | Configuration exists and destructive replacement was refused. |
| `policy_invalid` | 5 | Policy is malformed, unsupported, or internally inconsistent. |
| `policy_changed` | 5 | Current policy no longer matches the signed policy digest. Includes extractor version drift. |
| `coverage_uncovered` | 3 | An in-scope source file is claimed by no configured extractor. |
| `coverage_duplicate_claim` | 3 | An in-scope source file is claimed by more than one extractor. |
| `coverage_unindexed` | 3 | A claimed source file was not reported as processed by its extractor. |
| `coverage_unsupported` | 3 | Policy requires a coverage class the extractor cannot supply. |
| `extraction_failed` | 3 | Extractor process failed, timed out, or emitted malformed output. |
| `extraction_incomplete` | 3 | Required canonical metadata was absent from a candidate. |
| `no_baseline` | 4 | No signed baseline exists yet. |
| `session_missing` | 1 | No review session. Run `review start`. |
| `session_stale` | 2 | The caller's expected session revision is behind the persisted one. Re-read and retry. |
| `note_stale` | 2 | A symbol note changed since the caller last read it. |
| `not_ready_to_sign` | 2 | Items are pending, carry unresolved feedback, or are incomplete. |
| `item_not_found` | 1 | The requested review item is not in the current session. |
| `summary_missing` | 2 | A context-bearing symbol lacks its required one-line summary. |
| `signer_failed` | 1 | The external signer failed or returned an unusable result. |
| `signature_invalid` | 4 | A signature is malformed or does not verify against the statement bytes. |
| `signer_untrusted` | 4 | The signature verifies but the key is outside the trusted set. |
| `trusted_key_missing` | 4 | No trusted key was supplied from outside repository authority. |
| `approval_evidence_invalid` | 4 | Stored evidence is malformed, incomplete, non-canonical, or self-inconsistent. |
| `repository_mismatch` | 4 | Evidence belongs to a different repository identity. |
| `approval_stale` | 4 | Approval is older than the caller-required sequence. |
| `surface_mismatch` | 2 | The freshly built surface differs from the signed surface. |
| `io` | 1 | Filesystem or process I/O failure. |
| `malformed` | 1 | Malformed persisted JSON or TOML not otherwise classified. |
| `invalid_argument` | 1 | Unusable argument combination, including every usage error. |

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
| `--preset <ID>` | Extractor preset to configure. Repeatable. Detected when omitted. |
| `--source-root <PATH>` | Repository-relative source root to put in scope. Repeatable. Detected when omitted. |
| `--force` | Replace an existing configuration instead of refusing. |

```json
{
  "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
  "policy_path": ".symbol-gate/policy.toml",
  "roots": ["crates"],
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
  "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
  "surface_digest": "b9100b4182dfa6b666fd7aead1c8c51ac0aa57d5664ed55c6e08ade3ab742abc",
  "policy_digest": "635a6e0739fed231d747d62bbe57910fcb188e90994f10469604a6e610a09a34",
  "symbols": 47,
  "files": 8,
  "resolved_versions": { "rust": "rust-analyzer 1.96.0" },
  "diagnostics": []
}
```

`resolved_versions` reports what each extractor's executable actually identified
itself as. It matched `pinned_version`, or the scan would have failed with
`policy_changed`.

Also writes an inspection-only sidecar of source locations to
`.symbol-gate/work/`. That sidecar is never authority: `verify` ignores it.

### `status`

Rebuilds the current surface and reports the repository's standing against its
**stored** approval evidence.

```json
{
  "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
  "approved": false,
  "approval": {
    "format_version": 1,
    "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
    "approval_kind": "baseline",
    "policy_sha256": "635a6e…",
    "surface_sha256": "b9100b…",
    "sequence": 1,
    "signer_hint": "SHA256:2xN0mCgS8Ol0jWq0oZ0h4l0J1vQ0m0S8w2r4A6b8C0E",
    "approved": [
      {
        "key": "rust::pkg:nmp/mod:relay/struct:RelayUrl",
        "kind": "struct",
        "name": "RelayUrl",
        "operation": "added",
        "shape": { "form": "type_decl" },
        "summary": "A validated relay endpoint."
      }
    ]
  },
  "surface_digest": "9f2c1a…",
  "policy_digest": "635a6e…",
  "approval_kind": "change",
  "added": 2,
  "removed": 0,
  "changed": 1,
  "covered_files": 8,
  "session_revision": 3,
  "readiness": {
    "ready": false,
    "pending": ["item-c6aad8058396f1f0fc145eec55cdb132"],
    "feedback_requested": [],
    "incomplete": []
  },
  "note": "status compares source against stored approval evidence; it does not check a signature. Run `symbol-gate verify --trusted-key <path>` for that."
}
```

**`status` is not verification.** It compares source against evidence already in
the repository and never consults a trusted key, so `approved: true` means "the
files in this repository agree with each other". `verify` is what establishes that
a trusted key signed them. The `note` field says so in the output, every time.

`approval_kind` is what signing *now* would produce. `session_revision` and
`readiness` are present only when a session exists.

### `review start`

Rescans and derives a session containing exactly one item per diff item. Prior
decisions carry over only where the item digest is byte-identical; feedback on a
superseded item is carried as context, never as a decision. Persists to user-local
state.

### `review list`

Prints the current session without scanning. Fails with `session_missing` when
none has been derived.

Both `review start` and `review list` return the full session plus its readiness:

```json
{
  "schema_version": 1,
  "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
  "approval_kind": "change",
  "previous_surface_digest": "b9100b…",
  "current_surface_digest": "9f2c1a…",
  "policy_digest": "635a6e…",
  "revision": 3,
  "items": [ { "…": "one per diff item" } ],
  "readiness": {
    "ready": false,
    "pending": ["item-c6aad8058396f1f0fc145eec55cdb132"],
    "feedback_requested": [],
    "incomplete": []
  }
}
```

The session's own fields are flattened into the result; `readiness` sits alongside
them. `revision` is a monotonic counter incremented on every mutation and every
re-derivation, for clients detecting a concurrent change; a mutation naming an
older revision fails with `session_stale`. It carries no authority over approval, which binds
to an exact item digest. The full item shape is in
[canonical-surface.md](canonical-surface.md#the-review-session-user-local).

Human output is one line per item:

```
3 items, surface 9f2c1a000000
item-c6aad8058396f1f0fc145eec55cdb132  changed  pending    rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl
item-de67ee0404ed10c4c219feccab8b2281  added    pending    rust::pkg:nmp-query/mod:missing_summary/struct:UndocumentedBudget  [needs summary]
```

### `review approve <item-id>`

Records approval for exactly one item digest. Nothing else is approved: not
descendants, not ancestors, not siblings, not similarly named symbols. There is no
inherited approval anywhere in Symbol Gate.

Fails with `item_not_found` for an unknown id, and with `summary_missing` for an
item whose completeness is `missing_summary`.

### `review unapprove <item-id>`

Withdraws an approval, returning that one item to `pending`. It touches exactly
the item named — it is not a general undo — and the surface stays unapproved until
the item is decided again.

An item that is not currently approved cannot be unapproved: a pending or
feedback-requested item fails with `invalid_argument` (exit `1`) naming its actual
state, rather than being quietly re-marked pending.

### `review feedback <item-id> <message>...`

Attaches reviewer feedback, moving the item to `feedback_requested` and blocking
signing until it is cleared. Remaining words are joined with single spaces, so
quoting is optional.

### `review clear-feedback <item-id>`

Withdraws feedback, returning the item to `pending`. Clearing is not approval.

All four decision commands — `approve`, `unapprove`, `feedback`, and
`clear-feedback` — return the new state of that one item:

```json
{
  "item_id": "item-c6aad8058396f1f0fc145eec55cdb132",
  "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
  "operation": "changed",
  "decision": "approved",
  "item_digest": "c6aad8058396f1f0fc145eec55cdb132c3ac5ec116a454809c9ac93a7fb093dd",
  "note_path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
  "readiness": {
    "ready": true,
    "pending": [],
    "feedback_requested": [],
    "incomplete": []
  }
}
```

### `review sign`

```
symbol-gate review sign [--baseline] [--policy-change] [--signer-command ARGV...]
```

Rescans, rechecks readiness, refuses a stale session, signs the canonical approval
statement, and stores the evidence atomically.

Readiness requires **every** current item explicitly approved for its exact digest,
**no** item carrying unresolved feedback, and **no** item incomplete for a missing
summary. Otherwise `not_ready_to_sign`, exit `2`.

| Flag | Effect |
| --- | --- |
| `--baseline` | Adopt the current surface as this repository's first signed baseline. Required to sign a repository with no approval evidence — without it the first signature fails with `no_baseline`, exit `4` — and refused with `invalid_argument` once a baseline exists. |
| `--policy-change` | Sign an extraction-policy change that no review item covers. |
| `--signer-command <ARGV>...` | Sign by running this command. Consumes the rest of the line, so put it last. |

Adopting an existing repository is explicit in both directions: a first signature
without `--baseline` is refused, and `--baseline` on an already approved repository
is refused as `invalid_argument`.

**The extraction policy is signed, but it is not reviewed symbol by symbol.** The
diff compares surfaces, so a policy edit that changes no declaration produces zero
review items and a session that is vacuously ready. Signing it would bind a new
`policy_sha256` with nothing shown to anyone.

So when the current policy digest differs from the one the stored approval binds,
signing is refused with `policy_changed` (exit `5`) unless `--policy-change` says
you meant it. Two edits make that worth a gate rather than a convenience:
`unindexed_files = "allow_unreported"` turns a coverage failure into silence, and
`env` injects environment into a process that runs on every `verify`. Both are
invisible to a reviewer looking at an empty diff.

One signature covers both digests; there is no separate policy approval. Symbol
Gate stores only the approved policy's *digest*, not the document, so it can report
that the policy moved but cannot by itself say which fields did.

Signer selection is command line first, then the user-local `signer.json`. **Nothing
in the repository may choose how an approval is signed.** With neither, signing
fails with `invalid_argument`.

```json
{
  "statement": {
    "format_version": 1,
    "repository_id": "sg-4b1d0f7a9c2e5d6180f3a4b5c6d7e8f9",
    "approval_kind": "change",
    "policy_sha256": "635a6e…",
    "surface_sha256": "9f2c1a…",
    "previous_surface_sha256": "b9100b…",
    "sequence": 2,
    "signer_hint": "SHA256:2xN0mCgS8Ol0jWq0oZ0h4l0J1vQ0m0S8w2r4A6b8C0E",
    "approved": [
      {
        "key": "rust::pkg:nmp/mod:relay/struct:RelayUrl",
        "kind": "struct",
        "name": "RelayUrl",
        "operation": "changed",
        "shape": { "form": "type_decl" },
        "summary": "A validated relay endpoint."
      }
    ]
  },
  "surface_digest": "9f2c1a…",
  "sequence": 2,
  "signer_fingerprint": "SHA256:2xN0mCgS8Ol0jWq0oZ0h4l0J1vQ0m0S8w2r4A6b8C0E"
}
```

### `feedback list`

Every unresolved reviewer concern in the current session.

```json
{
  "records": [
    {
      "item_id": "item-883d467b59fcb6e793113163c04bc7ef",
      "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
      "ancestors": ["rust::pkg:nmp-nip29/mod:relay"],
      "message": "Say what it is, not what was done to it.",
      "item_digest": "883d467b59fcb6e793113163c04bc7efed6ad144d47914bb7ccadb7fb2f5b6bb",
      "note_path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
      "current": true
    }
  ]
}
```

Written for agents. See [agents.md](agents.md).

### `feedback export`

Writes the same records to `.symbol-gate/feedback/current.json` for remote or
sandboxed agents that cannot run the CLI.

```json
{
  "path": ".symbol-gate/feedback/current.json",
  "record_count": 1,
  "surface_digest": "9f2c1a…",
  "note": "the export is a collaborative convenience for coding agents; editing or deleting it never clears reviewer feedback and never approves anything."
}
```

### `notes path <symbol-key>`

Reports where a symbol's note lives, without creating it.

```json
{
  "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
  "path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
  "exists": true,
  "content_digest": "3c1f…",
  "known_symbol": true,
  "known_symbol_evidence": "the approved surface or the current review session"
}
```

`content_digest` is the SHA-256 of the note file's exact bytes, absent when the
note does not exist. Use it as an ETag for `notes edit --if-unchanged`.

`known_symbol` says whether the key appears in the evidence named by
`known_symbol_evidence`. Resolving a note path deliberately does **not** rerun
extractors — an agent may call it per symbol — so the answer is a claim about
stored evidence, not about a freshly built surface. A key nothing knows about still
resolves to a path, because a note is keyed by the string as given; the human
rendering prints a warning.

The symbol key is validated as `<language>::<segment>/…`. A mistyped key is a usage
error rather than a note filed under a hash of nonsense.

### `notes show <symbol-key>`

Prints a symbol's note body. Same shape plus `body`, both absent when the note does
not exist. A note that exists but is garbled is an error (`malformed`), never an
empty note.

### `notes edit <symbol-key> --body-file PATH [--if-unchanged SHA256]`

Replaces a note's body with the contents of a file; `-` reads stdin. Front matter
is rewritten from the key, so a mangled header is repaired rather than propagated.

`--if-unchanged` takes the `content_digest` reported by `notes path` or
`notes show` and refuses the write unless the note's current bytes still hash to
it, failing with `note_stale` (exit `2`) otherwise. Without it the write is
unconditional, so two writers can silently overwrite each other.

```json
{
  "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
  "path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
  "content_digest": "8ab3…",
  "body_bytes": 74
}
```

### `verify`

```
symbol-gate verify (--trusted-key PATH | --trusted-store) [--min-sequence N] [--expect-surface DIGEST]
```

Freshly rebuilds the surface and accepts the repository only when valid signed
evidence from a trusted key matches it exactly. Requires no network access and no
GitHub API.

| Flag | Effect |
| --- | --- |
| `--trusted-key <PATH>` | A file of Nostr public keys: `npub1…` or 64 lowercase hex, one per line, `#` comments allowed. |
| `--trusted-store` | Accept approvals from the user-local trust store. Opt-in on every invocation. |
| `--min-sequence <N>` | Refuse an approval whose statement `sequence` is below `N`. |
| `--expect-surface <DIGEST>` | Require the approved surface digest to equal this exact value. |

**A trust source must be named on every invocation.** Exactly one of
`--trusted-key` and `--trusted-store`: neither is `trusted_key_missing` (exit `4`),
both is `invalid_argument`. There is no fallback.

The user-local store is not a default because it is shared by every repository on
this machine, and an extractor is a repository-configured command that runs
unsandboxed as you. Scanning one hostile repository can leave a key in that store,
and a silent fallback would let that key authorize a later `verify` of an unrelated
repository. `--trusted-store` says you meant that store.

> `--trusted-store` currently fails with `trusted_key_missing` even when the store
> holds a usable key: the CLI loads it through the unnamed path that the core then
> refuses. Use `--trusted-key <path>` until that is fixed.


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
  "surface_digest": "a0154934be8088cc3086874e0d114fe894689ab3350d46300ed9679c803f23ff",
  "policy_digest": "12aecc20bf9a82e840b05af56305f0c1c6cf52f8f217abb909eafd59da3ca67f",
  "sequence": 1,
  "signature": {
    "fingerprint": "npub1cqw3d2zukxu95s83pyd9wpmp9esns03z4c8hscrcx2ukgl5g9zxq82rgyk",
    "namespace": "kind 29999 / symbol-gate",
    "trusted_key_source": "/etc/symbol-gate/trusted_keys:1"
  },
  "covered_files": 8,
  "proof_note": "The authorized secret key signed this exact canonical surface and policy. This proves key possession, not that any particular person or account reviewed the change."
}
```

This result carries its own `schema_version` inside the envelope's `result`,
because the verification document is a core library type that a consumer may store
independently of the CLI envelope.

`trusted_key_source` reports where the accepted key came from, as `<path>:<line>`,
so an operator can see which trust root — and which key in it — decided the
outcome. `proof_note` is the honest claim, shipped
in the output rather than left to the reader.

On `surface_mismatch` (exit `2`) the failure names the symbols responsible rather
than only reporting that digests differ.

### `label set <symbol-key> [value]...` / `label clear` / `label list`

Attaches signed labels to one exact symbol, replacing whatever it carried.
`label set` with no values clears them, exactly like `label clear`. Values are
sorted and deduplicated before they are written. `label list` shows every labelled
symbol in the policy, or just one with `--symbol`.

A label lives in the signed policy **and** in the labelled symbol's canonical
content, so editing one has two consequences at once, and the output says so every
time rather than leaving them to be discovered from a failing `verify`:

```json
{
  "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
  "values": ["public-api", "wire-format"],
  "policy_digest": "a3cf0c037b3e96ad9085255b8d1c0ac80b9e0c05eb82580f3d97d2a9290abd36",
  "session_revision": 76,
  "reopened_items": ["item-d608658fc8cdc9f6e10ac2c27d57234e"],
  "readiness": {
    "ready": false,
    "pending": ["item-d608658fc8cdc9f6e10ac2c27d57234e"],
    "feedback_requested": [],
    "incomplete": []
  },
  "note": "a label is part of the signed policy: the policy digest moved, so `verify` answers policy_changed until this is signed, and the labelled symbol reopens for review. One signature covers both digests. A label annotates one exact symbol and never creates a parent or a grouping."
}
```

The policy digest moves, so `verify` answers `policy_changed` until the change is
signed; and the labelled symbol reopens for review, listed in `reopened_items`. One
signature covers both. `label set` refuses a key that is not in the current
surface.

A label never creates a parent, a grouping, or a node of any kind. Labelling three
packages `groups` does not create a `groups` layer.

### `trust add <pubkey-path>` / `trust list`

Manage the user-local trust store. Repository contents never name a trusted key.

`trust add` appends any key not already present, leaving existing lines alone:

```json
{
  "trust_store": "/home/you/.local/share/symbol-gate/trusted_keys",
  "added": ["SHA256:2xN0mCgS8Ol0jWq0oZ0h4l0J1vQ0m0S8w2r4A6b8C0E"],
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
key, so the only thing it can record is *who to ask*. In this build the signer
command is the only way to sign: the intended browser path, NIP-07 in the review
web application, is a separate change that has not landed — see
[scope.md](scope.md#no-browser-ui-in-this-change).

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
subcommand is `serve` with a browser window. `--port` picks a port; an ephemeral
one is chosen when it is omitted. `--no-open` suppresses the browser.

**A default build cannot serve anything.** The web application is a separate
change, and the CLI carries no server of its own: these commands exist behind an
optional `web` feature that is not wired to a crate in this build, so they fail
with `invalid_argument` and say to rebuild with the feature or drive the review
from the command line. See [scope.md](scope.md#no-browser-ui-in-this-change).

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
  repos/<id-hash>/session.json   review state (never authority)
  trusted_keys                   user trust store
  signer.json                    signer configuration
```

`<id-hash>` is the first 32 hex characters of the SHA-256 of the `repository_id`,
so the directory name is a safe path component on every platform.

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
checks the kind and marker tag, and checks the signature against the key the event
reports. A signer that returns something unverifiable fails with `signer_failed`,
which is why a substituted `signer.json` cannot forge an approval.

## Repository layout

```
.symbol-gate/
  policy.toml                  signed extraction policy
  approved/surface.json        the approved canonical surface
  approved/statement.json      the exact signed bytes
  approved/statement.event.json  signed Nostr event, kind 29999, never published
  notes/<32-hex>.md            symbol-owned Markdown notes
  feedback/current.json        collaborative feedback export
  work/                        extractor scratch; never in scope, never authority
```

Everything here is untrusted. `approved/` is believed only after a signature from
an externally trusted key says so.

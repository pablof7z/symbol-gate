# Working with Symbol Gate as a coding agent

You are reading this because a repository you are editing is gated on its declared
symbol surface. A human reviewer approves every added, removed, or changed name,
and where they want something different they leave feedback attached to that exact
symbol. Your job is to read that feedback, change the source, and confirm the
change landed.

A handful of commands and one file type are all you need.

## The hard boundary

**Editing notes or the feedback export creates no approval and clears no reviewer
feedback.**

You have write access to everything under `.symbol-gate/`. Nothing you write there
advances the gate. Specifically:

- Writing `.symbol-gate/approved/surface.json`, `statement.json`, or
  `statement.event.json` produces evidence that fails verification. The signature
  is made by a Nostr secret key you do not have, over exact bytes. Editing the
  event's `content` breaks its recomputed id; editing `statement.json` splits it
  from the event that signs it; signing with your own key is an untrusted signer.
- Deleting or rewriting `.symbol-gate/feedback/current.json` changes nothing. It is
  a copy for you. Authoritative feedback is user-local, and the reviewer still has
  it.
- Editing a note under `.symbol-gate/notes/` is welcome and useful, and moves no
  item out of `pending` or `feedback_requested`.
- Editing `.symbol-gate/policy.toml` changes the policy digest, so verification
  fails with `policy_changed` until a human re-signs.

The way to resolve feedback is to change the source so the symbol is what the
reviewer asked for. There is no other way, and attempting one wastes a cycle and
shows up as a failed verification.

## The JSON envelope

Every command under `--json` prints exactly one value on stdout, success or
failure, and nothing else. Progress text is suppressed rather than redirected.

```json
{"schema_version": 1, "command": "feedback list", "result": { "…": "…" }}
```

```json
{"schema_version": 1, "command": "scan", "error": {"code": "extraction_failed", "message": "…", "details": [{"extractor": "rust"}]}}
```

Three keys, always. `command` is the command as typed, including its subcommand.
Branch on `error.code`, never on `error.message`. A failure also sets a non-zero
exit code — see [reading errors](#reading-errors).

Everything below reads the payload as `.result`.

## Reading feedback

```sh
symbol-gate feedback list --json
```

```json
{
  "schema_version": 1,
  "command": "feedback list",
  "result": {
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
}
```

Field by field:

| Field | What it means for you |
| --- | --- |
| `item_id` | The review item's stable id, `item-` plus 32 hex characters — the first half of `item_digest`. Quote it when you report what you did. |
| `symbol_key` | Exactly which declaration the feedback is about. Read it right to left: the last segment is the symbol, the ones before it are its real parents. Here: a struct named `RelayUrl`, in module `relay`, in package `nmp-nip29`. |
| `ancestors` | The ancestors that exist as their own symbols, nearest first. Shorter than the key's textual chain — a package segment usually has no node of its own — so use the key for the full path and this for context. |
| `message` | What the reviewer wants. Ordinary prose. Read it literally. |
| `item_digest` | The exact content the feedback is attached to, and the thing that must change. See [confirming your change](#confirming-your-change). |
| `note_path` | Repository-relative path of this symbol's Markdown note. It may not exist yet. |
| `current` | `true` when the feedback still applies to the symbol as it stands now. `false` means the symbol has already changed since the reviewer wrote it — historical context, not a live request. **Act on `current: true` records.** |

There is no separate "get feedback for one symbol" command. Filter the records by
`symbol_key`.

Sandboxed, without the CLI? Read `.symbol-gate/feedback/current.json`, which holds
the same records under the same schema, plus `repository_id` and `surface_digest`.
It is written by `symbol-gate feedback export` and may be stale; the CLI is
authoritative between the two.

## Symbol notes

Each canonical symbol may have one Markdown note. Notes are for durable reasoning:
why a name is what it is, what was considered and rejected, what a reviewer
explained last time. They persist across scans and reviews. They are not signed and
are not part of the surface.

### Locating and reading

```sh
symbol-gate notes path 'rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl' --json
```

```json
{
  "schema_version": 1,
  "command": "notes path",
  "result": {
    "symbol_key": "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
    "path": ".symbol-gate/notes/a0cf17473376af04db3acf51aeed3b9f.md",
    "exists": true,
    "content_digest": "24808b15b21823b7341fd117ba6f810d7e064cf632bbca4acc1594064066d50c",
    "known_symbol": true,
    "known_symbol_evidence": "the approved surface or the current review session"
  }
}
```

Quote the key in your shell: it contains `:` and `/`, and may contain `#`. A
mistyped key is a usage error, not a note filed under a hash of nonsense.

`known_symbol: false` means the key is in neither the approved surface nor the
current session. The path still resolves — a note is keyed by the string as given —
but check for a typo before writing there. This check deliberately does not rerun
extractors, so it is cheap enough to call per symbol.

`symbol-gate notes show <key> --json` returns the same fields plus `body`.

### Writing

Use the command. Do not write the file yourself.

```sh
symbol-gate notes edit 'rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl' \
  --body-file note.md \
  --if-unchanged 24808b15b21823b7341fd117ba6f810d7e064cf632bbca4acc1594064066d50c \
  --json
```

`--body-file -` reads the body from stdin. The body replaces everything after the
front matter, byte for byte.

**Always pass `--if-unchanged` with the `content_digest` you read.** If the note
changed since you read it — a reviewer edited it, another agent wrote to it — the
write fails with `note_stale` instead of destroying their text. Re-read, merge, and
retry. Without the flag you overwrite unconditionally.

`notes edit` rewrites the front matter from the key, so you cannot corrupt it and
you do not need to reproduce it. That is why writing the file directly is worse:
the three front matter entries must be exactly right, in exactly that order, with a
`key_hash` matching the `symbol_key`, or the note is rejected as malformed and the
reviewer sees an error instead of your prose.

For reference, the format is:

```markdown
---
schema_version: 1
symbol_key: "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl"
key_hash: "a0cf17473376af04db3acf51aeed3b9f"
---

Kept as a value type so a relay set is a plain `Vec<RelayUrl>`.
```

Never rename or move a note file. The filename stem is a hash of the symbol key,
and a note filed under the wrong stem is rejected.

When a symbol is renamed, its old note stays on disk as history and the new key
starts with no note. Symbol Gate never assumes a removal plus an addition was a
rename.

## Confirming your change

Feedback is attached to an `item_digest`, a hash over the item's operation, symbol
key, and exact before/after canonical content. **The digest moving is the mechanical
proof that your edit reached the surface.** A change that does not move it did not
change anything the reviewer is looking at.

The loop:

```sh
# 1. Read what is being asked.
symbol-gate feedback list --json > /tmp/feedback.json

# 2. Note the digest of the item you are about to work on.
jq -r '.result.records[] | select(.current) | "\(.item_id) \(.item_digest) \(.symbol_key)"' /tmp/feedback.json
# item-883d467b59fcb6e793113163c04bc7ef  883d467b59fcb6e79311…  rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl

# 3. Change the source. Not .symbol-gate/ — the source.
#    Here: the reviewer wants the type's doc comment rewritten.

# 4. Rescan, so the surface reflects the source.
symbol-gate scan --json

# 5. Confirm the digest moved.
symbol-gate review start --json \
  | jq -r '.result.items[]
           | select(.symbol_key == "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays")
           | "\(.id) \(.digest) \(.decision)"'
```

Use `review start` rather than `review list` at step 5: `list` prints the persisted
session without scanning, so it can still show the pre-edit state. `start` rescans
and re-derives.

Three outcomes, and they mean different things:

**The digest changed.** Your edit reached the surface. The item is now a different
item, back in `pending`, and the reviewer will see it fresh. The old feedback stays
attached to the old digest and reappears as `carried_feedback` on the new item —
context for the reviewer, not a decision, and not a blocker.

**The digest is unchanged.** Your edit did not touch anything canonical. The most
common cause is editing a function body, a comment that is not the first
documentation paragraph, or formatting — none of which are in the surface. Read
`changed_fields` on the item to see which fields the reviewer is actually looking
at, and change one of those.

**The symbol key is gone from the session.** You renamed or moved the declaration.
That is one `removed` item plus one `added` item, not a change. Both are new review
work. If a rename is what the reviewer asked for, say so in your report so they are
not surprised by a removal.

## What changes the surface

Worth knowing before you edit, so you do not waste a cycle:

**Changes the surface:** a declared name; a declaration's real parent; its kind; its
visibility; the first non-empty paragraph of its documentation; a signed label; a
parameter's position; a declared type, return type, or variant payload; declaration
modifiers; generic bounds; whether a declaration is source-authored or generated.

**Does not change the surface:** function and method bodies; formatting and line
breaks; file names, file paths, and line numbers; comments that are not the
extracted summary paragraph; Git history, commits, and rebases; anything under
`.symbol-gate/`.

## Required summaries

A new or changed **context-bearing** symbol — package, module, namespace, struct,
class, enum, union, interface, trait, type alias — must have a one-line summary
taken from its source documentation. Without one, its review item is marked
incomplete and the reviewer **cannot approve it**, no matter how much they want to.
`review list` flags these as `[needs summary]`.

If you add a public type, write its doc comment in the same edit. The summary is
the first non-empty prose paragraph of the attached documentation, normalized to
one line. A package with no documentation may fall back to its manifest
description.

Fields, methods, variants, and parameters do not require summaries; their parents
and types supply the context.

Do not write a summary into a note and expect it to count. Notes are not the
surface. The summary must be in the source documentation.

## Commands you can run

| Command | Use |
| --- | --- |
| `symbol-gate feedback list --json` | Read every unresolved feedback record. |
| `symbol-gate notes path <key> --json` | Locate a symbol's note and read its content digest. |
| `symbol-gate notes show <key> --json` | Read a note's body. |
| `symbol-gate notes edit <key> --body-file PATH --if-unchanged D --json` | Replace a note's body safely. |
| `symbol-gate notes migrate <from> <to> --json` | Copy a note to a renamed symbol, preserving the original. |
| `symbol-gate scan --json` | Rebuild the current surface after editing source. |
| `symbol-gate status --json` | See how the current surface differs from the stored approval. |
| `symbol-gate review start --json` | Re-derive the session and read every item with its current digest. |
| `symbol-gate review list --json` | Read the persisted session without scanning. |

`-C <path>` runs any of them as if from another directory.

## Commands that are not yours

`review approve`, `review unapprove`, `review clear-feedback`, `review sign`,
`label set`, `label clear`, `trust add`, `signer set`, and `verify` belong to the
reviewer. `sign` needs a private key you do not have; `label` edits the signed policy, which
invalidates the current approval until a human re-signs; `verify` requires the
human to name a trust source, and one named from inside the repository is refused;
the rest write reviewer-local state or the trust store, which is the one thing
standing between a repository and self-approval. Running them on the reviewer's
behalf is not something to attempt.

## Reading errors

Under `--json`, every failure is one object on stdout with a non-zero exit code.
Branch on `error.code`. The ones you will hit:

| Code | Exit | What to do |
| --- | --- | --- |
| `coverage_uncovered` | 3 | You added a source file no extractor claims. Either it belongs to a configured language and the extractor's `claims` need widening, or it should be excluded. Both are policy edits needing a human re-signature — report it, do not edit the policy. |
| `coverage_unindexed` | 3 | The indexer never processed a file it claims. Usually a new crate missing from the workspace, or a file outside `tsconfig.json`. Fix the project configuration. |
| `extraction_failed` | 3 | The indexer failed. Its stderr is in `message` — often your source does not compile or type-check. Fix that first. |
| `summary_missing` | 2 | A context-bearing symbol needs a doc comment. Write one in the source. |
| `note_stale` | 2 | The note changed since you read it. Re-read, merge, retry with the new digest. |
| `session_missing` | 1 | No session has been derived. Run `review start`. |
| `policy_changed` | 5 | Something changed the policy or an indexer version. Report it; it needs a human re-signature. |
| `not_initialized` | 5 | You are not inside a repository with `.symbol-gate/policy.toml`. |
| `invalid_argument` | 1 | A usage error — including a malformed symbol key. |

Full table: [cli.md](cli.md#exit-codes).

## Reporting back

When you finish a feedback item, a useful report says: the `item_id` you addressed,
what you changed in the source, the digest before and after, and whether the item
is now pending or has become a removal plus an addition. That is what lets the
reviewer confirm your work in one glance instead of re-deriving it.

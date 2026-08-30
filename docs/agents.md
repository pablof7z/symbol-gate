# Working with Symbol Gate as a coding agent

You are reading this because a repository you are editing is gated on its declared
symbol surface. A human reviewer signs each declaration — the name, the kind, the
visibility, and everything written inside it. Where they cannot tell what a
declaration is for, they ask, and you answer.

Two facts do most of the work:

**What is signed is the declaration, never the documentation.** So writing a doc
comment, an example, or a note can never invalidate a signature. That is what lets
the question-and-answer loop terminate instead of undoing itself.

**Approval is derived per symbol, never recorded.** There is no session, no review
item, no approve step, and no decision sitting anywhere to be advanced or
retracted. A symbol is approved when a trusted key has signed exactly its current
declaration, recomputed on every run.

If you are writing doc comments, summaries, or examples, read
[`.claude/skills/symbol-gate/SKILL.md`](../.claude/skills/symbol-gate/SKILL.md).
It is the working guidance — accepted syntax per language, what makes a summary
worth reading, and what an example has to satisfy. This document covers the
commands and the boundary; it does not repeat the skill.

## The hard boundary

**Nothing you write under `.symbol-gate/` creates an approval.**

You have write access to all of it. None of it advances the gate:

- Writing an event into `.symbol-gate/approved/events/` produces evidence that
  fails verification. Each event is signed by a Nostr secret key you do not have,
  over exact bytes; editing `content` breaks the recomputed id, and signing with
  your own key is an untrusted signer.
- Editing `.symbol-gate/approved/index.json` changes which files are consulted,
  not whether their signatures verify.
- Editing a note under `.symbol-gate/notes/` is welcome and useful, and approves
  nothing.
- Editing `.symbol-gate/policy.toml` moves the policy digest, so verification
  fails with `policy_changed` until a human re-signs. Report it; do not edit it.

The way to get a declaration approved is to make it something a reviewer will
sign, and then let them sign it. There is no other way, and attempting one shows
up as a failed verification.

## Answering a question

This is the whole agent-facing interface.

```sh
symbol-gate feedback
```

```
nmp_query::query::filters::Scope — "what happens when Relays is empty?"
  write to .symbol-gate/notes/plain-cobalt-kettle.md
```

Write Markdown into the path it gives you, with an ordinary file write. There is no
API, no protocol, and nothing mediating it.

Under `--json`:

```json
{
  "schema_version": 1,
  "command": "feedback",
  "result": {
    "open": [
      {
        "symbol": "nmp_query::query::filters::Scope",
        "question": "what happens when Relays is empty?",
        "note_path": ".symbol-gate/notes/plain-cobalt-kettle.md"
      }
    ]
  }
}
```

Three rules:

**Take the path from the command.** Note file names are three words and carry no
structure. Nothing is derived from the symbol, so there is no path to compute and
guessing one writes into a file nobody reads.

**Append when asked again.** The reviewer may not understand the first answer. Add
to the same file rather than replacing it — the note accumulates until they
understand the symbol well enough to sign it.

**It prints nothing when nothing was asked**, and exits 0, so it is safe in a loop.

A question stops being listed once the note file exists and is newer than the
question. There is no status field, no resolution state, and no command to clear
one — being answered is a fact about the filesystem rather than something someone
has to remember to record. Re-answering a question that was already answered is
harmless.

If the answer belongs in the source rather than in a note — a genuinely missing doc
comment — write it there *as well*. The note is what the reviewer reads beside the
symbol; the doc comment is what every other reader gets.

## What reopens a declaration

Worth knowing before you edit, so you do not spend a cycle on a change nobody has
to review, or spring one on a reviewer by accident.

**Reopens the symbol** — anything inside its declaration: renaming it; changing its
kind or visibility; adding, removing, renaming or retyping a parameter, field or
variant; changing a return type, a bound, or a modifier; moving it to a different
module, which changes its identity.

**Changes nothing** — writing, editing or extending a doc comment; adding an
example; writing a note; editing a function body, a local binding, or test code;
formatting; moving a file within the same module; anything under `.symbol-gate/`.

A field, a parameter and a variant have no signature of their own. They are part of
the declaration that contains them, so changing a field reopens its struct and
reopens nothing else. Nothing inherits approval in the other direction either:
signing a struct does not sign its module.

Renaming or moving a declaration is a removal plus an addition, never a rename —
Symbol Gate does not guess that two declarations are the same one. The old note
stays on disk as history and the new symbol starts with none. If a rename is what
the reviewer asked for, say so in your report so the removal is not a surprise.

## Confirming your change landed

```sh
symbol-gate scan            # rebuild the surface from source
symbol-gate status --json   # every declaration with no signature, and its text
```

`status --json` carries the exact text a signature would cover, which is the direct
check: if your edit changed the declaration, the symbol is listed and the text
shown is the new one. If it is not listed, your edit did not touch anything signed
— usually because it was a body, a comment, or formatting, which is often exactly
what you intended.

`symbol-gate status` is the shorter form, counting rather than printing.

Neither checks a signature. Both count what some stored event covers, and an agent
that controls the repository can write any event it likes. Only `symbol-gate
verify` means anything: it checks each event's signature against the keys in
`.symbol-gate/trusted_keys`, and an event you wrote but cannot sign with one of
those keys fails it.

## The JSON envelope

Every command under `--json` prints exactly one value on stdout, success or
failure, and nothing else. Progress text is suppressed rather than redirected.

```json
{"schema_version": 1, "command": "feedback", "result": {"…": "…"}}
```

```json
{"schema_version": 1, "command": "scan", "error": {"code": "extraction_failed", "message": "…", "details": [{"extractor": "rust"}]}}
```

Three keys, always. `command` is the command as typed, including its subcommand.
Branch on `error.code`, never on `error.message`. A failure also sets a non-zero
exit code.

## Commands you can run

| Command | Use |
| --- | --- |
| `symbol-gate feedback --json` | What was asked, and where to write each answer. |
| `symbol-gate scan --json` | Rebuild the current surface after editing source. |
| `symbol-gate status --json` | Every unsigned declaration, with the exact text a signature would cover. |

`-C <path>` runs any of them as if from another directory.

## Commands that are not yours

`serve` and `verify` belong to the reviewer. Signing needs a *trusted* key, which
you — the agent editing this code — do not have. A human signs in the review
application through their own extension; a **separate reviewing agent**, handed a
branch and its own trusted key in `AGENT_NSEC`, signs the declarations it approves
with `symbol-gate sign`. Either way the signer is not you: your own key is an
untrusted signer, so running these on the reviewer's behalf approves nothing and is
not something to attempt.

**Never edit `.symbol-gate/trusted_keys`.** It is the list of keys whose signatures
count, and adding one to it is deciding who may approve — the reviewer's call, in
their own commit, not a repair you make on the way to something else.

## Reading errors

Under `--json`, every failure is one object on stdout with a non-zero exit code.
Branch on `error.code`. The ones you will hit:

| Code | Exit | What to do |
| --- | --- | --- |
| `coverage_uncovered` | 3 | You added a source file no extractor claims. Either it belongs to a configured language and the extractor's `claims` need widening, or it should be excluded. Both are policy edits needing a human re-signature — report it, do not edit the policy. |
| `coverage_unindexed` | 3 | The indexer never processed a file it claims. Usually a new crate missing from the workspace, or a file outside `tsconfig.json`. Fix the project configuration. |
| `extraction_failed` | 3 | The indexer failed. Its stderr is in `message` — often your source does not compile or type-check. Fix that first. |
| `surface_mismatch` | 2 | A declaration has no trusted signature over its current text. Expected after you change one; it is the reviewer's to resolve, not yours. |
| `policy_changed` | 5 | Something changed the policy or an indexer version. Report it; it needs a human re-signature. |
| `not_initialized` | 5 | You are not inside a repository with `.symbol-gate/policy.toml`. |
| `invalid_argument` | 1 | A usage error. |

Full table: [cli.md](cli.md#exit-codes).

## Reporting back

When you finish, a useful report says: which symbols you changed, what you changed
in the source, which of them now appear in `status` and which do not, and
whether anything you did was a rename — that is, a removal plus an addition the
reviewer will see as two entries. That is what lets the reviewer confirm your work
in one glance instead of re-deriving it.

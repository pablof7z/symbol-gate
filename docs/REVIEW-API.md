# Symbol Gate review API — wire contract v1

This document is the single source of truth for the local review protocol between
the embedded frontend and `symbol-gate serve`. Both halves are written from it:

- Rust: `crates/symbol-gate-web/src/wire.rs`
- TypeScript: `frontend/src/api/types.ts`

The two halves must stay byte-compatible. When they disagree, this document wins.

## The system

```
1. The server sends the browser the symbols, each with the exact text to sign.
2. The reviewer signs the declarations that look right.        window.nostr.signEvent
3. The browser POSTs the signed events. The server writes them into the repository.
4. CI verifies, per symbol: is there a signature by a trusted key over exactly
   this symbol's current declaration?                          symbol-gate verify
```

That is the whole system. Step 3 is the entire write path, and it decides
nothing.

## Approval is derived, never recorded

A symbol is approved when a trusted key has signed **exactly** its current
declaration. Nothing stores "this was approved".

- A declaration nobody touched keeps its approval across any number of rescans,
  with no further action. That is what makes the tool usable: a reviewer
  approves a symbol once, not once per commit.
- A declaration that changed by one character loses its approval, **and only its
  own**. Every other symbol is unaffected.
- A batch of events is posted together only so the extension prompts once. Each
  event names one symbol and stands alone as evidence; an event is a container,
  never a unit of validity.

It follows that there is no review session, no decision, no revision, no
readiness, no sequence number, no baseline and no staleness. All of that existed
to track state that is now computed from the repository.

## The server validates nothing

`POST /sign` does not check the signature, the key, or whether the content
matches any declaration. **This is the design, not an omission.**

A signature over text that matches nothing in the repository is not an attack to
be caught — it is inert. It covers no current symbol, so it approves nothing, and
no check at write time can make it more or less true. A check here would also be
a check whose result a reader has to trust, and the point of `verify` is that its
answer does not depend on the server having behaved. A server that stored garbage
produces signatures that verify against nothing, and `verify` says so.

So the server is not in the trust path at all. `symbol-gate verify` is, and it
runs from a clone with the trusted key — no server, no session, no network.

## Transport

- Bind: `127.0.0.1`, port `29999` by default. `--port` overrides it; `--port 0`
  asks for an ephemeral port. If the default port is already bound — almost
  always another `symbol-gate serve` — binding fails with an actionable error
  rather than silently falling back. Loopback binding is the product's entire
  access-control story.
- Same origin serves both the static bundle and `/api/v1/*`.
- **Access control depends on the repository's `trusted_keys`.** A repository
  that names no trusted key has no login to require: every route is served to
  anything that can reach the bound port, and loopback binding is the entire
  access-control story — the single-machine tool `symbol-gate serve` has always
  been. A repository that names any trusted key *does* require a login: every
  route but `/auth` needs a live bearer token minted from a signed NIP-98 event
  by one of those keys. That is what lets the same server be fronted by a TLS
  proxy and reached from beyond loopback (§ Authentication, § Multi-target
  deployment). There is still no `Origin` check; a bearer token a page cannot
  read cross-origin is the cross-origin story.
- The launch URL is a plain `http://127.0.0.1:PORT/` — no fragment, no query
  parameter, nothing to strip.

## Authentication

Off for a repository with no trusted keys; required for one with any. When
required, the gate is a bearer token and the only way to mint one is `POST
/auth`.

- **The login is a signed NIP-98 event** (kind 27235) — the browser hands the
  declaration of intent to a NIP-07 extension, or signs it in memory from an
  `nsec` the reviewer typed and that never leaves the tab. The server checks the
  signature and that the key is in the repository's `trusted_keys`, then mints an
  opaque token. It never receives a private key: possession is proven by the
  signature, exactly as an approval proves it over a declaration.
- **The token is opaque and in-memory.** It is a random handle the server maps to
  a session, not a signed claim the client can read, and it lives only for this
  server process. Send it as `Authorization: Bearer <token>`; the one exception
  is `GET /events`, where `EventSource` cannot set a header and the token rides
  as `?token=` for that route alone.
- **Every failure is one `401`.** Which key is untrusted, or that a login was
  merely stale, tells an attacker something and a real reviewer nothing they
  cannot re-derive, so the reason is carried as text and the status never varies.
- **No key ever crosses the wire or lands on disk.** Not the private signing key,
  not a `trusted_keys` entry — the server reads the trusted set from the
  repository under review and answers only with tokens and public `npub`s.

## Content Security Policy

Every HTML response carries:

```
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self';
  img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none';
  form-action 'none'; frame-ancestors 'none'
```

No `unsafe-inline`, no remote hosts. Also sent: `X-Content-Type-Options: nosniff`,
`Referrer-Policy: no-referrer`, `Cache-Control: no-store` on API responses.

## Versioning

`API_VERSION = 1`. Every response carries `api_version`. The frontend sends
`X-Symbol-Gate-Api: 1` on every request. A mismatch is a hard failure
(`incompatible_version`), never a silent degradation.

`SCHEMA_VERSION = 1` is the payload schema version, carried alongside.

## Endpoints

All under `/api/v1`. All responses `Content-Type: application/json; charset=utf-8`
and `Cache-Control: no-store`.

| method | path | body | 200 response |
|---|---|---|---|
| GET | `/session` | — | `SessionResponse` |
| POST | `/sign` | `{events: SignedEvent[]}` | `SignResult` |
| POST | `/ask` | `{symbol, question}` | `AskResult` |
| POST | `/rescan` | `{}` | `SessionResponse` |
| GET | `/events` | — | `text/event-stream` |
| GET | `/pulls` | — | `PullsResponse` |
| POST | `/auth` | one NIP-98 event | `AuthResult` |

Seven routes. A path that is not in this table is `404 not_found`, never a
fallthrough into one that is; a path in it reached with the wrong method is
`405` with an `Allow` header.

### Review targets

Every route above except `/auth` and `/pulls` acts on one **review target**,
named by a `?target=` query parameter and defaulting to `main` when it is
absent. `main` is the primary checkout; `pr-<n>` is a git worktree of pull
request `<n>`'s head, prepared on demand. A signature posted with
`?target=pr-7` lands in *that* worktree's approval store, so it can be committed
onto the pull request's own branch and merge with the symbols it covers — a
signature over a declaration that exists only on the branch has nowhere else to
live. An unknown or unpreparable target is not a transport error: its workspace
is served as the one blocking screen explaining why, exactly as an unopenable
`main` is.

`/auth` and `/pulls` carry no target: a login is checked against the
repository's trusted keys, and the pull requests are a property of the
repository, neither of which a target changes.

Targets exist only where a deployment configures the git handling for them (the
`SYMBOL_GATE_PR_PREPARE` and `SYMBOL_GATE_PR_LIST` scripts, § Multi-target
deployment). Without them, `main` is the only target and `/pulls` is empty — the
single-checkout tool the local `symbol-gate serve` has always been.

`POST /sign` accepts a body up to **64 MiB**, because the events carry
declarations verbatim and the body scales with how much was approved in one
sitting. Every other route accepts 64 KiB. The limit is generous on purpose: one
that made the material too big to send would be one that pushed somebody back
towards signing a digest.

## Types

### `Shape`

```ts
{ form: ShapeForm, declared_type?: string, return_type?: string, payload?: string,
  default_value?: string, modifiers: string[], bounds: string[] }
```

`modifiers` and `bounds` are always present, possibly empty. A callable
deliberately carries no parameter count: a field derived from a declaration's
children would make adding one parameter reopen two things.

### `MemberView`

One declaration shown inline on the row of the declaration that owns it.

```ts
{ key: string, name: string, kind: SymbolKind, shape: Shape,
  summary: string | null, type_references: TypeReference[] }
```

A parameter, a variant and a field **are** the declaration that owns them: they
sit inside its signed text, so approving the owner covers them and nothing is
ever signed twice. They have no row, no `symbol`, and nothing to sign. Changing a
field reopens its struct and reopens nothing else.

### `TreeNode`

One row of the deterministic projection. The frontend never invents rows and
never inserts a node the server did not send.

```ts
{ key: string,
  parent_key: string | null,
  name: string,
  kind: SymbolKind,
  visibility: Visibility,
  summary: string | null,
  shape: Shape,
  type_references: TypeReference[],
  labels: string[],
  generated: boolean,
  has_children: boolean,
  members: MemberView[],
  extended_documentation: string | null,
  doc_links: DocLink[],

  reviewable: boolean,
  symbol: string | null,
  declaration: string | null,
  signed: boolean,
  question: string | null,
  note: string | null }
```

- `nodes` arrives in **deterministic pre-order tree order**.
- `reviewable === true` iff `symbol !== null` iff `declaration !== null`. A row
  that is not reviewable is context: selectable, readable, never signed.
- **`declaration` is signed verbatim.** The page must not reformat, re-indent, or
  re-serialize it. A signature covers bytes, and one changed space is a different
  declaration.
- `symbol` is the readable path — `fava::builder::BuildError` — and is the `symbol` tag on
  this declaration's event.
- **`signed` is stored evidence, never authorization.** Nothing behind it
  consulted a trusted key, and a coding agent that controls the repository can
  write any event it likes. The UI must not render it as "approved". Only
  `symbol-gate verify` decides.
- `question` is what the reviewer asked; `note` is the agent's answer, read from
  the note file. Neither is part of the signed content, so answering a question
  can never invalidate a signature — which is what lets the loop terminate.

### `SessionView`

```ts
{ repository: { id: string, display_name: string },
  policy: { digest: string, signed: boolean,
            review: { excluded_kinds: SymbolKind[], exclude_non_public: boolean } },
  nodes: TreeNode[] }
```

`display_name` is the repository root directory's file name. Never an absolute
path.

`policy.signed` is the same kind of claim as a node's `signed`: stored evidence,
not authorization. The policy decides which symbols are reviewable at all, so it
is signed like any declaration — unsigned, an attacker edits it, symbols vanish
from review, and nothing notices. It is a separate event from any symbol's, which
is what keeps a policy change from invalidating a declaration nobody touched.

### `SessionResponse`

```ts
{ state: "ready", schema_version: 1, api_version: 1, session: SessionView }
| { state: "blocked", schema_version: 1, api_version: 1,
    blocking: { code: string, message: string, remedy: string | null } }
```

`blocked` is an application state, not a transport error: HTTP 200. It is the one
blocking screen the webapp shows instead of a partial tree. `code` is a core
`ErrorCode` wire string; `remedy`, when present, is a runnable command such as
`symbol-gate init`.

### `SignedEvent`

A NIP-01 event, exactly as the extension returned it.

```ts
{ id: string, pubkey: string, kind: 29999, created_at: number,
  tags: [["symbol", "<path>"]], content: string, sig: string }
```

`content` is **one symbol's declaration, verbatim** — the text the reviewer read.
Not a digest of it, and not a document containing one.

Kind **29999** is in the ephemeral range, which relays are specified not to
store. That is the intent: Symbol Gate publishes nothing, and an approval that
leaked cannot quietly become part of someone's feed.

There is **no `d` tag, no repository id, and no `["symbol-gate", "v1"]` marker.**
Both were raised and rejected. A signature says a trusted key approved this
declaration text, which is true wherever that text appears; scoping it to a
repository would claim something the signature does not establish.

`created_at` is envelope metadata. It never enters a comparison, so a wrong clock
makes no signature more or less valid.

### `SignRequest` and `SignResult`

```ts
// POST /sign
{ events: SignedEvent[] }

{ schema_version: 1, api_version: 1, stored: number }
```

One event per symbol. `stored` is how many of them were actually new writes —
zero means every event was already in the repository, which the extension uses
to tell a re-sign from a first one.

There is no disclaimer field here. Storing was never verifying and this
endpoint decides nothing about the signature either way, but nothing in the
frontend ever read a note carried on this response to say so — the one place it
means something to say it is the extension's own UI, not the wire.

### `AskRequest` and `AskResult`

```ts
// POST /ask
{ symbol: string, question: string }

{ schema_version: 1, api_version: 1, note: string }
```

The other write endpoint, and as small as signing. It records the reviewer's
question against a symbol. It never writes a note: an agent runs
`symbol-gate feedback`, is told what was asked and which file to answer in, and
writes that file directly. Nothing in this codebase mediates the answer.

One question per symbol, replaced rather than accumulated. It is a request for an
explanation, not a thread — no history, no author, no resolution state.

### `PullsResponse`

```ts
// GET /pulls
{ schema_version: 1, api_version: 1, pulls: PullView[] }

// PullView
{ number: number, title: string, author: string, updated_at: string }
```

The open pull requests to offer on the index page, in the order the listing tool
returned them. `number` is both the display `#<number>` and the `pr` value the
index links to (`/?pr=<number>`, which the client sends as `?target=pr-<number>`).
`title` and `author` come from outside the process, so both are collapsed to one
bounded line with absolute paths redacted — the same treatment every externally
sourced string on the wire gets. Empty whenever the deployment lists no pull
requests; never an error.

### `AuthResult`

```ts
// POST /auth  — body is one signed NIP-98 event (kind 27235)
{ schema_version: 1, api_version: 1, token: string, npub: string, expires: number }
```

`token` is an opaque bearer handle to send as `Authorization: Bearer <token>` on
every later request (and as `?token=` on the one `EventSource` read, which cannot
set a header). `npub` is the trusted key that logged in, echoed so the
application can show whose session it is; `expires` is the Unix time the token
stops being honoured. Every login failure is a single `401` carrying no detail —
which key is untrusted, or that a login was merely stale, is said as text for a
real reviewer and never as a distinguishable status. See § Authentication.

## NIP-07 signing

Approval evidence is a **Nostr signature produced through NIP-07**. It is the
only signature scheme; there is no other and no fallback.

The reviewer's key lives in their browser extension. The page calls
`window.nostr.signEvent()`. **The private key never enters page JavaScript, the
frontend bundle, an API payload, or the repository.**

The page passes each event to `signEvent()` **unmodified**. The event id is the
SHA-256 of the NIP-01 serialization of exactly those values, so a single
re-serialization of `content` produces a signature over different bytes — and
those bytes match no declaration, so the result verifies against nothing.

**Never render an npub as an identity claim.** A valid signature proves
possession of a key, not that any named person reviewed anything. An npub looks
like a person — it carries a profile and a display name — which makes this easy
to get wrong and no less wrong.

**No field anywhere in the application may accept an `nsec1…`.** There is no
input that wants one. If one is pasted into a text field, treat it as the leaked
bearer secret it is: refuse it, say the key should be rotated, and do not
transmit it.

### Failure states the frontend owns

These never reach the server, so they are the page's to render:

- **No extension.** `window.nostr` is undefined. Say plainly that signing needs a
  NIP-07 extension; do not offer another scheme, because there is not one.
- **No signature.** The reviewer abandoned the prompt, or the extension threw, or
  it never resolved. Carry the extension's own words, leave everything intact,
  and phrase it as the ordinary way to abandon a signature rather than as an
  alarm.

Two states, not three, and the reason is honesty: NIP-07 gives an extension no
way to say "the person declined" as distinct from "something went wrong", and
every extension spells its rejection differently. Guessing at message text to
show a distinction we cannot actually make would be a worse answer than not
making it.

## Error envelope

Any failing request returns

```json
{ "schema_version": 1, "api_version": 1,
  "error": { "code": "policy_invalid", "message": "…", "details": [] } }
```

`details` is a list of
`{ "kind": "symbol" | "item" | "file" | "note" | "extractor", "value": "…" }`,
one kind per `symbol_gate_core::ErrorDetail` variant.

### Error codes

Web-layer codes:

| code | HTTP | meaning |
|---|---|---|
| `incompatible_version` | 400 | `X-Symbol-Gate-Api` is not `1` |
| `bad_request` | 400 | malformed JSON, missing field, wrong method |
| `not_found` | 404 | unknown route |
| `payload_too_large` | 413 | request body over the route's limit |
| `internal` | 500 | unexpected failure |

Core codes pass through unchanged. The mapping is **exhaustive** — a new core
variant must be a compile error, never a silent 500:

| core code | HTTP | why |
|---|---|---|
| `invalid_argument`, `malformed` | 400 | the request was wrong |
| `signer_failed` | 502 | an external process this server delegated to failed |
| `io` | 500 | genuine local failure |
| everything else | 409 | stored evidence disagrees with the current state, or the repository cannot be read: a finding, not a fault |

"Everything else" is the remaining fifteen: `not_initialized`,
`already_initialized`, `policy_invalid`, `policy_changed`, `coverage_uncovered`,
`coverage_duplicate_claim`, `coverage_unindexed`, `coverage_unsupported`,
`extraction_failed`, `extraction_incomplete`, `signature_invalid`,
`signer_untrusted`, `trusted_key_missing`, `approval_evidence_invalid`, and
`surface_mismatch`. `status_for` in `wire.rs` matches them by name rather than with
a wildcard, so adding a core variant fails to compile here.

Nothing maps to 404 or 422 any more. Both existed for the review-session model: 404
for an item id that named nothing, 422 for a state-dependent refusal like
`summary_missing` or `not_ready_to_sign`. There are no items and no such refusals —
a declaration is signable whenever it exists — so those codes went with the model.

**No response body may ever contain**: private key material, a signer command's
raw stdout/stderr beyond a sanitized one-line reason, or an absolute filesystem
path. Paths that must be shown are repository-relative with `/` separators.

## Enumerations

`SymbolKind` — exactly `symbol_gate_core::symbol::SymbolKind`'s wire names:
`repository package module namespace struct class enum union interface trait
type_alias function method constructor field property constant static enum_variant
parameter type_parameter lifetime_parameter macro local other`.

`Visibility`: `public package module protected private unspecified`.

`ShapeForm`: `container type_decl contract_decl callable data_member variant
parameter_decl macro_decl unclassified`.

`TypeRefRole`: `declared_type return_type payload bound implements extends`.

## Event stream

`GET /api/v1/events` returns `text/event-stream`, `Cache-Control: no-store`,
`X-Accel-Buffering: no`. Because `EventSource` cannot set request headers at all,
it accepts the protocol version as `?api=1` in addition to `X-Symbol-Gate-Api`,
and the request is still accepted if neither is present.

| event | data | meaning |
|---|---|---|
| `hello` | `{}` | sent immediately on connect |
| `session` | `{category}` | refetch `GET /session` |

`category` ∈ `feedback rescan signing extraction blocked`. There is no
`approval` and no `labels` category: nothing approves an item, and nothing edits
a label.

A `:keepalive` comment line is emitted every 20 seconds.

Events are advisory and carry no revision, because there is no session to be a
revision of. The client never applies an incremental patch from an event; it
refetches the complete session, and after any reconnect it refetches rather than
assuming it missed nothing.

## Multi-target deployment

One `symbol-gate serve` can review `main` and any open pull request, each on its
own checkout. The git handling stays out of the server the way the extractor
does — the server shells out to two scripts, named by environment variables, and
never runs `git` or `gh` itself:

- **`SYMBOL_GATE_PR_PREPARE`** — a script run as `<script> <number>` from the
  main checkout. It prepares pull request `<number>`'s head as a git worktree
  and prints that worktree's path on stdout. The server opens an engine there and
  caches it as the `pr-<number>` target. Because the worktree is on the pull
  request's own head branch, a signature stored there can be committed straight
  onto that branch. Setting this variable is what turns PR targets on; without
  it, `main` is the only target.
- **`SYMBOL_GATE_PR_LIST`** — a script run with no arguments from the main
  checkout, printing the open pull requests as a JSON array of
  `{number, title, author, updated_at}`. It backs `GET /pulls` and the index
  page. Optional even when prepare is set: a deployment can resolve a PR by
  number without listing them. A failure here yields an empty list, never a
  broken index.

Signatures are written into whichever checkout the target names and committed
from there — `main`'s onto `main`, a `pr-<n>`'s onto the pull request's branch —
by a committer outside this server (a timer that stages only `.symbol-gate/`
and pushes). Splitting them this way is the point: a signature covers a
declaration's exact text, and a declaration that exists only on a branch is
approved only where that branch can carry the evidence.

## Rollback

Reverting a declaration to any previously signed form makes that older signature
verify again, and nothing notices. This is a deliberate consequence of the rule —
if the signature matches the declaration, the declaration is one a trusted key
approved — and not an oversight. There is no sequence number, no minimum, and
nothing here is a defence against it.

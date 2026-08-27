# Symbol Gate review API — wire contract v1

This document is the single source of truth for the local review protocol between
the embedded frontend and `symbol-gate review`. Both halves are written from it:

- Rust: `crates/symbol-gate-web/src/wire.rs`
- TypeScript: `frontend/src/api/types.ts`

The two halves must stay byte-compatible. When they disagree, this document wins.

## Versioning

`API_VERSION = 1`. Every response carries `api_version`. The frontend sends
`X-Symbol-Gate-Api: 1` on every request. A mismatch is a hard failure
(`incompatible_version`), never a silent degradation.

`SCHEMA_VERSION = 1` is the payload schema version, carried alongside.

## Transport

- Bind: `127.0.0.1`, port `29999` by default (Symbol Gate's own Nostr approval
  kind, reused so the review URL is memorable and stops changing on every
  restart). `--port` overrides it; `--port 0` asks for an ephemeral port
  instead. If the default port is already bound — almost always another
  `symbol-gate serve` — binding fails with an actionable error rather than
  silently falling back to a different port; use `--port` to review a second
  repository at the same time. Loopback binding is the product's entire
  access-control story.
- Same origin serves both the static bundle and `/api/v1/*`.
- **There is no request-level authentication of any kind, and no `Origin`
  check.** Any process that can reach the bound loopback port — a browser tab,
  `curl`, another local tool — is served, including every mutating `POST`. This
  is a deliberate product decision, not an oversight: for a strictly-local,
  single-user tool, loopback binding was judged sufficient, and the token and
  `Origin` machinery this document described in earlier revisions were removed
  rather than kept optional. A reviewer who wants to expose a session beyond
  their own machine is expected to front it with their own reverse proxy (for
  example, a proxy that adds HTTP auth), which this application does not do.
- The launch URL is a plain `http://127.0.0.1:PORT/` — no fragment, no query
  parameter, nothing to strip. `symbol-gate review` prints and opens exactly
  this URL.
- Nothing is minted, stored, or dies with the process, because there is no
  credential to manage.

## Content Security Policy

Every HTML response carries:

```
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self';
  img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none';
  form-action 'none'; frame-ancestors 'none'
```

No `unsafe-inline`, no remote hosts. Also sent: `X-Content-Type-Options: nosniff`,
`Referrer-Policy: no-referrer`, `Cache-Control: no-store` on API responses.

## Error envelope

Any failing request returns

```json
{ "schema_version": 1, "api_version": 1,
  "error": { "code": "session_stale", "message": "…", "details": [] } }
```

`details` is a list of
`{ "kind": "symbol" | "item" | "file" | "note" | "extractor", "value": "…" }`,
one kind per `symbol_gate_core::ErrorDetail` variant. `extractor` names the
extractor that failed; dropping it would leave a reviewer with a coverage or
extraction failure and no way to tell which indexer produced it.

A `file` value is repository-relative. An absolute path never reaches the
browser — see the redaction rule below.

### Error codes

Web-layer codes:

| code | HTTP | meaning |
|---|---|---|
| `incompatible_version` | 400 | `X-Symbol-Gate-Api` is not `1` |
| `bad_request` | 400 | malformed JSON, missing field, wrong method |
| `not_found` | 404 | unknown route, or unknown symbol key |
| `payload_too_large` | 413 | request body over the limit |
| `internal` | 500 | unexpected failure |

Core codes pass through unchanged, using `symbol_gate_core::ErrorCode`'s snake_case
wire strings. The mapping is **exhaustive** — a new core variant must be a compile
error here, never a silent 500. A blanket 500 would send an operator hunting a
crash that did not happen, so each code maps to the status that is honest about
whose problem it is:

| core code | HTTP | why |
|---|---|---|
| `session_stale`, `note_stale` | 409 | the client's view is out of date; refetch and retry |
| `session_missing` | 409 | the session the client named is gone |
| `invalid_argument`, `malformed` | 400 | the request was wrong |
| `item_not_found` | 404 | no such item in the current session |
| `summary_missing`, `not_ready_to_sign` | 422 | well-formed, refused on the current state's merits — the reviewer's move, not a bug |
| `signer_failed` | 502 | an external process this server delegated to failed; render it as a signer outcome |
| `signature_invalid`, `signer_untrusted`, `approval_evidence_invalid`, `surface_mismatch`, `repository_mismatch`, `approval_stale`, `no_baseline` | 409 | stored evidence disagrees with the current state: a finding, not a fault |
| `coverage_uncovered`, `coverage_duplicate_claim`, `coverage_unindexed`, `coverage_unsupported`, `extraction_failed`, `extraction_incomplete`, `policy_invalid`, `policy_changed`, `not_initialized`, `already_initialized`, `trusted_key_missing` | 409 | surfaced as the `state: "blocked"` screen naming the concrete cause and its recovery command |
| `io` | 500 | genuine local failure |

**No response body may ever contain**: private key material, a signer command's raw
stdout/stderr beyond a sanitized one-line reason, or an absolute filesystem path.
Paths that must be shown are repository-relative with `/` separators.

## Enumerations

`SymbolKind` — exactly `symbol_gate_core::symbol::SymbolKind`'s wire names:
`repository package module namespace struct class enum union interface trait
type_alias function method constructor field property constant static enum_variant
parameter type_parameter lifetime_parameter macro local other`.

`Visibility`: `public package module protected private unspecified`.

`ShapeForm`: `container type_decl contract_decl callable data_member variant
parameter_decl macro_decl unclassified`.

`TypeRefRole`: `declared_type return_type payload bound implements extends`.

`DiffOp`: `added removed changed`.

`Decision`: `pending approved feedback_requested`.

## Types

### `Shape`

```ts
{ form: ShapeForm, declared_type?: string, return_type?: string, payload?: string,
  default_value?: string, arity?: number, modifiers: string[], bounds: string[] }
```

### `TypeReference`

```ts
{ role: TypeRefRole, text: string,
  target: { kind: "resolved", symbol_key: string }
        | { kind: "external", moniker: string }
        | { kind: "unresolved" } }
```

Only `resolved` targets are rendered as navigable controls. `external` and
`unresolved` stay plain, non-interactive text.

### `DocLink`

One intra-doc link from a symbol's documentation.

```ts
{ text: string,
  target: { kind: "resolved", symbol_key: string }
        | { kind: "external", moniker: string }
        | { kind: "unresolved" } }
```

`text` is the link text as written — `RelayUrl` from `` [`RelayUrl`] ``. As with
`TypeReference`, only `resolved` targets are rendered as navigable controls.

### `MemberView`

One declaration shown inline on the row of the declaration that owns it.

A parameter is not something a reviewer approves. It is part of the signature of
the callable that declares it, so a changed parameter reopens the *callable*. An
enum's variants stand in the same relation to their enum. Both remain
`CanonicalNode`s in the signed surface, byte for byte, and both are shown to the
reviewer — on the declaration whose meaning they are part of, never as a unit of
review work of their own.

```ts
{ key: string,
  name: string,
  kind: SymbolKind,
  shape: Shape,
  summary: string | null,
  type_references: TypeReference[],
  presence: "current" | "removed",
  changed: boolean }
```

- `key` is the member's own canonical key, unchanged by being shown inline. It is
  what `GET /symbol` answers for, and what a `resolved` type reference may name.
- `kind` is `parameter` or `enum_variant`.
- `shape` carries `declared_type` for a parameter and `payload` for a variant.
- `presence === "removed"` means the change deletes the member; it is still shown,
  in its former place in its owner's declaration.
- `changed` is true when this member differs between the approved and the current
  surface. It is what explains a callable that reopened while none of its own
  fields moved: the owning item names `members` in its `changed_fields`, and these
  flags say which ones.
- **A member carries no `item_id`, no `reviewable`, and no decision.** There is
  nothing on it to approve or to request feedback on; every decision that
  concerns it is taken on the owning row. A member never appears in `items`.

### `TreeNode`

One row of the deterministic projection. The frontend never invents rows and never
inserts a node the server did not send.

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
  presence: "current" | "removed",
  reviewable: boolean,
  item_id: string | null,
  has_children: boolean,
  members: MemberView[],
  extended_documentation: string | null,
  doc_links: DocLink[] }
```

- `nodes` arrives in **deterministic pre-order tree order**. Index in the array is
  the canonical tree order used by `J`/`K` and by "advance to next pending item".
- `reviewable === false` means no review item on this row: selectable,
  inspectable, never approvable, no change marker. It does **not** say why.
  Unchanged context and policy-excluded both land here, and only
  [`ReviewPolicyState`](#reviewpolicystate) tells them apart — the first keeps its
  row, the second is elided.
- `item_id !== null` iff `reviewable === true`. A policy-excluded symbol may still
  carry an item, and then it keeps its row: an item with no row is review work
  nobody can reach.
- `presence === "removed"` means the node comes from the approved surface and is
  shown in its former actual location.
- `has_children` is true iff at least one other node in `nodes` names this key as
  its `parent_key`. Inline members are not children: a callable whose every
  parameter folded has `has_children === false` and no disclosure control.
- A node whose `parent_key` is not itself in `nodes` is a root. The server
  guarantees every non-root node's parent is present.
- `members` is always an array and never absent, so a callable that declares no
  parameters stays distinguishable from a declaration that cannot have any. It is
  non-empty only on callables (`function`, `method`, `constructor`, `macro`) and
  enum-likes (`enum`, `union`).
- `members` is in **declaration order**, never alphabetical: a signature's order is
  part of its meaning.
- A parameter and an enum variant have no row of their own. They are in view, on
  their owner's row, and `GET /symbol` answers for them with
  `in_projection: false` — there is no row for tree selection to land on, so the
  frontend opens the read-only inspector. A field is *not* a member: a field is a
  declaration in its own right and keeps its own row and its own decision.

### `CanonicalChange`

```ts
{ field: string, before: string | null, after: string | null }
```

`field` is a canonical field name from `symbol_gate_core::diff::changed_fields`
(`name`, `kind`, `visibility`, `summary`, `shape.declared_type`,
`shape.return_type`, `shape.payload`, `parent_key`, `labels`, …). `before`/`after`
are already-rendered one-line strings; `null` means the field was absent on that
side. Only fields that actually differ appear.

### `ReviewItemView`

```ts
{ id: string,
  digest: string,
  operation: DiffOp,
  symbol_key: string,
  decision: Decision,
  approvable: boolean,
  completeness: { state: "complete" }
              | { state: "missing_summary", symbol_key: string },
  changes: CanonicalChange[],
  feedback: { message: string } | null,
  carried_feedback: { message: string }[],
  note_path: string }
```

`approvable` mirrors `Completeness::is_approvable()`. `changes` is empty for
`added` and `removed`.

#### Carried approvals must be visually distinct

An approval the browser did not just make is **not evidence that a human made
it**. Extractors are repository-configured commands running as the user, and
although the engine now reads the persisted session before scanning — closing the
window where an extractor could approve the very run it was part of — a session
poisoned during one run is the legitimate prior session at the next. The engine
cannot fully close that, so the client must not present a carried decision as
settled fact.

The frontend keeps, **in memory for this browser sitting only**, the set of item
digests it has itself approved. An item with `decision: "approved"` whose digest
is not in that set is a *carried* approval and is rendered distinctly from one
made in this sitting — in the tree row and in the inspector. After a page reload
every approval is carried, which is the honest answer rather than a defect.

This is presentation, never authority: the set is never persisted, never sent to
the server, and never affects readiness. The core remains the only judge of what
is approved.

### `Readiness`

```ts
{ ready: boolean, pending: string[], feedback_requested: string[],
  incomplete: string[], blocking_reason: string | null }
```

`blocking_reason` is one concise human sentence, present iff `ready === false`.
It is shown only on demand, in the disabled `Sign` button's tooltip.

### `SessionView`

```ts
{ repository: { id: string, display_name: string },
  mode: "baseline" | "change",
  revision: number,
  surface_digest: string,
  policy: PolicyState,
  readiness: Readiness,
  nodes: TreeNode[],
  items: ReviewItemView[] }
```

### `PolicyState`

```ts
{ digest: string,
  changed_since_signed: boolean,
  changed_fields: string[],
  review: ReviewPolicyState | null }
```

The policy is part of what a signature binds, and a policy edit can be
consequential while producing **no symbol change at all** — turning a coverage
failure into silence, or injecting environment into the process that runs on
every `verify`. A reviewer shown "0 items to review" must not be able to sign
such a change without seeing it. When `changed_since_signed` is true and `nodes`
is otherwise unremarkable, the UI states that the policy changed and lists
`changed_fields`, and `/sign` refuses without `accept_policy_change`.

`review` is the policy **in force**, not the one the signature bound. Only the
signed policy's digest is stored, so the signed rule is not recoverable — and the
live rule is the one that decided which symbols in *this* session got an item.

### `ReviewPolicyState`

```ts
{ excluded_kinds: SymbolKind[],
  exclude_non_public: boolean }
```

`symbol_gate_core::policy::ReviewablePolicy`, whole. Which symbols the policy
makes **separately approvable at all** — a different question from whether one
has a review item right now:

- `reviewable === true` — an item exists; approve it.
- `reviewable === false`, and the policy includes this symbol — **unchanged
  context**. It could have had an item; it just did not change. It is worth a row.
- `reviewable === false`, and the policy excludes this symbol — nobody can ever
  approve it under this policy. It is **not** worth a row, and the frontend elides
  it: the row disappears and its children lift to the nearest ancestor that still
  has one, exactly as an unchecked kind does.

Both non-reviewable cases arrive with `item_id: null`, and **nothing else on the
wire separates them**. That is what this field is for.

A symbol is excluded when `excluded_kinds` contains its `kind`, or when
`exclude_non_public` is true and its `visibility` is exactly `"private"`. Only
`"private"`: a symbol whose visibility an extractor does not report stays
reviewable, because scip-typescript reports none for anything and treating absence
as private would silently stop reviewing an entire language. Visibility is judged
on the symbol's **own** declaration and never inherited — a private module can
re-export public API, so eliding the module must lift its children, never drop
them.

An excluded symbol stays in `nodes`, in `search`, and in the signed surface. It is
still selectable through search and through a type reference; it simply has no row
of its own. The surface is signed precisely so a private symbol cannot change
silently, and this decides only what gets a row.

`review: null` means the document does not state the rule — a session written
before this field existed. A client that is not told the rule applies none of it
and elides nothing. A live server always sends it.

`revision` is `symbol_gate_core::review::ReviewSession::revision`: a `u64` starting
at 1 when the session is derived and incremented by the core on every mutation. The
web layer never computes it. It is the only value a mutation's `session_revision`
is compared against.

`display_name` is the repository root directory's file name. Never an absolute path.

### `SessionResponse`

```ts
{ schema_version: 1, api_version: 1, state: "ready", session: SessionView }
| { schema_version: 1, api_version: 1, state: "blocked",
    blocking: { code: string, message: string, remedy: string | null } }
```

`blocked` is an application state, not a transport error: HTTP 200. It is the one
blocking screen the webapp shows instead of a partial tree. `code` is a core
`ErrorCode` wire string. `remedy`, when present, is a runnable command such as
`symbol-gate init`.

### `SymbolView`

Returned by `GET /symbol` for type navigation. May describe a symbol outside the
projected tree.

```ts
{ key: string,
  name: string,
  kind: SymbolKind,
  visibility: Visibility,
  summary: string | null,
  shape: Shape,
  type_references: TypeReference[],
  labels: string[],
  ancestors: { key: string, name: string, kind: SymbolKind }[],
  source: "current" | "approved",
  in_projection: boolean,
  item_id: string | null }
```

`ancestors` is nearest-parent-first. `in_projection` tells the frontend whether to
move tree selection or open a read-only inspector view.

### `NoteView`

```ts
{ symbol_key: string, path: string, exists: boolean,
  revision: string | null, body: string }
```

`revision` is `NoteLocation::content_digest` — the SHA-256 of the note file's exact
bytes — or `null` when the note does not exist. `path` is repository-relative.
`body` is raw Markdown with the front matter stripped.

### `MutationResult`

Every mutation returns the authoritative replacement state.

```ts
{ schema_version: 1, api_version: 1,
  revision: number,
  item: ReviewItemView | null,
  session_replaced: boolean }
```

`session_replaced === true` means the whole projection changed (labels, rescan) and
the client must refetch `GET /session`. Otherwise `item` carries the single
authoritative row that changed.

### Signing is two-phase, and the browser signs

Approval evidence is a **Nostr signature produced through NIP-07**. It is the only
signature scheme; there is no other, and no fallback.

The reviewer's key lives in their NIP-07 browser extension. The page calls
`window.nostr.signEvent()`; the extension holds the private key and returns a
signed event. **The private key never enters page JavaScript, the frontend
bundle, an API payload, or the repository** — which is the same guarantee as
before, reached a different way.

That makes signing two round trips instead of one:

1. `POST /sign/prepare` — the server rescans, revalidates readiness, and returns
   the **exact unsigned event** to sign. It signs nothing itself.
2. The page calls `window.nostr.signEvent(unsigned_event)`.
3. `POST /sign/complete` — the server verifies the returned event's signature,
   checks the signing pubkey is trusted, checks the event's content is byte-identical
   to what it issued, and only then stores the approval.

The server **must not** accept a `/sign/complete` whose content it did not issue
in a `/sign/prepare` for the same session revision. A browser that can choose the
bytes being signed can approve a surface nobody reviewed.

### `UnsignedEvent`

A NIP-01 event awaiting a signature:

```ts
{ kind: 29999,
  created_at: number,
  tags: string[][],     // [["d", "<repository_id>"], ["symbol-gate", "v1"]]
  content: string }     // the canonical ApprovalStatement JSON, verbatim
```

Kind **29999** plus the `["symbol-gate", "v1"]` tag are the cross-protocol-reuse
defense: a Nostr note the reviewer signed for any other purpose must never verify
as an approval. Both are enforced on signing and on verification.

The page passes this object to `window.nostr.signEvent()` **unmodified** — it must
not add, drop, reorder, or reserialize a field. The event id is
`sha256` of the NIP-01 serialization of exactly these values, so a single
re-serialization of `content` breaks the signature by design, and the server
refuses content it did not issue.

### The pre-sign confirmation is the last human checkpoint

The extension prompt shows `content`, which is a repository id, two 64-character
digests, and a sequence number. **Nobody can look at `surface_sha256: a3f2…` and
tell whether it means what they just reviewed.** The extension dialog is
therefore not a review step, and nothing may be built as though it were.

The meaningful check happens on the page, immediately before `signEvent()` is
called. That screen states in human terms what is about to be approved — the
counts, a sample of the symbols, and whether the policy changed — and it is the
same screen the baseline and policy-change confirmations live on.

This is also why carried approvals must render distinctly. Signing is one click
further from the review than it was, so "you approved this" versus "this was
already approved when you got here" is carrying more weight.

### `SignedEvent`

What the extension returns, sent back verbatim:

```ts
{ id: string, pubkey: string, kind: number, created_at: number,
  tags: string[][], content: string, sig: string }
```

### `PrepareResult`

```ts
{ state: "ready", unsigned_event: UnsignedEvent, session_revision: number }
| { state: "blocked", readiness: Readiness, message: string }
| { state: "stale", revision: number, message: string }
```

### `SignResult`

```ts
{ state: "signed", surface_digest: string, sequence: number,
  signer_pubkey: string, revision: number }
| { state: "blocked", readiness: Readiness, message: string }
| { state: "stale", revision: number, message: string }
| { state: "signer_untrusted", message: string }
| { state: "signature_invalid", message: string }
```

`signer_pubkey` is the signing key as an `npub1…` — public information, and the
only key identity the browser ever handles.

**Never render an npub as an identity claim.** A valid signature proves
possession of a key, not that any named person reviewed anything. An npub looks
like a person — it carries a profile and a display name — which makes this easy
to get wrong and no less wrong.

**No field anywhere in the application may accept an `nsec1…`.** There is no
input that wants one. If one is ever pasted into a text field, treat it as the
leaked bearer secret it is: refuse it, say the key should be rotated, and do not
transmit it.

`signer_untrusted` means the signature verified but the key is not among the
trusted keys, which come from user-local configuration or a CLI path — **never
from anywhere under the repository, and never from the browser.** A key named by
repository contents has no authority.

On every non-`signed` state, and on the reviewer declining the extension prompt,
**every review decision survives untouched** and no approval evidence is claimed.

### NIP-07 failure states the frontend owns

These never reach the server, so they are the page's to render:

- **No extension.** `window.nostr` is undefined. Say plainly that signing needs a
  NIP-07 extension; do not offer another scheme, because there is not one.
- **The reviewer declines the prompt.** Not an error — the ordinary way to
  abandon a signature. Return to the review surface with every decision intact
  and no alarm.
- **The extension throws or never resolves.** A concrete message, decisions
  intact, and the reviewer can try again.

The page must never hold, log, or render a private key, and must never ask for
one. NIP-07 exposes `getPublicKey()` and `signEvent()`; nothing else is used.

## Endpoints

All under `/api/v1`. All responses `Content-Type: application/json; charset=utf-8`
and `Cache-Control: no-store`.

| method | path | body | 200 response |
|---|---|---|---|
| GET | `/session` | — | `SessionResponse` |
| GET | `/symbol?key=<urlencoded canonical key>` | — | `SymbolView` (404 `not_found` if unknown) |
| POST | `/items/approve` | `{item_id, item_digest, session_revision}` | `MutationResult` |
| POST | `/items/unapprove` | `{item_id, item_digest, session_revision}` | `MutationResult` |
| POST | `/items/feedback` | `{item_id, item_digest, session_revision, message}` | `MutationResult` |
| POST | `/items/feedback/clear` | `{item_id, item_digest, session_revision}` | `MutationResult` |
| GET | `/notes?key=<urlencoded canonical key>` | — | `NoteView` |
| POST | `/notes/save` | `{symbol_key, base_revision, body}` | `NoteView` (409 `note_stale`) |
| POST | `/labels/set` | `{session_revision, symbol_key, values}` | `MutationResult` (`session_replaced: true`) |
| GET | `/presets` | — | `{presets: {id, text}[]}` |
| POST | `/presets/save` | `{presets: {id, text}[]}` | `{presets: {id, text}[]}` |
| POST | `/rescan` | `{}` | `MutationResult` (`session_replaced: true`) |
| POST | `/sign/prepare` | `{session_revision, accept_baseline, accept_policy_change}` | `PrepareResult` |
| POST | `/sign/complete` | `{session_revision, event}` | `SignResult` |
| GET | `/events` | — | `text/event-stream` |

Notes:

- `item_digest` and `session_revision` are both checked on every item mutation.
  Either mismatch is `session_stale` (409) and nothing is written.
- Approving touches exactly one item digest. There is no bulk endpoint and there
  never will be: **no parent, child, sibling, label peer, or referenced type ever
  inherits a decision.** A UI that wants to approve several items issues several
  calls.
- `/labels/set` regenerates the surface, so the response never claims the old
  revision is still current.
- `/sign/prepare` **always** rescans before issuing an unsigned event. If the
  rescan changes the item set, it returns `stale` and issues nothing.
- `/sign/complete` verifies the returned event's signature, that the signing
  pubkey is trusted, and that the content is byte-identical to what
  `/sign/prepare` issued for this session revision. Any mismatch stores nothing.
- `accept_baseline` must be `true` when `mode === "baseline"`; otherwise `/sign`
  returns `blocked`. This is the single baseline grandfathering confirmation.
- `accept_policy_change` must be `true` when `policy.changed_since_signed` is
  true; otherwise `/sign` returns `blocked`. A policy edit that produced no
  surface change is otherwise invisible to a reviewer looking at an empty diff.
  These are the only two confirmations in the signing flow; an ordinary reviewed
  change has none.
- Presets are user-local, under `UserPaths::client_dir("web")/feedback_presets.json`.
  They are never repository state and never touch policy, review state, or the
  signed surface.
- The trusted key is **never** supplied by the browser and never read from anywhere
  under the repository. No endpoint accepts one.

## Event stream

`GET /api/v1/events` returns `text/event-stream`, `Cache-Control: no-store`,
`X-Accel-Buffering: no`. No credential is required, same as every other route.
The one thing this endpoint does specially: because `EventSource` cannot set
request headers at all, it accepts the protocol version as `?api=1` in
addition to `X-Symbol-Gate-Api`, and the request is still accepted even if
neither is present.

Events:

| event | data | meaning |
|---|---|---|
| `hello` | `{revision}` | sent immediately on connect |
| `session` | `{revision, category}` | refetch `GET /session` |
| `note` | `{symbol_key, revision}` | that note changed on disk |
| `signing` | `{state, message}` | `state` is `started` / `succeeded` / `failed` |

`category` ∈ `approval feedback labels rescan signing extraction blocked`.

A `:keepalive` comment line is emitted every 20 seconds.

Events are advisory. The client never applies an incremental patch from an event;
it refetches the complete session. After any reconnect it refetches the complete
session rather than assuming it missed nothing.

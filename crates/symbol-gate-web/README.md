# symbol-gate-web

The local browser approval application for Symbol Gate: a loopback HTTP server
that serves an embedded React application and a versioned same-origin JSON API
over the Symbol Gate engine.

`symbol-gate serve` — and the bare `symbol-gate review` — start it.

## What it is for

Symbol Gate can mechanically extract, diff, approve, sign, and verify a
repository's symbol surface. That machinery is only worth having if the human
review step is cheaper than reading the implementation.

So the product here is **the symbol tree**. A reviewer scans a hierarchy of real
source symbols — crate, module, type, member, callable, parameter — and notices
that a name sounds wrong before opening any secondary panel. `MissingEventId` is
easy to judge when it is visibly nested under `CreateSimpleGroupError`, itself
under simple-group creation. The same name shown alone is not.

Everything else is subordinate to that. The inspector holds the decision, the
exact canonical facts that changed, notes, and type navigation. There is no
source viewer, no file-path panel, no generated explanation, no dashboard.

## What it is not

The browser is **not the approval authority**. It operates the core review
session and asks this process to invoke an external signer only once the core
reports every current item approved. It never holds a private key, never
supplies a trusted key, and never decides readiness.

## Architecture

```
lib.rs          serve(), ReviewServerOptions
engine/         the ONLY boundary to symbol-gate-core
  mod.rs        the Engine trait, EngineSnapshot, EngineNote
  workspace.rs  the real adapter over core's Workspace
  fake.rs       an in-memory Engine, so everything above is testable
wire.rs         the protocol types in docs/REVIEW-API.md
projection.rs   surfaces + session -> the deterministic symbol tree
state.rs        the snapshot cache, security guards, and event fan-out
api.rs          route handlers
assets.rs       the embedded frontend bundle
browser.rs      launching the platform browser
token.rs        the process-scoped session token
http/           a self-contained blocking HTTP/1.1 and SSE server
build.rs        generates the embedded asset table from frontend/dist
```

Two decisions shape the rest:

**Everything above `engine::Engine` is testable without a repository, an
extractor process, or a signing key.** That is what `fake.rs` is for, and it is
why the routing, projection, and protocol layers could be built and tested
before the core engine existed.

**No async runtime and no HTTP framework.** The server is blocking, over
`std::net::TcpListener`, with a bounded thread pool. The crate adds **no
third-party dependency at all** beyond what the workspace already carries —
`symbol-gate-core`, `serde`, `serde_json`, `sha2`, `hex`, `getrandom`. The whole
traffic is a handful of same-origin connections from a client this crate also
ships; pulling in an async ecosystem to serve that would cost far more than it
buys, and it would undercut the promise that this needs no daemon, no hosted
service, and no network access.

## Security properties

These are properties of the code's shape, not policies someone has to remember.

- **Loopback only.** `Server::bind` writes the address as a literal
  `[127, 0, 0, 1]`. There is no host field, no `--host` flag, and no code path
  that constructs another address. The port is ephemeral by default and read
  back from the kernel.
- **A mandatory process-scoped token.** 256 bits from the operating system;
  a randomness failure is an error, never a weaker fallback. Compared in
  constant time. `Debug` is hand-written to print `SessionToken(<redacted>)`.
  Not `Clone`, no setter, never persisted. It dies with the process.
- **Delivered through the URL fragment**, so it never reaches a server log. The
  frontend strips it with `history.replaceState` and holds it in memory only —
  never `localStorage`, never a cookie. The one exception is
  `GET /api/v1/events?token=`, because `EventSource` cannot set headers; that is
  the only place a token may appear in a URL.
- **Origin is validated on every mutation**, against the server's own origin,
  compared whole.
- **A restrictive Content Security Policy** with no `unsafe-inline` and no
  remote host. The production bundle loads no remote script, font, image, or
  analytics, and works with no internet connection.
- **Redaction at the engine boundary.** No response body carries private key
  material, a signer's raw output beyond a sanitized one-line reason, or an
  absolute filesystem path. Core errors embed absolute paths; they do not
  survive this boundary.
- **No endpoint accepts a trusted key**, and nothing here reads one from
  anywhere under the repository.

## Invariants the UI could quietly break

Each of these has a regression test, because each is a way the product could
keep working while ceasing to mean anything.

- **No invented hierarchy.** Every row is a real symbol from the current or
  approved surface. Labels, kinds, change types, and search results never become
  parents.
- **No inherited approval.** Approving anything approves exactly one item
  digest. There is one approve endpoint, taking one item id and its exact
  digest. There is no bulk endpoint and there will not be one.
- **No hidden work.** Collapsing, filtering, searching, resizing, virtualizing,
  navigating, and rescanning never reduce the set of required decisions and
  never enable signing while a pending item exists.
- **No authoritative state in the browser.** `localStorage` holds panel width,
  collapsed branches, and the last selected tab. Never a decision, never
  feedback, never signing state, never the token.
- **Carried approvals are visually distinct.** An approval this browser did not
  just make is not evidence a human made it — an extractor is a
  repository-configured command running as the user, and a session poisoned
  during one run is the legitimate prior session at the next. The frontend
  tracks, in memory for one sitting, which digests it approved, and renders the
  rest differently. Presentation only: never persisted, never sent, never
  affecting readiness.

## The protocol

`docs/REVIEW-API.md` is the single source of truth. Both halves are written from
it — `src/wire.rs` and `frontend/src/api/types.ts` — and when code and document
disagree, the document wins.

## Building

The Rust crate builds without a frontend bundle: `build.rs` emits an empty asset
table, `assets::is_embedded()` reports false, and a `cargo:warning` says how to
produce one. That keeps `cargo build` working without Node.

For a binary that can actually serve:

```sh
npm --prefix frontend ci
npm --prefix frontend run build     # produces frontend/dist
cargo build -p symbol-gate --release
```

The bundle is content-hashed and reproducible, and is embedded with
`include_bytes!`. There is no Node.js requirement at runtime.

`symbol-gate` builds with the `web` feature on by default. `--no-default-features`
drops this crate and leaves the complete command-line review workflow; the
`serve` command then says what the binary was built without.

## Testing

```sh
cargo test -p symbol-gate-web          # unit and contract tests
npm --prefix frontend test             # component, hook, and axe tests
npm --prefix frontend run e2e          # Playwright end-to-end
```

Review-session fixtures live in `fixtures/` here and in `frontend/fixtures/`.
They are complete, contract-valid `SessionResponse` documents, validated
mechanically rather than by eye. They are a different thing from the repository
root's `fixtures/`, which holds fixture *repositories* for the core build.

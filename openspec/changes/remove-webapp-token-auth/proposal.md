## Why

The review server binds `127.0.0.1` only, which already keeps remote network attackers out. On top of that it runs a bespoke, per-process bearer-token scheme (URL-fragment delivery, in-memory-only custody, constant-time compare) plus an `Origin` check on every mutating request. The product owner has decided this is unnecessary complexity for a strictly-local, single-user tool: the token exists to guard against a narrow threat (another browser tab on the same machine sending forged requests to the loopback port) that they have judged not worth the code, the extra frontend module, and the extra request plumbing it costs. If they ever want to expose a session beyond their own machine, that is a reverse-proxy's job (e.g. Caddy with HTTP auth in front), not this app's.

## What Changes

- **BREAKING**: The review server no longer requires `Authorization: Bearer <token>` on any request. `/api/v1/*` and the static bundle are open to anything that can reach `127.0.0.1:PORT`.
- **BREAKING**: The review server no longer checks the `Origin` header on mutating (`POST`) requests. `origin_rejected` is removed as an error code.
- **BREAKING**: `symbol-gate review` no longer mints a per-process token and no longer opens the browser at a URL carrying `#t=<token>`. It opens (or prints) a plain `http://127.0.0.1:PORT/` URL.
- The frontend no longer reads, strips, or forwards any token. `src/api/token.ts` and its `MissingSessionTokenError`/`missing_token` fatal state are removed. Every client request drops the `Authorization` header.
- `docs/REVIEW-API.md` § Transport is rewritten to document the new, auth-free contract as the law both halves implement from.
- Every test and fixture that currently exercises `unauthorized` or `origin_rejected` behavior is removed or rewritten to reflect that those conditions no longer exist.

## Capabilities

### New Capabilities

- `webapp-review-transport`: how a browser reaches the local review server and the static bundle over HTTP — binding, same-origin serving, and (after this change) the explicit absence of a request-level auth or origin gate. No existing spec file covers the review server's transport contract today, so this is authored as new rather than as a delta against nothing.

### Modified Capabilities

_(none — no existing `openspec/specs/**` capability currently documents this behavior; see above)_

## Impact

- **Rust**: `crates/symbol-gate-web/src/token.rs` (deleted), `api.rs` (drop the bearer-token and `Origin` checks from every handler), `http/*` (drop whatever request plumbing exists solely to carry/compare the token), `lib.rs`/`ReviewServerOptions` (stop minting a token, stop building the `#t=` URL), `wire.rs`/error codes (`unauthorized`, `origin_rejected` removed from `WebErrorCode`).
- **CLI**: `crates/symbol-gate/` — wherever `review` constructs and prints/opens the URL.
- **Frontend**: `frontend/src/api/token.ts` (deleted), `client.ts` (drop the `Authorization` header and the token-missing gate), `events.ts` (drop `?token=` from the event-stream URL), `state/session.ts` / the app shell (drop the `missing_token` fatal screen and its state).
- **Docs**: `docs/REVIEW-API.md` § Transport, and any other doc referencing the token/Origin scheme as a security property of the product.
- **Tests/fixtures**: any Rust test asserting `401 unauthorized` or `403 origin_rejected`; any frontend/Playwright test constructing a `#t=` URL or asserting the missing-token screen; `docs/WEBAPP-WORKER-CONTRACT.md`'s "No private key in the browser" / "No authoritative state in the browser" invariants stay intact (this change removes an auth token, not signing key custody or decision state), but its text should be checked for stale references to the token scheme.

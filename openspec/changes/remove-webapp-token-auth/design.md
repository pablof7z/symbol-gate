## Context

See `proposal.md` § Why for motivation. Today, per `docs/REVIEW-API.md` § Transport: the server binds `127.0.0.1`; every request requires `Authorization: Bearer <session-token>`; the token is minted per process and delivered once via `#t=<token>` in the launch URL; every `POST` additionally requires a matching `Origin` header; `unauthorized` (401) and `origin_rejected` (403) are the corresponding error codes. `crates/symbol-gate-web/src/token.rs` owns token minting and constant-time comparison; `api.rs` enforces both checks on every handler; `frontend/src/api/token.ts` owns browser-side custody (read-once from the URL fragment, stripped immediately, held only in a module-private variable); `client.ts` attaches the header; `events.ts` attaches `?token=` (the one place a token may appear in a URL, since `EventSource` cannot set headers).

## Goals / Non-Goals

**Goals:**
- Remove every line of code whose only purpose is the token/Origin scheme, on both the Rust and frontend sides.
- Leave `127.0.0.1`-only binding exactly as it is today — that stays the product's entire access-control story.
- Keep `docs/REVIEW-API.md` accurate as the wire contract both halves are written from, per its own "law" status.

**Non-Goals:**
- Adding any replacement auth mechanism, optional flag, or configuration toggle. This is a removal, not a swap — the product owner's explicit position is that loopback binding is sufficient and anything beyond that is the operator's own problem (e.g. a reverse proxy).
- Changing anything about signer/key custody (`docs/WEBAPP-WORKER-CONTRACT.md`'s "No private key in the browser" invariant is untouched — this change removes a request-auth token, not signing-key material).
- Changing decision/session state authority or `localStorage` rules — unrelated to this change.

## Decisions

**Remove rather than make optional.** A feature flag or `--no-auth` switch would keep both code paths alive, double the surface every future change to `api.rs`/`client.ts` has to reason about, and contradicts the explicit direction: the token scheme is judged not worth keeping *at all*, not worth keeping *behind a flag*. Alternative considered and rejected: keep the token machinery but default it off — rejected because it's the exact complexity being removed, just hidden.

**Origin check goes with the token, not separately re-justified.** The Origin check's only role was defense-in-depth for the same threat model the token addressed (a foreign page issuing requests to the loopback server). With no token to protect, an Origin check on its own would just reject legitimate same-machine tools (curl, scripts, other local clients) for no remaining benefit. Removed in the same pass.

**Launch URL becomes a plain path, not a path with an empty fragment.** `symbol-gate review` prints/opens `http://127.0.0.1:PORT/` — no `#`, no empty query string left over from the old scheme. Anything that would leave a vestigial `#t=` parse point in the URL builder is dead code and goes too.

## Risks / Trade-offs

- **[Risk]** Any other local process or browser tab can now issue requests — including mutating ones — to a running review session with zero gate beyond guessing/scanning the loopback port. → **Mitigation**: none within this product, by explicit decision (see proposal's Why and the removed requirements' Migration note in the spec delta). Documented plainly in `docs/REVIEW-API.md` so it's not a silent regression future readers have to rediscover.
- **[Risk]** `docs/REVIEW-API.md` is treated as law by both implementation halves (`docs/WEBAPP-WORKER-CONTRACT.md` rule 3). Any future worker reading the transport section on a checkout mid-migration could implement against a stale description. → **Mitigation**: update the doc in the same pass as the code, not after.
- **[Risk]** Tests/fixtures asserting `401`/`403` behavior, if left behind, would either fail (if enforcement code is gone) or silently pass for the wrong reason (if a fixture just happens not to exercise the removed path). → **Mitigation**: explicitly enumerate and update/remove them as part of this change rather than leaving them for a later, unrelated CI failure to surface.

## Migration Plan

Single-pass removal, no staged rollout: this is a pre-1.0, single-maintainer local tool with no deployed instances to migrate. Rust and frontend changes land together since `docs/REVIEW-API.md` must describe one consistent contract at all times per the worker contract's own rule. No rollback plan beyond normal git revert — there is no persisted state whose shape depends on the token existing.

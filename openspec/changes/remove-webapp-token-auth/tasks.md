## 1. Rust server: remove token minting and enforcement

- [x] 1.1 Delete `crates/symbol-gate-web/src/token.rs` and its `pub mod token;` declaration in `lib.rs`; verify `cargo build -p symbol-gate-web` fails at every now-dangling reference so nothing is missed
- [x] 1.2 Remove the bearer-token check and the `Origin` header check from every handler in `api.rs`; verify no handler references `Authorization`, `Bearer`, or `Origin` (`grep -rn` returns nothing outside comments/docs)
- [x] 1.3 Remove token-carrying request plumbing from `http/*` (whatever exists solely to read/compare the token or the event-stream `?token=` query param); verify `cargo test -p symbol-gate-web` passes
- [x] 1.4 Remove `unauthorized` and `origin_rejected` from `WebErrorCode` in `wire.rs` and every match arm/response path that produces them; verify `cargo build -p symbol-gate-web` and `cargo clippy -p symbol-gate-web` are clean
- [x] 1.5 Stop minting a token and building a `#t=` fragment in `lib.rs`/`ReviewServerOptions`; the launch URL becomes `http://127.0.0.1:PORT/` with no fragment; verify by inspection and by the CLI task below

## 2. CLI: plain launch URL

- [x] 2.1 Update `crates/symbol-gate/src/commands/serve.rs` (and any other CLI code building or printing the review URL) to use the plain URL with no token; verify `cargo test -p symbol-gate` passes and a manual `symbol-gate review` run opens/prints a `#`-free URL — confirmed via manual smoke test (`symbol-gate serve --no-open` printed `http://127.0.0.1:51299/`); no other URL-building code found in `crates/symbol-gate/`

## 3. Rust tests and fixtures

- [x] 3.1 Remove or rewrite every Rust test asserting `401 unauthorized` or `403 origin_rejected`; verify `cargo test --workspace` passes with zero references to either code remaining in test names or assertions — `cargo test -p symbol-gate-web` clean (232 unit + 13 contract tests); `cargo test --workspace` fails, but from a pre-existing, unrelated break in `crates/symbol-gate/tests/{cli_args,cli_e2e}.rs` (stale `signer_key` field references from an earlier unrelated rename, confirmed via `git status`/`git log` to predate this change)
- [x] 3.2 Update any fixture or test helper that constructs requests with an `Authorization` header or `Origin` header purely to satisfy the old checks; verify the same tests pass without those headers

## 4. Frontend: remove token custody and usage

- [x] 4.1 Delete `frontend/src/api/token.ts` and its test file; verify `npm run typecheck` fails at every now-dangling import so nothing is missed
- [x] 4.2 Remove the `Authorization` header and the token-missing gate from `frontend/src/api/client.ts`; verify `npm run typecheck` passes
- [x] 4.3 Remove `?token=` from the event-stream URL in `frontend/src/api/events.ts`; verify its colocated test no longer asserts a token query param
- [x] 4.4 Remove the `missing_token` fatal state and its screen from `frontend/src/state/session.ts` and `frontend/src/App.tsx` (`MissingTokenState`, `FatalReason`'s `missing_token` variant, and the branch that renders it); verify `npm run typecheck` passes and no component imports `MissingTokenState` or references `missing_token`
- [x] 4.5 Remove `MissingSessionTokenError` from `frontend/src/api/errors.ts` if nothing else uses it; verify `npm run typecheck` passes — its one other caller (`state/session.ts`'s `recordFailure`) was removed in the same pass
- [x] 4.6 (follow-up, not in the original breakdown) Remove `UnauthorizedError`/`isUnauthorizedError`, the `unauthorized` member of `ApiFailureKind`/`FatalReason`, and `"unauthorized"`/`"origin_rejected"` from `frontend/src/api/types.ts`'s `WEB_ERROR_CODES` — dead code once the Rust side (task 1.4) stops ever emitting either code, and `types.ts` is the TS half of the wire contract that must stay byte-compatible with `wire.rs`. Updated `types.test-d.ts`'s `_webErrorCodeCount` from 7 to 5 accordingly.

## 5. Frontend tests

- [x] 5.1 Update every colocated test that constructs a `#t=` URL, injects a token, or asserts the missing-token screen; verify `npm test` passes with zero references to a session token remaining — includes updating `client.test.ts`/`session.test.ts` error-envelope-parsing cases and classes for the task 4.6 follow-up
- [x] 5.2 Update Playwright specs under `e2e/` that construct a `#t=` launch URL; verify `npx tsc --noEmit -p e2e` passes (full Playwright run only if a browser is available in this environment) — `tsc --noEmit -p e2e` shows 4 pre-existing errors unrelated to this change (confirmed via `git stash` diff: stale `signer_failed`/`signer_hint`/`SymbolView` field drift in `stub-server.ts`)

## 6. Documentation

- [x] 6.1 Rewrite `docs/REVIEW-API.md` § Transport to describe the no-auth contract (loopback binding only, no `Authorization`, no `Origin` check, plain launch URL); remove `unauthorized`/`origin_rejected` from its error code table; verify no other section of that document still describes the token scheme
- [x] 6.2 Check `docs/WEBAPP-WORKER-CONTRACT.md` and `frontend/README.md` for stale references to the token/Origin scheme and update them; verify by `grep -rn "bearer\|Bearer\|origin_rejected\|session.token\|#t="` across `docs/` and `frontend/README.md` returning nothing stale — also updated `crates/symbol-gate-web/README.md`, found carrying the same stale claims though not explicitly named in this task

## 7. Whole-tree verification

- [x] 7.1 `cargo test --workspace` passes — **caveat**: fails workspace-wide only because of the pre-existing, unrelated `cli_args`/`cli_e2e` break noted in 3.1; every crate this change touches (`symbol-gate-web`, `symbol-gate`) passes on its own (`cargo test -p symbol-gate-web`, `cargo test -p symbol-gate --bin symbol-gate --features web`)
- [x] 7.2 `cargo clippy --workspace` adds no new warnings — confirmed clean (exit 0), remaining warnings are pre-existing and in `symbol-gate-core`/unrelated `symbol-gate` files
- [x] 7.3 `npm run typecheck && npm run lint && npm test` (in `frontend/`) all pass — typecheck/test clean; lint shows only pre-existing, unrelated errors (2 in `SignButton.tsx`/`SearchPalette.tsx`, 3 in `SymbolDocs.tsx` from separate in-progress markdown-rendering work already present in this worktree before this change)
- [x] 7.4 `grep -rn` across `crates/symbol-gate-web`, `crates/symbol-gate`, `frontend/src`, and `docs/` for `token`, `Bearer`, `origin_rejected`, `unauthorized` turns up nothing but unrelated hits (e.g. a signer's own "trusted key" language, which is a different concept) — every remaining hit is read and confirmed unrelated, not just counted — confirmed on both the Rust side (HTTP token grammar, `scrub_token`/`redact_paths_in_token` helpers, unrelated) and the frontend side (one hit: `"sessionToken"` as an example forbidden-key string in `preferences.test.ts`'s allow-list test, unrelated to the removed module)

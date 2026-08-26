# Symbol Gate webapp — implementation worker contract

Read this and `docs/REVIEW-API.md` before touching anything. You are one of many
workers building the local browser approval application described in
`openspec/changes/build-symbol-gate-webapp/`.

A second Claude session is concurrently implementing the core engine and CLI under
`crates/symbol-gate-core/` and `crates/symbol-gate/`. **Those are not yours.**

## Absolute rules

1. **Own only your files.** Your brief names the exact files you own. Never edit a
   file another worker owns, and never edit `crates/symbol-gate-core/**` or
   `crates/symbol-gate/**` under any circumstance. If you need a change outside
   your files, DO NOT make it — report it in your final message and work around it.
2. **Do not change public signatures** in files you own unless your brief says you
   may. Other workers are compiling against them right now.
3. **`docs/REVIEW-API.md` is law.** Both wire halves are written from it. If your
   code and that document disagree, your code is wrong. If the document is wrong,
   report it; do not unilaterally diverge.
4. **Never call `symbol_gate_core` outside `engine.rs`.** Every other Rust module
   depends on the `Engine` trait and the types in `wire.rs`, so every one of them
   is testable with `FakeEngine` and none of them blocks on the other session.
   (`wire.rs` and `projection.rs` may import the pure data types —
   `symbol::*`, `surface::Surface`, `review::*`, `diff::*` — but never `Workspace`,
   never the filesystem, never a process.)
5. **Fail closed.** Every uncertain, missing, malformed, or partial condition is an
   error with the most specific code, never a silently empty or partial result.
   A partial extraction is never rendered as reviewable work.
6. **Determinism is the product.** The projection order, the row contents, and the
   canonical facts must be identical for identical input. No `HashMap` iteration
   order, no timestamps, no locale, no randomness anywhere that reaches output.
   Use `BTreeMap`/`BTreeSet` and explicit sorts.
7. **Keep `#![warn(missing_docs)]` clean** in Rust. Every public item needs a doc
   comment. Comments explain *why*, not *what*; match the density already in
   `crates/symbol-gate-core/src/`.
8. **Test your own module in-file** (`#[cfg(test)] mod tests`) with hand-built
   inputs. Do not write cross-module integration tests — other modules may still be
   `todo!()`. Frontend workers colocate `*.test.tsx` next to the component.
9. **Verify before you finish.** Rust: `cargo test -p symbol-gate-web` must pass and
   `cargo clippy -p symbol-gate-web` must add no warnings in your files. Frontend:
   `npm run typecheck`, `npm run lint`, and `npm test` must pass. Use the
   `CARGO_TARGET_DIR` your brief gives you to avoid lock contention.
10. **Never claim something is absent without running the search that proves it.**

## The product in one paragraph

The symbol tree is the product. A reviewer scans a hierarchy of *actual source
symbols* — crate, module, type, member, callable, parameter — and notices that a
name sounds wrong before opening any secondary panel. Every changed symbol is one
independently selectable, independently approvable row. The inspector is secondary:
it holds the decision controls, the exact canonical facts that changed, notes, and
type navigation. The browser is not the approval authority; it operates the core
review session and asks the local process to invoke an external signer only when
the core says every current item is approved.

## Invariants your UI can quietly break

- **No invented hierarchy.** Every tree row is a real symbol from the current or
  approved surface. Labels, kinds, categories, change types, and search results
  never become parents, sections, or grouping nodes.
- **No inherited approval.** Approving anything approves exactly one item digest.
  No parent, child, sibling, label peer, or referenced type inherits it. There is
  no bulk-approve endpoint and no "approve all" control.
- **No hidden work.** Collapsing, filtering, searching, resizing, virtualizing,
  navigating, or rescanning never removes an item from the set of required
  decisions and never enables signing while a pending item exists.
- **No source viewer.** No file paths, no line numbers, no copied declarations, no
  `pub enum Foo { … }` blocks — not in the tree, not in the inspector.
- **No generated prose.** Summaries are source-owned. A missing required summary is
  shown plainly as missing and blocks approval; it never hides the symbol and is
  never filled in by the application.
- **No dashboard chrome.** No persistent counters, no status cards, no sidebar, no
  breadcrumbs, no progress bars, no `What is this?` headings, no data tables.
- **No private key in the browser.** No API response, bundle, or log line carries
  key material, a signer credential, or a raw signer transcript.
- **No authoritative state in the browser.** `localStorage` may hold only
  presentation preferences: panel width, collapsed branches, last selected tab.
  Never a decision, feedback text, signing state, or the session token.

## Rust layout — `crates/symbol-gate-web/src/`

```
lib.rs          ORCHESTRATOR  crate root, ReviewServerOptions, serve()
engine.rs       W-ENGINE   the ONLY module that touches symbol_gate_core::workspace
wire.rs         W-WIRE     serde DTOs for docs/REVIEW-API.md + error envelope
projection.rs   W-PROJ     surfaces + session -> deterministic Vec<TreeNode>
state.rs        W-STATE    server state: snapshot cache, revisions, SSE broadcast
api.rs          W-API      route handlers: Request -> Response over state
assets.rs       W-ASSETS   embedded static bundle, MIME, CSP, cache headers
browser.rs      W-ASSETS   opening the platform browser
token.rs        ORCHESTRATOR  session token generation and constant-time compare
http/mod.rs     W-HTTP     module root and public re-exports
http/request.rs W-HTTP     HTTP/1.1 request line, headers, body parsing
http/response.rs W-HTTP    response building and writing
http/server.rs  W-HTTP     TcpListener, thread pool, keep-alive, dispatch
http/sse.rs     W-HTTP     server-sent event stream writer
build.rs        W-ASSETS   generates the embedded asset table from frontend/dist
```

## Frontend layout — `frontend/`

```
package.json, vite.config.ts, tsconfig*.json, tailwind.config.ts,
postcss.config.js, index.html, components.json      F-SCAFFOLD
src/components/ui/**                                F-SCAFFOLD  (shadcn primitives, owned)
src/styles/globals.css                              F-SCAFFOLD
src/api/types.ts, src/api/client.ts, src/api/events.ts   F-CLIENT
src/state/**                                        F-CLIENT    (session store, revisions)
src/tree/**                                         F-TREE      (SymbolTree, rows, virtualization)
src/inspector/**                                    F-INSPECTOR (panel, canonical facts, tabs)
src/decisions/**                                    F-DECISIONS (approve, feedback, presets, shortcuts)
src/notes/**                                        F-NOTES     (Markdown editor, autosave, conflict)
src/labels/**                                       F-NOTES     (inline labels, label popover)
src/search/**                                       F-SEARCH    (Command palette, type navigation history)
src/shell/**                                        F-SHELL     (header, Sign, blocking states, layout)
src/App.tsx, src/main.tsx                           F-SHELL
e2e/**, playwright.config.ts                        F-E2E
```

## Storage the webapp may touch

- User-local only, through the `Engine`: `UserPaths::client_dir("web")/feedback_presets.json`.
- Nothing else. The webapp never writes to `.symbol-gate/` except through the
  engine's note and label operations.

## Definition of done for a worker

Your files compile, your tests pass, your module has no `todo!()` left, `clippy`
is clean, and your final message states: what you implemented, every public item
you added, anything you needed from another worker and worked around instead, and
every assumption you made. Do not report completion for work you did not verify.

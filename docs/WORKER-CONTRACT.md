# Symbol Gate — implementation worker contract

> **Historical.** This is the brief that was handed to the workers who built the
> initial implementation, kept as the record of what they were told. Its premise is
> finished — no `todo!()` remains in the workspace — and the layout and CLI surface
> it describes are the ones from that brief, not the ones that exist now. The
> review-session model it names (`review start / approve / clear-feedback`,
> `feedback list / export`, `notes path`, `approved/statement.json`) was removed
> when approval became derived per symbol.
>
> For what is actually there: [cli.md](cli.md) for the command surface,
> [canonical-surface.md](canonical-surface.md) for the documents and the key
> grammar, [trust-model.md](trust-model.md) for what a signature proves. Read those
> instead of this. The rules under "Absolute rules" below are the part that has
> aged well and still describe how this codebase is written.

Read this before touching anything. The workspace already compiles: every module
has concrete public types and `todo!()` bodies. Your job is to replace the
`todo!()`s **in the files you own** with real implementations.

## Absolute rules

1. **Own only your files.** Never edit a file another worker owns. If you need a
   change to a shared type, DO NOT make it — report it in your final message and
   work around it. The orchestrator integrates.
2. **Do not change public signatures** in files you own unless your brief says
   you may. Other workers are compiling against them right now.
3. **Do not add workspace dependencies.** Available already: serde, serde_json,
   sha2, hex, thiserror, toml, globset, walkdir, unicode-normalization, scip,
   protobuf, k256 (features schnorr+std), bech32, dirs, getrandom; dev-dep tempfile.
   CLI crate also has clap (derive) and anyhow.
4. **Fail closed.** Every uncertain, missing, malformed, or partial condition is
   an `Err` with the most specific `ErrorCode`, never a silently empty result.
5. **Determinism is the product.** No timestamps, absolute paths, locale, HashMap
   iteration order, or randomness may reach anything that gets hashed. Use
   `BTreeMap`/`BTreeSet` and explicit sorts.
6. **Keep `#![warn(missing_docs)]` clean.** Every public item needs a doc comment.
   Comments explain *why*, not *what*; match the density already in the file.
7. **Unit-test your module in-file** (`#[cfg(test)] mod tests`) using
   hand-constructed inputs. Do NOT write cross-module integration tests — other
   modules are still `todo!()`. Deterministic fixture tests for every
   canonicalization rule you implement, and adversarial tests for every tamper
   path you implement.
8. **Verify before you finish**: `cargo +stable test -p <crate> <your module>`
   must pass and `cargo +stable clippy` must not add warnings in your files.
   Use your own `CARGO_TARGET_DIR` (given in your brief) to avoid lock contention.
9. **Never claim something is absent without running the search that proves it.**

## The product in one paragraph

Symbol Gate extracts a repository's declared vocabulary (packages, modules,
types, traits, functions, methods, fields, variants, **and parameters**) into a
deterministic canonical surface, diffs it against the last signed surface, makes
one review item per changed symbol, and accepts the result only when an
externally trusted Nostr public key verifies a BIP-340 signature over an
approval event binding the exact canonical surface + policy. Coding agents are assumed to control the whole
repository, including everything under `.symbol-gate/` — the trusted key file
among it. What they do not control is the private key, and no signature exists
without it.

## Invariants that cut across modules

- **No invented hierarchy.** A parent is only ever a real source-owned parent
  reported by the language indexer. Labels, kinds, and categories never become
  parents.
- **Child-independent parents.** A node's canonical content never mentions its
  children. Adding an enum variant or a parameter produces exactly one review
  item — the child — and leaves the parent unchanged.
- **Paths and ranges are inspection metadata only.** They never enter a canonical
  node, a digest, or a symbol key.
- **No inherited approval.** Approving anything approves exactly one item digest.
- **Repository files are never authority.** Trusted keys come from a CLI path or
  user/CI trust config; a key named by repository contents has none.
- **Approval binds no Git commit.** Rebases and body-only edits keep it valid.
- **Summaries are source-owned.** First non-empty prose paragraph of attached
  documentation, or a package manifest description. Never AI-generated. A missing
  summary stays visible as missing; it never removes a symbol from review.
  Context-bearing symbols (`SymbolKind::is_context_bearing`) that are new or
  changed are *not approvable* until source supplies one — except where the
  explicit initial baseline grandfathers a pre-existing omission.

## Layout

```
crates/symbol-gate-core/src/
  canonical.rs   DONE  canonical JSON (RFC8785-style), text normalization, digests
  error.rs       DONE  ErrorCode taxonomy + exit codes
  symbol.rs      DONE  SymbolKey / SymbolKind / Visibility / Shape / TypeReference / CanonicalNode
  surface.rs     DONE  Surface (sorted nodes, digest, ancestors, children)
  policy.rs      DONE  Policy, ExtractorConfig, labels, digest, TOML load/save
  store.rs       DONE  RepoPaths / UserPaths / atomic writes / repository ids
  inventory.rs         source-file inventory + coverage classification
  extractor/mod.rs     extractor process protocol, timeouts, version pinning
  extractor/native.rs  versioned non-SCIP extractor contract
  extractor/scip_adapter.rs  SCIP index -> canonical candidates
  extractor/presets.rs rust-analyzer / scip-typescript presets
  scan.rs              inventory -> extract -> filter -> canonical surface
  diff.rs              added / removed / changed with exact item digests
  review.rs            sessions, decisions, readiness
  notes.rs             symbol-owned Markdown notes
  feedback.rs          reviewer feedback + collaborative export
  approval.rs          canonical approval statement + stored approved state
  signing.rs           external signer contract, event verification, trusted keys
  verify.rs            fresh extraction vs signed evidence
crates/symbol-gate/src/   CLI
fixtures/                 Rust + TypeScript fixture repositories
docs/                     product documentation
```

## Storage layout (repository, untrusted)

**Superseded.** `approved/` now holds `index.json` and one signed event per file
under `events/`; there is no `statement.json`, no `feedback/`, and no user-local
`session.json`. See
[canonical-surface.md](canonical-surface.md) for the layout that exists.

```
.symbol-gate/
  policy.toml
  approved/{surface.json,statement.json,statement.event.json}
  notes/<32-hex>.md
  feedback/current.json
  work/                 extractor scratch; never in scope, never authority
```

User-local (authoritative for review state, never for verification):
`$SYMBOL_GATE_HOME` or the platform data dir + `symbol-gate/`:
`repos/<repository_id>/session.json`, `trusted_keys`, `signer.json`.

## CLI surface (worker W10 owns this)

**Superseded.** This is the surface as briefed. Most of it no longer exists — see
[cli.md](cli.md) for the nine commands that do.

```
symbol-gate init | scan | status
symbol-gate review start | list | approve <item-id> | feedback <item-id> <message>
symbol-gate review clear-feedback <item-id> | sign
symbol-gate feedback list | export
symbol-gate notes path <symbol-key>
symbol-gate verify
```
Every command takes `--json`. JSON success = one documented value with a schema
version; human progress text never mixes into stdout under `--json`. JSON failure
= `{schema_version, error:{code, message, details}}` with a non-zero exit from
`ErrorCode::exit_code()`.

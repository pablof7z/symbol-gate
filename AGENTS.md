# Symbol Gate repository guidance

## Build and test

- Build Rust with `tools/bazelw build //...` and run every Rust test binary with
  `tools/bazelw test //...`.
- `rules_rust` is pinned to 0.75.0 and Rust to 1.99.1. Keep `Cargo.toml` and
  `Cargo.lock`; crate_universe reads the lockfile.
- Do not add Cargo build, test, lint, formatting, install, or release commands.
- Remove worktrees with `tools/worktree-rm <path>` so their Bazel output bases
  are expunged before Git removes the worktree.

## Symbol approval boundary

Read [`docs/agents.md`](docs/agents.md) before changing a repository gated by
Symbol Gate. Never edit `.symbol-gate/trusted_keys` or try to sign on a
reviewer's behalf.

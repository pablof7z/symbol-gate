# Verifying anywhere

You need three things: the `symbol-gate` binary, the extractor toolchain the
signed policy pins, and the public key. No CI system, no network, no service.

```sh
git clone <repo> /tmp/review && cd /tmp/review

# The key comes from wherever you got it — a colleague, a release page, an
# organization keyring. Anywhere except this checkout.
export SYMBOL_GATE_TRUSTED_KEY=~/keys/symbol-gate.pub

symbol-gate verify --trusted-key "$SYMBOL_GATE_TRUSTED_KEY" --json
```

Exit 0 means an authorized key signed this exact canonical surface and policy,
and a fresh extraction of the working tree still produces them. Nothing else is
claimed: the signature says a person with the key approved these declarations,
not that the code behind them is correct.

`examples/ci/verify.sh` wraps that command with the checks a build log wants —
it refuses a key path inside the checkout, and it turns the exit code and the
JSON error into something readable. It has no CI dependencies either:

```sh
SYMBOL_GATE_TRUSTED_KEY=~/keys/symbol-gate.pub sh examples/ci/verify.sh
```

## Pin the toolchain

The extractor's version string is part of the signed policy digest. Upgrading
rust-analyzer or scip-typescript changes the digest, and verification fails with
`policy_changed` (exit 5) until someone reapproves. That is the intended
behavior — a new indexer can report a different surface, and a surface nobody
looked at is not an approved surface — but it means a verifier has to run the
version the policy names.

Read it out of the policy before you start:

```sh
grep -A1 pinned_version .symbol-gate/policy.toml
```

Then install that exact version. For Rust, `rustup toolchain install <version>
--component rust-analyzer` and `RUSTUP_TOOLCHAIN=<version>`; the bare
`rust-analyzer` on `PATH` is a rustup shim that otherwise resolves whatever
`rust-toolchain.toml` selects. For TypeScript, `npx @sourcegraph/scip-typescript@<version>`.

## Exit codes

0 clean, 2 an unapproved change, 3 a coverage or extraction failure, 4 invalid
or untrusted evidence, 5 a policy failure, 1 anything else. They come from
`ErrorCode::exit_code()` in `crates/symbol-gate-core/src/error.rs`. Codes 3, 4,
and 5 mean the question was never answered — treat them as failures, not as
permission to continue.

## What this does not depend on

Not GitHub, not GitLab, not any hosted runner, and not network access at
verification time. Not a server holding approval state: the evidence is in
`.symbol-gate/approved/`, and the authority is the key in your hand. Two people
with the same key and the same commit get the same answer, which is the property
that makes CI enforcement worth having and also the property that makes CI
enforcement replaceable.

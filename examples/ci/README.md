# CI enforcement examples

`symbol-gate verify` is the whole check. It reads the trusted keys committed
at `.symbol-gate/trusted_keys`, rebuilds the canonical surface from source,
and fails if it does not match a signed approval. No key handling, no network
access, no CI-specific API.

`.github/workflows/symbol-gate.yml` and `verify-gitlab.yml` run that same
command on two CI systems, to show there is no dependency on either.

## Pin the extractor toolchain

The extractor's version string is part of the signed policy digest, so the
verifier has to run the version the policy names:

```sh
grep -A1 pinned_version .symbol-gate/policy.toml
```

Install that exact version before calling `verify` — see the two workflow
files for how each CI system does it.

## Exit codes

0 clean, 2 an unapproved change (`surface_mismatch`), 3 a coverage or
extraction failure, 4 invalid or untrusted evidence, 5 a policy failure, 1
anything else. Treat 3, 4, and 5 as failures, not as "inconclusive, proceed" —
the question was never answered. The mapping comes from
`ErrorCode::exit_code()` in `crates/symbol-gate-core/src/error.rs`.

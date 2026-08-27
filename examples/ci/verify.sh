#!/bin/sh
# Verify that this checkout declares only the symbols an authorized key signed.
#
# CI is where this check runs. It is not what makes the check trustworthy. An
# agent with write access to this repository can delete the workflow that calls
# this script, and enforcement stops here — but it still cannot produce approval
# evidence that passes, because the private key is not in the repository and
# never was. The gate is the key. This script only makes the gate visible in a
# build log, and the same command reproduces the result anywhere.
#
# Needs: the `symbol-gate` binary, the extractor toolchain the signed policy
# pins, and a public key file. No network access. No GitHub API. No hosted CI
# service of any kind. See verify-generic.md to run this on a laptop.
#
# Exit codes are the contract, taken from `ErrorCode::exit_code()` in
# crates/symbol-gate-core/src/error.rs:
#
#   0  clean — fresh extraction matches the signed surface
#   1  unclassified — I/O, malformed persisted JSON, unusable arguments
#   2  unapproved change — `surface_mismatch`: source declares something no one
#      approved, or approved something that no longer matches
#   3  coverage or extraction failure — the surface could not be built honestly,
#      so nothing is asserted about it either way
#   4  evidence failure — signature invalid, signer untrusted, no trusted key,
#      evidence malformed, wrong repository, or stale approval
#   5  policy failure — policy malformed, changed since signing, or absent
#
# Treat 3, 4, and 5 as hard failures, not as "inconclusive, proceed". A build
# that cannot extract the surface has not shown the surface is unchanged.

set -eu

# --- the trusted key ---------------------------------------------------------
#
# The key path comes from the environment, and the environment comes from the CI
# system's own configuration: a secret written to a temp file, a mounted volume,
# an organization-level file. It must not come from the repository. Everything
# under the checkout is exactly what is under review, so a key committed
# alongside the code proves only that whoever last edited the code also chose
# the key that approves it. The refusal below is not a lint; it is the trust
# boundary, enforced.

: "${SYMBOL_GATE_TRUSTED_KEY:=}"
: "${SYMBOL_GATE_REPO:=}"
: "${SYMBOL_GATE_BIN:=symbol-gate}"

die() {
    printf 'symbol-gate: %s\n' "$1" >&2
    exit 1
}

if [ -z "$SYMBOL_GATE_TRUSTED_KEY" ]; then
    die 'SYMBOL_GATE_TRUSTED_KEY is unset. Point it at a public key file that
  lives outside this checkout — a CI secret written to a temp path, a mounted
  volume, or a path your CI system configures. There is deliberately no default
  and no fallback to a repository path.'
fi

[ -n "$SYMBOL_GATE_REPO" ] || SYMBOL_GATE_REPO=$(pwd -P)

# Absolute paths without realpath(1), which is absent on macOS and on minimal
# container images.
absolute() {
    absolute_dir=$(dirname -- "$1")
    absolute_base=$(basename -- "$1")
    ( cd -- "$absolute_dir" >/dev/null 2>&1 && printf '%s/%s\n' "$(pwd -P)" "$absolute_base" )
}

[ -f "$SYMBOL_GATE_TRUSTED_KEY" ] ||
    die "trusted key $SYMBOL_GATE_TRUSTED_KEY does not exist or is not a file"

key_path=$(absolute "$SYMBOL_GATE_TRUSTED_KEY") ||
    die "cannot resolve trusted key path $SYMBOL_GATE_TRUSTED_KEY"
repo_path=$(absolute "$SYMBOL_GATE_REPO") ||
    die "cannot resolve repository path $SYMBOL_GATE_REPO"

case "$key_path" in
"$repo_path" | "$repo_path"/*)
    die "trusted key $key_path is inside the repository under review ($repo_path).
  A key the repository supplies has no authority: anything that can edit the
  code can replace the key that approves it. Supply the key from CI
  configuration instead."
    ;;
esac

# --- run ---------------------------------------------------------------------
#
# Extra arguments are passed through, which is how verify-strict.sh adds
# --min-sequence.

printf 'symbol-gate: verifying %s against %s\n' "$repo_path" "$key_path"

if output=$( cd "$repo_path" && "$SYMBOL_GATE_BIN" verify --trusted-key "$key_path" --json "$@" ); then
    status=0
else
    status=$?
fi

# --- report ------------------------------------------------------------------

if [ "$status" -eq 0 ]; then
    if command -v jq >/dev/null 2>&1; then
        printf '%s' "$output" | jq -r '
            "verified surface \(.surface_digest)",
            "  policy    \(.policy_digest)",
            "  sequence  \(.sequence)",
            "  signer    \(.signature.fingerprint // "unknown") from \(.signature.trusted_key_source // "unknown")",
            "  files     \(.covered_files)",
            "  \(.proof_note)"'
    else
        printf '%s\n' "$output"
    fi
    exit 0
fi

# Best-effort extraction so a runner without jq still names the failure. It
# reads a quoted scalar out of a flat JSON object and is not a JSON parser; the
# raw document is printed alongside it so nothing is lost to a parsing miss.
json_scalar() {
    printf '%s' "$2" | tr -d '\n' |
        sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p"
}

printf '\n'
if command -v jq >/dev/null 2>&1; then
    printf '%s' "$output" | jq -r '
        "FAILED  code=\(.error.code)  exit='"$status"'",
        "  \(.error.message)",
        (.error.details // [] | .[] | to_entries[] | "  \(.key): \(.value)")' ||
        printf '%s\n' "$output"
else
    code=$(json_scalar code "$output")
    message=$(json_scalar message "$output")
    printf 'FAILED  code=%s  exit=%s\n' "${code:-unknown}" "$status"
    [ -z "$message" ] || printf '  %s\n' "$message"
    printf '  install jq for a symbol-by-symbol listing; raw result follows\n'
    printf '%s\n' "$output"
fi

printf '\n'
case "$status" in
2) printf 'This source declares symbols outside the approved surface. Review and
sign them, or revert the change. The symbols named above are the whole
difference.\n' ;;
3) printf 'The surface could not be built, so nothing was proved about it. Usually a
missing or drifted extractor toolchain, or an in-scope file no extractor
claims. This is a failure, not an inconclusive result.\n' ;;
4) printf 'The approval evidence did not hold up against the trusted key. Either it was
never signed by an authorized key, it was tampered with, it belongs to another
repository, or it is older than this build requires.\n' ;;
5) printf 'The policy is malformed, absent, or no longer matches the signed policy
digest. A changed extractor version lands here: the pinned version is part of
the signed policy, so a toolchain upgrade requires reapproval.\n' ;;
*) printf 'Verification did not complete. Treat this as a failure.\n' ;;
esac

exit "$status"

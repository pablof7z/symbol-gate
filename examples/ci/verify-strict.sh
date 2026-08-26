#!/bin/sh
# verify.sh, plus a floor on which approval is allowed to satisfy it.
#
# What --min-sequence closes:
#
# A plain verify asks whether an authorized key signed this exact surface. Every
# approval this repository has ever had answers yes to that question about the
# tree it was made against. So resetting the repository to any earlier signed
# state verifies cleanly — the surface really was approved, just not recently.
# An agent that wants a symbol back only has to find the last commit where it
# existed and go there. Nothing is forged; an old truth is replayed.
#
# --min-sequence refuses approvals below a floor. Approval sequences increase,
# so a floor turns "was this ever approved?" into "was this approved at or after
# the point we have already reached?", and the rollback stops verifying.
#
# The floor has to come from outside the repository for the same reason the key
# does: a floor stored in the checkout can be lowered by whatever lowered the
# surface. Keep it in CI configuration — a variable, a protected setting, an
# organization-level value — and raise it when you sign.
#
# Exit codes are verify.sh's. A rejected rollback is `approval_stale`, which is
# exit 4: an evidence failure, alongside an untrusted signer.

set -eu

: "${SYMBOL_GATE_MIN_SEQUENCE:=}"

if [ -z "$SYMBOL_GATE_MIN_SEQUENCE" ]; then
    printf 'symbol-gate: %s\n' 'SYMBOL_GATE_MIN_SEQUENCE is unset. Set it from CI
  configuration to the approval sequence this branch has reached. Without it,
  use verify.sh and accept that any previously signed state verifies.' >&2
    exit 1
fi

case "$SYMBOL_GATE_MIN_SEQUENCE" in
'' | *[!0-9]*)
    printf 'symbol-gate: SYMBOL_GATE_MIN_SEQUENCE must be a non-negative integer, got %s\n' \
        "$SYMBOL_GATE_MIN_SEQUENCE" >&2
    exit 1
    ;;
esac

# Invoked through `sh` rather than directly, so this works from a checkout that
# did not preserve the executable bit.
exec sh "$(dirname -- "$0")/verify.sh" --min-sequence "$SYMBOL_GATE_MIN_SEQUENCE" "$@"

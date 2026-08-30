#!/bin/sh
# Publish the signatures the review server wrote, once signing has settled.
#
# `symbol-gate serve` appends signed events to `.symbol-gate/approved/` in
# whichever checkout the review target names and does no more. This commits what
# it wrote and pushes it to that checkout's branch, so signing from the browser
# lands with no hand-committing:
#
#   - the main checkout       -> the `main` branch
#   - each pull-request worktree under $SYMBOL_GATE_PR_WORKTREES -> the pull
#     request's own head branch (that worktree's current branch)
#
# A pull request's signatures go onto the pull request's branch on purpose: a
# signature covers a declaration's exact text, and a declaration that exists
# only on the branch is approved only where the branch can carry the evidence.
#
# Append-only: only `.symbol-gate/approved` is ever staged, so a stray edit
# elsewhere is never carried along. Debounced: while signatures are still
# arriving the checkout is left alone, and a batch becomes one commit only after
# a full minute of quiet. Run often on a timer.
set -eu

MAIN="${SYMBOL_GATE_MAIN:-$HOME/fava}"
WORKTREES="${SYMBOL_GATE_PR_WORKTREES:-$HOME/symbol-gate-pr}"
QUIET="1 minute"

# Commit and push $1's approval store to branch $2, or do nothing if there is
# nothing new or signing is still in flight.
publish() {
    dir="$1"
    branch="$2"
    store="$dir/.symbol-gate/approved"

    [ -d "$store" ] || return 0

    # Nothing signed since last time.
    if [ -z "$(git -C "$dir" status --porcelain .symbol-gate/approved)" ]; then
        return 0
    fi

    # Still signing: any write to the store in the last minute means the reviewer
    # is mid-batch. Wait, so a run of signatures becomes one commit.
    if [ -n "$(find "$store" -type f -newermt "-$QUIET" 2>/dev/null)" ]; then
        return 0
    fi

    git -C "$dir" add .symbol-gate/approved
    git -C "$dir" commit -q -m "Sign declarations from the review server

Appended to the approval store by sign.f7z.io. Append-only: adds coverage,
changes no source." || return 0

    # Stay current with the remote before publishing. Only this host writes the
    # approval store and the remote's other changes never touch it, so a rebase
    # is expected to be clean; if it is not, abort and leave the commit local for
    # the next run rather than wedge the checkout the server is reading.
    if ! git -C "$dir" pull -q --rebase origin "$branch"; then
        git -C "$dir" rebase --abort 2>/dev/null || true
        echo "rebase against origin/$branch failed; leaving the commit local" >&2
        return 1
    fi

    git -C "$dir" push -q origin "$branch"
    echo "published signatures to origin/$branch"
}

# The baseline surface.
publish "$MAIN" main

# Every prepared pull-request worktree, onto its own head branch.
if [ -d "$WORKTREES" ]; then
    for worktree in "$WORKTREES"/*/; do
        [ -d "$worktree/.symbol-gate" ] || continue
        branch="$(git -C "$worktree" rev-parse --abbrev-ref HEAD 2>/dev/null)" || continue
        [ "$branch" != "HEAD" ] || continue
        publish "$worktree" "$branch"
    done
fi

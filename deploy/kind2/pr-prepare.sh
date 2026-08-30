#!/bin/sh
# Prepare a pull request's head as a git worktree for `symbol-gate serve`.
#
# Named by SYMBOL_GATE_PR_PREPARE and run as `<script> <number>` from the main
# checkout, the first time a `pr-<number>` target is opened. It checks the pull
# request's head branch out into its own worktree and prints that worktree's
# path on stdout — the one thing the server reads. The server opens an engine
# there and caches it.
#
# The worktree is on the pull request's own head *branch* (not a detached
# `pull/N/head`), so a signature the review server writes into that worktree can
# be committed and pushed straight back onto the branch by apply-approvals.sh.
# That needs push access to the head branch, i.e. a same-repository pull request.
#
# Requires `gh` (authenticated) and `git`. The worktrees live under
# $SYMBOL_GATE_PR_WORKTREES (default: $HOME/symbol-gate-pr).
set -eu

number="$1"
base="${SYMBOL_GATE_PR_WORKTREES:-$HOME/symbol-gate-pr}"
worktree="$base/$number"

# An existing worktree is reused as-is: it may hold signatures the review server
# has written but apply-approvals.sh has not yet committed, and re-fetching over
# them would throw that work away. The surface is a point-in-time view of the
# branch from when the target was first opened; restart the server to re-prepare
# against newer commits.
if git worktree list --porcelain | grep -qxF "worktree $worktree"; then
    printf '%s\n' "$worktree"
    exit 0
fi

# The head branch name — what the worktree checks out and the committer pushes.
branch="$(gh pr view "$number" --json headRefName --jq .headRefName)"
git fetch -q origin "$branch"

mkdir -p "$base"
git worktree add -q -B "$branch" "$worktree" "origin/$branch"

printf '%s\n' "$worktree"

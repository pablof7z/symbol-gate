#!/bin/sh
# Name the unsigned declarations on a pull request, in one sticky comment.
#
# Everything this writes is untrusted by construction, which is what makes it
# cheap. The comment is a convenience for the reviewer, never evidence: anyone
# with write access can edit it, and it does not matter, because `verify`
# re-derives every declaration from source before checking a signature against
# it. A signature made over doctored comment text covers nothing the extractor
# produces, so the pull request stays red. Nothing downstream reads this
# comment back.
#
# It reads `symbol-gate review list --json`, not `status --json`: `status`
# reports the unsigned symbols by path only, and the reviewer has to see the
# exact bytes that get signed.
#
# Environment:
#   SG         path to the symbol-gate binary
#   GH_TOKEN   token for the GitHub API
#   REPO       owner/repo
#   REPO_URL   the repository's web URL, for the signing page
#   PR_NUMBER  the pull request to comment on
#   HEAD_SHA   the pull request's head commit, which is what gets signed
#   IS_FORK    "true" when the head repository is a fork
set -eu

# The comment is found by this marker, so repeated pushes edit one comment
# instead of stacking. Not `gh pr comment --edit-last`: that keys on "the last
# comment by this actor", which is a different comment as soon as any other
# workflow using the same token comments too. The signing page matches on the
# same string, so it is versioned: a reader that does not know a future format
# should refuse the payload rather than misread it.
MARKER='<!-- symbol-gate:pr-comment:v1 -->'

# How many declarations to quote in full for a human reading the pull request.
# Twenty is about a screenful; past that the comment stops being read and the
# signing page is where the reviewer works anyway. This bounds only the prose:
# the machine-readable payload below always carries every unsigned declaration,
# because a page that signed a silently truncated subset would be worse than a
# page that refused.
NAMED_MAX=20

# GitHub rejects a comment body over 65536 characters. Stay under it by quoting
# fewer declarations rather than by truncating one, since half a declaration is
# worse than none: it is not what anybody signs.
BODY_MAX=60000

log() { printf 'symbol-gate: %s\n' "$*" >&2; }

: "${SG:?SG must name the symbol-gate binary}"
: "${REPO:?REPO must be owner/repo}"
: "${REPO_URL:?REPO_URL must be the repository web URL}"
: "${PR_NUMBER:?PR_NUMBER must be the pull request number}"
: "${HEAD_SHA:?HEAD_SHA must be the head commit}"

# A pull request from a fork gets a read-only token, so commenting would fail
# for a reason that has nothing to do with signing. Say so and stop: the verify
# step already decided whether this pull request passes.
if [ "${IS_FORK:-false}" = "true" ]; then
  log "this pull request comes from a fork, whose token cannot write comments; skipping."
  log "the declarations awaiting a signature are in the verify step's output."
  exit 0
fi

if [ ! -x "$SG" ]; then
  log "no symbol-gate binary at $SG; skipping the comment."
  exit 0
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
listing="$work/listing.json"

if ! "$SG" review list --json >"$listing" 2>"$work/err"; then
  log "\`review list\` failed; skipping the comment."
  sed 's/^/  /' "$listing" >&2 || true
  sed 's/^/  /' "$work/err" >&2 || true
  exit 0
fi

# `pr` is not redundant with `commit`: without it the signing page has to ask
# GitHub which pull request a commit belongs to before it can find this comment,
# and that is a second call against an unauthenticated hourly budget the whole
# IP address shares.
link=$(jq -rn --arg repo "$REPO_URL" --arg commit "$HEAD_SHA" --arg pr "$PR_NUMBER" \
  '"https://sign.f7z.io/?repo=" + ($repo | @uri)
   + "&commit=" + ($commit | @uri)
   + "&pr=" + ($pr | @uri)')

unsigned=$(jq -r '.result.unsigned | length' "$listing")
policy_signed=$(jq -r '.result.policy_signed' "$listing")

# Render the comment body: $1 declarations quoted for a human, and the
# machine-readable payload included when $2 is true.
#
# The payload carries the declaration strings exactly as `review list` emitted
# them, through JSON and nothing else. The signing page puts each one into a
# Nostr event's `content` verbatim; any reflowing, trimming or newline
# normalization on the way would produce a signature covering a declaration the
# extractor never renders, and `verify` would reject it.
build_body() {
  jq -r --arg marker "$MARKER" --arg link "$link" \
        --arg repo "$REPO_URL" --arg commit "$HEAD_SHA" --argjson pr "$PR_NUMBER" \
        --argjson named "$1" --argjson payload "$2" '
    # A fence must be longer than the longest backtick run inside it, or the
    # declaration closes its own block early and the rest of it lands in the
    # comment as raw Markdown — mangling the one thing this comment exists to
    # show exactly, and leaving a stray block the signing page then has to
    # disambiguate from the payload. Four is the floor, not the answer.
    def fence:
      . as $text
      | ([$text | scan("`+") | length] | max // 0) as $run
      | ("`" * (if $run >= 4 then $run + 1 else 4 end)) as $rail
      | $rail + "\n" + $text + "\n" + $rail;
    .result as $r
    | ($r.unsigned | sort_by(.symbol)) as $u
    | ($u | length) as $n
    | ({
        schema_version: 1,
        repository: $repo,
        commit: $commit,
        pr: $pr,
        policy_signed: $r.policy_signed,
        # `total` counts unsigned declarations and nothing else — never the
        # size of the whole surface. So `complete: true` implies
        # `total == (unsigned | length)`, and the signing page enforces exactly
        # that. Do not repurpose this field: widening it to mean "declarations
        # in the surface" would fire that check on every valid comment and the
        # page would refuse every payload it is sent.
        total: $n,
        # The one field separating "nothing to sign" from "too large to carry":
        # both have an empty `unsigned`, and only this says which.
        complete: $payload,
        unsigned: (if $payload then $u else [] end)
      } | tojson) as $json
    | [$marker]
      + (if $r.policy_signed then []
         else ["> **The extraction policy is not signed.** Until it is, `verify` fails whatever else carries a signature.", ""]
         end)
      + (if $n == 0
         then ["### Symbol Gate: every declaration carries a signature",
               "",
               "Nothing on this pull request is waiting for a reviewer. This comment reports; `symbol-gate verify` decides.",
               ""]
         else ["### Symbol Gate: "
               + (if $n == 1 then "1 declaration needs" else ($n | tostring) + " declarations need" end)
               + " a signature",
               "",
               "Below is the exact text a reviewer signs, byte for byte. `verify` rebuilds it from source and checks the signature against what it rebuilt, so what is displayed and what is checked cannot come apart.",
               ""]
         end)
      + (($u | .[0:$named]) | map(["**`" + .symbol + "`**", "", (.declaration | fence), ""]) | add // [])
      + (if $n > $named
         then [(($n - $named) | tostring) + " more not quoted here; the signing page lists all " + ($n | tostring) + ".", ""]
         else [] end)
      + (if $n > 0 or ($r.policy_signed | not)
         then ["[Review and sign these declarations](" + $link + ")", ""]
         else [] end)
      + ["<details>",
         "<summary>Machine-readable payload — what the signing page reads</summary>",
         "",
         "```json symbol-gate",
         $json,
         "```",
         "",
         "</details>",
         ""]
      + ["<sub>Anyone can edit this comment, and it changes nothing: `symbol-gate verify` re-derives every declaration from source, so a signature over edited text covers nothing and the check stays red. This is a convenience, not evidence.</sub>"]
    | join("\n")
  ' "$listing"
}

body="$work/body.md"

# Shrink in the order that loses least. The prose goes first, since the signing
# page shows the same declarations; the payload goes last, and when it goes it
# is replaced by `complete: false`, which tells a reader to refuse rather than
# to sign whatever happens to have survived.
for attempt in "$NAMED_MAX true" "5 true" "0 true" "0 false"; do
  # shellcheck disable=SC2086
  set -- $attempt
  build_body "$1" "$2" >"$body"
  if [ "$(wc -c <"$body")" -le "$BODY_MAX" ]; then
    break
  fi
  log "the comment body exceeded $BODY_MAX characters; falling back (quoted=$1, payload=$2)."
done

comment_id=$(gh api --paginate "repos/$REPO/issues/$PR_NUMBER/comments" \
  --jq ".[] | select(.body | startswith(\"$MARKER\")) | .id" | head -n 1) || comment_id=""

if [ -n "$comment_id" ]; then
  jq -n --rawfile body "$body" '{body: $body}' \
    | gh api --method PATCH "repos/$REPO/issues/comments/$comment_id" --input - >/dev/null \
    || { log "could not update comment $comment_id; the verify result stands regardless."; exit 0; }
  log "updated comment $comment_id ($unsigned awaiting a signature)."
elif [ "$unsigned" -eq 0 ] && [ "$policy_signed" = "true" ]; then
  log "nothing is awaiting a signature and there is no comment to update; posting nothing."
else
  jq -n --rawfile body "$body" '{body: $body}' \
    | gh api --method POST "repos/$REPO/issues/$PR_NUMBER/comments" --input - >/dev/null \
    || { log "could not post the comment; the verify result stands regardless."; exit 0; }
  log "posted a comment naming $unsigned declarations awaiting a signature."
fi

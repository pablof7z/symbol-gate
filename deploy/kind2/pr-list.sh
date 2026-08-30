#!/bin/sh
# List the repository's open pull requests for `symbol-gate serve`.
#
# Named by SYMBOL_GATE_PR_LIST and run with no arguments from the main checkout.
# Prints exactly the JSON array `GET /pulls` expects — one object per open pull
# request, with the four fields the index renders:
#
#   [{ "number": 7, "title": "…", "author": "…", "updated_at": "…" }]
#
# `gh` prints `[]` when there are none, which the server shows as "only main".
# Any failure exits non-zero and the server falls back to an empty list rather
# than a broken index, so this never needs to guard its own success.
set -eu

gh pr list --state open --limit 100 \
    --json number,title,author,updatedAt \
    --jq 'map({number: .number, title: .title, author: .author.login, updated_at: .updatedAt})'

#!/usr/bin/env bash
# Apply or revert one fixture mutation against a copy of the pristine fixture.
#
#   ./apply.sh --list
#   ./apply.sh <mutation> <target-dir>
#   ./apply.sh --revert <mutation> <target-dir>
#
# A mutation is a directory next to this script containing `overlay/`, a tree
# mirroring the fixture, and optionally `remove.txt`, one fixture-relative path
# per line to delete. Applying records enough state under
# <target-dir>/.mutation-backup/<mutation>/ to revert exactly.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

list() {
  find "$here" -mindepth 1 -maxdepth 1 -type d -exec basename {} \; | sort
}

die() { printf 'apply.sh: %s\n' "$1" >&2; exit 2; }

revert=0
if [ "${1:-}" = "--list" ]; then list; exit 0; fi
if [ "${1:-}" = "--revert" ]; then revert=1; shift; fi
[ $# -eq 2 ] || die "usage: apply.sh [--revert] <mutation> <target-dir>  (or --list)"

mutation="$1"
target="$(cd "$2" && pwd)"
src="$here/$mutation"
[ -d "$src" ] || die "unknown mutation '$mutation'; try --list"
backup="$target/.mutation-backup/$mutation"

if [ "$revert" -eq 1 ]; then
  [ -d "$backup" ] || die "no recorded application of '$mutation' in $target"
  if [ -f "$backup/created.txt" ]; then
    while IFS= read -r rel; do
      [ -n "$rel" ] || continue
      rm -f "$target/$rel"
      # Prune directories the overlay created, innermost first, stopping at the
      # first one that still holds something.
      dir="$(dirname "$rel")"
      while [ "$dir" != "." ] && [ "$dir" != "/" ]; do
        rmdir "$target/$dir" 2>/dev/null || break
        dir="$(dirname "$dir")"
      done
    done < "$backup/created.txt"
  fi
  if [ -d "$backup/files" ]; then
    (cd "$backup/files" && find . -type f -print0) | while IFS= read -r -d '' rel; do
      mkdir -p "$target/$(dirname "$rel")"
      cp "$backup/files/$rel" "$target/$rel"
    done
  fi
  rm -rf "$backup"
  rmdir "$target/.mutation-backup" 2>/dev/null || true
  printf 'reverted %s in %s\n' "$mutation" "$target"
  exit 0
fi

[ -d "$backup" ] && die "'$mutation' is already applied in $target; revert it first"
mkdir -p "$backup/files"
: > "$backup/created.txt"

if [ -d "$src/overlay" ]; then
  (cd "$src/overlay" && find . -type f -print0) | while IFS= read -r -d '' rel; do
    if [ -e "$target/$rel" ]; then
      mkdir -p "$backup/files/$(dirname "$rel")"
      cp "$target/$rel" "$backup/files/$rel"
    else
      printf '%s\n' "$rel" >> "$backup/created.txt"
    fi
    mkdir -p "$target/$(dirname "$rel")"
    cp "$src/overlay/$rel" "$target/$rel"
  done
fi

if [ -f "$src/remove.txt" ]; then
  while IFS= read -r rel; do
    [ -z "$rel" ] && continue
    [ -e "$target/$rel" ] || die "remove.txt names a missing path: $rel"
    mkdir -p "$backup/files/$(dirname "$rel")"
    cp "$target/$rel" "$backup/files/$rel"
    rm -f "$target/$rel"
  done < "$src/remove.txt"
fi

printf 'applied %s to %s\n' "$mutation" "$target"

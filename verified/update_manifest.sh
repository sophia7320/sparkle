#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

ROOT="$(cd .. && pwd)"
MANIFEST="$PWD/source_manifest.txt"

if [ ! -f "$MANIFEST" ]; then
    echo "FAIL: missing $MANIFEST" >&2
    exit 1
fi

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
while read -r _old path; do
    [ -n "${path:-}" ] || continue
    if [ ! -f "$ROOT/$path" ]; then
        echo "FAIL: mapped source file missing: $path" >&2
        exit 1
    fi
    hash="$(sha256sum "$ROOT/$path" | awk '{print $1}')"
    printf '%s  %s\n' "$hash" "$path" >> "$tmp"
done < "$MANIFEST"
mv "$tmp" "$MANIFEST"
trap - EXIT
echo "updated $MANIFEST"

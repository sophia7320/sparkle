#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

ROOT="$(cd .. && pwd)"
MANIFEST="$PWD/source_manifest.txt"

if [ ! -f "$MANIFEST" ]; then
    echo "FAIL: missing $MANIFEST" >&2
    exit 1
fi

stale=0
while read -r expected path; do
    [ -n "${path:-}" ] || continue
    if [ ! -f "$ROOT/$path" ]; then
        echo "STALE: mapped source file missing: $path" >&2
        stale=1
        continue
    fi
    actual="$(sha256sum "$ROOT/$path" | awk '{print $1}')"
    if [ "$actual" != "$expected" ]; then
        echo "STALE: $path changed since the proof model was synced (review proofs, then run verified/update_manifest.sh)" >&2
        stale=1
    fi
done < "$MANIFEST"
if [ "$stale" -ne 0 ]; then
    echo "FAIL: proof models may be stale; re-sync proofs with mapped sources and update verified/source_manifest.txt" >&2
    exit 1
fi

VERUS="${VERUS:-}"
if [ -z "$VERUS" ]; then
    if command -v verus >/dev/null 2>&1; then
        VERUS=verus
    elif [ -x "$HOME/.local/bin/verus" ]; then
        VERUS="$HOME/.local/bin/verus"
    else
        echo "FAIL: verus not found (set VERUS=/path/to/verus)" >&2
        exit 1
    fi
fi

shopt -s nullglob
files=(*.rs)
if [ "${#files[@]}" -eq 0 ]; then
    echo "FAIL: no proof files found in $(pwd)" >&2
    exit 1
fi

for file in "${files[@]}"; do
    # 兜底扫描：任何"作弊"记号都直接拒绝（--no-cheating 之外的防线）
    if grep -nE '(assume|admit|assume_specification|assume_termination|external_fn_specification)[[:space:]]*\(|verifier::external_body|axiom[[:space:]]+fn' "$file"; then
        echo "FAIL: forbidden trust/cheat marker found in $file" >&2
        exit 1
    fi

    "$VERUS" --crate-type lib --no-cheating "$file"
    echo "OK: $file (verified, no cheating markers)"
done

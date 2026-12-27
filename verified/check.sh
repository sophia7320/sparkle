#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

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

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "FAIL: not inside a git work tree" >&2
    exit 1
fi

branch="$(git symbolic-ref --quiet --short HEAD || true)"
if [ -z "$branch" ]; then
    echo "FAIL: detached HEAD; check out an experimental branch first" >&2
    exit 1
fi
case "$branch" in
    master|main)
        echo "FAIL: refusing to sync master into branch '$branch' (keep experiment isolated)" >&2
        exit 1
        ;;
esac

if [ -n "$(git status --porcelain)" ]; then
    echo "FAIL: working tree is dirty; commit or stash changes before syncing" >&2
    git status --short >&2
    exit 1
fi

if [ "${VERUS_SYNC_FETCH:-0}" = "1" ]; then
    git fetch --quiet origin master || {
        echo "FAIL: git fetch origin master failed" >&2
        exit 1
    }
fi

if git show-ref --verify --quiet refs/heads/master; then
    target="master"
elif git show-ref --verify --quiet refs/remotes/origin/master; then
    target="origin/master"
else
    echo "FAIL: neither local master nor origin/master exists" >&2
    exit 1
fi

if git merge-base --is-ancestor "$target" HEAD; then
    echo "OK: $target is already merged into $branch; no merge needed"
else
    echo "Merging $target into $branch..."
    if ! git merge --no-edit "$target"; then
        echo "FAIL: merge conflict while merging $target into $branch" >&2
        echo "Resolve manually or abort with: git merge --abort" >&2
        exit 1
    fi
    echo "OK: merged $target into $branch"
fi

./verified/check.sh

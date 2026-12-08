#!/usr/bin/env bash
# Sync this fork with the upstream MG1937 repository.
#
# origin   -> your fork (git@github.com:Activity163/PeiQi-Rust-ASC.git)
# upstream -> the author's repo (git@github.com:MG1937/rust_ASC.git)
#
# Default action is a read-only report. Pass --apply to actually rebase the
# current branch onto upstream/main, which requires a clean working tree.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

APPLY=0
[ "${1:-}" = "--apply" ] && APPLY=1

git fetch upstream --tags
git fetch origin

BEHIND=$(git rev-list --count HEAD..upstream/main)
AHEAD=$(git rev-list --count upstream/main..HEAD)
echo "branch:     $(git rev-parse --abbrev-ref HEAD)"
echo "behind:     $BEHIND commit(s) from upstream/main"
echo "ahead:      $AHEAD local commit(s)"

# The radguard submodule always points at an upstream commit, so report its
# state too: a stale pin is easy to miss otherwise.
echo
echo "==> radguard submodule"
RD_BEHIND=$(git -C radguard rev-list --count HEAD..upstream/main 2>/dev/null || echo "?")
echo "behind:     $RD_BEHIND commit(s) from radguard upstream/main"
echo "note:       the parent repo pins a specific radguard commit; bumping it is"
echo "            a deliberate dependency change, not a routine sync."

if [ "$BEHIND" -gt 0 ]; then
  echo
  echo "==> upstream commits"
  git log --oneline HEAD..upstream/main
fi

if [ "$APPLY" -eq 1 ]; then
  [ "$BEHIND" -gt 0 ] || { echo; echo "already up to date"; exit 0; }
  if [ -n "$(git status --porcelain)" ]; then
    echo "error: working tree is dirty; commit or stash first" >&2
    exit 1
  fi
  echo
  echo "==> rebasing onto upstream/main"
  git rebase upstream/main
else
  echo
  echo "dry run. re-run with --apply to rebase onto upstream/main."
fi

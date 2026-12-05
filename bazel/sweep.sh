#!/usr/bin/env bash
# Lists the Bazel output bases whose checkout is gone, and with --delete removes them:
#   bazel/sweep.sh [--delete] <cache>...
#
# <cache> is a directory that bazel/bazel.sh keeps its caches in (NAMI_BAZEL_CACHE, the main
# checkout's .claude/worktrees/bazel-cache, or ${XDG_CACHE_HOME:-~/.cache}/nami-bazel). Bazel
# puts a checkout's output base at <cache>/out/<md5 of the checkout's path> and writes that path
# to the base's DO_NOT_BUILD_HERE. A worktree deleted without `bazel clean --expunge` leaves its
# base behind, up to about 5 GB.
#
# A base is removed only when its name is the md5 of the path it records and nothing exists at
# that path. Nothing else is touched: not out/install or out/cache, nor disk/, repo/ or
# bazelisk/. A checkout this shell cannot see counts as gone, so --delete is refused in the
# agents' sandbox (NAMI_AGENT_SANDBOX=1): it shows a session only the checkout it started in,
# and a session in a worktree sees no other worktree.
set -euo pipefail

delete=0
if [[ "${1:-}" == "--delete" ]]; then
  delete=1
  shift
fi
if [[ "$delete" == "1" && "${NAMI_AGENT_SANDBOX:-}" == "1" ]]; then
  echo "sweep.sh: --delete is refused in the agents' sandbox, which hides other sessions'" >&2
  echo "checkouts: their output bases would look stale. Run it outside the sandbox." >&2
  exit 1
fi
if [[ $# -eq 0 ]]; then
  echo "usage: bazel/sweep.sh [--delete] <cache>..." >&2
  echo "e.g.:  bazel/sweep.sh ~/.cache/nami-bazel .claude/worktrees/bazel-cache" >&2
  exit 2
fi
found=0
for cache in "$@"; do
  if [[ ! -d "$cache/out" ]]; then
    echo "sweep.sh: $cache/out is not a directory; is $cache a cache of bazel/bazel.sh?" >&2
    exit 1
  fi
  for base in "$cache"/out/*; do
    name="$(basename "$base")"
    if [[ ! "$name" =~ ^[0-9a-f]{32}$ || ! -f "$base/DO_NOT_BUILD_HERE" ]]; then
      continue
    fi
    workspace="$(cat "$base/DO_NOT_BUILD_HERE")"
    if [[ "$(printf '%s' "$workspace" | md5sum | cut -d ' ' -f 1)" != "$name" ]]; then
      echo "sweep.sh: kept $base: its name is not the md5 of $workspace, which it records" >&2
      continue
    fi
    if [[ -e "$workspace" ]]; then
      continue
    fi
    found=$((found + 1))
    size="$(du -sh "$base" | cut -f 1)"
    if [[ "$delete" == "1" ]]; then
      # Bazel makes parts of a base read-only, which rm cannot descend into.
      chmod -R u+w "$base"
      rm -rf "$base"
      echo "removed $base ($size), the base of $workspace"
    else
      echo "would remove $base ($size), the base of $workspace"
    fi
  done
done
if [[ "$found" == "0" ]]; then
  echo "No output base whose checkout is gone."
elif [[ "$delete" == "0" ]]; then
  echo "A dry run, $found output base(s): pass --delete to remove them."
fi

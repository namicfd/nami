#!/usr/bin/env bash
# Runs bazelisk with every cache on the real disk, never on the RAM-backed $HOME or /tmp.
#
# The caches sit in `bazel-cache/` beside the worktree when the worktree is under
# `.claude/worktrees/`, so that every worktree there shares them; otherwise inside the worktree.
# Usage: bazel/bazel.sh test //...
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
parent="$(dirname "$root")"
if [[ "$(basename "$parent")" == "worktrees" ]]; then
  cache="$parent/bazel-cache"
else
  cache="$root/.bazel-out-root"
fi
mkdir -p "$cache/bazelisk" "$cache/out" "$cache/disk" "$cache/repo"

local_rc="$root/.bazelrc.local"
wanted="startup --output_user_root=$cache/out
common --disk_cache=$cache/disk
common --repository_cache=$cache/repo"
# The machine's cargo links with mold (~/.cargo/config.toml); do the same where it is installed.
if command -v mold >/dev/null; then
  wanted+=$'\n'"build --@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-fuse-ld=mold"
fi
if [[ ! -f "$local_rc" ]] || [[ "$(cat "$local_rc")" != "$wanted" ]]; then
  printf '%s\n' "$wanted" > "$local_rc"
fi

bazelisk="$root/tools-local/bazelisk"
if [[ ! -x "$bazelisk" ]]; then
  echo "bazel.sh: $bazelisk is missing: download bazelisk-linux-amd64 v1.31.0 from" >&2
  echo "github.com/bazelbuild/bazelisk/releases and check its sha256 against the release's" >&2
  exit 1
fi
export BAZELISK_HOME="$cache/bazelisk"
# What `bazel run //:ratchet` runs to build another tree (bazel/ratchet.sh).
export BAZEL="$bazelisk"
cd "$root"
exec "$bazelisk" "$@"

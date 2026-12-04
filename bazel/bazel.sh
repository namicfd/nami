#!/usr/bin/env bash
# `bazel` for a checkout, with its machine-local settings: bazel/bazel.sh test //...
#
# Plain bazelisk works too; this wrapper adds what an agents' machine needs, in the gitignored
# .bazelrc.local, which .bazelrc imports:
#
# - Every cache on one disk, shared by every checkout, and never where tidy or the ratchet
#   would walk it: in `bazel-cache/` beside the checkout when it is a worktree under
#   `.claude/worktrees/`, so that all worktrees share them (that is inside the main checkout,
#   but tidy skips the root's `.claude/` and the ratchet the root's `.claude/worktrees/`);
#   otherwise in `${XDG_CACHE_HOME:-$HOME/.cache}/nami-bazel`. Set NAMI_BAZEL_CACHE to put
#   them elsewhere. A cache inside this checkout, or inside the main checkout but outside its
#   `.claude/worktrees/`, is refused. (On the agents' machine $HOME and /tmp are RAM disks.)
# - At most NAMI_BAZEL_JOBS cores (8 unless set): the machine is shared.
# - mold as the linker where it is installed, as the machine's cargo uses it.
#
# It runs bazelisk from PATH, or tools-local/bazelisk (gitignored) where PATH has none. Bazelisk
# runs the Bazel of .bazelversion and checks it against .bazeliskrc's sha256. It exports BAZEL
# for `bazel run //:ratchet`, which builds the head tree with the same Bazel.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
parent="$(dirname "$root")"
if [[ -n "${NAMI_BAZEL_CACHE:-}" ]]; then
  cache="$NAMI_BAZEL_CACHE"
elif [[ "$(basename "$parent")" == "worktrees" ]]; then
  cache="$parent/bazel-cache"
else
  cache="${XDG_CACHE_HOME:-$HOME/.cache}/nami-bazel"
fi
# The main checkout: the one whose .git directory this checkout shares (itself, unless it is a
# worktree), or this one when git cannot say.
common="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir 2> /dev/null || true)"
main="$root"
if [[ -n "$common" ]]; then
  main="$(dirname "$common")"
fi
refused=""
case "$cache/" in
  "$root"/*) refused="inside this checkout" ;;
  "$main"/.claude/worktrees/*) ;;
  "$main"/*) refused="inside the main checkout $main, outside its .claude/worktrees/" ;;
esac
if [[ -n "$refused" ]]; then
  echo "bazel.sh: the cache $cache is $refused, where tidy and the ratchet would walk it;" >&2
  echo "set NAMI_BAZEL_CACHE to a directory outside it" >&2
  exit 1
fi
mkdir -p "$cache/bazelisk" "$cache/out" "$cache/disk" "$cache/repo"

jobs="${NAMI_BAZEL_JOBS:-8}"
wanted="startup --output_user_root=$cache/out
common --disk_cache=$cache/disk
common --repository_cache=$cache/repo
common --jobs=$jobs
common --local_resources=cpu=$jobs
common --local_test_jobs=$jobs"
if command -v mold > /dev/null; then
  wanted+=$'\n'"build --@rules_rust//rust/settings:extra_rustc_flag=-Clink-arg=-fuse-ld=mold"
fi
local_rc="$root/.bazelrc.local"
if [[ ! -f "$local_rc" ]] || [[ "$(cat "$local_rc")" != "$wanted" ]]; then
  printf '%s\n' "$wanted" > "$local_rc"
fi

if command -v bazelisk > /dev/null; then
  bazelisk="$(command -v bazelisk)"
elif [[ -x "$root/tools-local/bazelisk" ]]; then
  bazelisk="$root/tools-local/bazelisk"
else
  echo "bazel.sh: no bazelisk on PATH or in tools-local/: install bazelisk v1.31.0" >&2
  echo "(github.com/bazelbuild/bazelisk/releases, bazelisk-linux-amd64, sha256" >&2
  echo "37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1)" >&2
  exit 1
fi
export BAZELISK_HOME="$cache/bazelisk"
export BAZEL="$bazelisk"
cd "$root"
exec "$bazelisk" "$@"

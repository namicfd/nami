#!/usr/bin/env bash
# `bazel` for a checkout, with its machine-local settings: bazel/bazel.sh test //...
#
# Plain bazelisk works too; this wrapper adds what an agents' machine needs, in the gitignored
# .bazelrc.local, which .bazelrc imports:
#
# - Every cache on one disk, and never where tidy or the ratchet would walk it: for a worktree
#   anywhere below the main checkout's `.claude/worktrees/`, nested ones too, in that
#   directory's `bazel-cache/`, which all of them share (that is inside the main checkout, but
#   tidy skips the root's `.claude/` and the ratchet the root's `.claude/worktrees/`);
#   otherwise in `${XDG_CACHE_HOME:-$HOME/.cache}/nami-bazel`. Set NAMI_BAZEL_CACHE, an
#   absolute path without empty, `.` or `..` parts, to put them elsewhere. A cache inside this
#   checkout or the main checkout is refused, except in or below the main checkout's
#   `.claude/worktrees/bazel-cache`. (On the agents' machine $HOME and /tmp are RAM disks.)
# - At most NAMI_BAZEL_JOBS cores (8 unless set): the machine is shared.
# - mold as the linker where it is installed, as the machine's cargo uses it.
#
# It runs bazelisk from PATH, or tools-local/bazelisk (gitignored) where PATH has none, and only
# when that file has the pinned sha256 of bazelisk v1.31.0 for linux-amd64. Bazelisk
# runs the Bazel of .bazelversion and checks it against .bazeliskrc's sha256. It exports BAZEL
# for `bazel run //:ratchet`, which builds the head tree with the same Bazel.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# The main checkout: the one whose .git directory this checkout shares (itself, unless it is a
# worktree), or this one when git cannot say.
common="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir 2> /dev/null || true)"
main="$root"
if [[ -n "$common" ]]; then
  main="$(dirname "$common")"
fi
shared="$main/.claude/worktrees/bazel-cache"
if [[ -n "${NAMI_BAZEL_CACHE:-}" ]]; then
  cache="$NAMI_BAZEL_CACHE"
elif [[ "$root/" == "$main/.claude/worktrees/"* ]]; then
  cache="$shared"
else
  base="${XDG_CACHE_HOME:-$HOME/.cache}"
  cache="${base%/}/nami-bazel"
fi
# Compared as text, so the path must be absolute and plain: a relative one is resolved against
# whatever directory Bazel runs in, and `..` could leave the one allowed directory.
refused=""
case "/$cache/" in
  //*) ;;
  *) refused="not an absolute path" ;;
esac
case "$cache/" in
  *//* | */./* | */../*) refused="a path with an empty, . or .. part" ;;
esac
if [[ -z "$refused" && "$cache/" != "$shared/"* ]]; then
  case "$cache/" in
    "$root"/*) refused="inside this checkout" ;;
    "$main"/*) refused="inside the main checkout $main" ;;
  esac
fi
if [[ -n "$refused" ]]; then
  echo "bazel.sh: the cache $cache is $refused." >&2
  echo "The only cache allowed inside a checkout is $shared." >&2
  echo "Set NAMI_BAZEL_CACHE to an absolute path outside the checkouts, or unset it." >&2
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

# tools-local/ is gitignored, so no diff shows what is there: its bazelisk runs only when it is
# the pinned release, else any file there could pass the stop gate without running a test.
pinned="37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1"
if command -v bazelisk > /dev/null; then
  bazelisk="$(command -v bazelisk)"
elif [[ -x "$root/tools-local/bazelisk" ]]; then
  bazelisk="$root/tools-local/bazelisk"
  if command -v sha256sum > /dev/null; then
    actual="$(sha256sum "$bazelisk")"
  else
    actual="$(shasum -a 256 "$bazelisk")"
  fi
  if [[ "${actual%% *}" != "$pinned" ]]; then
    echo "bazel.sh: tools-local/bazelisk has sha256 ${actual%% *}, not the pinned" >&2
    echo "$pinned of bazelisk v1.31.0 (bazelisk-linux-amd64); replace it, or put" >&2
    echo "bazelisk on PATH" >&2
    exit 1
  fi
else
  echo "bazel.sh: no bazelisk on PATH or in tools-local/: install bazelisk v1.31.0" >&2
  echo "(github.com/bazelbuild/bazelisk/releases, bazelisk-linux-amd64, sha256" >&2
  echo "$pinned)" >&2
  exit 1
fi
export BAZELISK_HOME="$cache/bazelisk"
export BAZEL="$bazelisk"
cd "$root"
exec "$bazelisk" "$@"

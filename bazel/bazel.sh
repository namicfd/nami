#!/usr/bin/env bash
# `bazel` for a checkout, with its machine-local settings: bazel/bazel.sh test //...
#
# Plain bazelisk works too; this wrapper adds what an agents' machine needs, in the gitignored
# .bazelrc.local, which .bazelrc imports:
#
# - Every cache on one disk, and never where tidy or the ratchet would walk it: in
#   `${XDG_CACHE_HOME:-$HOME/.cache}/nami-bazel`, which every checkout and worktree shares.
#   Set NAMI_BAZEL_CACHE, an absolute path without empty, `.` or `..` parts, to put them
#   elsewhere. A cache inside this checkout or the main checkout is refused. In the agents'
#   sandbox (NAMI_AGENT_SANDBOX=1), where $HOME and /tmp are RAM disks, a cache on a tmpfs or
#   ramfs is refused.
# - At most NAMI_BAZEL_JOBS cores (8 when unset or empty): the machine is shared.
# - A cache or a NAMI_BAZEL_JOBS that holds ASCII whitespace or control characters, or one of
#   # ' " \, is refused: it would split, end or change a word of its line in .bazelrc.local.
# - A Bazel server that exits after 15 minutes without a command, not Bazel's three hours: the
#   machine runs many checkouts, and each idle server holds gigabytes of memory.
# - On Linux, no linker of the machine's: the build links with the pinned C toolchain's gcc and
#   binutils `ld` (MODULE.bazel, @c_toolchain), not with the mold that the machine's cargo may
#   use.
#
# It runs the first of PATH's bazelisk and tools-local/bazelisk (gitignored) that has the pinned
# sha256 of bazelisk v1.31.0 for the machine, linux-amd64 or darwin-arm64, and
# fails when neither has it or the machine is neither. Bazelisk runs the Bazel of .bazelversion
# and checks it against .bazeliskrc's sha256, or on darwin-arm64 against the one this script
# exports. It exports BAZEL for `bazel run //:ratchet`, which builds the head tree with the same
# Bazel.
set -euo pipefail

# No descriptor above 2 reaches anything this script starts. The Bazel server daemonises and
# outlives the script, and would keep every descriptor it inherited open until its idle timeout:
# one that holds a lock, as `flock <lock> bazel/check.sh` gives its command, would keep that lock
# held for as long, with no job running. Closing them here keeps the warm server and its
# caches, which a `bazel shutdown` on exit would throw away. /dev/fd lists them on Linux and on
# macOS; bash moves its own descriptor for this script out of the way when it is closed.
if [[ ! -d /dev/fd ]]; then
  echo "bazel.sh: /dev/fd is missing, so the inherited descriptors cannot be closed and" >&2
  echo "a Bazel server could hold the caller's lock; run on a machine that has /dev/fd." >&2
  exit 1
fi
for open_fd in /dev/fd/*; do
  open_fd="${open_fd##*/}"
  if [[ "$open_fd" -gt 2 ]]; then
    eval "exec $open_fd>&-"
  fi
done

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# .bazelrc.local is this machine's, written below. One that git tracks would be a commit's flags,
# which .bazelrc imports into every Bazel run outside this wrapper and which this wrapper would
# overwrite in silence: refuse it. Only a tree that git reports to be in no repository (an
# exported one) skips the check; without git, the script fails. Anywhere else git must answer:
# tracked (0) is refused, untracked (1) goes on, and anything else, such as a repository git
# refuses or a damaged index, fails the script.
in_repository=false
if [[ -e "$root/.git" ]]; then
  in_repository=true
elif probe="$(LC_ALL=C git -C "$root" rev-parse --show-toplevel 2>&1)"; then
  in_repository=true
# Discovery's wording, "(or any of the parent directories)" or "(or any parent up to mount
# point ...)", not the one for a GIT_DIR that names no repository.
elif [[ "$probe" != *"not a git repository (or any "* ]]; then
  echo "bazel.sh: git cannot say whether $root is in a repository: $probe" >&2
  exit 1
fi
if $in_repository; then
  tracked=0
  git -C "$root" ls-files --error-unmatch -- .bazelrc.local > /dev/null 2>&1 || tracked=$?
  if [[ $tracked -eq 0 ]]; then
    echo "bazel.sh: git tracks .bazelrc.local, which is machine-local and gitignored." >&2
    echo "Take it out of the index: git rm --cached -- .bazelrc.local" >&2
    exit 1
  elif [[ $tracked -ne 1 ]]; then
    echo "bazel.sh: git ls-files failed ($tracked) on .bazelrc.local; is the checkout sound?" >&2
    exit 1
  fi
fi
# The main checkout: the one whose .git directory this checkout shares (itself, unless it is a
# worktree), or this one when git cannot say.
common="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir 2> /dev/null || true)"
main="$root"
if [[ -n "$common" ]]; then
  main="$(dirname "$common")"
fi
if [[ -n "${NAMI_BAZEL_CACHE:-}" ]]; then
  cache="$NAMI_BAZEL_CACHE"
else
  base="${XDG_CACHE_HOME:-$HOME/.cache}"
  cache="${base%/}/nami-bazel"
fi
# Compared as text, so the path must be absolute and plain: a relative one is resolved against
# whatever directory Bazel runs in, and `..` could lead back into a checkout.
refused=""
case "/$cache/" in
  //*) ;;
  *) refused="not an absolute path" ;;
esac
case "$cache/" in
  *//* | */./* | */../*) refused="a path with an empty, . or .. part" ;;
esac
if [[ -z "$refused" ]]; then
  case "$cache/" in
    "$root"/*) refused="inside this checkout" ;;
    "$main"/*) refused="inside the main checkout $main" ;;
  esac
fi
if [[ -n "$refused" ]]; then
  echo "bazel.sh: the cache $cache is $refused." >&2
  echo "Set NAMI_BAZEL_CACHE to an absolute path outside the checkouts, or unset it." >&2
  exit 1
fi
# Both values go into .bazelrc.local's lines. Bazel reads them as bytes: it splits a line into
# words at a space, tab, CR or LF, ends it at a #, and takes ' and " as quotes and \ as an
# escape. Such
# a byte would add a flag to every run, or change one, so a value that holds one, or an ASCII
# control character, is refused, not written. The C locale makes the classes those bytes in
# every locale; other bytes, such as a UTF-8 character's, stay part of the word.
rc_unsafe() {
  local LC_ALL=C
  case "$1" in
    *[[:space:][:cntrl:]\#\'\"\\]*) return 0 ;;
  esac
  return 1
}
unsafe_bytes="ASCII whitespace or control characters, or one of # ' \" \\"
if rc_unsafe "$cache"; then
  printf 'bazel.sh: the cache %q holds %s,\n' "$cache" "$unsafe_bytes" >&2
  echo "which would split, end or change a word of its line in .bazelrc.local." >&2
  echo "Set NAMI_BAZEL_CACHE to an absolute path outside the checkouts without them." >&2
  exit 1
fi
# Any other value is Bazel's to read: --jobs, --local_resources=cpu= and --local_test_jobs all
# take a whole number or HOST_CPUS with an optional [-|*]<float>, such as HOST_CPUS*.5, and
# Bazel refuses a value that one of them does not take, such as 0, or auto, which only --jobs
# takes.
jobs="${NAMI_BAZEL_JOBS:-8}"
if rc_unsafe "$jobs"; then
  printf 'bazel.sh: NAMI_BAZEL_JOBS is %q, which holds %s,\n' "$jobs" "$unsafe_bytes" >&2
  echo "which would split, end or change a word of its line in .bazelrc.local." >&2
  echo "Set it to the number of cores Bazel may use, such as 8, or unset it for 8." >&2
  exit 1
fi
mkdir -p "$cache/bazelisk" "$cache/out" "$cache/disk" "$cache/repo"
# In the agents' sandbox $HOME and /tmp are RAM disks: a cache there builds cold every session
# and fills memory, so it is refused, not used. The sandbox binds a directory on disk instead.
if [[ "${NAMI_AGENT_SANDBOX:-}" == "1" ]]; then
  filesystem="$(stat -f -c %T "$cache")"
  if [[ "$filesystem" == "tmpfs" || "$filesystem" == "ramfs" ]]; then
    echo "bazel.sh: the cache $cache is on a $filesystem (a RAM disk) in the agents' sandbox." >&2
    echo "The sandbox must bind a cache directory on disk, such as ~/.cache/nami-bazel," >&2
    echo "read-write, and set NAMI_BAZEL_CACHE to it." >&2
    exit 1
  fi
fi

wanted="startup --output_user_root=$cache/out
startup --max_idle_secs=900
common --disk_cache=$cache/disk
common --repository_cache=$cache/repo
common --jobs=$jobs
common --local_resources=cpu=$jobs
common --local_test_jobs=$jobs"
local_rc="$root/.bazelrc.local"
# Never written through a link, which could point at a tracked file: a symbolic link is
# refused, and the file is removed before it is written, so a hard link is broken, not followed.
if [[ -L "$local_rc" ]]; then
  echo "bazel.sh: $local_rc is a symbolic link; remove it, and this script writes the file." >&2
  exit 1
fi
if [[ ! -f "$local_rc" ]] || [[ "$(cat "$local_rc")" != "$wanted" ]]; then
  rm -f -- "$local_rc"
  printf '%s\n' "$wanted" > "$local_rc"
fi

# Bazelisk runs only when it is the pinned release, checked before every run and failing closed:
# neither PATH nor the gitignored tools-local/ shows in a diff, so any other file there could
# pass the stop gate without running a test. linux-amd64 is pinned, and darwin-arm64, on which nami
# builds and runs but is not tested (ADR-20261231-1643); elsewhere nothing runs.
# The stop hook holds the linux-amd64 pin (BAZELISK_SHA256 in xtask/src/hook.rs).
platform="$(uname -s)-$(uname -m)"
case "$platform" in
  Linux-x86_64)
    asset="bazelisk-linux-amd64"
    pinned="37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1"
    ;;
  Darwin-arm64)
    asset="bazelisk-darwin-arm64"
    pinned="c3e737c6728970d967a9b0a06d1314fe1b829224f13ffc2360b9b97dae8db0d8"
    # .bazeliskrc pins Bazel's linux-x86_64 binary; bazelisk reads this variable before that
    # file. The sha256 of github.com/bazelbuild/bazel/releases/download/9.3.3/
    # bazel-9.3.3-darwin-arm64.sha256: a new .bazelversion changes both.
    export BAZELISK_VERIFY_SHA256="5bcb76f9e94651f1eeec72243a69b03b4cd589c104611c583a59d4abbf9ea15a"
    ;;
  *)
    echo "bazel.sh: no bazelisk is pinned for $platform" >&2
    exit 1
    ;;
esac
sha256() {
  if command -v sha256sum > /dev/null; then
    sha256sum "$1" | cut -d ' ' -f 1
  else
    shasum -a 256 "$1" | cut -d ' ' -f 1
  fi
}
bazelisk=""
for candidate in "$(command -v bazelisk || true)" "$root/tools-local/bazelisk"; do
  if [[ -z "$bazelisk" && -n "$candidate" && -x "$candidate" ]]; then
    if [[ "$(sha256 "$candidate")" == "$pinned" ]]; then
      bazelisk="$candidate"
    else
      echo "bazel.sh: $candidate is not the pinned bazelisk; skipped" >&2
    fi
  fi
done
if [[ -z "$bazelisk" ]]; then
  echo "bazel.sh: no bazelisk with the pinned sha256 on PATH or in tools-local/: install" >&2
  echo "bazelisk v1.31.0 (github.com/bazelbuild/bazelisk/releases, $asset," >&2
  echo "sha256 $pinned)." >&2
  echo "README.md, Prerequisites, has the commands." >&2
  exit 1
fi
export BAZELISK_HOME="$cache/bazelisk"
export BAZEL="$bazelisk"
cd "$root"
exec "$bazelisk" "$@"

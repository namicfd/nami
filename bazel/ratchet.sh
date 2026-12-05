#!/usr/bin/env bash
# `bazel run //:ratchet -- <ratchet arguments>`: `cargo xtask ratchet` with both xtask binaries
# from Bazel's cache.
#
# The arguments are the ratchet's, unchanged (cargo xtask ratchet --help), and resolve against
# the directory bazel was run from. Two things differ from `cargo xtask ratchet`, and neither
# changes what the ratchet decides:
#
# - The ratchet that runs is this checkout's xtask, built by Bazel, so `--base` must be this
#   checkout, as for cargo.
# - Unless the arguments name `--head-xtask`, the head's xtask is built by Bazel in the head
#   tree and passed as `--head-xtask`, which the ratchet runs as it would run its own cargo
#   build of it. A head without Bazel files gets no `--head-xtask`: the ratchet builds it with
#   cargo. A head whose Bazel build fails fails the script, with no fallback to cargo
#   (ADR-20261204-1959): to judge such a head with cargo, a person runs `cargo xtask ratchet`,
#   or passes a head xtask built by other means as `--head-xtask`.
#
# Everything else, the planting, tidy and dylint runs and the mutation testing, is the
# ratchet's own, with cargo where it uses cargo.
#
# Usage (from bazel run): ratchet.sh <xtask> <ratchet arguments...>
set -euo pipefail

# The base judges the head, so the judge is copied out of Bazel's output base before the head
# builds: the head's build runs the PR's code (build scripts, proc-macros, repository rules), and
# Bazel's sandbox on the agents' machine does not isolate it from the output base. This keeps
# the judge out of what the head's build writes; it does not stop head code that sets out to
# write elsewhere as the same user, which cargo's build of the head could do as well.
judge="$(mktemp -d)"
trap 'rm -rf "$judge"' EXIT
cp "$PWD/$1" "$judge/xtask"
chmod 0500 "$judge/xtask"
xtask="$judge/xtask"
shift
cd "${BUILD_WORKING_DIRECTORY:?run this with bazel run}"

head=""
has_head_xtask=false
previous=""
for argument in "$@"; do
  [[ "$previous" == "--head" ]] && head="$argument"
  [[ "$argument" == "--head-xtask" ]] && has_head_xtask=true
  previous="$argument"
done

extra=()
if ! $has_head_xtask && [[ -n "$head" && -f "$head/MODULE.bazel" ]]; then
  # The head's own Bazel configuration builds the head's xtask, and nothing is written to the
  # head tree, which the ratchet reads: no convenience links, MODULE.bazel.lock only read. This
  # checkout's machine-local settings apply, but the head's build gets no disk cache, so Bazel
  # writes none of the head's action results where a later build of the base would read them.
  bazel="${BAZEL:-bazel}"
  startup=()
  [[ -f "$BUILD_WORKSPACE_DIRECTORY/.bazelrc.local" ]] &&
    startup=(--bazelrc="$BUILD_WORKSPACE_DIRECTORY/.bazelrc.local")
  flags=(--symlink_prefix=/ --lockfile_mode=error --noshow_progress --disk_cache=)
  echo "ratchet.sh: building the head's xtask with Bazel in $head" >&2
  if ! (cd "$head" && "$bazel" "${startup[@]}" build "${flags[@]}" //xtask:xtask >&2); then
    echo "ratchet.sh: the head's Bazel build of //xtask:xtask failed (above). Fix the head's" \
      "build, or judge the head with cargo: cargo xtask ratchet with the same arguments." >&2
    exit 1
  fi
  execution_root="$(cd "$head" && "$bazel" "${startup[@]}" info "${flags[@]}" execution_root)"
  built="$(cd "$head" && "$bazel" "${startup[@]}" cquery "${flags[@]}" --output=files \
    //xtask:xtask 2> /dev/null)"
  extra=(--head-xtask "$execution_root/$built")
fi

"$xtask" ratchet "$@" "${extra[@]}"

#!/usr/bin/env bash
# The Bazel equivalent of `just check-full`: bazel/check-full.sh [extra bazel flags...]
#
# Three invocations, because two of the four parts need another configuration of the whole
# build (bazel/README.md lists what stays on cargo):
#
# 1. `just check` and `just deny`: bazel test //... --config=check, which is formatting, clippy,
#    tidy's three parts, cargo deny's two graphs, and every test and doctest;
# 2. `just dylint`: the dylint library on the workspace's targets, on the nightly;
# 3. `just test-checked`: every test again in the release-checked profile.
#
# Each part reports its own failures; the script runs all three and fails if any failed. The
# extra flags, such as --config=ci, go to each invocation. BAZEL names the bazel to run,
# bazel/bazel.sh unless set.
set -uo pipefail

bazel="${BAZEL:-$(dirname "${BASH_SOURCE[0]}")/bazel.sh}"
failed=()

run() {
  local name="$1"
  shift
  echo "check-full: $name" >&2
  if ! "$bazel" "$@"; then
    failed+=("$name")
  fi
}

run "check and deny" test //... --config=check "$@"
# taskui is left out, as `just dylint` leaves it out: gpui does not build on the nightly.
run "dylint" build --config=dylint "$@" -- //... -//apps/...
run "test-checked" test //... --config=release-checked "$@"

if [[ ${#failed[@]} -gt 0 ]]; then
  echo "check-full: failed: ${failed[*]}" >&2
  exit 1
fi
echo "check-full: all passed" >&2

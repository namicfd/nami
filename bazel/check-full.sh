#!/usr/bin/env bash
# The Bazel equivalent of `just check-full`: bazel/check-full.sh [extra bazel flags...]
#
# Four invocations, because three of the five parts need another configuration of the whole
# build (bazel/README.md lists what stays on cargo):
#
# 1. `just check`, `just deny` and `just bare-metal`: bazel test //... --config=check, which is
#    formatting, clippy, tidy's three parts, cargo deny's graphs, every test and doctest, and
#    `base` and `kernels` built for x86_64-unknown-none (//bazel:bare_metal). It adds what no
#    `just` recipe runs: rustdoc on every workspace crate, private items included, with
#    warnings denied;
# 2. `just dylint`: the dylint library on the workspace's targets, on the nightly, and clippy
#    on the dylint library and its test code (//lints:clippy), the part of `just clippy` that
#    needs the nightly, with the lints of its `[lints.clippy]` table on its UI cases
#    (//lints:ui_clippy);
# 3. `just test-checked`: the tests of crates/ and apps/ again in the release-checked
#    profile;
# 4. `just test-release`: the same tests in the release profile, debug assertions off
#    (ADR-0004). What parts 3 and 4 leave out of `//...`, such as the tools' tests, tidy and
#    //bazel:bare_metal, part 1 runs or builds in the dev profile (ADR-20261222-1807).
#
# Each part reports its own failures; the script runs all four and fails if any failed. The
# extra flags, such as --config=ci, go to each invocation. BAZEL names the bazel to run,
# bazel/bazel.sh unless set.
#
# When CHECK_FULL_STATUS_FILE is set, the script writes to that file one line per part,
# `<part> <bazel's exit code>`, for the parts `check`, `dylint`, `test-checked` and
# `test-release`, in that order; the file is replaced, not appended to. The script's own exit
# code does not change, except that it fails at once, before any part, when it cannot write the
# file. The home
# runner's cache builder reads it to tell a test that failed (Bazel's exit code 3, after which
# the build and the passing tests are still cached) from a build or download that broke
# (ADR-20261204-1907).
set -uo pipefail

bazel="${BAZEL:-$(dirname "${BASH_SOURCE[0]}")/bazel.sh}"
status_file="${CHECK_FULL_STATUS_FILE:-}"
# Bazel never sees the variable: the cache builder sets it and the CI job does not, so in
# Bazel's client environment it could make their cache keys differ (ADR-20261204-1907, point 6).
unset CHECK_FULL_STATUS_FILE
if [[ -n "$status_file" ]]; then
  : > "$status_file" || exit 1
fi
failed=()

run() {
  local part="$1"
  local name="$2"
  shift 2
  echo "check-full: $name" >&2
  local code=0
  "$bazel" "$@" || code=$?
  if [[ -n "$status_file" ]]; then
    echo "$part $code" >> "$status_file"
  fi
  if [[ $code -ne 0 ]]; then
    failed+=("$name")
  fi
}

# //bazel:bare_metal is in `//...`, but named too: a pattern skips a target that is incompatible
# with its platform, and a target named explicitly fails instead. It is CI's `bare metal` build.
run check "check and deny" test //... //bazel:bare_metal --config=check "$@"
# taskui and viewer are left out, as `just dylint` leaves them out: gpui does not build on the
# nightly. viewer-core, which has no gpui, is linted.
run dylint "dylint" build --config=dylint "$@" -- \
  //... -//apps/taskui/... -//apps/viewer/... //lints:clippy //lints:ui_clippy
run test-checked "test-checked" test //crates/... //apps/... --config=release-checked "$@"
run test-release "test-release" test //crates/... //apps/... --config=release "$@"

if [[ ${#failed[@]} -gt 0 ]]; then
  echo "check-full: failed: ${failed[*]}" >&2
  exit 1
fi
echo "check-full: all passed" >&2

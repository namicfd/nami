#!/usr/bin/env bash
# Runs a crate's test, or a doc test's runner, with the PATH of bazel/hermetic.sh in place of
# Bazel's: `empty`, for a crate's unit and integration tests, which run no program, so that one
# that starts to run a program fails instead of using the host's; or `base`, for a doc test,
# whose runner, a script of rules_rust, runs `env` and `ln` before it clears the environment for
# rustdoc (bazel/cargo_package.bzl). The test keeps the rest of the environment that Bazel gives
# it, which holds nothing of the host's but USER: Bazel's TEST_* variables, HOME set to
# TEST_TMPDIR, and the rule's `env`.
#
# Usage: crate_test.sh --path empty|base -- <test executable> [test arguments...]
set -euo pipefail
source "$PWD/bazel/hermetic.sh"

if [[ $# -lt 4 || "$1" != --path || "$3" != -- ]]; then
  hermetic_fail "usage: crate_test.sh --path empty|base -- <test executable> [arguments...]"
fi
case "$2" in
  empty) path="" ;;
  base)
    path="$TEST_TMPDIR/bin"
    hermetic_bin "$path"
    ;;
  *) hermetic_fail "--path is empty or base, not $2" ;;
esac
test="$(hermetic_absolute "$4")"
shift 4
PATH="$path" exec "$test" "$@"

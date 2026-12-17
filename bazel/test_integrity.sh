#!/usr/bin/env bash
# `bazel run //:test_integrity -- <test-integrity arguments>`: `cargo xtask test-integrity` with
# this checkout's xtask from Bazel's cache.
#
# The arguments are test-integrity's, unchanged (`--base <ref> [--root <dir>] [--pr <number>]`),
# and resolve against the directory bazel was run from, as cargo's do. As in CI, run it from a
# checkout of the base, so that the base's check judges the head: `--root` names the head tree.
# The check builds and runs none of the head's code, so the binary runs where Bazel put it.
#
# Usage (from bazel run): test_integrity.sh <xtask> <test-integrity arguments...>
set -euo pipefail

xtask="$PWD/$1"
shift
cd "${BUILD_WORKING_DIRECTORY:?run this with bazel run}"
exec "$xtask" test-integrity "$@"

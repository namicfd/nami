#!/usr/bin/env bash
# `bazel run //:determinism_write`: runs the canonical problem set twice with the examples that
# Bazel built and writes their hashes to crates/solver/determinism.txt in this checkout, with the
# program that `bazel test //:determinism` checks them with (xtask/src/determinism.rs).
#
# Usage (from bazel run): determinism_write.sh <xtask> <directory of the examples>
set -euo pipefail

xtask="$PWD/$1"
examples="$PWD/$2"
cd "${BUILD_WORKSPACE_DIRECTORY:?run this with bazel run}"
exec "$xtask" determinism --examples "$examples" --write

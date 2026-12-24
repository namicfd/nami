#!/usr/bin/env bash
# The stop gate: bazel/check.sh [extra bazel flags...]
#
# 1. `bazel test //... --config=check`: formatting (//:fmt_check and the rustfmt aspect), clippy,
#    tidy's three parts, cargo deny, every test and doctest, and rustdoc on every workspace
#    crate, private items included, with warnings denied;
# 2. `bazel build --config=dylint`: the dylint library on the targets of crates/ and apps/
#    (taskui and viewer left out: gpui does not build on the nightly; viewer-core is linted; the
#    tools are held to a baseline without these lints, ADR-20261223-0701), and clippy on the
#    dylint library and its test code (//lints:clippy).
#
# Every result is cached by its inputs, so a tree that already passed, by this script or by any
# `bazel test` with the same config, passes again in seconds. The Claude Code stop hook runs this
# script, with BAZEL unset, and fails without running it
# when the pinned bazelisk is missing (xtask/src/hook.rs, ADR-20261205-1211).
# BAZEL names the bazel to run, bazel/bazel.sh unless set.
set -euo pipefail

bazel="${BAZEL:-$(dirname "${BASH_SOURCE[0]}")/bazel.sh}"
"$bazel" test //... --config=check "$@"
"$bazel" build --config=dylint "$@" -- \
  //crates/... //apps/... -//apps/taskui/... -//apps/viewer/... //lints:clippy

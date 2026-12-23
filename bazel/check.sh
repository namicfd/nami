#!/usr/bin/env bash
# The Bazel equivalent of `just check dylint`, the stop gate: bazel/check.sh [extra bazel flags...]
#
# 1. `bazel test //... --config=check`: formatting (//:fmt_check and the rustfmt aspect), clippy,
#    tidy's three parts, cargo deny, every test and doctest, and rustdoc on every workspace
#    crate, private items included, with warnings denied;
# 2. `bazel build --config=dylint`: the dylint library on the workspace's targets, as
#    `just dylint` (taskui and viewer left out: gpui does not build on the nightly; viewer-core
#    is linted), and clippy on the dylint library and its test code (//lints:clippy), the part
#    of `just clippy` that needs the nightly, with the lints of its `[lints.clippy]` table on
#    its UI cases (//lints:ui_clippy).
#
# Every result is cached by its inputs, so a tree that already passed, by this script or by any
# `bazel test` with the same config, passes again in seconds. The Claude Code stop hook runs this
# script in every checkout with MODULE.bazel, with BAZEL unset, and fails without running it
# when the pinned bazelisk is missing (xtask/src/hook.rs, ADR-20261205-1211).
# BAZEL names the bazel to run, bazel/bazel.sh unless set.
set -euo pipefail

bazel="${BAZEL:-$(dirname "${BASH_SOURCE[0]}")/bazel.sh}"
"$bazel" test //... --config=check "$@"
"$bazel" build --config=dylint "$@" -- \
  //... -//apps/taskui/... -//apps/viewer/... //lints:clippy //lints:ui_clippy

#!/usr/bin/env bash
# Runs a crate's test, or a doc test's runner, with the PATH of bazel/hermetic.sh in place of
# Bazel's: `empty`, for a crate's unit and integration tests, which look no program up on PATH, so
# that one that does fails instead of using the host's (a test that runs a program names it by its
# path: its package's binary, in `NEXTEST_BIN_EXE_<name>`, or a base program, such as `/bin/sh`); or
# `base`, for a doc test, whose runner, a script of rules_rust, runs `env` and `ln` before it clears
# the environment for rustdoc (bazel/cargo_package.bzl). It replaces TMPDIR too, which Bazel sets
# to the client's, outside the test's key (ADR-20261217-0423), with a symbolic link to a fresh
# directory, both below TEST_TMPDIR, so that a test's files and a path sized by TMPDIR depend on no
# value of the host's. For a doc test, TEST_TMPDIR is that link too: its runner gives rustdoc
# TEST_TMPDIR as the TMPDIR of the examples.
# The test keeps the rest of the environment that Bazel gives it, which holds nothing of the host's
# but USER, which Bazel's test runner sets to the name of the account that runs the test: Bazel's
# TEST_* variables, HOME set to Bazel's TEST_TMPDIR, and the rule's `env`.
#
# Each `--needs <variable>` names a variable of that environment that must name a readable file,
# such as taskui's FONTCONFIG_FILE: when it is unset, empty, or names no readable file, the
# wrapper fails, naming it, instead of starting a test that would fall back to the host's.
#
# Usage: crate_test.sh --path empty|base [--needs <variable>]... -- <test executable> [args...]
set -euo pipefail
source "$PWD/bazel/hermetic.sh"

usage="usage: crate_test.sh --path empty|base [--needs <variable>]... -- <test> [arguments...]"
if [[ $# -lt 2 || "$1" != --path ]]; then
  hermetic_fail "$usage"
fi
mode="$2"
shift 2
while [[ $# -ge 2 && "$1" == --needs ]]; do
  if [[ ! "$2" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
    hermetic_fail "--needs takes a variable's name, not $2"
  fi
  needed="${!2:-}"
  if [[ -z "$needed" ]]; then
    hermetic_fail "the test needs $2, which is not set"
  fi
  if [[ ! -f "$needed" || ! -r "$needed" ]]; then
    hermetic_fail "the test needs $2, whose file $needed is missing or unreadable"
  fi
  shift 2
done
if [[ $# -lt 2 || "$1" != -- ]]; then
  hermetic_fail "$usage"
fi
case "$mode" in
  empty) path="" ;;
  base)
    path="$TEST_TMPDIR/bin"
    hermetic_bin "$path"
    ;;
  *) hermetic_fail "--path is empty or base, not $mode" ;;
esac
test="$(hermetic_absolute "$2")"
shift 2
# A symbolic link, as hermetic_tools_env gives xtask's tests and as on macOS, where TMPDIR lies
# below /var, a link to /private/var: a test that compares a path below TMPDIR with the same path
# resolved fails on Linux too. For the tools' crates that is the only place in CI, as the macOS
# jobs, the post-merge gate and the `gpui apps` jobs, run no tests of theirs (ADR-20261222-1807).
# mkdir without -p: TEST_TMPDIR is fresh for each test, so an existing directory is a bug.
tmpdir="$TEST_TMPDIR/tmp"
mkdir "$TEST_TMPDIR/real-tmp"
ln -s "$TEST_TMPDIR/real-tmp" "$tmpdir"
if [[ "$mode" == base ]]; then
  export TEST_TMPDIR="$tmpdir"
fi
PATH="$path" TMPDIR="$tmpdir" exec "$test" "$@"

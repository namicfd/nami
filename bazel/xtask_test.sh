#!/usr/bin/env bash
# Runs one xtask test binary in a real copy of its declared data, one process per test.
#
# xtask's tests find the workspace root from the current directory and walk the tree; some of
# its checks reject symlinks. Bazel's runfiles are symlinks, so this copies them into
# $TEST_TMPDIR/checkout, dereferenced, and runs the tests there. Only declared data is copied:
# the test sees exactly its inputs, which is what makes its cached result trustworthy.
#
# The tests are written for nextest, which runs each test in a process of its own: some name
# scratch directories by process id, some change process-wide state. So this lists the tests
# (the arguments filter them, as libtest's do) and runs each one alone, like nextest.
#
# Usage: xtask_test.sh <test binary> <xtask binary> [libtest filters and --skip...]
set -euo pipefail

runfiles="$PWD"
test_relative="$1"
xtask_relative="$2"
test_binary="$runfiles/$test_relative"
xtask_binary="$runfiles/$xtask_relative"
shift 2

checkout="$TEST_TMPDIR/checkout"
mkdir -p "$checkout"
# Copy the data, not the two binaries, with the files' modes and times. Portable to bash 3.2 and
# BSD tools, as on macOS: each file's directory is made first, writable, then `cp -p`, which on
# GNU and BSD cp alike follows a link given as its source and keeps the mode and times. Every
# step that can fail is a simple command, outside any subshell or `||`: macOS's bash 3.2
# applies `set -e` to simple commands only (4.0 adds pipelines, 4.1 any command). The current
# directory is the runfiles.
files="$TEST_TMPDIR/files"
find -L . -type f ! -path "./$test_relative" ! -path "./$xtask_relative" -print0 > "$files"
while IFS= read -r -d '' file; do
  if [[ ! -d "$checkout/${file%/*}" ]]; then
    mkdir -p "$checkout/${file%/*}"
  fi
  cp -p "$file" "$checkout/$file"
done < "$files"

# git must not find a repository above the copy: the output base may sit inside a checkout.
export GIT_CEILING_DIRECTORIES="$TEST_TMPDIR"
# A private scratch directory, short enough for unix socket paths (sccache's): not the shared
# /tmp, where pid-named scratch directories of earlier runs linger.
scratch="$(mktemp -d /tmp/nami-bazel.XXXXXX)"
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT
export TMPDIR="$scratch"
export CARGO_BIN_EXE_xtask="$xtask_binary"
export HOME="${HOME:-$TEST_TMPDIR/home}"
mkdir -p "$HOME"
cd "$checkout"

# Two simple commands, not a pipeline, so that a failed listing stops the script on bash 3.2.
"$test_binary" --list --format terse "$@" > "$TEST_TMPDIR/list.txt"
sed -n 's/: test$//p' "$TEST_TMPDIR/list.txt" > "$TEST_TMPDIR/tests.txt"
# BSD wc pads the count with spaces.
count="$(wc -l < "$TEST_TMPDIR/tests.txt" | tr -d ' ')"
# A filter that matches nothing, such as a renamed test, would pass with "0 passed": refuse it,
# and with --exact, refuse fewer tests than the names given. A binary run without arguments may
# hold no test (xtask's binary has none yet).
exact=false
names=0
skip_next=false
for arg in "$@"; do
  if [[ "$skip_next" == true ]]; then
    skip_next=false
    continue
  fi
  case "$arg" in
    --skip) skip_next=true ;;
    --exact) exact=true ;;
    -*) ;;
    *) names=$((names + 1)) ;;
  esac
done
if [[ "$#" -gt 0 && "$count" -eq 0 ]]; then
  echo "xtask_test.sh: the arguments $* select no test of $test_relative" >&2
  exit 1
fi
if [[ "$exact" == true && "$names" -gt 0 && "$count" -ne "$names" ]]; then
  echo "xtask_test.sh: $names exact names given, $count tests found; is one renamed?" >&2
  exit 1
fi
outputs="$TEST_TMPDIR/outputs"
mkdir -p "$outputs"

# A test passes only when libtest reports it run and passed. libtest also exits 0 for an
# `#[ignore]`d test ("0 passed; ... 1 ignored"), as nextest skips one: it is reported as not
# run, never counted as passed. Any other outcome fails, with its log.
run_one() {
  local name="$1"
  local out="$outputs/${name//::/__}"
  if "$test_binary" --exact "$name" > "$out.log" 2>&1; then
    if grep -q '^test result: ok\. 1 passed;' "$out.log"; then
      : > "$out.ok"
    elif grep -q '^test result: ok\. 0 passed; 0 failed; 1 ignored;' "$out.log"; then
      : > "$out.ignored"
    fi
  fi
}
export -f run_one
export test_binary outputs
xargs -P "${NAMI_TEST_PROCESSES:-4}" -I{} bash -c 'run_one "$1"' _ {} < "$TEST_TMPDIR/tests.txt"

failed=0
ignored=0
while read -r name; do
  out="$outputs/${name//::/__}"
  if [[ -e "$out.ok" ]]; then
    continue
  elif [[ -e "$out.ignored" ]]; then
    echo "not run: $name is #[ignore]d"
    ignored=$((ignored + 1))
  else
    echo "---- $name ----"
    cat "$out.log"
    failed=$((failed + 1))
  fi
done < "$TEST_TMPDIR/tests.txt"
passed=$((count - failed - ignored))
result="$([[ $failed -eq 0 ]] && echo ok || echo FAILED)"
echo "test result: $result. $passed passed; $failed failed; $ignored ignored, not run"
[[ $failed -eq 0 ]]

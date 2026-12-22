#!/usr/bin/env bash
# Runs one xtask test binary in a real copy of its declared data, one process per test, in the
# hermetic environment of bazel/hermetic.sh: only the base and the pinned tools on PATH, an empty
# HOME, and rustup's and cargo's homes below a fresh scratch directory.
#
# xtask's tests find the workspace root from the current directory and walk the tree; some of
# its checks reject symlinks. Bazel's runfiles are symlinks, so this copies the declared data,
# dereferenced, into the scratch directory, and runs the tests there (hermetic_copy). The
# scratch directory goes below the parent that the rule passes (/tmp): cargo reads the
# configuration of every directory above the one it runs in, and Bazel's output base may lie
# below a home or a checkout that holds one. It is also short enough for unix socket paths.
#
# The tests are written for nextest, which runs each test in a process of its own: some name
# scratch directories by process id, some change process-wide state. So this lists the tests
# (the arguments filter them, as libtest's do) and runs each one alone, like nextest.
#
# Usage: xtask_test.sh <options of hermetic_options> -- <test binary> <xtask binary>
#   [libtest filters and --skip...]
set -euo pipefail
source "$PWD/bazel/hermetic.sh"
hermetic_options "$@"
set -- "${HERMETIC_ARGUMENTS[@]}"

runfiles="$PWD"
test_relative="$1"
xtask_relative="$2"
test_binary="$runfiles/$test_relative"
xtask_binary="$runfiles/$xtask_relative"
shift 2

scratch="$(hermetic_scratch "$HERMETIC_SCRATCH_PARENT")"
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT
checkout="$scratch/checkout"
# The data, not the two binaries.
hermetic_copy "$checkout" "$test_relative" "$xtask_relative"
hermetic_tools_env "$scratch"
HERMETIC_ENV+=("CARGO_BIN_EXE_xtask=$xtask_binary")
# The environment for the test processes below, which xargs starts in shells of their own.
environment="$TEST_TMPDIR/environment"
printf '%s\0' "${HERMETIC_ENV[@]}" > "$environment"
cd "$checkout"

# Two simple commands, not a pipeline, so that a failed listing stops the script on bash 3.2.
env -i "${HERMETIC_ENV[@]}" "$test_binary" --list --format terse "$@" > "$TEST_TMPDIR/list.txt"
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
  local out="$outputs/${name//::/__}" variables=() variable
  while IFS= read -r -d '' variable; do
    variables+=("$variable")
  done < "$environment"
  if env -i "${variables[@]}" "$test_binary" --exact "$name" > "$out.log" 2>&1; then
    if grep -q '^test result: ok\. 1 passed;' "$out.log"; then
      : > "$out.ok"
    elif grep -q '^test result: ok\. 0 passed; 0 failed; 1 ignored;' "$out.log"; then
      : > "$out.ignored"
    fi
  fi
}
export -f run_one
export test_binary outputs environment
# BSD xargs replaces at most 255 bytes per argument (its -S): a longer test name would not be
# run, and fails below as one that left no log.
xargs -P "${NAMI_TEST_PROCESSES:-4}" -I{} bash -c 'run_one "$1"' _ {} < "$TEST_TMPDIR/tests.txt"

failed=0
ignored=0
while read -r name; do
  out="$outputs/${name//::/__}"
  # In libtest's words, which `cargo xtask task check-pr` reads in the test's log
  # (xtask/src/task/acceptance.rs).
  if [[ -e "$out.ok" ]]; then
    echo "test $name ... ok"
  elif [[ -e "$out.ignored" ]]; then
    echo "test $name ... ignored, not run"
    ignored=$((ignored + 1))
  else
    echo "---- $name ----"
    if [[ -e "$out.log" ]]; then
      cat "$out.log"
    else
      echo "xtask_test.sh: $name left no log: it never ran"
    fi
    failed=$((failed + 1))
  fi
done < "$TEST_TMPDIR/tests.txt"
passed=$((count - failed - ignored))
result="$([[ $failed -eq 0 ]] && echo ok || echo FAILED)"
echo "test result: $result. $passed passed; $failed failed; $ignored ignored, not run"
[[ $failed -eq 0 ]]

#!/usr/bin/env bash
# Times one run of `just check` or its Bazel equivalent in one scenario; prints one line. It is
# how bazel/README.md's timings were taken, and how to take them again.
#
# Usage: bazel/measure.sh <cargo|bazel> <none|touch|edit-tidy|edit-kernels|edit-docs> <label>
#
# cargo is `just check`: fmt-check, tidy, clippy, rustdoc, the tests and the doctests. bazel is
# `bazel test //... --config=check`: the same, plus cargo deny's two tests (cached unless a
# manifest changes). An edit scenario changes a file uniquely (a Rust file: comment lines
# before its first `use`; a document: a line at its end), runs, restores the file and runs
# again, unmeasured, so that the next run starts warm.
set -euo pipefail

tool="$1"
scenario="$2"
label="$3"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
cache="${NAMI_BAZEL_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/nami-bazel}"
logs="${cache%/}/measure-logs"
# The logs go where bazel/bazel.sh keeps its caches: an absolute path outside this checkout.
case "$cache/" in
  "$root"/*) echo "measure.sh: the cache $cache is inside this checkout" >&2 && exit 1 ;;
  /*) ;;
  *) echo "measure.sh: the cache $cache is not an absolute path" >&2 && exit 1 ;;
esac
mkdir -p "$logs"
log="$logs/$tool-$scenario-$label-$(date +%s).log"

run_cargo() {
  CARGO_BUILD_JOBS=8 NEXTEST_TEST_THREADS=8 just check
}

run_bazel() {
  bazel/bazel.sh test //... --config=check --test_summary=short
}

run() {
  if [[ "$tool" == cargo ]]; then run_cargo; else run_bazel; fi
}

edit() {
  local file="$1"
  cp "$file" "$logs/restore"
  if [[ "$file" == *.md ]]; then
    printf '\nMeasured at %s (%s).\n' "$(date +%s.%N)" "$label" >> "$file"
    return
  fi
  # A number of comment lines that differs between runs: rustc's output depends on the spans,
  # not on a comment's text, so equal line counts would compile to identical, cached outputs.
  # Each line is a sentence, as tidy's comment-sentence rule asks, so that the checks pass.
  local lines=$(( 10#$(date +%N) % 40 + 1 ))
  local comment=""
  for _ in $(seq "$lines"); do comment+="\/\/ Measure $label.\n"; done
  sed -i "0,/^use /s//${comment}use /" "$file"
}

file=""
case "$scenario" in
  none) ;;
  touch) touch xtask/src/tidy/text.rs ;;
  edit-tidy) file=xtask/src/tidy/text.rs ;;
  edit-kernels) file=crates/kernels/src/update.rs ;;
  edit-docs) file=docs/ARCHITECTURE.md ;;
  *) echo "unknown scenario $scenario" >&2; exit 2 ;;
esac
if [[ -n "$file" ]]; then edit "$file"; fi

load="$(cut -d' ' -f1 /proc/loadavg)"
start="$(date +%s.%N)"
status=0
run >"$log" 2>&1 || status=$?
end="$(date +%s.%N)"

if [[ -n "$file" ]]; then
  cp "$logs/restore" "$file"
  run >/dev/null 2>&1 || true
fi

elapsed="$(echo "$end - $start" | bc)"
summary="$(grep -E '^Executed|tests? (pass|fail)' "$log" | tail -1 || true)"
cached="$(grep -c '(cached) PASSED' "$log" || true)"
echo "$tool $scenario $label status=$status elapsed=${elapsed}s load=$load cached=$cached $summary"

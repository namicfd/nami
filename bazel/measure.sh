#!/usr/bin/env bash
# Times one run of the check, by cargo or by Bazel, in one scenario. Prints one result line.
#
# Usage: bazel/measure.sh <cargo|bazel> <none|touch|edit-tidy|edit-kernels> <label>
# The edit scenarios insert a unique comment line before the file's first `use`, run, and
# then restore the file and run again, unmeasured, so that the next run starts warm.
set -euo pipefail

tool="$1"
scenario="$2"
label="$3"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
logs="$root/../bazel-cache/measure-logs"
mkdir -p "$logs"
log="$logs/$tool-$scenario-$label-$(date +%s).log"

run_cargo() {
  export CARGO_BUILD_JOBS=8
  cargo clippy --workspace --exclude taskui --all-targets --locked --quiet -- -D warnings &&
    cargo nextest run --workspace --exclude taskui --locked --no-tests=pass \
      --test-threads=8 --status-level=none --final-status-level=none &&
    cargo test --workspace --exclude taskui --doc --locked --quiet
}

run_bazel() {
  bazel/bazel.sh test //... --config=clippy --test_summary=short
}

run() {
  if [[ "$tool" == cargo ]]; then run_cargo; else run_bazel; fi
}

edit() {
  local file="$1"
  cp "$file" "$logs/restore.rs"
  # A number of comment lines that differs between runs: rustc's output depends on the spans,
  # not on a comment's text, so equal line counts would compile to identical, cached outputs.
  local lines=$(( 10#$(date +%N) % 40 + 1 ))
  local comment=""
  for _ in $(seq "$lines"); do comment+="\/\/ measure $label\n"; done
  sed -i "0,/^use /s//${comment}use /" "$file"
}

file=""
case "$scenario" in
  none) ;;
  touch) touch xtask/src/tidy/text.rs ;;
  edit-tidy) file=xtask/src/tidy/text.rs ;;
  edit-kernels) file=crates/kernels/src/update.rs ;;
  *) echo "unknown scenario $scenario" >&2; exit 2 ;;
esac
if [[ -n "$file" ]]; then edit "$file"; fi

load="$(cut -d' ' -f1 /proc/loadavg)"
start="$(date +%s.%N)"
status=0
run >"$log" 2>&1 || status=$?
end="$(date +%s.%N)"

if [[ -n "$file" ]]; then
  cp "$logs/restore.rs" "$file"
  run >/dev/null 2>&1 || true
fi

elapsed="$(echo "$end - $start" | bc)"
summary="$(grep -E '^Executed|tests? (pass|fail)' "$log" | tail -1 || true)"
cached="$(grep -c '(cached) PASSED' "$log" || true)"
echo "$tool $scenario $label status=$status elapsed=${elapsed}s load=$load cached=$cached $summary"

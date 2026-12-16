#!/usr/bin/env bash
# Clippy's naming lints on the dylint library's UI cases, lints/ui/*.rs:
#
#   bash lints/ui_clippy.sh <clippy-driver> <Cargo.toml> <clippy.toml> <case.rs>...
#
# The cases are no target of the `nami_lints` crate: `dylint_testing` compiles them with the
# dylint driver, without clippy, so `cargo clippy` in lints/ never reads them. This script
# compiles each case with clippy-driver, with the flags of its `// compile-flags:` line, as the
# UI test does, and fails when a lint of the `[lints.clippy]` table of the given Cargo.toml,
# configured by the given clippy.toml, reports in it. Only that table's lints run: the cases
# break clippy's other lints on purpose (`f64::max`, an empty `if`, `std::mem::forget`), as
# they are the input the dylint lints must report.
#
# Every case must compile, except those in `NOT_COMPILING`, which must fail to: a case that
# does not compile hides its names from clippy, so the script fails on one that it does not
# expect, as it does on a missing driver, manifest, clippy.toml or case.
# `just clippy` runs it with rustup's clippy-driver of lints/rust-toolchain.toml, and
# //lints:ui_clippy with the nightly toolchain's under --config=dylint.
set -euo pipefail

# The cases that do not compile on purpose, by file name: the compiler's error is what the UI
# test expects.
NOT_COMPILING=("test_gate_malformed_cfg.rs")

fail() {
  echo "error: $*" >&2
  exit 1
}

[[ $# -ge 4 ]] || fail "usage: ui_clippy.sh <clippy-driver> <Cargo.toml> <clippy.toml> <case.rs>..."
driver="$1"
manifest="$2"
config="$3"
shift 3
[[ -x "$driver" ]] || fail "the clippy-driver \`$driver\` is not an executable file"
[[ -f "$manifest" ]] || fail "the manifest \`$manifest\` is not a file"
[[ -f "$config" ]] || fail "the clippy configuration \`$config\` is not a file"

# The lints of the table, every one denied. Each line of the table must be `name = "level"`:
# another form, such as an inline table, fails rather than being read as no lint. Every finding
# has a help line that links the lint's documentation, `index.html#<name>`.
lints=()
links=()
table="$(sed -n '/^\[lints\.clippy\]$/,/^\[/{/^\[/d;/^#/d;/^$/d;p}' "$manifest")"
[[ -n "$table" ]] || fail "$manifest has no [lints.clippy] table to run on the UI cases"
while IFS= read -r line; do
  [[ "$line" =~ ^([a-z_]+)\ =\ \"[a-z-]+\"$ ]] ||
    fail "$manifest: \`$line\` in [lints.clippy] is not \`name = \"level\"\`, the form read here"
  lints+=("-D" "clippy::${BASH_REMATCH[1]}")
  links+=("-e" "rust-clippy/master/index.html#${BASH_REMATCH[1]}\$")
done <<<"$table"

conf_dir="$(dirname -- "$config")"
sysroot="$(dirname -- "$(dirname -- "$driver")")"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
failed=0
for case in "$@"; do
  [[ -f "$case" ]] || fail "the UI case \`$case\` is not a file"
  flags=()
  read -r -a flags < <(sed -n 's|^// compile-flags: ||p' "$case") || true
  status=0
  report="$(CLIPPY_CONF_DIR="$conf_dir" "$driver" --sysroot "$sysroot" --edition=2024 \
    "${flags[@]}" -A warnings -A clippy::all "${lints[@]}" --emit=metadata --out-dir "$out" \
    "$case" 2>&1)" || status=$?
  expected=0
  for name in "${NOT_COMPILING[@]}"; do
    [[ "$(basename -- "$case")" == "$name" ]] && expected=1
  done
  if grep -q "${links[@]}" <<<"$report"; then
    echo "$report" >&2
    echo "error: clippy reports names in $case; rename them, and re-bless the case's .stderr" \
      "where the rename changes it (TIGER_STYLE.md, Naming)" >&2
    failed=1
  elif [[ $expected -eq 0 && $status -ne 0 ]]; then
    echo "$report" >&2
    echo "error: $case does not compile, so clippy cannot read it; fix it, or, if it fails" \
      "on purpose, add it to NOT_COMPILING in lints/ui_clippy.sh" >&2
    failed=1
  elif [[ $expected -eq 1 && $status -eq 0 ]]; then
    echo "error: $case compiles, but NOT_COMPILING in lints/ui_clippy.sh lists it" >&2
    failed=1
  fi
done
[[ $failed -eq 0 ]] || exit 1

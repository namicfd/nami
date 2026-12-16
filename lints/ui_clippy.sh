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
# they are the input the dylint lints must report, and one case does not compile on purpose.
# `just clippy` runs it with rustup's clippy-driver of lints/rust-toolchain.toml, and
# //lints:ui_clippy with the nightly toolchain's under --config=dylint.
set -euo pipefail

driver="$1"
manifest="$2"
config="$3"
shift 3

# The lints of the table, one `name = "level"` line each, every one denied. A finding ends in
# a help line that links the lint's documentation, `index.html#<name>`.
lints=()
links=()
while IFS= read -r name; do
  lints+=("-D" "clippy::$name")
  links+=("-e" "rust-clippy/master/index.html#$name\$")
done < <(sed -n '/^\[lints\.clippy\]$/,/^\[/s/^\([a-z_]*\) = "[a-z]*"$/\1/p' "$manifest")
if [[ ${#lints[@]} -eq 0 ]]; then
  echo "error: $manifest has no [lints.clippy] table to run on the UI cases" >&2
  exit 1
fi

conf_dir="$(dirname -- "$config")"
sysroot="$(dirname -- "$(dirname -- "$driver")")"
out="$(mktemp -d)"
trap 'rm -rf -- "$out"' EXIT
failed=0
for case in "$@"; do
  flags=()
  read -r -a flags < <(sed -n 's|^// compile-flags: ||p' "$case") || true
  report="$(CLIPPY_CONF_DIR="$conf_dir" "$driver" --sysroot "$sysroot" --edition=2024 \
    "${flags[@]}" -A warnings -A clippy::all "${lints[@]}" --emit=metadata --out-dir "$out" \
    "$case" 2>&1 || true)"
  if grep -q "${links[@]}" <<<"$report"; then
    echo "$report" >&2
    failed=1
  fi
done
if [[ $failed -ne 0 ]]; then
  echo "error: clippy reports names in the UI cases above; rename them, and re-bless a case's" \
    ".stderr where the rename changes it (TIGER_STYLE.md, Naming)" >&2
  exit 1
fi

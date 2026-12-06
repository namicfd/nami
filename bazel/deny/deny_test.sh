#!/usr/bin/env bash
# Runs cargo deny's bans, licenses and sources checks on a graph that crate_sources.bzl computed,
# with no network and no advisory database: `cargo deny --offline check bans licenses sources`,
# as `cargo xtask deny` runs them (just deny, ADR-20261204-1031).
#
# Usage: deny_test.sh <cargo-deny> <metadata.json> <deny.toml> <manifest>
# The first three are runfiles paths, as $(rootpath) gives them; the manifest is the graph's root
# below the workspace copy of crate_sources.
set -euo pipefail
source "$PWD/bazel/hermetic.sh"

cargo_deny="$PWD/$1"
metadata_runfile="$PWD/$2"
config="$PWD/$3"
manifest_relative="$4"

# The metadata names the crate sources' repository by a placeholder: its path in the runfiles.
crate_sources="$(cd "$(dirname "$metadata_runfile")" && pwd)"
metadata="$TEST_TMPDIR/metadata.json"
sed "s|@@CRATE_SOURCES@@|${crate_sources}|g" "$metadata_runfile" > "$metadata"

# The base's PATH, which holds no cargo, and an empty cargo home: no advisory database, no
# index, nothing the checks could read besides their declared inputs (bazel/hermetic.sh).
hermetic_base_env
cargo_home="$TEST_TMPDIR/cargo-home"
mkdir -p "$cargo_home"
HERMETIC_ENV+=("CARGO_HOME=$cargo_home")

cd "$TEST_TMPDIR"
log="$TEST_TMPDIR/deny.log"
status=0
env -i "${HERMETIC_ENV[@]}" "$cargo_deny" --offline \
  --manifest-path "$crate_sources/ws/$manifest_relative" --metadata-path "$metadata" \
  --config "$config" check bans licenses sources 2> "$log" || status=$?
cat "$log"

# The test has no cargo and no crates.io index, by design: the metadata and the sources are its
# inputs. cargo deny logs that as two errors, that it cannot run cargo to fetch crates and cannot
# read the index; the verdicts are `just deny`'s. Any other error means a check ran on less than
# it should: fail.
expected='failed to fetch crates: failed to run cargo|'
expected+='failed to open the local crates.io index'
unexpected="$(grep -E '\[ERROR\]' "$log" | grep -v -E "$expected" || true)"
if [[ -n "$unexpected" ]]; then
  echo "deny_test.sh: cargo deny logged an error this test does not expect:" >&2
  echo "$unexpected" >&2
  exit 1
fi
exit "$status"

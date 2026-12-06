#!/usr/bin/env bash
# Runs cargo deny's bans, licenses and sources checks on a graph that crate_sources.bzl computed,
# with no network and no advisory database: `cargo deny --offline check bans licenses sources`,
# as `cargo xtask deny` runs them (just deny, ADR-20261204-1031).
#
# Usage: deny_test.sh <scratch parent> <cargo-deny> <metadata.json> <deny.toml> <manifest>
# The scratch parent is an absolute directory, /tmp from bazel/checks.bzl; the next three are
# runfiles paths, as $(rootpath) gives them; the manifest is the graph's root below the
# workspace copy of crate_sources.
set -euo pipefail
source "$PWD/bazel/hermetic.sh"

scratch_parent="$1"
cargo_deny="$PWD/$2"
metadata_runfile="$PWD/$3"
config="$PWD/$4"
manifest_relative="$5"

# cargo deny looks up the crates.io index through the cargo configuration of the workspace root
# and of every directory above it, whatever CARGO_HOME says. The runfiles lie below Bazel's
# output base, which may lie below a home or a checkout, so the workspace is copied into a
# fresh scratch directory that no cargo configuration lies above; hermetic_scratch fails,
# naming the file, if one does. The copy's own .cargo/config.toml, which crate_sources.bzl
# writes, is a declared input and stays.
scratch="$(hermetic_scratch "$scratch_parent")"
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT
crate_sources="$(cd "$(dirname "$metadata_runfile")" && pwd)"
workspace="$scratch/ws"
cp -RL "$crate_sources/ws" "$workspace"

# The metadata names the crate sources' repository by a placeholder: the workspace's members
# are in the copy, the rest in the runfiles.
metadata="$TEST_TMPDIR/metadata.json"
sed -e "s|@@CRATE_SOURCES@@/ws/|${workspace}/|g" -e "s|@@CRATE_SOURCES@@/ws\"|${workspace}\"|g" \
  -e "s|@@CRATE_SOURCES@@|${crate_sources}|g" "$metadata_runfile" > "$metadata"
if grep -q -F "$crate_sources/ws" "$metadata"; then
  hermetic_fail "the metadata names the workspace in a form this script does not move"
fi

# The base's PATH, which holds no cargo, and an empty cargo home: no advisory database, no
# index, and no cargo configuration but the workspace copy's (bazel/hermetic.sh).
hermetic_base_env
cargo_home="$scratch/cargo-home"
mkdir -p "$cargo_home"
HERMETIC_ENV+=("CARGO_HOME=$cargo_home")

cd "$workspace"
log="$TEST_TMPDIR/deny.log"
status=0
env -i "${HERMETIC_ENV[@]}" "$cargo_deny" --offline \
  --manifest-path "$workspace/$manifest_relative" --metadata-path "$metadata" \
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

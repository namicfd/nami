#!/usr/bin/env bash
# Runs cargo deny's four checks on a graph that crate_sources.bzl computed, against the advisory
# database pinned in MODULE.bazel, with no network: `cargo deny --offline check`, as
# `cargo xtask deny` runs after its download (just deny).
#
# Usage: deny_test.sh <cargo-deny> <metadata.json> <deny.toml> <the database's README.md>
#   <manifest>
# The first four are runfiles paths, as $(rootpath) gives them; the manifest is the graph's root
# below the workspace copy of crate_sources.
set -euo pipefail

cargo_deny="$PWD/$1"
metadata_runfile="$PWD/$2"
config="$PWD/$3"
database="$(cd "$(dirname "$PWD/$4")" && pwd)"
manifest_relative="$5"

# The metadata names the crate sources' repository by a placeholder: its path in the runfiles.
crate_sources="$(cd "$(dirname "$metadata_runfile")" && pwd)"
metadata="$TEST_TMPDIR/metadata.json"
sed "s|@@CRATE_SOURCES@@|${crate_sources}|g" "$metadata_runfile" > "$metadata"

# cargo deny looks for the database below $CARGO_HOME/advisory-dbs, in a directory named after
# the database's URL: advisory-db-<hash of https://github.com/rustsec/advisory-db>. A copy of
# the archive with no git history serves, offline; cargo deny skips symlinked files, so the copy
# is real. A cargo-deny that hashes the URL otherwise finds no database and fails, so a wrong
# name cannot pass.
export CARGO_HOME="$TEST_TMPDIR/cargo-home"
mkdir -p "$CARGO_HOME/advisory-dbs"
cp -RL "$database" "$CARGO_HOME/advisory-dbs/advisory-db-3157b0e258782691"

cd "$TEST_TMPDIR"
log="$TEST_TMPDIR/deny.log"
status=0
"$cargo_deny" --offline --manifest-path "$crate_sources/ws/$manifest_relative" \
  --metadata-path "$metadata" --config "$config" check 2> "$log" || status=$?
cat "$log"

# The test has no cargo and no crates.io index, by design: the metadata and the sources are its
# inputs. cargo deny logs that as three errors and checks no crate for being yanked, which
# deny.toml leaves at its default, a warning, so the verdict is the same. Any other error means
# a check ran on less than it should: fail.
expected='failed to fetch crates: failed to run cargo|'
expected+='failed to open the local crates.io index|'
expected+='unable to acquire cargo global package lock'
unexpected="$(grep -E '\[ERROR\]' "$log" | grep -v -E "$expected" || true)"
if [[ -n "$unexpected" ]]; then
  echo "deny_test.sh: cargo deny logged an error this test does not expect:" >&2
  echo "$unexpected" >&2
  exit 1
fi
exit "$status"

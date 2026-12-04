#!/usr/bin/env bash
# Moves the advisory database pin to the head of rustsec/advisory-db's main:
# bazel/bump-advisory-db.sh
#
# It rewrites the commit, the date and the sha256 in bazel/advisory_db.MODULE.bazel, and nothing
# else. The archive is downloaded twice and must hash the same both times, since GitHub builds it
# on request. When the pin is already the head, it changes nothing and says so. The scheduled
# bump PR runs it (ADR-20261204-1031); run it by hand to see whether a new advisory fails
# //:deny_* before the bump does. It needs git, curl and sha256sum.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
pin="$root/bazel/advisory_db.MODULE.bazel"
repository="https://github.com/rustsec/advisory-db"

fail() {
  echo "bump-advisory-db: $*" >&2
  exit 1
}

old="$(sed -n 's/^ADVISORY_DB_COMMIT = "\([0-9a-f]\{40\}\)"$/\1/p' "$pin")"
[[ -n "$old" ]] || fail "no ADVISORY_DB_COMMIT line in $pin"
new="$(git ls-remote "$repository" refs/heads/main | cut -f1)"
[[ "$new" =~ ^[0-9a-f]{40}$ ]] || fail "cannot read the head of $repository's main: '$new'"
if [[ "$new" == "$old" ]]; then
  echo "bump-advisory-db: the pin is the head of main, $old"
  exit 0
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
hashes=()
for try in first second; do
  curl --fail --silent --show-error --location --retry 3 \
    --output "$work/$try.tar.gz" "$repository/archive/$new.tar.gz"
  hashes+=("$(sha256sum "$work/$try.tar.gz" | cut -d' ' -f1)")
done
[[ "${hashes[0]}" == "${hashes[1]}" ]] || fail "the archive of $new hashed differently twice"
[[ "${hashes[0]}" =~ ^[0-9a-f]{64}$ ]] || fail "not a sha256: ${hashes[0]}"

sed -i \
  -e "s/^ADVISORY_DB_COMMIT = \"$old\"$/ADVISORY_DB_COMMIT = \"$new\"/" \
  -e "s/^ADVISORY_DB_DATE = \"[0-9-]*\"$/ADVISORY_DB_DATE = \"$(date -u +%F)\"/" \
  -e "s/^    sha256 = \"[0-9a-f]\{64\}\",$/    sha256 = \"${hashes[0]}\",/" \
  "$pin"
grep -q "^ADVISORY_DB_COMMIT = \"$new\"$" "$pin" || fail "the commit was not rewritten"
grep -q "^    sha256 = \"${hashes[0]}\",$" "$pin" || fail "the sha256 was not rewritten"
echo "bump-advisory-db: $old -> $new"

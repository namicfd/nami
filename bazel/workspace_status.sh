#!/usr/bin/env bash
# Bazel's workspace status (.bazelrc, --workspace_status_command): the commit of the checkout and
# whether the tree differs from it, for the output header (ADR-0041). Bazel runs it on every
# build, but a library reads the values only under --stamp (bazel/cargo_package.bzl).
# STABLE_ keys rebuild what reads them when they change.
#
# Dirty is defined as under cargo (ADR-20261205-1758): a tracked file differs from the
# commit, or an untracked file exists that git does not ignore. `--untracked-files=normal`
# overrides a user's `status.showUntrackedFiles=no`, and `--no-optional-locks` keeps git from
# rewriting the index. A git error fails the script, and with it the build: the assignments
# below run under `set -e`.
set -euo pipefail

commit="$(git --no-optional-locks rev-parse HEAD)"
changes="$(git --no-optional-locks status --porcelain --untracked-files=normal)"
if [[ -n "${changes}" ]]; then
    dirty=true
else
    dirty=false
fi
echo "STABLE_NAMI_COMMIT ${commit}"
echo "STABLE_NAMI_DIRTY ${dirty}"

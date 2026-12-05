#!/usr/bin/env bash
# Bazel's workspace status (.bazelrc, --workspace_status_command): the commit of the checkout and
# whether a tracked file differs from it, for the output header (ADR-0041). Bazel runs it on
# every build, but a library reads the values only under --stamp (bazel/cargo_package.bzl).
# STABLE_ keys rebuild what reads them when they change.
set -euo pipefail

commit="$(git rev-parse HEAD)"
if git diff --quiet HEAD --; then
    dirty=false
else
    dirty=true
fi
echo "STABLE_NAMI_COMMIT ${commit}"
echo "STABLE_NAMI_DIRTY ${dirty}"

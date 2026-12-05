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
#
# Bazel runs the script in the workspace root. Git searches upward for a repository, so a tree
# with no `.git` of its own, such as an exported tree placed inside a checkout, would report the
# outer checkout's commit and status: the script fails unless the root has a `.git` (a
# directory, or a worktree's file).
set -euo pipefail

if [[ ! -e .git ]]; then
    echo "workspace_status.sh: ${PWD} has no .git; build from a git checkout or worktree" \
        "(git would search the parent directories and could report another tree's commit)" >&2
    exit 1
fi

commit="$(git --no-optional-locks rev-parse HEAD)"
changes="$(git --no-optional-locks status --porcelain --untracked-files=normal)"
if [[ -n "${changes}" ]]; then
    dirty=true
else
    dirty=false
fi
echo "STABLE_NAMI_COMMIT ${commit}"
echo "STABLE_NAMI_DIRTY ${dirty}"

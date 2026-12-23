#!/usr/bin/env bash
# Bazel's workspace status (.bazelrc, --workspace_status_command): the commit of the checkout and
# whether the tree differs from it, for a checkpoint's index (ADR-0041). Bazel runs it on every
# build, but a library reads the values only under --stamp (bazel/cargo_package.bzl).
# STABLE_ keys rebuild what reads them when they change.
#
# Dirty is defined as under cargo (ADR-20261205-1758): a tracked file differs from the
# commit, or an untracked file exists that git does not ignore. `--untracked-files=normal`
# overrides a user's `status.showUntrackedFiles=no`, and `--no-optional-locks` keeps git from
# rewriting the index. A git error fails the script, and with it the build: the assignments
# below run under `set -e`.
#
# Bazel runs the script in the workspace root. Git searches upward for a repository, past a
# root with no `.git` or with a `.git` directory that is not a repository, such as an exported
# tree placed inside a checkout, and would report the outer checkout's commit and status. So the
# script fails unless git names the workspace root itself as the top level of its checkout or
# worktree, and fails with git outside any repository.
set -euo pipefail

top="$(git --no-optional-locks rev-parse --show-toplevel)"
root="$(pwd -P)"
if [[ "${top}" != "${root}" ]]; then
    echo "workspace_status.sh: ${root} is not the top level of a git checkout or worktree;" \
        "git found ${top}, whose commit it would report" >&2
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

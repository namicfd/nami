#!/usr/bin/env bash
# Bazel's workspace status (.bazelrc, --workspace_status_command): the commit of the checkout and
# whether the build's inputs differ from it, for the output header (ADR-0041). Bazel runs it on
# every build, but a library reads the values only under --stamp (bazel/cargo_package.bzl).
# STABLE_ keys rebuild what reads them when they change.
#
# Dirty means the same as in m0-output's build script under cargo: a file under `inputs` differs
# from the commit, or an untracked file that git does not ignore lies under them, which a glob
# such as cargo_package's `src/**/*.rs` would compile. `--no-optional-locks` keeps git from
# rewriting the index. A git error fails the script, and with it the build: the assignments
# below run under `set -e`.
set -euo pipefail

inputs=(crates/ Cargo.toml Cargo.lock rust-toolchain.toml .cargo/)
commit="$(git --no-optional-locks rev-parse HEAD)"
changes="$(git --no-optional-locks status --porcelain --untracked-files=normal -- "${inputs[@]}")"
if [[ -n "${changes}" ]]; then
    dirty=true
else
    dirty=false
fi
echo "STABLE_NAMI_COMMIT ${commit}"
echo "STABLE_NAMI_DIRTY ${dirty}"

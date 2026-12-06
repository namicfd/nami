#!/usr/bin/env bash
# Runs a tool of the checkout, such as `xtask tidy`, in a real copy of the test's declared data,
# in the hermetic environment of bazel/hermetic.sh, as xtask_test.sh runs a test binary.
#
# The tool finds the workspace root from the current directory, walks the tree and rejects
# symlinks; Bazel's runfiles are symlinks. So this copies the declared data, dereferenced, into a
# fresh scratch directory below the parent that the rule passes, and runs the tool there.
#
# Usage: checkout_test.sh <options of hermetic_options> -- <tool binary> [tool arguments...]
set -euo pipefail
source "$PWD/bazel/hermetic.sh"
hermetic_options "$@"
set -- "${HERMETIC_ARGUMENTS[@]}"

tool_relative="$1"
tool="$PWD/$tool_relative"
shift

scratch="$(hermetic_scratch "$HERMETIC_SCRATCH_PARENT")"
trap 'chmod -R u+w "$scratch" 2>/dev/null; rm -rf "$scratch"' EXIT
checkout="$scratch/checkout"
# The data, not the tool.
hermetic_copy "$checkout" "$tool_relative"
hermetic_tools_env "$scratch"
cd "$checkout"
# Not exec: the trap removes the scratch directory once the tool is done.
env -i "${HERMETIC_ENV[@]}" "$tool" "$@"

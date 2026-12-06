#!/usr/bin/env bash
# Runs a tool of the checkout, such as `xtask tidy`, in a real copy of the test's declared data.
#
# The tool finds the workspace root from the current directory, walks the tree and rejects
# symlinks; Bazel's runfiles are symlinks. So this copies the declared data, dereferenced, into
# $TEST_TMPDIR/checkout and runs the tool there. Only declared data is copied: the tool sees
# exactly the test's inputs, which is what makes a cached result trustworthy.
#
# Usage: checkout_test.sh <tool binary> [tool arguments...]
set -euo pipefail

tool_relative="$1"
tool="$PWD/$tool_relative"
shift

checkout="$TEST_TMPDIR/checkout"
mkdir -p "$checkout"
# Copy the data, not the tool, as xtask_test.sh does, portable to bash 3.2 and BSD tools: each
# file's directory first, writable, then the file with its mode and times.
files="$TEST_TMPDIR/files"
find -L . -type f ! -path "./$tool_relative" -print0 > "$files"
while IFS= read -r -d '' file; do
  if [[ ! -d "$checkout/${file%/*}" ]]; then
    mkdir -p "$checkout/${file%/*}"
  fi
  cp -p "$file" "$checkout/$file"
done < "$files"

# git must not find a repository above the copy: the output base may sit inside a checkout.
export GIT_CEILING_DIRECTORIES="$TEST_TMPDIR"
cd "$checkout"
exec "$tool" "$@"

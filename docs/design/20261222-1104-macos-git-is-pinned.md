# ADR-20261222-1104: On macOS the Bazel tests' git is pinned too

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261206-1406 (Summary, last sentence; point 5 and its heading; Enforcement,
  Rule 5, "and on Linux without `--tools`"; Consequences, the macOS bullet); ADR-20261207-0215
  (Consequences, the known gap on macOS's git and base); ADR-20261208-1041 (point 2, "and its
  git, base and clang")
- Summary: On the macOS jobs, the hermetic wrappers give a test git from conda-forge's osx-arm64
  packages, each pinned by sha256, as on Linux from Ubuntu's; only the base programs and clang
  stay the image's.

## Context

ADR-20261206-1406, point 5, let the macOS jobs' tests take git from the runner image, as a base
program, and named that a known gap (#606). Within one image nothing pinned it: a new image
could change the git that xtask's tests run, with no change to any Bazel input. The macOS cache
is keyed by the image (ADR-20261205-1214, point 6), so a cached result stayed correct, but the
tests could run another git from one image to the next.

conda-forge publishes git for osx-arm64 as a `.conda` file with a sha256 in its index. Its
programs find their libraries through an `@rpath` relative to themselves (`@loader_path/../lib`
for `bin/git`, `@loader_path/../../lib` for `libexec/git-core/git`), so they can run from the
unpacked tree unmodified, as signed when they were built. The `git` binary
loads four libraries beyond macOS's own: libiconv, libintl, pcre2 and zlib, each a package of
its own, whose libraries load only macOS's and each other (libintl loads libiconv).

## Decision

1. **The macOS jobs' git is pinned.** `MODULE.bazel`'s `test_tools_macos` holds git and the
   four libraries it loads, conda-forge osx-arm64 packages, each by its path and sha256. A
   repository rule beside `deb_tree`, `conda_tree` (`bazel/debs.bzl`), unpacks them without
   rewriting their prefix or running any script.
2. **The wrappers take `--tools` on both systems.** `bazel/hermetic.sh` requires it on macOS as
   on Linux, links git's programs into the test's `PATH`, and points `GIT_EXEC_PATH` and
   `GIT_TEMPLATE_DIR` into the tree. `git` leaves macOS's `HERMETIC_BASE`. A missing tree or a
   missing library fails the test; nothing falls back to the image's git.
3. **The rest of point 5 stands.** The base programs and `sh` stay the image's, as glibc and the
   coreutils stay the machine's on Linux, and clang stays the image's (#617).

So ADR-20261206-1406's Summary now ends: on the macOS jobs' host, the Rust tools and git are
pinned as on Linux, and the base is the image's. Its point 5's heading reads: macOS: the Rust
tools and git pinned, the base the image's. Its point 5's "git, `sh` and the rest of the
base come from the runner image, as base programs. For git that is a known gap, #606." reads:
git comes from the pinned conda-forge packages of `test_tools_macos`; `sh` and the rest of the
base come from the runner image, as base programs. Its "plus `sha256sum` on Linux and `shasum`
and git on macOS" reads: plus `sha256sum` on Linux and `shasum` on macOS. Its Enforcement's
"and on Linux without `--tools`" reads: and without `--tools`. Its Consequences' "the git,
clang and base programs" reads: the clang and base programs, and "(#606 for git and the base,
#617 for clang)" reads: (#617 for clang). ADR-20261207-0215's known gap on macOS reads: on
macOS, the base programs (ADR-20261206-1406, point 5) and clang (#617; ADR-20261206-1406,
point 4) are the image's. ADR-20261208-1041's point 2 reads "and its base and clang".

## Enforcement

- Point 1: Bazel checks each package's sha256 when it fetches it; `conda_tree` fails on a
  package that holds no single `pkg-*.tar.zst`.
- Point 2: `bazel/xtask.bzl` passes `--tools` for both hosts, and `bazel/hermetic.sh` fails
  without it. The macOS Bazel gate (`post-merge.yml`) runs every xtask test that runs git with
  the pinned tree: a git that cannot load a library fails those tests. `xtask/tests/
  bazel_hermetic.rs` runs the wrappers on Linux only, as before.
- Point 3: no new check.

## Consequences

- A new macOS image no longer changes the git that the tests run.
- Each system's git is pinned, but not to one version: Linux runs Ubuntu's 2.43.0, macOS
  conda-forge's 2.56.1. Each is bumped on its own, so a test that differs between the gates
  may differ by git's version.
- Bumping git on macOS is a change to `MODULE.bazel`'s pins (`bazel/README.md`, Pinned tools);
  a library that a new git loads needs a package of its own, or the macOS gate fails.
- The tree costs a download of about 16 MB on a macOS job with an empty repository cache.
- git's http, ftp and imap helpers, which load libcurl, libexpat or openssl, are left out, as on
  Linux: git over those fails on both systems.

## Alternatives considered

- **Homebrew's bottle of git.** Rejected: a bottle's load commands hold a placeholder prefix that
  Homebrew rewrites and re-signs when it pours, so the unpacked binary would not run without
  the image's `install_name_tool` and `codesign`.
- **Building git from source in a repository rule.** Rejected: it compiles with the image's
  clang (#617), and costs minutes on every fetch.
- **Leaving the gap.** Rejected: #606 asked for the fix, and it is small.

## Evidence

The claims below come from the packages' contents, downloaded and read on Linux: nothing of
them had run on macOS when this was written. The macOS Bazel gate is their first run.

- conda-forge's index (`https://api.anaconda.org/package/conda-forge/git/files`) for
  `osx-arm64/git-2.56.1-pl5440h9d5d2b8_1.conda`: depends on libcurl, libexpat, libiconv,
  libintl, libzlib, openssl, pcre2 and perl; `bin/git`'s load commands name only
  `@rpath/libiconv.2.dylib`, `@rpath/libintl.8.dylib`, `@rpath/libpcre2-8.0.dylib` and
  `@rpath/libz.1.dylib` beyond macOS's own, and carry a code signature. Each has two rpaths:
  first the build's own prefix, left unrewritten
  (`/Users/runner/miniforge3/conda-bld/git_1795001857516/_h_env_placehold.../lib`), which dyld
  tries first and which no runner has, then `@loader_path/../lib/` (`libexec/git-core/git`:
  `@loader_path/../../lib/`), which finds the tree's `lib/`. Of
  `libexec/git-core`, only `git-http-fetch`, `git-http-push`, `git-imap-send` and
  `git-remote-http` (with its links `-https`, `-ftp` and `-ftps`) load libcurl, libexpat or
  openssl.
- The four libraries' own load commands name only macOS's libraries and each other
  (libintl loads libiconv).

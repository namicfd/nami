# ADR-20261205-1758: Bazel builds build scripts

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (Enforcement, point 1: the layouts on which `cargo_package`
  fails); ADR-20261202-1021 (point 8 and its Enforcement: who reviews a build script)
- Summary: `cargo_package` builds a package's `build.rs` with rules_rust's
  `cargo_build_script`, lints it like any target, and gives the script `NAMI_CARGO_LOCK` and
  `NAMI_BUILD_SYSTEM=bazel`. Under `--stamp`, the package's library gets the commit and dirty
  flag in `NAMI_BUILD_COMMIT` and `NAMI_BUILD_DIRTY`; without it, the literal `unstamped`.
  Every crate may have a build script, and every `build.rs` is code-owned.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context, the build fields are the
  output's metadata, since outputs have no header (ADR-20261217-0001); the alternative of an edit in
  place, which ADR-20261222-1352 has since allowed
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `bazel/` and `.bazelrc` have no
  code owner (ADR-20261222-1353)

## Context

ADR-20261204-1031 has `cargo_package` fail on a `build.rs`, because the macro did not model
one. M0's output metadata (ADR-0041) needs the rustc version, a hash of `Cargo.lock`, the commit
and whether the tree differs from it, and the task m0-output reads them in
`crates/solver/build.rs`. Under cargo a build script can run git in the checkout and find the
lockfile at the workspace root. Under Bazel it runs in a sandbox that holds only the files it
declares and none of the checkout's git state.

The design was proposed by the m0-output agent and approved by the maintainer through their
supervisor session on 2026-12-05. The maintainer also decided, the same day, that build
scripts are allowed in every crate and that each needs the code owner, and that the dirty
flag is exact: the whole tree, untracked files included.

## Decision

1. **`cargo_package` builds `build.rs`** when a package has one, as cargo finds it, with
   rules_rust's `cargo_build_script`. Its output reaches the library, the binary and the
   integration tests, as cargo's does. A package's `BUILD.bazel` is unchanged: the macro finds
   the file, and takes no new argument.
2. **The script sees** `NAMI_CARGO_LOCK`, the lockfile's absolute path, and
   `NAMI_BUILD_SYSTEM=bazel`, beside what rules_rust sets, such as `RUSTC`.
3. **The commit and dirty flag come from Bazel's workspace status.** `.bazelrc` runs
   `bazel/workspace_status.sh` on every build: it prints `STABLE_NAMI_COMMIT` (`git rev-parse
   HEAD`) and `STABLE_NAMI_DIRTY`. Dirty is exact, and a build script under cargo uses the
   same definition: `true` when a tracked file differs from the commit or an untracked file
   exists that git does not ignore, that is when `git status --porcelain
   --untracked-files=normal` prints anything, whatever the user's `status.showUntrackedFiles`.
   Bazel runs the script on every build; under cargo, the value is only as fresh as the
   build script's `rerun-if-changed` lines make it. Git runs with `--no-optional-locks`, so it
   never rewrites the index. A git error fails the script, and with it the build, as does a
   workspace root that `git rev-parse --show-toplevel` does not name as its top level: git
   searches upward past a root with no `.git`, or with a `.git` directory that is not a
   repository, so a tree exported into another checkout would otherwise report that
   checkout's commit.
4. **Stamping is Bazel's `--stamp`.** The library of a package with a build script, and its
   unit test, which compiles the same sources, get `NAMI_BUILD_COMMIT` and `NAMI_BUILD_DIRTY`:
   the workspace status under `--stamp`, the literal `unstamped` otherwise. Every gate and test
   runs without `--stamp`, so their results stay cached when the commit changes.
5. **The build script is checked like any target:** clippy, rustfmt and dylint run on it, as
   `--all-targets` does under cargo.
6. **Every crate may have a build script, and every `build.rs` is code-owned:** a new or
   changed build script waits for the code owner, like a manifest. A build script runs
   arbitrary code at build time, on every machine that builds the workspace.

ADR-20261204-1031, Enforcement, point 1: read "`cargo_package` fails on `src/bin/`,
`benches/`, `examples/`, `build.rs` and `tests/<dir>/main.rs`" as "`cargo_package` fails on
`src/bin/`, `benches/`, `examples/` and `tests/<dir>/main.rs`, and builds `build.rs`
(ADR-20261205-1758)". Its Decision, point 1, holds: a layout the macro does not model still
fails the build.

ADR-20261202-1021, point 8, says that no CODEOWNERS line covers a build script under
`crates/` outside `crates/reference/`, so ordinary review is its only guard, and its
Enforcement says the same. Read both as: every `build.rs` is code-owned (point 6), so the
code owner's review guards it; a build script's routes round that ADR's check stay unchecked.
A script under another name, set by `[package] build = "<file>.rs"`, is code-owned only
through the `Cargo.toml` edit that names it; later edits to its file stay with ordinary
review. No manifest sets `build` today.

## Enforcement

- Points 1, 2, 4 and 5: `bazel/cargo_package.bzl`, which has no code owner: the reviewer app
  reviews a change to it (ADR-20261222-1353). rules_rust tags the script's binary `manual`, so the
  macro adds the alias `<name>_build_script_binary`, which puts it in `//...`, where the aspects of
  `--config=check` and `--config=dylint` reach it.
- Point 3: `.bazelrc` and `bazel/workspace_status.sh`, which the reviewer app reviews too.
- Point 6: `**/build.rs @cxkoda` in `.github/CODEOWNERS`, which `cargo xtask protected` reads.
  The rule paths' lines come last and the last match wins, so a file named `build.rs` under a
  rule path, such as `lints/src/build.rs`, stays a rule path: the ratchet already calls a change
  to it an edit that only a code owner's approval settles (AGENTS.md, Protected paths).
- tidy's `build-file-form` is unchanged: a package's `BUILD.bazel` is still one `cargo_package`
  call with the same arguments, so it gains no way to switch a test off.

## Consequences

- A package may have a `build.rs` under both builds. Under cargo, the script must set
  `NAMI_BUILD_COMMIT` and `NAMI_BUILD_DIRTY` itself; under Bazel (`NAMI_BUILD_SYSTEM=bazel`)
  it must not, since the macro sets them for the library.
- Under Bazel, the library and its unit test carry `NAMI_BUILD_COMMIT` and
  `NAMI_BUILD_DIRTY`. So does the doc test, by a reading of rules_rust 0.75's source not yet
  run: `rust_doc_test` copies the library's `rustc_env_files`, but its rustdoc action is
  given no status files, so under `--stamp` it would see the literal `{STABLE_NAMI_COMMIT}`
  and `{STABLE_NAMI_DIRTY}`, and `unstamped` otherwise; no gate runs with `--stamp`. The
  package's binary, its unit test and the integration tests carry neither: `env!` on them
  fails to compile there, and `option_env!` gives `None`. Code that records the commit reads
  it in the library, and a binary gets it by calling that code. Giving the values to other
  targets is outside this ADR and needs a request of its own.
- A build without `--stamp` gives the library `unstamped` in place of the commit: a build
  meant to record its commit must use `--stamp`.
- Every Bazel build runs `git rev-parse` and `git status`, a few milliseconds, and fails
  outside a git checkout, in a tree that is not the top level of its own checkout or
  worktree, or on a git error.
- Known gap: the macro gives the script no workspace build-dependencies. One that a script
  needs fails its compile, as a missing `workspace_deps` entry does.

## Alternatives considered

- **Let the script run git under Bazel.** The sandbox holds none of the checkout's git state:
  in a worktree whose output base lies inside the main checkout, git there finds the main
  checkout's repository and reports its commit, not the build's. And a result that depends on
  the commit would rebuild the library on every commit, cold for every gate.
- **Leave `{STABLE_NAMI_COMMIT}` unreplaced when not stamping.** rules_rust does that by
  default; `unstamped` says what happened instead of looking like a broken substitution, at the
  cost of a `select` and two small env files.
- **A `build_script` argument to `cargo_package`.** It would widen `build-file-form`'s
  allow-list, a rule change, for nothing the macro cannot find itself.
- **Edit ADR-20261204-1031 in place.** ADR-20261129-1613 forbade it until ADR-20261222-1352.

## Evidence

A scratch `crates/solver/build.rs`, never pushed, read `NAMI_CARGO_LOCK` and ran `$RUSTC
--version`, and a scratch unit test printed what reached the library, on a clean tree:

- `bazel/check.sh` passed, with the build script built, run and linted.
- Without `--stamp`: `["unstamped", "unstamped", "rustc 1.100.0 (0ef1bc386 2026-11-09)",
  "159873", ".../execroot/_main/./Cargo.lock", "bazel"]`. 159873 is the size of `Cargo.lock`
  in bytes. A run two commits later printed the same sandbox path, which the build script's
  run records: neither the script's run nor the test's compile was redone for the new commit.
- With `--stamp`: `["c850a929a031d8f1b99c894d9b47fe02dd116f08", "false", ...]`, the scratch
  commit, clean; `"true"` with an untracked file at the root of the checkout.
- `cargo xtask protected` on the scratch commit listed `crates/solver/build.rs`.
- `bazel/workspace_status.sh` in a scratch repository: `false` when clean and when only an
  ignored file was added; `true` with a changed `README` and with an untracked `crates/new.rs`;
  exit 128, with git's `fatal: .git/index: index file smaller than expected`, on a corrupt
  index; `true` with `status.showUntrackedFiles no` and an untracked file. Exit 128, with
  git's `not a git repository`, outside any repository. Exit 1, with `is not the top level
  of a git checkout or worktree; git found <the outer tree>`, in a directory under this
  worktree's `target/` with no `.git` and with an empty `.git` directory, where git found
  this worktree, and in a subdirectory of a scratch repository, where it found that
  repository. In the worktree itself, whose `.git` is a file, it
  printed the worktree's commit.
- With an `unwrap()` planted in the script, `bazel build --config=clippy` failed on
  `//crates/solver:solver_build_script_` with `used unwrap() on a Result value`.

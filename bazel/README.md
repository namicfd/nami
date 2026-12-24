# Bazel

nami builds and checks with Bazel (rules_rust), the source of truth for building, testing and
linting (ADR-20261217-0159). `Cargo.toml` and `Cargo.lock` are the declaration that Bazel reads:
they say what is built and from which crates, and the Bazel files derive their targets and
dependencies from them. Bazel adds what cargo cannot: it caches every build step and test
result by its declared inputs, so it reruns only what an edit can change.

## Setup

- **bazelisk** on `PATH`, or `tools-local/bazelisk` (gitignored): v1.31.0,
  `bazelisk-linux-amd64`, sha256
  `37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1`. `bazel/bazel.sh` and the
  stop hook check that sha256 before use and refuse any other file. For the macOS jobs,
  `bazel/bazel.sh` also pins `bazelisk-darwin-arm64`, sha256
  `c3e737c6728970d967a9b0a06d1314fe1b829224f13ffc2360b9b97dae8db0d8`; no other platform is
  pinned. It runs the Bazel of `.bazelversion` and checks it against the sha256 in
  `.bazeliskrc`, or on macOS the one `bazel/bazel.sh` exports.
- **`bazel/bazel.sh`** runs bazelisk with the machine-local settings it writes to the
  gitignored `.bazelrc.local`: every cache on one disk, never where tidy or the ratchet walks:
  in `${XDG_CACHE_HOME:-~/.cache}/nami-bazel`, shared by every checkout and worktree
  (`NAMI_BAZEL_CACHE`, an absolute path outside the
  checkouts, moves them; in the agents' sandbox, `NAMI_AGENT_SANDBOX=1`, a cache in RAM
  is refused); at most `NAMI_BAZEL_JOBS` cores (8 when unset or empty; Bazel's forms such as
  `HOST_CPUS*.5` work too), a server that exits after 15 minutes idle
  (`--max_idle_secs=900`). It sets no linker: the build links with the pinned C toolchain
  (`@c_toolchain`), whatever the machine's cargo uses. A cache path or a `NAMI_BAZEL_JOBS`
  that holds ASCII whitespace or control characters, or one of `#`, `'`, `"` and `\`, is
  refused: it would split, end or change a word of its line in `.bazelrc.local`. Plain `bazel` works too, with your own `~/.bazelrc`.
- **`bazel/sweep.sh [--delete] <cache>...`** lists, and with `--delete` removes, the output
  bases under `<cache>/out` whose checkout no longer exists; `--delete` runs outside the sandbox.
- Nothing else: Bazel downloads the Rust toolchains, every crate and the tools, each pinned by
  sha256, or a git dependency by its locked commit.

## Commands

The configs are in `.bazelrc`.

| What | Command |
|---|---|
| The stop gate: formatting, clippy, rustdoc, tidy, cargo deny, every test and doctest, the determinism hash, the bare-metal build, dylint | `bazel/check.sh` |
| The whole gate, CI's: the stop gate, and the tests of `crates/` and `apps/` in both release profiles | `bazel/check-full.sh` |
| Formatting | `bazel test //:fmt_check`; `cargo xtask fmt` formats |
| Clippy | `bazel build //... --config=clippy`, and for `lints/` `bazel build --config=dylint -- //lints:clippy` |
| Rustdoc | `bazel build //...`, which builds the `_rustdoc` targets |
| Tidy | `bazel test //:tidy_sources //:tidy_documents //:tidy_references` |
| Tests | `bazel test //...` |
| Tests, release-checked | `bazel test //crates/... //apps/... --config=release-checked` |
| Tests, release | `bazel test //crates/... //apps/... --config=release` |
| dylint | `bazel build --config=dylint -- //crates/... //apps/... -//apps/taskui/... -//apps/viewer/...` |
| cargo deny | `bazel test //:deny_workspace //:deny_apps` |
| The bare-metal build | `bazel build //bazel:bare_metal` |
| The determinism hash | `bazel test //:determinism`; `bazel run //:determinism_write` writes the file |
| The ratchet | `bazel run //:ratchet -- ...` |
| test-integrity | `bazel run //:test_integrity -- ...` |

CI adds `--config=ci`, which refuses a `MODULE.bazel.lock` that is not current.

## Layout

| File | What it holds |
|---|---|
| `MODULE.bazel` | Bazel modules, toolchains, crates (from `Cargo.lock`), and the pinned tools |
| `MODULE.bazel.lock` | What the module extensions resolved, each crate with its sha256 |
| `.bazelrc` | Shared settings and the configs; `.bazelrc.local` is the machine's |
| `.bazelversion`, `.bazeliskrc` | Bazel's version and sha256 |
| `.bazelignore` | `.bazel/`, where the convenience links go (`.bazel/bin`, `.bazel/testlogs`); the worktrees, which are other checkouts; cargo's `target/` and `tools-local/` |
| `BUILD.bazel` | The checkout's file groups, tidy, deny, the ratchet and test-integrity |
| `<package>/BUILD.bazel` | One `cargo_package` per workspace package |
| `bazel/cargo_package.bzl` | The macro that makes a package's targets as cargo finds them |
| `bazel/hermetic.sh` | The hermetic environment every test wrapper sources: the base, the pinned tools, the scratch directory and the copy (ADR-20261206-1406) |
| `bazel/crate_test.sh` | The wrapper of a crate's unit, integration and doc tests |
| `bazel/debs.bzl` | `deb_tree`: pinned Ubuntu packages, fetched and extracted into one tree; `conda_tree`: the same from pinned conda packages, for macOS's git; `deb_c_toolchain`: the C toolchain of such packages, whose `toolchain` target `bazel/BUILD.bazel` defines and `MODULE.bazel` registers |
| `bazel/c_tool.sh` | Each tool of that C toolchain, as `bin/<tool>`: the pinned gcc and binutils over the packages' own libraries and sysroot |
| `bazel/rust_tools.bzl` | `rustup_toolchains`: rules_rust's toolchains laid out for a rustup home |
| `bazel/xtask.bzl`, `bazel/xtask_test.sh` | xtask's tests, each run over its declared files with the pinned tools |
| `bazel/checks.bzl`, `bazel/checkout_test.sh` | Tidy's three parts, `xtask fmt --check`, cargo deny and the determinism hash as tests |
| `bazel/deny/` | The inputs of cargo deny (`crate_sources.bzl`) and its test script |
| `bazel/dylint/` | The dylint aspect, driver and the driver's checked-in build output |
| `bazel/ratchet.sh` | `bazel run //:ratchet` |
| `bazel/test_integrity.sh` | `bazel run //:test_integrity` |
| `bazel/workspace_status.sh`, `bazel/build_info_stamped.env`, `bazel/build_info_unstamped.env` | The commit and dirty flag, and the two sets of values a build script's library gets with and without `--stamp` |
| `bazel/bazel.sh`, `bazel/check.sh`, `bazel/check-full.sh`, `bazel/sweep.sh` | Wrapper, the stop hook's gate, full gate, stale output bases |
| `bazel/determinism_write.sh` | `bazel run //:determinism_write` |

`MODULE.bazel`, `MODULE.bazel.lock` and `bazel/dylint/Cargo.lock` are protected
(`.github/CODEOWNERS`): they pin the modules and crates. The other files above have no code
owner (ADR-20261222-1353), though most of them decide what runs: a change that skips or narrows a
check is a rule change, with its policy ADR. Tidy's `build-file-form` holds a package's own
`BUILD.bazel` to the `load` and one `cargo_package` call with `name`, `workspace_deps`,
`workspace_dev_deps`, `data` or `test_data`, so that it cannot switch a test off.

## Targets

`cargo_package` (in `bazel/cargo_package.bzl`) makes a package's targets from its layout, the
way cargo discovers them, and takes the dependencies and the edition from `Cargo.toml` through
crate_universe:

| Cargo target | Bazel target |
|---|---|
| `src/lib.rs` | `:<name>`, or `:<name>_lib` when there is also a binary |
| `src/main.rs` | `:<name>` |
| the library's unit tests | `:<name>_unit_test` (compiled as `:<name>_unit_test_bin`) |
| the binary's unit tests | `:<name>_bin_unit_test` (`:<name>_bin_unit_test_bin`) |
| doctests | `:<name>_doc_test` (`:<name>_doc_test_bin`) |
| the library's documentation, private items included, warnings denied | `:<name>_rustdoc` |
| the binary's | `:<name>_bin_rustdoc` |
| `tests/<test>.rs` | `:<test>_test` (`:<test>_test_bin`) |
| `build.rs` | `:<name>_build_script` (rules_rust's `cargo_build_script`), and `:<name>_build_script_binary`, which puts the script's binary in `//...` so that clippy, rustfmt and dylint check it |

Each test is an `sh_test` that runs its compiled test through `bazel/crate_test.sh`, which gives
it an empty `PATH`, or the base's for a doc test, whose runner needs `env` and `ln`
(ADR-20261206-1406), and as `TMPDIR` a symbolic link, `tmp`, to a fresh, empty directory,
`real-tmp`, both below `TEST_TMPDIR`, in place of the client's, which Bazel sets outside the
test's key (ADR-20261217-0423). So a test that compares a path below `TMPDIR` with the same path
resolved fails before the merge, not only on macOS. A doc test's runner gives its examples
`TEST_TMPDIR` as their `TMPDIR` (it is described under taskui's doc test below), so the wrapper
sets a doc test's `TEST_TMPDIR` to the same link. The
compiled tests carry the tag `run_by_wrapper`, which `.bazelrc`'s
`--test_tag_filters` leaves out, so `bazel test` never runs one on its own; doc tests' are
`manual`. The compiled tests are not `manual`: `//...` still builds them, so that the clippy and
rustfmt aspects check the test code, and the dylint aspect that of the packages it is run on
(dylint, below).

taskui's and viewer's tests render with wgpu, which on Linux needs a Vulkan driver and fonts;
both apps' tests get Mesa's software driver, lavapipe, the
Vulkan loader, libglvnd's libEGL, libxkbcommon and the DejaVu fonts from the Ubuntu packages of
`@taskui_tools`, and an environment that points at them and away from the host's
(`TASKUI_TEST_ENV` in `bazel/cargo_package.bzl`): `LD_LIBRARY_PATH` is the tree's library
directory, `VK_DRIVER_FILES` an `lvp_icd.json` and `FONTCONFIG_FILE` a `fonts.conf` that
`deb_tree` writes into the tree, each naming its files by a path relative to itself, so that
lavapipe and the fonts come from the tree or not at all, and the loader's and libglvnd's search
paths are `/nonexistent`. `crate_test.sh` refuses to start a GUI app's test whose
`FONTCONFIG_FILE` or `VK_DRIVER_FILES` is unset or names no readable file (`--needs`): without
its `fonts.conf`, fontdb would read the host's fonts. With `VK_DRIVER_FILES` unset, the loader
would read `VK_ICD_FILENAMES`, which names the same manifest, and with both unset, any host
driver whose manifest lies in `/etc/vulkan/icd.d`; with the manifest missing, it finds no driver
at all. Under strace, a taskui test process opens nothing from the host but glibc (`libc.so.6`,
`libm.so.6`, `/etc/ld.so.cache`) and the kernel's files, besides the limits below. This does not
cover the programs that a test starts: the one that refreshes from a bare repository runs the
base's `/bin/sh` and the pinned git. On macOS the
GUI apps' tests get none of it: the tests that render are compiled only off macOS, where they
would render with Metal. On both systems, taskui's tests also get the pinned git of xtask's
tests, by the path in `NAMI_TEST_GIT` and not on their `PATH`, for the test that refreshes from
a bare repository. The apps' doc tests get none of it. A doc test's runner, which
rules_rust 0.75.0's `rust/private/rustdoc/rustdoc_test_writer.rs` writes, starts rustdoc's
process wrapper with `env -`, which clears the environment. It passes through only Bazel's
`TEST_*` and `RUNFILES_*` variables, `TEST_TMPDIR` as `crate_test.sh` set it, and it adds
fixed values of its own and, when `TEST_TMPDIR` is set, `TMPDIR`, `TMP` and `TEMP` set to it.
So none of the pinned environment would reach a
doc example. Neither app has a doc example, and `taskui_has_no_doc_example` and
`viewer_has_no_doc_example` (`xtask/tests/bazel_hermetic.rs`) keep it so: each fails on what
rustdoc could run as one (a fenced or indented code block in a line doc comment, a block doc
comment, or an attribute that sets `doc`, also inside `cfg_attr` and split over lines), which
would render with the host's driver and fonts. This is a known limit (ADR-20261207-0215,
Consequences):
`rust_doc_test` takes no `env`, and its runner cannot be replaced without patching rules_rust.
One route is untried: compiling the pinned paths into an app's library (`rustc_env` with
`compile_data`), for the app to set in its own environment at run time.

A build script's output reaches the library, the binary and the integration tests, as cargo's
does. It runs in Bazel's sandbox, which holds only its declared inputs and none of the
checkout's git state, and gets the lockfile's absolute path in `NAMI_CARGO_LOCK` and
`NAMI_BUILD_SYSTEM=bazel`. It must not run git itself: in a worktree whose output base lies
inside the main checkout, git would find that checkout's repository and report its commit. The library of a package with a build script
(and its unit test, which compiles the same sources) gets `NAMI_BUILD_COMMIT` and
`NAMI_BUILD_DIRTY` for a checkpoint's index (ADR-0041): under `--stamp`, the commit and `true` or
`false` from `bazel/workspace_status.sh`, which `.bazelrc` runs on every build; otherwise the
literal `unstamped`, so that builds and tests without `--stamp` stay cached when the commit
changes. Dirty is defined as under cargo: a tracked file differs from the commit, or an
untracked file exists that git does not ignore (`git status --porcelain
--untracked-files=normal` prints anything, whatever the user's `status.showUntrackedFiles`).
The script fails, and the build with it, on a git error, outside a git checkout, or when git
does not name the workspace root as its top level, such as in a tree exported into another
checkout, with or without an empty `.git`. Every
`build.rs` is code-owned (`.github/CODEOWNERS`, ADR-20261205-1758).

So `//xtask` is xtask's binary and `//crates/kernels` the kernels library. (`cargo xtask`
stays the way to run xtask: under `bazel run` it starts in the runfiles, outside the checkout it
looks for; `bazel run //:ratchet` changes back to it.)

The build fails, rather than silently building less than cargo, when:

- a package has a layout the macro does not model (`src/bin/`, `benches/`, `examples/`,
  `tests/<dir>/main.rs`);
- a `Cargo.toml`, such as a new workspace member's, lies in no Bazel package (the root
  `BUILD.bazel` globs for them, `check_workspace_members`) or below another package's own
  (`all_files`, which every package calls), so every member has a `BUILD.bazel` of its own;
- xtask's `BUILD.bazel` does not run every file of `xtask/tests/`.

The macro does not read Cargo's target tables (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]`,
`[[example]]`) or the `[package]` keys `build` and `auto*`, so tidy's rule `cargo-target-table`
refuses them in every manifest below the
root except the lints' (whose `[lib]` sets `crate-type`, and which `.github/CODEOWNERS` protects
instead) and those below `bazel/`; a package that needs one needs the macro extended. A path
dependency on another workspace package is the one thing listed by hand: `workspace_deps`, and
`workspace_dev_deps` for a dev-dependency, which only the tests get. One that is missing fails
the compile of the first target that uses it.

## How to

**Add a crate.** Add it to `Cargo.toml` as for cargo, then a `BUILD.bazel` beside its
`Cargo.toml`. `Cargo.lock`, which lists every package, and `MODULE.bazel` are protected, so a new
crate waits for the code owner; its BUILD file is not, and the root finds it without a list:

```starlark
load("//bazel:cargo_package.bzl", "cargo_package")

cargo_package(name = "<package name>")
```

and nothing else (tidy's `build-file-form`), and its manifest to `WORKSPACE_MANIFESTS` in
`MODULE.bazel`. The next build updates
`MODULE.bazel.lock`; commit it.

**Add a dependency.** Add it to `Cargo.toml` and run `cargo update -p <crate>` as usual: crate_universe
reads `Cargo.lock`, and `cargo_package` reads the dependency from `Cargo.toml`. A path dependency
on a workspace package also goes in `workspace_deps`, or in `workspace_dev_deps` for a
dev-dependency.

**Add a test.** A `#[test]` or a file in `tests/` needs nothing: `cargo_package` finds it. An
xtask integration test needs an entry in `INTEGRATION` in `xtask/BUILD.bazel`, with its data.

**Declare a test's inputs.** A test that reads files of the checkout gets them as `data`, and
sees only those: `xtask_test.sh` and `checkout_test.sh` copy the declared files into a scratch
tree and run there. A file that is not declared is missing, so the test fails instead of
passing on a stale cache. To find what a test reads, run it under strace in a full copy of the
checkout:

```sh
strace -f -e trace=openat,newfstatat,statx -o trace.txt <test binary> --exact <test>
```

and declare what it opened: a file, or a file group of the root `BUILD.bazel` (`tooling`,
`documents`, `walked`, `ruled_documents`, `checkout`, `workflows`, `toolchains`). The smaller
the set, the fewer edits rerun the test. An xtask unit test that reads the crates' code goes
in `UNIT_TREE` in `xtask/BUILD.bazel`, and any other that reads a document in `UNIT_DOCUMENTS`.
`--test_arg=<name>` cannot pick out a test of these two lists: `unit_test` skips it, and
the target that lists it fails on the repeated name. Run that whole target.

## Tidy

Tidy runs as three tests, one per part (`cargo xtask tidy --part <part>`), each over the files
that part reads:

| Test | Part | Reads | Reruns on |
|---|---|---|---|
| `//:tidy_sources` | every walked file's rules, the `#[expect]` budget, assertion density | everything but `docs/` and `.claude/` | a source edit |
| `//:tidy_documents` | the documents: titles, ADRs, plans and generated documents | the Markdown below `docs/`, all of `docs/design`, `docs/decisions` and `docs/exec-plans`, the manifests, `lints/src` | an edit to those |
| `//:tidy_references` | `adr-reference` and `cross-ref`: what a file cites exists; the file-tree rules | the whole checkout | any edit |

Their violations together are plain `cargo xtask tidy`'s; a unit test of tidy checks that.
Bazel's convenience links are in `.bazel/` (`--symlink_prefix`), which tidy and the ratchet
skip at the root like `target/`.

## cargo deny

`//:deny_workspace` checks the workspace against `deny.toml` with all features;
`//:deny_apps` checks each app, taskui, viewer and viewer-core, against `apps/deny.toml`.
Both run the cargo-deny release binary offline: bans, licenses and sources, which need no advisory database.
The advisories check is dropped (ADR-20261204-1031, point 5); GitHub's Dependabot alerts on
`Cargo.lock` report vulnerabilities instead, and gate nothing.

Their graph comes from `@crate_sources` (`bazel/deny/crate_sources.bzl`): it downloads every
crates.io package of `Cargo.lock` by the lockfile's checksum, fetches each git dependency at its
locked commit (depth 1, with the host's `git`), and runs `cargo metadata` over a copy of the
manifests. A source edit reruns neither test; a manifest or lockfile edit refetches (about two
minutes cold, less with the crates in the repository cache) and reruns both.

The test has no crates.io index and no cargo, so cargo deny logs two errors about them;
`deny_test.sh` expects exactly those and fails on any other.

## Same results as cargo

Each config builds the numerical crates with cargo's flags for the matching profile (the table
in the Evidence of ADR-20261204-1031 predates the opt-level 1 of ADR-0004):
`target-cpu=x86-64-v3` on every target crate on x86_64 Linux, as `.cargo/config.toml` sets it
there only (`build:linux` in `.bazelrc`, which applies on any Linux host; x86_64 is the only
Linux the Bazel build supports), dependencies at opt-level 2 and the crates of `crates/` at
opt-level 1 (ADR-0004), both with debug assertions, in the default build as cargo's `dev` has
them, and opt-level 3 with overflow checks (and debug assertions in release-checked) in the
release configs. crate_universe unifies features across the workspace, as `cargo build
--workspace` does; for the numerical crates that adds only libm's `default`, which changes no
code.

`crates/kernels/tests/determinism.rs` pins the bits of the kernels' results on fixed inputs. The
gate runs it in the dev, release-checked and release profiles. To see whether cargo's build gives
the same bits, run `cargo test --locked -p kernels --test determinism`; if only one build fails, a
flag or feature differs, so compare `cargo build -vv` with `bazel aquery
'mnemonic("Rustc", ...)'`.

## The determinism hash

`//:determinism` (`determinism_hash` in `bazel/checks.bzl`) runs `xtask determinism` over the
examples that `cargo_package` builds: the canonical problem set twice, compared with
`crates/solver/determinism.txt` (ADR-0005). It lies in `//...`, so both gates run it, in the dev
profile, and the macOS gate runs it again with `--config=release`. When a change moves the bits on
purpose, `bazel run //:determinism_write` runs the same program and writes the file.

## The ratchet

`bazel run //:ratchet -- <ratchet arguments>` runs `cargo xtask ratchet` with this checkout's
xtask from Bazel's cache, and builds the head's xtask with Bazel in the head tree (unless
`--head-xtask` is given), writing nothing to it. The ratchet itself is unchanged: its planting,
tidy and dylint runs are its own, with cargo where it uses cargo. A head
without Bazel files gets the ratchet's own cargo build. A head whose Bazel build fails fails the
run, with no fallback to cargo (ADR-20261204-1959): to judge it with cargo, run
`cargo xtask ratchet` with the same arguments.

On a probe head (one rule-path file changed), `cargo xtask ratchet --no-review` and
`bazel run //:ratchet` printed the same summary in about the same time: 56 s and 37 s with
cargo, 49 s and 40 s with Bazel (load about 29). Caching the ratchet would mean splitting the
observer into Bazel actions, a change to the ratchet itself; a cached test of the whole ratchet
was sketched and dropped (below), and its redesign is a separate piece of work.

**Where a run's time goes.** `xtask/src/ratchet.rs` and `ratchet/corpus.rs` instrumented, run
locally on 62fd48f (a rule-path edit of `xtask/src/tidy/manifest.rs`) and on a one-line edit of
`lints/src/recursion.rs`, 8 jobs, load 11 to 30. The rule-path run took 662 s, 640 s of it
mutation testing, which the ratchet no longer runs (ADR-20261204-2002, ADR-20261205-1116), so the
table leaves that out. The per-planting rows are summed over the
corpus's parallel workers, so they exceed the wall time:

| Part | Rule-path edit | Lint edit |
|---|---|---|
| the head's xtask build | 5.5 s cold, 0.2 s warm | 5.5 s |
| tidy corpus, wall | 20.9 s | 20.6 s |
| of which tree copies, one per planting | 324 × 13 ms = 4.1 s | the same |
| of which `tidy --file` | 324 × 1 ms = 0.4 s | the same |
| of which `tidy --root` (firing fixtures) | 231 × 673 ms = 155 s | 231 × 664 ms = 153 s |
| lint corpus (dylint on the UI cases) | none | 43.1 s |
| judge (tidy corpus, lint corpus, proof) | 0.6 s | 25.3 s, 24.7 of it the lint corpus |
| end to end, without mutation testing | 662 s - 640 s = 22 s | 100 s |

The tidy corpus is nearly all of what is left of the rule-path run, and `tidy --root` nearly all
of the corpus; copying trees costs little. In CI (guardrails runs of 2026-12-03 and 12-04) the
merge-queue job `ratchet (head)` took 586 to 726 s, of which 479 to 532 s were
`.github/actions/setup` installing the tools and 79 to 200 s the observation; the `ratchet`
job took 87 to 132 s, 68 to 107 s of it judging. A PR run observed in 83 s and judged in 18 s.

**What the last 50 merges to `main` needed** (2026-12-02 to 12-04, by `scope.rs`'s classes):
16 touched no `xtask/` or `lints/` path, so the ratchet stops after its scope step; 25 touched
xtask's core only (the tidy corpus and end to end, no class or review gate); 9 touched
a rule path. The lint corpus ran for 5 of them (3 rule, 2 core).

**The dropped design.** The ratchet as one cached Bazel test: a skeleton of the base and head
trees (every file name, the contents only of the tooling, the root `Cargo.toml` and the
protected paths), the merge base exported from git by a repository rule keyed on content, and
the base's xtask built by Bazel. It would rerun on 44 of the 50 merges above with the skeleton
as input, and on all 50 with whole trees, because the planting seed comes from the head's
fingerprint; and it would need a cache per trust level. Nothing of it was built.

## The stop hook

The Claude Code stop hook (`xtask/src/hook.rs`) runs `bazel/check.sh`. Without the pinned
bazelisk (by sha256) on `PATH` or in `tools-local/`, the gate fails, and its message says how to
install it (Setup above); there is no other gate to fall back to (ADR-20261205-1211,
ADR-20261222-2121). It skips the merge base's tree and the last tree that passed, and blocks a
stop at most three times in a row.

Timings at a load of 12 to 15: a tree the hook has not recorded but whose checks Bazel has
cached (an undone edit, or a tree another worktree passed) 4.4 to 6.7 s; a tree that passed
last time 0.18 s, skipped.

## xtask's tests

xtask's tests find the root from the current directory, walk the tree and reject symlinks, and
they assume a process per test. `xtask_test.sh` copies the test's declared data into a
real tree and runs each test in a process of its own. It and `checkout_test.sh` copy with
`find`, `mkdir -p` and `cp -p` alone, file by file (`hermetic_copy`), the same way for every
target, so they need no `cpio`. A declared file whose link points nowhere fails the copy, naming
the file, rather than going missing from it.

The wrappers and `bazel/hermetic.sh` run on Linux and on the macOS jobs' aarch64 macOS, whose
bash is 3.2 and whose tools are BSD's. So they keep to what both have: no `mapfile`, `${x^^}`,
`sed -z`, `xargs -r` or `cp --parents`, every step that can fail a simple command (bash 3.2
applies `set -e` to nothing else), and an array that may be empty expanded as
`${a[@]+"${a[@]}"}`. BSD `xargs -I` replaces at most 255 bytes, so a test name longer than that
would not run on macOS, and `xtask_test.sh` fails it as one that left no log.

Every xtask test and checkout test (tidy, `fmt_check`) runs in the hermetic environment of
`bazel/hermetic.sh` (ADR-20261206-1406), and so is cached and rerun only when a declared input
or a pin changes:

- **A fresh scratch directory** below `/tmp`, never below the output base, which may lie below a
  home or a checkout: it holds the copy of the checkout, `CARGO_HOME`, `RUSTUP_HOME` and
  `TMPDIR`, a symbolic link to the directory `real-tmp` beside it, as macOS's `/var` is to
  `/private/var`, so that a test that compares a path with the same path resolved fails here.
  The wrapper fails if a parent directory of it holds a `.cargo/config` or `.cargo/config.toml`,
  which cargo would read, and names the file.
- **No variable of the host's environment:** the test starts from `env -i` with `PATH`, an
  empty `HOME` below `TEST_TMPDIR`, the homes above, Bazel's `TEST_*` variables, and the
  variables each pinned tool needs to find its own files.
- **A `PATH` of one directory** below `TEST_TMPDIR`, with links to the base and the pinned tools
  and nothing else:
  - the base, from the machine (`HERMETIC_BASE`): the coreutils programs that GNU and BSD both
    ship, find, xargs, grep, sed, bash and `sh` (the fake programs of xtask's tests start with
    `#!/bin/sh`, and the hook runs `sh`), and a sha256 tool for the hook: `sha256sum` on Linux,
    `shasum` on macOS.
    On Linux the machine must have glibc 2.39 or later (Ubuntu 24.04's), which the wrapper
    checks; on macOS the base is the image's BSD programs and bash 3.2;
  - git: on Linux from the Ubuntu packages of `@test_tools` (`bazel/debs.bzl`, `deb_tree`),
    with the libraries it needs beyond glibc; on macOS from the conda-forge packages of
    `@test_tools_macos` (`conda_tree`), with the libraries it needs beyond macOS's own. Its
    http, ftp and imap helpers, which load libcurl, are left out, so git over those fails;
  - rustup 1.29.3 (`@rustup`, `@rustup_macos`) and its proxies (`cargo`, `rustc`, `rustfmt`,
    `cargo-clippy` and the rest), over a rustup home whose only toolchains are the two that
    rules_rust pins for the host, 1.100.0 (the default) and nightly-2026-08-20
    (`@rustup_toolchains`, `@rustup_toolchains_macos`, `bazel/rust_tools.bzl`). rustup cannot
    install another: `RUSTUP_AUTO_INSTALL=0`, and its download addresses do not resolve;
  - cargo-nextest (`@cargo_nextest`, `@cargo_nextest_macos`), which no test runs any more;
  - for a test whose cargo links a binary (`xtask_test`'s `cc`; none does now), `cc`. On Linux it is the
    gcc of the pinned C toolchain, `@c_toolchain`'s `bin/gcc`, which the build links every
    crate with (see Pins). On macOS it is the image's
    `/usr/bin/clang`, since rules_cc's compiler there is a relative path to a wrapper script
    that the test's files do not hold: a known gap (#617; ADR-20261206-1406, point 4). The wrapper fails when the compiler
    is no executable file.

`unit_test` runs most unit tests over the tooling files, never crate code or a document;
`unit_test_tree` runs those that read the whole checkout, and `unit_test_documents` the others
that read `docs/`, `AGENTS.md` or `.claude/`. `xtask/tests/bazel_hermetic.rs`
tests the wrappers themselves, on Linux, with fake trees and links to only base programs on
`PATH`. On Linux and macOS it also holds the guard of ADR-20261207-0215,
`no_test_reads_the_host_environment`: no rule, flag or tag lets a test read the host's
environment or leave the sandbox, `.bazelrc`'s `--test_tag_filters=-run_by_wrapper` stays, and
every test runs through one of the wrappers. Its data is the whole checkout (`//:checkout`),
`docs/` and `.claude/` included, where Bazel would load a package too, so that it reads a new
Starlark file, script or workflow without an edit of `xtask/BUILD.bazel`.

## dylint

`--config=dylint` runs `lints/` through an aspect on the targets that the command names. The gate
names `//crates/...` and `//apps/...` only: the tools have a baseline without these lints
(ADR-20261223-0701). The aspect (`bazel/dylint/dylint.bzl`) is rules_rust's clippy aspect with
the dylint driver in clippy's place. The whole build switches to nightly-2026-08-20 with
rustc-dev, because the driver is that nightly's rustc. The library is an input of every check, so
a lint change reruns all of them, which `cargo xtask dylint` needs a fingerprint for (ADR-0018).
taskui and viewer are left out (`-//apps/taskui/... -//apps/viewer/...`), since gpui does not
build on the nightly;
viewer-core, which has no gpui, is linted.

`--config=dylint` also passes `-Dwarnings` to clippy, so that `//lints:clippy`, which
`bazel/check.sh` and `bazel/check-full.sh` build in their dylint step, runs clippy on the
library and on its test code (`:nami_lints_test_code`, a `manual` `rust_library` of the same
sources compiled with `--test`, which no `bazel test` runs), with the `[lints]` table of
`lints/Cargo.toml`. The test code needs `dylint_testing`, so
`MODULE.bazel` gives `dylint` its `__driver_from_crates_io` feature, with which its build script
skips its check for a `../driver` directory, and `dylint_testing` the `RUSTUP_TOOLCHAIN` it
reads at compile time.

`dylint_driver`'s build script clones rust-clippy to list the symbols clippy_utils adds for the
nightly. For a pinned nightly its output is fixed: it is checked in as
`bazel/dylint/out_dir/extra_symbols.rs` and the build script is off.

## Pins, and how to bump them

| What | Pinned in | To bump |
|---|---|---|
| Bazel | `.bazelversion`, `.bazeliskrc`, `bazel/bazel.sh` | the version, and the release's `bazel-<v>-linux-x86_64.sha256` in `.bazeliskrc` and `bazel-<v>-darwin-arm64.sha256` in `bazel/bazel.sh` |
| Bazel modules | `MODULE.bazel`, `MODULE.bazel.lock` | the `bazel_dep` version; the build updates the lock |
| Rust toolchains | `MODULE.bazel` (`versions`, `RUST_SHA256S`) | the version, and `static.rust-lang.org/dist/<archive>.sha256` for each archive rules_rust's table lacks; a wrong sha256 fails the fetch |
| Crates | `Cargo.lock`, then `MODULE.bazel.lock` | `cargo update`; the next build updates the lock |
| dylint driver | `MODULE.bazel` (`crate.spec`), `bazel/dylint/Cargo.lock`, `bazel/dylint/out_dir/extra_symbols.rs` | the versions; the lock pins the driver's transitive crates, and `bazel/bazel.sh build --nobuild //...` rewrites it to the new specs, moving only the crates they need: commit it with `MODULE.bazel.lock`, which records its SHA-256 (`bazel-lockfile-fresh` fails otherwise). To move other transitive crates, write the lock from a scratch directory: a `[workspace]` package `direct-cargo-bazel-deps` 0.0.1 whose dependencies are the specs, `cargo generate-lockfile` (or `cargo update -p <crate> --precise <version>` from the old lock), and copy its `Cargo.lock`. Then regenerate the file: build once with the annotation's `gen_build_script = "off"` removed and copy `OUT_DIR/extra_symbols.rs` |
| cargo-deny | `MODULE.bazel` (`cargo_deny`, `cargo_deny_macos`) | each release URL and its `.sha256` |
| rustup | `MODULE.bazel` (`rustup`, `rustup_macos`) | the version in each URL, and the `rustup-init.sha256` beside it |
| The tests' rustup toolchains | `MODULE.bazel` (`rustup_toolchains`, `rustup_toolchains_macos`) | follow the Rust toolchains above; a component archive that replaces rules_rust's programs (today 1.100.0's rustfmt) needs its version and its sha256 in `RUST_SHA256S` |
| cargo-nextest | `MODULE.bazel` (`cargo_nextest`, `cargo_nextest_macos`) | each release URL (macOS's is `universal-apple-darwin`); the release publishes no sha256, so download the archive twice, check that both sha256s agree, and pin that one |
| git and its libraries | `MODULE.bazel` (`UBUNTU_SNAPSHOT`, `test_tools`) | a newer snapshot, then each package's `Filename` and `SHA256` from that snapshot's `dists/noble-updates/main/binary-amd64/Packages.xz` (or `noble`'s, `noble-security`'s); a library git newly loads (`readelf -d`, `NEEDED`) gets a package of its own |
| git and its libraries on macOS | `MODULE.bazel` (`test_tools_macos`) | git's newest `osx-arm64` `.conda` file and its `sha256` from `https://api.anaconda.org/package/conda-forge/<name>/files`, then for each library a file whose version lies within the range that git's `depends` gives; a library that a program of the tree newly loads (an `@rpath/` name in the load commands, `otool -L`, of `bin/git*`, of `libexec/git-core`'s programs and of the dylibs) gets a package of its own, or the program goes into `exclude` |
| taskui's and viewer's driver, fonts and their libraries | `MODULE.bazel` (`UBUNTU_SNAPSHOT`, `taskui_tools`) | as for git; the packages are the Depends closure of `mesa-vulkan-drivers`, `libvulkan1`, `libegl1`, `libglvnd0` and `fonts-dejavu-core` but `libc6`, each at its highest version in the snapshot, `libegl-dev` alone for its link `libEGL.so`, and `libxkbcommon0`, which both apps link, without the `xkb-data` it depends on, as no test reads that; the tree's own `lvp_icd.json` (`files`) copies `api_version` from the new package's `usr/share/vulkan/icd.d/lvp_icd.json`; a driver or layer that a new `mesa-vulkan-drivers` adds is excluded by name |
| The C toolchain: gcc, binutils and the C library | `MODULE.bazel` (`UBUNTU_SNAPSHOT`, `c_toolchain`) | as for git; `packages` are the Depends closure of `gcc-13` and `binutils` but `libc6`, `sysroot_packages` that of `libc6-dev` less those, and `libxkbcommon0` and `libxkbcommon-dev`, which the link of both apps reads, without `xkb-data`, which no link or test reads, each at its highest version in the snapshot; a new gcc major version changes the `-13` in `bazel/c_tool.sh` |
| git dependencies | `Cargo.lock` (commit) | through cargo, as above |

## What stays on cargo

Bazel is the source of truth for building, testing and linting (ADR-20261217-0159).
`Cargo.toml` and `Cargo.lock` are the declaration that Bazel reads, not a second build path.
That ADR lists what stays on cargo, and why: the manifests and the lockfile, cargo-gamma, Miri,
nami's own tools that check no code, the Claude Code hooks' driver, rust-analyzer and editors,
and, until the stop hook pins darwin-arm64, macOS where Bazel is not there yet. It also lists
the checks that still run on cargo until their Bazel forms exist, and the order in which their
cargo forms go. Today these are the lints' UI tests (`cargo test --locked` in `lints/`), which
check-pr runs through cargo too when they are a task's acceptance tests, the post-merge job
`determinism (x86-64)`, whose builds differ from the gate's on purpose, CI's test-integrity
job, and the ratchet with the canonical diffs (locally, `bazel run //:ratchet`
supplies only the xtask binaries). The gate itself, a fork's included, runs on Bazel alone
(ADR-20261222-2121).

## Known limits

- **Not hermetic** (ADR-20261207-0215, Consequences): taskui's and viewer's doc tests, which get
  none of the pinned driver and fonts: `taskui_has_no_doc_example` and
  `viewer_has_no_doc_example` keep both apps free of anything rustdoc could run as a doc
  example instead. Also the git fetches of `@crate_sources` (the
  host's `git`; integrity from the commit hash), the base, which comes from the machine
  (`bazel/hermetic.sh`), and on macOS the image's C toolchain, which rules_cc detects there,
  clang as a test's `cc` included (#617; ADR-20261206-1406, point 4).
- **The C toolchain on Linux runs the base and loads glibc.** `bazel/c_tool.sh`, the pinned
  gcc's and binutils' wrapper, runs the base's `env`, `bash` and `realpath`, which load
  libraries of the host's; gcc, collect2, `as` and `ld` load the packages' own libraries
  and, of the host's, only glibc. What a link reads, start files and C library included, is
  the tree's. A build script that probes the machine (`pkg-config`) still finds what the
  machine has, as before.
- **The guard reads text.** `no_test_reads_the_host_environment` (ADR-20261207-0215) scans the
  Starlark files (`*.bzl`, `BUILD.bazel`, `BUILD`), the bazelrcs (`.bazelrc`, `*.bazelrc`), the
  scripts here and below `.github/`, a root `justfile`, the workflows and the composite actions,
  so a form assembled from pieces gets past it: a tag or flag built by concatenation, a rule
  loaded under another name, a wrapper's label in a variable, a package reached through a link
  to a directory. Each takes a deliberate act (ADR-20261202-1638). A `rust_test` or
  `rust_doc_test` counts as wrapped when its file also defines an `sh_test` that runs a
  wrapper; the guard does not check that this wrapper runs it. Flags that no checked-in file
  holds, on a command line, in `.bazelrc.local` or in `~/.bazelrc`, are the machine's, and the
  guard does not see them.
- **taskui's and viewer's tests still read two host directories of the Vulkan loader:** it lists the
  manifests in `/etc/vulkan/implicit_layer.d`, which its version, 1.3.275, has no variable to
  move, and reads `/etc/vulkan/loader_settings.d/vk_loader_settings.json` if it exists.
  `VK_LOADER_LAYERS_DISABLE=~implicit~` keeps every implicit layer's library from loading.
  wgpu also looks for an already loaded RenderDoc (`RTLD_NOLOAD`), which loads nothing. The
  tests' environment also reaches the programs that run before the test: Bazel's
  `test-setup.sh` and `crate_test.sh`, with the host's bash, `uname` and `sed`, which
  then find the tree's libraries first; one that needs a newer version of such a library than
  Ubuntu 24.04's fails to start.
- **Bazel's test runner keeps Bazel's `PATH`.** Its own scripts (`test-setup.sh`,
  `generate-xml.sh`) need `bash` and coreutils; the wrappers give the test program its own
  `PATH` (ADR-20261206-1406). A test rule written without a wrapper fails
  `no_test_reads_the_host_environment` (ADR-20261207-0215, point 3).
- **crate_universe re-resolves** all three crate sets when `MODULE.bazel`'s `crate` tags change
  (about three minutes, with network). Its cargo fetches git dependencies with libgit2, which
  failed once here with an SSL error on wgpu and left a broken git database in its cargo home
  (`<output base>/modextwd/rules_rust++crate/.cargo_home`); deleting that database and
  `[net] git-fetch-with-cli = true` in that cargo home fixed it. With a current
  `MODULE.bazel.lock`, a fresh checkout does not re-resolve.
- **Two build definitions.** A cargo feature the macros do not model, such as an explicit target
  table, needs a change here too; the checks above catch the layouts, not every manifest key.

## Timings

`bazel test //... --config=check` on the agents' machine (32 cores, shared), 2026-12-06, limited
to 8 jobs: the median of three, warm, each run started at a 1-minute load under 32.

| Change | Time | Tests rerun |
|---|---|---|
| none | 0.8 s | 0 of 48 |
| a comment in `xtask/src/tidy/text.rs` | 20.7 s | 23 of 48: every xtask test but agent-token's, tidy's three parts, `fmt_check`, and taskui's doc test (taskui depended on `xtask_lib` then) |
| a line in `docs/ARCHITECTURE.md` | 5.6 s | 3 of 48: `tidy_references`, xtask's `unit_test` and `unit_test_tree` |
| a comment in `crates/kernels/src/update.rs` | 6.6 s | 13 of 48 (11 in one run, which found the kernels' unit and determinism tests cached): the kernels' and the solver's tests, `fmt_check`, `tidy_sources`, `tidy_references`, `unit_test_tree`, `crate_graph`, the style guide's examples |

A docs edit
leaves `tidy_sources` and `tidy_documents` cached (the file is in neither), and a crate edit
leaves `tidy_documents` cached. The table predates the guard of ADR-20261207-0215: since then
`bazel_hermetic` reads the whole checkout, so a crate or docs edit reruns it too, which takes
about a second. It also predates `unit_test_documents`, which a docs edit now reruns in place
of `unit_test`, and the rule `markdown-title`, for which a Markdown edit below `docs/` reruns
`tidy_documents`. Before the hermetic environment, the first row reran
`task_passes_rustup`, which was never cached. On 2026-12-04, `bazel/check-full.sh`, warm, took
11 s for check and deny and 2 s for dylint; release-checked from cold, 181 s. A fresh output
base resolves the crates and fetches the toolchains first: about half a minute with warm shared
caches, `@crate_sources` about two minutes more the first time.

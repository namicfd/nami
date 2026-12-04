# Bazel

nami builds and checks with Bazel (rules_rust) beside cargo. Cargo's files stay the source of
truth: `Cargo.toml` and `Cargo.lock` say what is built and from which crates, and the Bazel files
derive their targets and dependencies from them. Bazel adds what cargo cannot: it caches every
build step and test result by its declared inputs, so it reruns only what an edit can change.

## Setup

- **bazelisk** on `PATH`, or `tools-local/bazelisk` (gitignored): v1.31.0,
  `bazelisk-linux-amd64`, sha256
  `37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1`. It runs the Bazel of
  `.bazelversion` and checks it against the sha256 in `.bazeliskrc`.
- **`bazel/bazel.sh`** runs bazelisk with the machine-local settings it writes to the
  gitignored `.bazelrc.local`: every cache on one disk, shared by all worktrees under
  `.claude/worktrees/` (`NAMI_BAZEL_CACHE` moves them), at most `NAMI_BAZEL_JOBS` cores (8),
  and mold as the linker where installed. Plain `bazel` works too, with your own `~/.bazelrc`.
- Nothing else: Bazel downloads the Rust toolchains, every crate and the tools, each pinned by
  sha256.

## Commands

Each `just` recipe has a Bazel equivalent; the configs are in `.bazelrc`.

| `just` | Bazel |
|---|---|
| `just check` | `bazel test //... --config=check` (it also runs cargo deny) |
| `just fmt-check` | `bazel build //... --config=rustfmt` |
| `just clippy` | `bazel build //... --config=clippy` |
| `just tidy` | `bazel test //:tidy_sources //:tidy_documents //:tidy_references` |
| `just test` | `bazel test //...` |
| `just test-checked` | `bazel test //... --config=release-checked` |
| `cargo test --release` | `bazel test //... --config=release` |
| `just dylint` | `bazel build --config=dylint -- //... -//apps/...` |
| `just deny` | `bazel test //:deny_workspace //:deny_apps` |
| `just check-full` | `bazel/check-full.sh` |
| `cargo xtask ratchet ...` | `bazel run //:ratchet -- ...` |

CI adds `--config=ci`, which refuses a `MODULE.bazel.lock` that is not current.

## Layout

| File | What it holds |
|---|---|
| `MODULE.bazel` | Bazel modules, toolchains, crates (from `Cargo.lock`), and the pinned tools |
| `MODULE.bazel.lock` | What the module extensions resolved, each crate with its sha256 |
| `.bazelrc` | Shared settings and the configs; `.bazelrc.local` is the machine's |
| `.bazelversion`, `.bazeliskrc` | Bazel's version and sha256 |
| `.bazelignore` | `.bazel/`, where the convenience links go (`.bazel/bin`, `.bazel/testlogs`) |
| `BUILD.bazel` | The checkout's file groups, tidy, deny and the ratchet |
| `<package>/BUILD.bazel` | One `cargo_package` per workspace package |
| `bazel/cargo_package.bzl` | The macro that makes a package's targets as cargo finds them |
| `bazel/xtask.bzl`, `bazel/xtask_test.sh` | xtask's tests, each run over its declared files |
| `bazel/checks.bzl`, `bazel/checkout_test.sh` | Tidy's three parts and cargo deny as tests |
| `bazel/deny/` | The inputs of cargo deny (`crate_sources.bzl`) and its test script |
| `bazel/dylint/` | The dylint aspect, driver and the driver's checked-in build output |
| `bazel/ratchet.sh` | `bazel run //:ratchet` |
| `bazel/advisory_db.MODULE.bazel` | The advisory database's pin, which `MODULE.bazel` includes |
| `bazel/bump-advisory-db.sh` | Moves that pin to the head of rustsec/advisory-db |
| `bazel/bazel.sh`, `bazel/check-full.sh`, `bazel/measure.sh` | Wrapper, full gate, timings |

Every file above but the packages' own `BUILD.bazel` is protected (`.github/CODEOWNERS`,
ADR-20261204-1031): it decides what runs. A package's `BUILD.bazel` is not, and tidy's
`build-file-form` holds it to the `load` and one `cargo_package` call with `name`,
`workspace_deps`, `data` or `test_data`, so that it cannot switch a test off.

## Targets

`cargo_package` (in `bazel/cargo_package.bzl`) makes a package's targets from its layout, the
way cargo discovers them, and takes the dependencies and the edition from `Cargo.toml` through
crate_universe:

| Cargo target | Bazel target |
|---|---|
| `src/lib.rs` | `:<name>`, or `:<name>_lib` when there is also a binary |
| `src/main.rs` | `:<name>` |
| the library's unit tests | `:<name>_unit_test` |
| the binary's unit tests | `:<name>_bin_unit_test` |
| doctests | `:<name>_doc_test` |
| `tests/<test>.rs` | `:<test>_test` |

So `//xtask` is xtask's binary and `//crates/kernels` the kernels library. (`cargo xtask`
stays the way to run xtask: under `bazel run` it starts in the runfiles, outside the checkout it
looks for; `bazel run //:ratchet` changes back to it.)

The build fails, rather than silently building less than cargo, when:

- a package has a layout the macro does not model (`src/bin/`, `benches/`, `examples/`,
  `build.rs`);
- a workspace member has no `BUILD.bazel` (the root `BUILD.bazel` checks `Cargo.toml`'s
  `members` patterns);
- xtask's `BUILD.bazel` does not run every file of `xtask/tests/`.

A path dependency on another workspace package is the one thing listed by hand
(`workspace_deps`); one that is missing fails the compile. The macro does not read explicit
target tables (`[lib]`, `[[bin]]`, `[[test]]`): no package has one, and one that adds it needs the
macro extended.

## How to

**Add a crate.** Add it to `Cargo.toml` as for cargo, then a `BUILD.bazel` beside its
`Cargo.toml`:

```starlark
load("//bazel:cargo_package.bzl", "cargo_package")

cargo_package(name = "<package name>")
```

and nothing else (tidy's `build-file-form`), and its manifest to `WORKSPACE_MANIFESTS` in
`MODULE.bazel`. The next build updates
`MODULE.bazel.lock`; commit it.

**Add a dependency.** Add it to `Cargo.toml` and run `cargo update -p <crate>` as usual: crate_universe
reads `Cargo.lock`, and `cargo_package` reads the dependency from `Cargo.toml`. A path dependency
on a workspace package also goes in `workspace_deps`.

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
`walked`, `ruled_documents`, `checkout`, `workflows`, `toolchains`). The smaller the set, the
fewer edits rerun the test.

## Tidy

Tidy runs as three tests, one per part (`cargo xtask tidy --part <part>`), each over the files
that part reads:

| Test | Part | Reads | Reruns on |
|---|---|---|---|
| `//:tidy_sources` | every walked file's rules, the `#[expect]` budget, assertion density | everything but `docs/` and `.claude/` | a source edit |
| `//:tidy_documents` | the ADRs, plans, style guide and generated documents | `docs/design`, `docs/decisions`, `docs/exec-plans`, the style guide, the manifests, `lints/src` | an edit to those |
| `//:tidy_references` | `adr-reference`: every cited ADR exists | the whole checkout | any edit (it only scans text) |

Their violations together are plain `cargo xtask tidy`'s; a unit test of tidy checks that.
Bazel's convenience links are in `.bazel/` (`--symlink_prefix`), which tidy and the ratchet
skip at the root like `target/`.

## cargo deny

`//:deny_workspace` checks the workspace against `deny.toml` with all features;
`//:deny_apps` checks taskui against `apps/deny.toml`, as `just deny` does. Both run the
cargo-deny release binary offline, against the RustSec advisory database at a pinned commit.

Their graph comes from `@crate_sources` (`bazel/deny/crate_sources.bzl`): it downloads every
crates.io package of `Cargo.lock` by the lockfile's checksum, fetches each git dependency at its
locked commit (depth 1, with the host's `git`), and runs `cargo metadata` over a copy of the
manifests. A source edit reruns neither test; a manifest or lockfile edit refetches (about two
minutes cold, less with the crates in the repository cache) and reruns both.

Two differences from `just deny`, neither of which changes a verdict today:

- **The database is pinned** (`bazel/advisory_db.MODULE.bazel`), the same locally and in CI
  (ADR-20261204-1031). `cargo xtask deny` downloads the latest database every run
  (ADR-20261202-1842). Here a new advisory fails once the pin moves: a weekly bump PR runs
  `bazel/bump-advisory-db.sh`, so the advisory fails that PR and no other. (The scheduled
  workflow, and the required check that merges a bump-only PR without the code owner, come
  with CI's phase 2; run the script by hand meanwhile.)
- **No yanked check.** The test has no crates.io index, so cargo deny cannot tell whether a crate
  was yanked; `deny.toml` leaves that at its default, a warning. cargo deny logs three errors
  about the missing cargo and index; `deny_test.sh` expects exactly those and fails on any other.

## Same results as cargo

Each config builds the numerical crates with cargo's flags for the matching profile
(ADR-20261204-1031, Evidence, has the table): `target-cpu=x86-64-v3` on every target crate,
dependencies at opt-level 2 with debug assertions in the default build as cargo's `dev` has
them, and opt-level 3 with overflow checks (and debug assertions in release-checked) in the
release configs. crate_universe unifies features across the workspace, as
`cargo build --workspace` does; for the numerical crates that adds only libm's `default`, which
changes no code.

`crates/kernels/tests/determinism.rs` pins the bits of the kernels' results on fixed inputs. It
passes under cargo and Bazel in all three profiles; if it fails under one build only, a flag or
feature differs, so compare `cargo build -vv` with `bazel aquery 'mnemonic("Rustc", ...)'`.

## The ratchet

`bazel run //:ratchet -- <ratchet arguments>` runs `cargo xtask ratchet` with this checkout's
xtask from Bazel's cache, and builds the head's xtask with Bazel in the head tree (unless
`--head-xtask` is given), writing nothing to it. The ratchet itself is unchanged: its planting,
tidy and dylint runs and mutation testing are its own, with cargo where it uses cargo. A head
without Bazel files, or whose Bazel build fails, falls back to the ratchet's own cargo build.

On a probe head (one rule-path file changed), `cargo xtask ratchet --no-mutants --no-review`
and `bazel run //:ratchet` printed the same summary in about the same time: 56 s and 37 s with
cargo, 49 s and 40 s with Bazel (load about 29). The ratchet's time is its tidy runs on planted
trees, which Bazel does not change; caching those would mean splitting the observer into Bazel
actions, a change to the ratchet itself.

## xtask's tests

xtask's tests find the root from the current directory, walk the tree and reject symlinks, and
they assume nextest's process per test. `xtask_test.sh` copies the test's declared data into a
real tree and runs each test in a process of its own.

Hermetic, cached and rerun only when a declared input changes: `unit_test` (all but 9 unit
tests; the tooling files, never crate code), `unit_test_tree` (the 4 that walk the whole
checkout), and the integration tests, which run `git`, `bash` and `openssl` from `/usr/bin` on
scratch repositories.

Not hermetic (`*_rustup`, tag `rustup`): they run rustup's cargo, clippy, rustfmt or nextest,
which no Bazel input pins except through `rust-toolchain.toml`: `unit_test_rustup`,
`clippy_fixtures_rustup`, `style_guide_examples_rustup` and `task_passes_rustup`, which runs
cargo-nextest and is never cached (tag `external`).

## dylint

`--config=dylint` runs `lints/` on every target through an aspect
(`bazel/dylint/dylint.bzl`, rules_rust's clippy aspect with the dylint driver in clippy's
place). The whole build switches to nightly-2026-08-20 with rustc-dev, because the driver is
that nightly's rustc. The library is an input of every check, so a lint change reruns all of
them, which `cargo xtask dylint` needs a fingerprint for (ADR-0018). taskui is left out, as
`just dylint` leaves it out.

`dylint_driver`'s build script clones rust-clippy to list the symbols clippy_utils adds for the
nightly. For a pinned nightly its output is fixed: it is checked in as
`bazel/dylint/out_dir/extra_symbols.rs` and the build script is off.

## Pins, and how to bump them

| What | Pinned in | To bump |
|---|---|---|
| Bazel | `.bazelversion`, `.bazeliskrc` | the version, and the release's `bazel-<v>-linux-x86_64.sha256` |
| Bazel modules | `MODULE.bazel`, `MODULE.bazel.lock` | the `bazel_dep` version; the build updates the lock |
| Rust toolchains | `MODULE.bazel` (`versions`, `RUST_SHA256S`) | the version, and `static.rust-lang.org/dist/<archive>.sha256` for each archive rules_rust's table lacks; a wrong sha256 fails the fetch |
| Crates | `Cargo.lock`, then `MODULE.bazel.lock` | `cargo update`; the next build updates the lock |
| dylint driver | `MODULE.bazel` (`crate.spec`), `bazel/dylint/out_dir/extra_symbols.rs` | the versions, then regenerate the file: build once with the annotation's `gen_build_script = "off"` removed and copy `OUT_DIR/extra_symbols.rs` |
| cargo-deny | `MODULE.bazel` (`cargo_deny`) | the release URL and its `.sha256`, the version `.github/actions/setup` installs |
| Advisory database | `bazel/advisory_db.MODULE.bazel` | `bazel/bump-advisory-db.sh`: the head of rustsec/advisory-db's `main`, and the sha256 of its archive, downloaded twice to check it is stable |
| git dependencies | `Cargo.lock` (commit) | through cargo, as above |

## What stays on cargo

- `Cargo.toml` and `Cargo.lock`: the source of truth; Bazel reads them.
- **Formatting of `lints/`** and its UI cases: `--config=rustfmt` checks the workspace's targets
  only (`just fmt-check` checks both).
- **The lints' UI tests** (`cargo test` in `lints/`, CI's `lints` job).
- **Mutation testing** (cargo-mutants), and with it the ratchet's mutation evidence.
- **The ratchet's** dylint observations and mutants runs: `bazel run //:ratchet` supplies the
  xtask binaries only.
- **The yanked check** (see cargo deny).
- **`cargo xtask task check-pr`**, which runs a task's acceptance tests with nextest, and the
  Claude Code hooks, which run `cargo xtask` and `just check`.
- **CI**: the workflows still run `just`; switching them is a separate change.

## Known limits

- **Not hermetic:** the `*_rustup` tests (rustup's tools), taskui's tests (the host's Vulkan
  driver and fonts), the git fetches of `@crate_sources` (the host's `git`; integrity from the
  commit hash), and the xtask integration tests' `/usr/bin` tools.
- **crate_universe re-resolves** all three crate sets when `MODULE.bazel`'s `crate` tags change
  (about three minutes, with network). Its cargo fetches git dependencies with libgit2, which
  failed once here with an SSL error on wgpu and left a broken git database in its cargo home
  (`<output base>/modextwd/rules_rust++crate/.cargo_home`); deleting that database and
  `[net] git-fetch-with-cli = true` in that cargo home fixed it. With a current
  `MODULE.bazel.lock`, a fresh checkout does not re-resolve.
- **Two build definitions.** A cargo feature the macros do not model, such as an explicit target
  table, needs a change here too; the checks above catch the layouts, not every manifest key.

## Timings

Taken with `bazel/measure.sh` on the agents' machine (32 cores, shared), 2026-12-04: cargo is
`just check` (fmt-check, tidy, clippy, nextest, doctests, with sccache), Bazel is
`bazel test //... --config=check` (the same plus cargo deny), both limited to 8 jobs. Median of
three, warm, each run started at a 1-minute load under 32 (it was 25 to 32).

| Change | `just check` | Bazel | Bazel tests rerun |
|---|---|---|---|
| none | 27.7 s | 4.1 s | 1 of 38: `task_passes_rustup`, never cached |
| a comment in `xtask/src/tidy/text.rs` | 56.9 s | 26.6 s | 23 of 38: every xtask test, tidy's three parts |
| a line in `docs/ARCHITECTURE.md` | 27.3 s | 6.3 s | 5 of 38: `tidy_references`, xtask's `unit_test`, `unit_test_tree` and the two uncached ones |
| a comment in `crates/kernels/src/update.rs` | 29.0 s | 4.9 s | 8 of 38: the kernels' tests, `tidy_sources`, `tidy_references`, `unit_test_tree`, the style guide's examples |

Cargo reruns every check every time; its floor is tidy and nextest themselves. A docs edit
leaves `tidy_sources` and `tidy_documents` cached (the file is in neither), and a crate edit
leaves `tidy_documents` cached. `bazel/check-full.sh`, warm: 11 s for check and deny, 2 s for
dylint; release-checked from cold, 181 s. A fresh output base resolves the crates and fetches
the toolchains first: about half a minute with warm shared caches, `@crate_sources` about two
minutes more the first time.

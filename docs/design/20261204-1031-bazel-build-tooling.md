# ADR-20261204-1031: Bazel builds and tests the workspace beside cargo, with pinned tooling

- Date: 2026-12-04
- Deciders: maintainer
- Extends: ADR-0001 (the dependency policy), with a category for pinned, sha256-checked
  build-time tooling
- Amends: ADR-20261202-1842 (the advisory-database download): the cargo deny checks run
  against one pinned database, locally and in CI, and a weekly bump moves the pin
- Summary: Bazel builds and tests the workspace from `Cargo.toml` and `Cargo.lock`, with every
  download pinned by sha256; its shared files are protected, a package's `BUILD.bazel` is one
  `cargo_package` call, cargo deny checks one pinned advisory database that a weekly bump PR
  moves and that merges on a required check, and CI moves to Bazel in three phases.

## Context

`just check` reruns every check on every change: 28 s with nothing changed, 57 s after a comment
in tidy, on the agents' shared machine. Agents run it before every stop and every commit, so
most of their wall time in a session is spent on checks whose inputs did not change. A local
proof of concept on the branch `poc/bazel` builds the workspace with Bazel and rules_rust, beside
cargo, and caches every check by its inputs: 4 s with nothing changed, 27 s after the same tidy
comment (`bazel/README.md`, Timings). The maintainer leans towards adopting it and decided the
points below through a proxy session on 2026-12-04.

Bazel brings tooling that ADR-0001 does not list: Bazel itself (through bazelisk), its modules
(rules_rust, rules_shell, bazel_skylib, platforms, rules_cc), the Rust toolchains it downloads,
the cargo-deny release binary and the RustSec advisory database. None of them is linked into a
nami crate. ADR-0001 asks for a new ADR for anything added to its lists; this is that ADR.

Bazel's cache needs every input of a test to be fixed. cargo deny's advisory check, run as
ADR-20261202-1842 decides, downloads the latest database on every run, so its result depends
on the day and cannot be cached. A Bazel build file can also switch a test off (a `manual` tag,
a filter, a target left out), which no check of the cargo build would notice.

Finally, the numerical results must not depend on the build tool (ADR-0005). crate_universe
resolves one feature set per crate for the whole workspace, as `cargo build --workspace` does,
not per package; and Bazel passes its own compiler flags, not cargo's profiles.

## Decision

1. **Bazel builds and tests the workspace beside cargo; cargo stays the source of truth.**
   `Cargo.toml` and `Cargo.lock` decide the packages, dependencies, features and editions;
   crate_universe and `bazel/cargo_package.bzl` derive Bazel's targets from them and from
   cargo's layout, and a layout the macro does not model fails the build. Every Bazel config
   matches a cargo profile: the default build `dev`, `--config=release` `release`, and
   `--config=release-checked` `release-checked`, flag for flag on the target crates.
2. **Pinned build-time tooling is allowed (ADR-0001's fifth list).** A tool that the build
   downloads, and that is never linked into a nami crate, may be added when it is pinned to an
   exact version and checked by sha256 on download: `.bazeliskrc` for Bazel, `MODULE.bazel.lock`
   for the modules and crates, `RUST_SHA256S` for the toolchains, and an `http_archive`'s
   `sha256` for the rest. Adding one is an edit of `MODULE.bazel`, which the code owner
   reviews; a new kind of tool, such as a second language's toolchain, needs an ADR. The runtime
   rule of ADR-0001 is unchanged: `libm` only.
3. **The shared Bazel files are protected.** `MODULE.bazel`, `MODULE.bazel.lock`, the root
   `BUILD.bazel`, `.bazelrc`, `.bazelversion`, `.bazeliskrc`, `.bazelignore` and `bazel/` need
   the code owner's approval (`.github/CODEOWNERS`). They decide what runs and how.
4. **A package's `BUILD.bazel` is one `cargo_package` call.** It is the `load` of
   `//bazel:cargo_package.bzl` and one call with `name`, and optionally `workspace_deps`,
   `data` and `test_data`, as strings. It is not protected, so that a new crate needs no owner's
   approval; and it cannot switch a test off, because `run_tests`, `test_env`, `test_tags` and
   any other target are refused. A package that needs more gets it in the protected macro, or a
   protected BUILD file (today xtask's and the lints').
5. **One advisory database, pinned, the same locally and in CI.** `//:deny_workspace` and
   `//:deny_apps` check against the database at `ADVISORY_DB_COMMIT` in
   `bazel/advisory_db.MODULE.bazel`, downloaded by sha256. This replaces, for the Bazel checks,
   ADR-20261202-1842's download on every run and its three tries: the archive is fetched once
   into the repository cache, and a wrong hash fails closed.
6. **A weekly bump keeps the pin fresh.** A scheduled workflow runs
   `bazel/bump-advisory-db.sh` once a week. When the head of rustsec/advisory-db's `main` moved, it opens a PR as
   `nami-agent[bot]` that changes only `bazel/advisory_db.MODULE.bazel`; that PR's CI runs the
   deny tests against the new database. A new advisory against a locked crate therefore shows up
   as a failing bump PR, which an agent fixes by updating or replacing the crate, in the same PR
   or one before it. Until the bump PR merges, every other PR checks against the old pin and is
   not blocked by an advisory it did not cause. Once CI runs the Bazel checks (phase 2),
   `cargo xtask deny` is no longer the freshness check, and ADR-20261202-1842 then governs only
   the bump's download. Weekly is enough because the only runtime dependency is `libm`
   (ADR-0001); a pin that never moved would hide new advisories, a week's delay does not. The
   cadence is the workflow's schedule and may be changed by a PR to it, without a new ADR.
7. **A bump-only PR merges on a required check, without the code owner.** Although
   `bazel/advisory_db.MODULE.bazel` is protected, a PR that only moves the pin forward needs no
   code owner's approval. A required check, `advisory-bump`, proves it, and passes only if all of
   these hold:
   - the PR changes `bazel/advisory_db.MODULE.bazel` and no other file;
   - the new `ADVISORY_DB_COMMIT` descends from the old one on rustsec/advisory-db's `main`
     (a forward move; never back, never to another branch);
   - the new `sha256` is the hash of that commit's archive;
   - `//:deny_workspace` and `//:deny_apps` pass against the new database.

   A PR that fails any of these, or changes anything else, is an ordinary PR to a protected path
   and waits for the code owner. The AI review's approval of the head still satisfies the
   ruleset's last-push rule, as for additive rule PRs (ADR-0022).
8. **CI moves to Bazel in three phases.** Each phase is its own PR and keeps the earlier one's
   checks until the next phase has run green for a week.
   1. **Local tooling.** Agents and the hooks may run Bazel (`bazel/check-full.sh` is
      `just check-full`); CI still runs `just`. Cargo remains complete on its own.
   2. **CI on nami-home with a shared cache.** The gate's jobs on the self-hosted runner
      (ADR-20261203-0937) run `bazel/check-full.sh --config=ci`, with the disk and repository
      caches in one directory on the host that every job shares. `--config=ci` refuses a stale
      `MODULE.bazel.lock`. The weekly bump and its check (points 6 and 7) start here. The
      `just` jobs stay as a shadow until phase 2 has a week of agreeing runs, then are removed.
   3. **GitHub-hosted runners.** The jobs that run on GitHub's runners (macOS, the
      merge-queue checks) move to Bazel with a remote cache or a cache action, once its cost and
      trust are measured; a cache that a fork's PR can write to is never read by the gate.

## Enforcement

- Point 1: `cargo_package` fails on `src/bin/`, `benches/`, `examples/` and `build.rs`, and the
  root `BUILD.bazel` checks that every workspace member has a package (`check_workspace_members`).
  `crates/kernels/tests/determinism.rs` pins the bits of the kernels' reductions, `sqrt`, an
  explicit `mul_add` against a separate multiply and add, and a hundred conservative updates;
  cargo and Bazel must reproduce them in every profile.
- Point 2: Bazel's downloader checks every sha256; `--config=ci` adds `--lockfile_mode=error`.
  A missing hash is an omission the code owner's review of `MODULE.bazel` catches; no check
  refuses it mechanically yet.
- Point 3: `.github/CODEOWNERS`; `real_codeowners_protects_the_documented_paths` in
  `xtask/src/pr.rs` pins the list.
- Point 4: tidy's `build-file-form` rule (`xtask/src/tidy/manifest.rs`, fixtures
  `build-file-form.*.fixture`). It reads `BUILD.bazel` and `BUILD` everywhere except
  `CUSTOM_BUILD_FILES`, and `real_codeowners_protects_the_custom_build_files` checks that each
  of those is protected.
- Point 5: `bazel/deny/deny_test.sh` copies the pinned database into cargo deny's home and runs
  it `--offline`.
- Point 6: `bazel/bump-advisory-db.sh` downloads the new archive twice and refuses a hash that
  differs. Point 7: the `advisory-bump` check, required on `main`'s ruleset. The scheduled
  workflow and the check are not built yet; they come with phase 2 (Consequences).
- Point 8: the phases are PRs that touch `.github/`, which the code owner approves.

## Consequences

- An agent's `just check` drops from about 28 s to about 4 s when little changed; a new crate
  costs one four-line BUILD file.
- **Two build definitions** until cargo's own checks retire: a manifest key that
  `cargo_package` does not model, such as an explicit target table, needs the macro extended.
- **Feature unification.** crate_universe gives each crate the union of the features the
  workspace asks for, as `cargo build --workspace` does, where `cargo build -p <pkg>` resolves
  per package. The differences, and why none changes a result, are in Evidence; the
  determinism probe guards the numerical crates.
- **Build scripts see Bazel's view.** A dependency's build script reads `OPT_LEVEL` and
  `CARGO_CFG_TARGET_FEATURE` from rules_rust, which knows neither the per-crate opt-level nor
  `target-cpu`. For libm 0.2.16 this changes only cfgs and variables its library does not read.
  A future dependency whose build script reads them for its code would need an annotation in
  `MODULE.bazel`.
- **Host tools are built differently.** Bazel builds proc-macros and build scripts in its exec
  configuration (opt-level 3, no debug assertions); cargo's dev profile builds them at
  opt-level 2 with debug assertions. They produce tokens and configuration, not numbers.
- **No yanked check** in the Bazel deny tests: they have no crates.io index. The pinned
  database still reports advisories, and `cargo xtask deny` keeps the yanked check until
  phase 2 removes it; then a yanked crate goes unreported (`deny.toml` makes it a warning today).
- **The bump costs the code owner nothing** when it only moves the pin forward (point 7). A
  new advisory still fails the bump PR, which then needs a crate update and goes through the
  usual review.
- **A new advisory can take up to a week to show**, plus the time to fix the bump PR. Point 6
  says how to shorten it.
- **To build:** the weekly bump workflow and its bot PR, the `advisory-bump` check and its
  entry in the ruleset (all with phase 2), and phases 2 and 3.

## Alternatives considered

- **Keep cargo only, and cache in `just`.** A cache keyed on the tree would rerun every check
  after any edit; per-check input sets are what Bazel already tracks.
- **Download the latest database on every run (ADR-20261202-1842 as written).** The result would
  depend on the day, so Bazel could never cache the deny tests, and an advisory published
  overnight would fail every PR open that morning, each for a crate it did not touch.
- **Pin the database locally but fetch the latest in CI.** Rejected by the maintainer: local and
  CI would disagree, and an agent could not reproduce a CI failure.
- **Protect every `BUILD.bazel`.** Every new crate would wait for the code owner, for a file the
  macro already decides.
- **A crate universe per package**, to resolve features as `cargo build -p` does. It would
  triple crate_universe's resolution time and change no result today (Evidence).

## Evidence

All from the proof of concept on `poc/bazel`, 2026-12-04, Bazel 9.3.3 and rules_rust 0.75.0.

**Features**, per package, `cargo tree -e features -p <pkg>` against the crate_features that
crate_universe recorded:

| Package | Crate | Bazel adds | Effect |
|---|---|---|---|
| base, solver, reference, alloc-guard | (none) | nothing | no dependency |
| kernels | libm 0.2.16 | `default` | none: `default = ["arch"]`, which is on anyway; libm's source never tests `feature = "default"`. `cargo build --workspace` adds it too, through wgpu |
| xtask | proc-macro2, quote | `default`, `proc-macro` | tooling only; the same set `cargo build --workspace` gives xtask |
| xtask | syn 3 | `clone-impls`, `default`, `derive`, `extra-traits`, `fold`, `proc-macro`, `visit-mut` | tooling only; more API, no change to what xtask's code does |
| `--workspace` (taskui's graph) | gpui_macros, hashbrown, indexmap, proc-macro2, serde, serde_core, syn 2 and 3, zbus_utils, zvariant | a few features each (gpui_macros' `inspector` is a deliberate annotation) | app and tooling crates; no numerical crate depends on them |

**Flags** of the numerical crates' rustc invocations (`cargo build -vv` against `bazel aquery`):

| Profile | Crate | cargo | Bazel |
|---|---|---|---|
| dev | kernels | opt 0, target-cpu=x86-64-v3 | the same |
| dev | libm | opt 2, debug-assertions, target-cpu | the same (debug-assertions added by this change) |
| release | kernels, libm | opt 3, overflow-checks, target-cpu | the same (`--config=release` added by this change) |
| release-checked | kernels, libm | opt 3, debug-assertions (with them overflow-checks), target-cpu | the same, overflow-checks also explicit |
| all | all | no codegen-units, lto, or panic flag: cargo's defaults | none either |

libm's build script under Bazel's default config emits `arch_enabled` but not
`optimizations_enabled`, and sees the baseline target features; libm's `src/` references
neither `optimizations_enabled` nor the `CFG_*` variables (they are for its own tests), and
`x86_no_sse` applies to 32-bit x86 only.

**Determinism probe** (`crates/kernels/tests/determinism.rs`): the same seven values in all six
builds, cargo and Bazel in dev, release and release-checked, and with cargo at the baseline
`-Ctarget-cpu=x86-64`, where `mul_add` is a libcall instead of an FMA instruction:
`sum_fixed` `0x40e78207a453ded6`, `sum_compensated` `0x40e78207a453ded7`, and checksums
`sqrt` `0x4c6be7bfc2725635`, fused `0x31d39c76398cd921`, unfused `0x6cb0e7160f0966a8`,
advected `0xe966aee3c2da5eeb` with total `0x40e78207a453ded7`.

**Timings**: `bazel/README.md`, Timings.

# ADR-20261204-1031: Bazel builds and tests the workspace beside cargo, with pinned tooling

- Date: 2026-12-04
- Deciders: maintainer
- Extends: ADR-0001 (the dependency policy), with a category for pinned, sha256-checked
  build-time tooling
- Amends: ADR-0001 (Enforcement, "`[licenses]` and `[advisories]` enabled"): the advisories
  check is dropped; ADR-0019 (point 2, "What it runs"): the stop gate runs `bazel/check.sh`
  where Bazel is available; ADR-20261201-2115 (point 3, "advisories denied" in
  `apps/deny.toml`, and Enforcement, points 2 and 3): `just deny` runs only bans, licenses and
  sources on the apps; ADR-20261202-1021 (point 6, the walk's excluded
  directories): the root's `.bazel/`, Bazel's convenience links, is excluded too, and the
  ratchet also excludes the root's `.claude/worktrees/`, where the worktrees' Bazel cache lives;
  tidy, and only tidy, excludes the root's `runs/`, where the examples' configurations write
- Summary: Bazel builds and tests the workspace from `Cargo.toml` and `Cargo.lock`, with every
  download pinned by sha256 (a git dependency by its locked commit); `MODULE.bazel` and its lock
  are protected, a package's `BUILD.bazel` is one `cargo_package` call, cargo deny checks only bans,
  licenses and sources, offline, and drops the advisories check for Dependabot's alerts, and CI
  moves to Bazel in three phases.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 5, dropping the advisories check,
  folded in from the ADR on its downloads
- Changed: 2026-12-23, #1178, ruled by the maintainer: the Summary, points 3 and 4 and their
  Enforcement, of the shared Bazel files only `MODULE.bazel` and its lock are protected
  (ADR-20261222-1353)
- Changed: 2026-12-31, #1338, ruled by the maintainer: Amends and Consequences, tidy and
  Bazel's packages leave out the root's `runs/`
- Changed: 2026-12-31, #1344, ruled by the maintainer: point 6.3, no job on
  GitHub's runners is a macOS one

## Context

`just check` reruns every check on every change: 28 s with nothing changed, 57 s after a comment
in tidy, on the agents' shared machine. Agents run it before every stop and every commit, so
most of their wall time in a session is spent on checks whose inputs did not change. A local
proof of concept on the branch `poc/bazel` builds the workspace with Bazel and rules_rust, beside
cargo, and caches every check by its inputs: 4 s with nothing changed, 27 s after the same tidy
comment (`bazel/README.md`, Timings). The maintainer leans towards adopting it and decided the
points below through a proxy session on 2026-12-04.

Bazel brings tooling that ADR-0001 does not list: Bazel itself (through bazelisk), its modules
(rules_rust, rules_shell, bazel_skylib, platforms, rules_cc) and the Rust toolchains it
downloads. It also downloads cargo-deny's release binary, which ADR-0001 lists among the
binaries installed at pinned versions, in a new way. None of them is linked into a nami crate.
ADR-0001 asks for a new ADR for anything added to its lists; this is that ADR.

Bazel's cache needs every input of a test to be fixed. cargo deny's advisory check downloaded the
latest database on every run, so its result depended on the day and could not be cached. Pinning
the database instead needs a bump to keep it fresh: a scheduled workflow, a weekly PR to a
protected path, and a required check to merge it without the code owner. A Bazel build file can
also switch a test off (a `manual` tag, a filter, a target left out), which no check of the cargo
build would notice.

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
2. **Pinned build-time tooling is allowed (a sixth list of ADR-0001's).** A tool that the build
   downloads, and that is never linked into a nami crate, may be added when it is pinned to an
   exact version and checked by sha256 on download: `.bazeliskrc` for Bazel, `MODULE.bazel.lock`
   for the modules and crates, `RUST_SHA256S` for the toolchains, and an `http_archive`'s
   `sha256` for the rest. Adding one is an edit of `MODULE.bazel`, which the code owner
   reviews; a new kind of tool, such as a second language's toolchain, needs an ADR. The runtime
   rule of ADR-0001 is unchanged: `libm` only.
3. **Of the shared Bazel files, `MODULE.bazel` and `MODULE.bazel.lock` are protected.** They need
   the code owner's approval (`.github/CODEOWNERS`), as every manifest, lockfile and tool
   configuration does, those in `bazel/` included. The root `BUILD.bazel`, `.bazelrc`,
   `.bazelversion`, `.bazeliskrc`, `.bazelignore` and the rest of `bazel/` also decide what runs
   and how, but have no owner: a change to them merges on the checks and the reviewer app's
   approval (ADR-20261222-1353). The same holds for `REPO.bazel` and the `WORKSPACE` files, which
   do not exist but would be read if added: they could hide directories from `//...`.
4. **A package's `BUILD.bazel` is one `cargo_package` call.** It is the `load` of
   `//bazel:cargo_package.bzl` and one call with `name`, and optionally `workspace_deps`,
   `data` and `test_data`, as strings. It cannot switch a test off, because `run_tests`,
   `test_env`, `test_tags` and any other target are refused, so it is not protected: a change
   to an existing package's dependencies or test data needs no owner's approval. A new crate
   still does, for `Cargo.lock`, which lists every workspace package, and for its manifest in
   `MODULE.bazel`'s `WORKSPACE_MANIFESTS`. A package that needs more gets it in the macro, or
   in a BUILD file that `build-file-form` exempts (today xtask's and the lints').
5. **The advisories check is dropped; cargo deny keeps bans, licenses and sources.** This narrows
   a check. `cargo xtask deny`, `just deny`'s loop over the apps, `//:deny_workspace` and
   `//:deny_apps` run `cargo deny --offline check bans licenses sources`, which needs no advisory
   database and downloads nothing; both `deny.toml` files lose their `[advisories]` table. The
   download of the database and its three tries go too, since they existed only for that check.
   This replaces ADR-0001's "`[advisories]` enabled", and the "advisories denied" of
   ADR-20261201-2115's point 3 for `apps/deny.toml`. cargo-deny's yanked check is part of the
   advisories check and goes with it.

   Why the narrowing is acceptable: the workspace's only runtime dependency is `libm`
   (ADR-0001), a math library that reads no input but numbers. Every other locked crate is
   build-time tooling (xtask, the lints, Bazel's tools), run on the project's own files, or a
   dependency of `apps/taskui`, a local viewer that runs on the maintainer's machine and is
   shipped to nobody. An advisory against one of them cannot reach a numerical result or a user.
   Meanwhile a check against a fresh database cannot be cached, and fails PRs for advisories they
   did not cause, and a pinned one needs a weekly bump (Context).

   Vulnerability awareness moves to GitHub's Dependabot security alerts on `Cargo.lock`. They
   are informational and gate nothing: no check reads them, and Dependabot's security-update
   PRs stay off. An agent or the maintainer who sees an alert that matters files an issue
   (`cargo xtask issue file --kind bug`). The maintainer turned on the dependency graph and
   Dependabot alerts in the repository's security settings on 2026-12-04.
6. **CI moves to Bazel in three phases.** Each phase is its own PR and keeps the earlier one's
   checks until the next phase has run green for a week.
   1. **Local tooling.** Agents may run Bazel (`bazel/check-full.sh` is `just check-full`),
      and the Claude Code stop hook runs `bazel/check.sh` (`just check` and `just dylint`)
      where the checkout has `MODULE.bazel` and bazelisk is installed, so a tree whose checks
      Bazel has cached passes in seconds. Its skip rules and its limit of three blocks are
      unchanged; where Bazel is missing it runs `just check dylint` and says so when it blocks.
      CI still runs `just`, and the ratchet stays on cargo. Cargo remains complete on its own.
   2. **CI on nami-home with a shared cache.** The gate's jobs on the self-hosted runner
      (ADR-20261203-0937) run `bazel/check-full.sh --config=ci`, with the disk and repository
      caches in one directory on the host that every job shares. `--config=ci` refuses a stale
      `MODULE.bazel.lock`. The `just` jobs stay as a shadow until phase 2 has a week of
      agreeing runs, then are removed.
   3. **GitHub-hosted runners.** The jobs that run on GitHub's runners (such as the
      merge-queue checks) move to Bazel with a remote cache or a cache action, once its cost and
      trust are measured; a cache that a fork's PR can write to is never read by the gate.

## Enforcement

- Point 1: `cargo_package` fails on `src/bin/`, `benches/`, `examples/`, `build.rs` and
  `tests/<dir>/main.rs`; the root `BUILD.bazel` fails when any `Cargo.toml`, such as a
  workspace member's, lies in no package (`check_workspace_members`), and every package when
  one lies below its own (`all_files`); and tidy's rule
  `cargo-target-table` refuses Cargo's target tables (`[lib]`, `[[bin]]`, `[[test]]`,
  `[[bench]]`, `[[example]]`) and the `[package]` keys `build` and `auto*`, which the macro
  does not read, in the manifest of every package that `cargo_package` builds. `crates/kernels/tests/determinism.rs` pins the result
  bits of the kernels' reductions, `sqrt`, an explicit `mul_add` against a separate multiply
  and add, and a hundred conservative updates; cargo and Bazel must reproduce them in every
  profile. It pins results, not flags: these values are correctly rounded IEEE arithmetic, the
  same at any opt-level or target CPU, so a flag that differs without changing a result passes.
  The flags themselves were compared by hand (Evidence).
- Point 2: Bazel's downloader checks every sha256; `--config=ci` adds `--lockfile_mode=error`.
  A missing hash is an omission the code owner's review of `MODULE.bazel` catches; no check
  refuses it mechanically yet.
- Point 3: `.github/CODEOWNERS`. In `xtask/src/pull_request.rs`,
  `real_codeowners_protects_the_documented_paths` pins `MODULE.bazel` and its lock, and
  `real_codeowners_leaves_the_rest_without_an_owner` the files without an owner.
- Point 4: tidy's `build-file-form` rule (`xtask/src/tidy/manifest.rs`, fixtures
  `build-file-form.*.fixture`). It reads `BUILD.bazel` and `BUILD` everywhere except
  `CUSTOM_BUILD_FILES`, which have no owner: the reviewer app reviews a change to them
  (ADR-20261222-1353).
- Point 5: `the_checks_are_offline_and_leave_out_advisories` in `xtask/src/deny.rs` pins the
  arguments of `cargo xtask deny`, `--offline` and without `advisories`; `deny_excludes_exactly_the_apps` in
  `xtask/tests/workflows.rs` pins the `justfile`'s recipe; `bazel/deny/deny_test.sh` runs with
  an empty cargo home, so a check that needed a database would fail. The Dependabot alerts are
  a setting, which no check reads.
- Point 6: the phases are PRs that touch `.github/`, which the code owner approves; phase 1's
  hook is `GateRun` in `xtask/src/hook.rs`, with its test
  `the_gate_runs_with_bazel_only_where_it_can` and `xtask/tests/checkout.rs`.

## Consequences

- An agent's `just check` drops from about 28 s to about 4 s when little changed; a new crate
  costs a BUILD file of one `load` and one call, and a line in `MODULE.bazel`, beside its cargo
  manifest.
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
- **Tidy and the ratchet skip the root's `.bazel/`**, as they skip `target/`: it holds Bazel's
  convenience links into its output base, outside the tree, so ADR-20261202-1021's ban on links
  in the walked tree does not reach them. The ratchet also skips the root's `.claude/worktrees/`,
  which tidy skips with `.claude/`: the worktrees there are other checkouts, and `bazel/bazel.sh`
  puts their shared cache beside them. The ratchet still refuses anything git tracks in either.
- **Tidy skips the root's `runs/`,** which git ignores: the configurations beside the solver's
  examples write there, a directory for each output time, and nothing in it is source. So the
  source rules read no file there, not even one that `git add -f` commits. The file-tree rules
  judge a committed one only in a plain `cargo xtask tidy` in a git checkout. The gate, whose
  copy of the checkout leaves `runs/` out, judges none there, as with `target/`. The ratchet and
  test integrity still read the directory. Bazel leaves it out too: `.bazelignore` hides a
  package below it from `//...`, so none is built, linted or tested, and `NOT_CHECKED_IN` keeps a
  `Cargo.toml` there from `check_workspace_members`, which would else report it.
- **The judge does not run from where the head's build writes.** `bazel run //:ratchet` copies
  the base's xtask out of the output base before it builds the head's, and builds the head with
  no disk cache: Bazel's sandbox on the agents' machine does not isolate a PR's build scripts.
  Head code that sets out to write elsewhere as the same user is not stopped, as under cargo.
- **Bazelisk is pinned by sha256** (v1.31.0, linux-amd64), checked by `bazel/bazel.sh` before
  every run and by the stop hook before it picks the Bazel gate, failing closed: an untracked
  executable at `tools-local/bazelisk` or on `PATH` switches the gate to Bazel only when it is
  the pinned binary. The hook clears `BAZEL`, which `bazel/check.sh` would otherwise run.
- **A narrower check.** No check reports a crate with a known vulnerability, or a yanked
  crate. A Dependabot alert reports the first, to whoever reads it, and blocks nothing. A future runtime
  dependency beyond `libm` needs an ADR anyway (ADR-0001), which should then decide whether an
  advisories check comes back.
- **cargo deny needs no network** and gives the same verdict every day, so Bazel caches it and
  a transient download failure no longer fails the gate.
- **To build:** phases 2 and 3.

## Alternatives considered

- **Keep cargo only, and cache in `just`.** A cache keyed on the tree would rerun every check
  after any edit; per-check input sets are what Bazel already tracks.
- **Download the latest database on every run,** as before. The result would depend on the day, so
  Bazel could never cache the deny tests, and an advisory published overnight would fail every PR
  open that morning, each for a crate it did not touch.
- **Pin the database locally but fetch the latest in CI.** Rejected by the maintainer: local and
  CI would disagree, and an agent could not reproduce a CI failure.
- **Pin the database and move the pin with a weekly bump PR** that merges on a required check
  (this ADR's first draft). Rejected by the maintainer: a scheduled workflow, a bot PR and a
  required check to build and keep, for advisories that cannot reach a result.
- **Protect every `BUILD.bazel`.** Every change to a package's Bazel dependencies or test data
  would wait for the code owner, for a file whose form the rule already decides.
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

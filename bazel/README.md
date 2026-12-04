# Bazel proof of concept

An experiment, not a migration: does Bazel (rules_rust) earn its keep for nami? Cargo stays the
source of truth. Nothing here changes `Cargo.toml`, `Cargo.lock`, `.cargo/`, the `justfile`, the
toolchain files, CI or the hooks.

## Running it

```sh
# bazelisk v1.31.0, sha256 37c6c243a5a0d2cb6a16a74012c108c47ae9eb5c0455251881e66e7f393a4ce1
# (the release's bazelisk-linux-amd64.sha256), in tools-local/ (gitignored).
bazel/bazel.sh test //... --config=clippy     # build, clippy -D warnings, all tests
bazel/bazel.sh build //... --config=rustfmt   # rustfmt --check with the pinned nightly
bazel/bazel.sh test //... --config=release-checked
bazel/measure.sh <cargo|bazel> <none|touch|edit-tidy|edit-kernels> <label>
```

`bazel/bazel.sh` keeps every cache on the real disk: next to the worktree in
`.claude/worktrees/bazel-cache/` (output root, disk cache, repository cache, bazelisk), so all
worktrees there share them. It writes the machine-local `.bazelrc.local`.

## What is mapped

| Cargo | Bazel |
|---|---|
| workspace crates, `xtask`, `apps/taskui` | `rust_library`/`rust_binary` per crate |
| `Cargo.lock` | `crate_universe` `crate.from_cargo` over every member manifest |
| `[workspace.lints]` | `extract_cargo_lints` → `lint_config` on every target |
| `clippy.toml`, `-D warnings` | `--config=clippy` (rules_rust clippy aspect) |
| `rustfmt.toml` + nightly rustfmt | `--config=rustfmt` (rustfmt aspect, nightly-2026-08-20) |
| `profile.release-checked` | `--config=release-checked`: `-c opt` + debug assertions + overflow checks |
| `.cargo/config.toml` `target-cpu=x86-64-v3` | `extra_rustc_flag` in `.bazelrc` |
| `profile.dev.package."*"` `opt-level = 2` | not mapped (dependencies build at opt-level 0) |
| unit tests, `tests/*.rs`, doctests | `rust_test`, `rust_doc_test`; xtask tests via `xtask_test.sh` |

## The xtask tests

xtask's tests find the root from the current directory, walk the tree and reject symlinks, and
they assume nextest's process per test. `xtask_test.sh` copies the test's declared data out of
the runfiles into a real tree and runs each test in a process of its own. Each test declares
only what it reads: every test was traced on its own with `strace` in a full copy of the
checkout.

Hermetic (cached, and rerun only when a declared input changes):

- `unit_test`: 532 of the 541 unit tests; reads the tooling files (`//:tooling`: docs, `.github`,
  `.claude` agents and skills, `lints/`, xtask fixtures, the crate manifests), never crate code.
- `unit_test_tree`: the 4 that walk the whole checkout (`workspace_is_tidy`,
  `tidy_exit_code_follows_the_result`, `findings_are_well_formed_on_this_workspace`,
  `the_rule_paths_are_in_the_dialect`): data `//:checkout`, so any edit reruns them.
- `agent_token`, `checkout`, `ci_gate_recipes`, `ratchet`, `task_claims`, `task_commands`,
  `task_passes` (12 of 13), `workflow_runners`, `workflows`, `workspace_root`: they run `git`,
  `bash`, `openssl` from `/usr/bin` and the xtask binary, on scratch repositories.
- `style_guide_examples` (9 of 11): reads `TIGER_STYLE.md`, the toolchain files and
  `crates/kernels/src` (the style guide quotes the kernels).

Ported, not hermetic (`*_rustup`, tag `rustup`, inherit `PATH`, `HOME`, `RUSTUP_HOME`,
`CARGO_HOME`): they run rustup's tools, which no Bazel input pins except through
`rust-toolchain.toml`.

- `unit_test_rustup`: 5 hook tests that run the pinned nightly's rustfmt.
- `clippy_fixtures_rustup`: all 8; run `cargo clippy` on a scratch crate.
- `style_guide_examples_rustup`: 2; run `cargo` on the style guide's code blocks.
- `task_passes_rustup`: 1; runs `cargo nextest`, whose version nothing pins: tag `external`,
  never cached.

Not ported: none. All 724 tests that `cargo nextest run --workspace --exclude taskui` runs pass
under `bazel test //...`, plus taskui's 4.

## dylint

`bazel/bazel.sh build //crates/... //xtask/... --config=dylint` runs `lints/` on every target,
like `just dylint` (which also skips taskui). `bazel/dylint/dylint.bzl` is rules_rust's clippy
aspect with the dylint driver in clippy-driver's place. The config switches the whole build to
nightly-2026-08-20 with rustc-dev, because the driver is that nightly's rustc and cannot read
stable metadata; cargo dylint does the same in its own target directory. The lint library and
the driver (`bazel/dylint/driver.rs`, which `cargo dylint` would generate) come from two more
crate_universe repositories: `lints/Cargo.lock`, and a spec for `dylint_driver`. No fingerprint
trick is needed: the library is an input of every check. Caveats: `dylint_driver`'s build script
clones rust-clippy from GitHub (not hermetic), and the library is copied to the
`lib<name>@<toolchain>.so` name the driver parses.

## Timings

Machine: 32 cores, shared; Bazel `--jobs=8`, cargo `CARGO_BUILD_JOBS=8`, nextest 8 threads.
Cargo is `just check` minus fmt and tidy (`clippy --all-targets -D warnings`, `nextest run`,
`test --doc`); Bazel is `bazel test //... --config=clippy`. Both exclude taskui. Median of 3,
warm (everything built once before), 1-minute load 5 to 28.

| Scenario | cargo + sccache | Bazel | Bazel targets rerun |
|---|---|---|---|
| no change | 15.4 s | 3.7 s | 1 of 29 (`task_passes_rustup`, never cached) |
| `touch xtask/src/tidy/text.rs` | 26.1 s | 3.2 s | 1 of 29 |
| one-line edit, `xtask/src/tidy/text.rs` | 23.7 s | 26.6 s | 18 of 29 (every xtask test) |
| one-line edit, `crates/kernels/src/update.rs` | 15.3 s | 4.8 s | 5–6 of 29: kernels' 2, `unit_test_tree`, `style_guide_examples` (+ `_rustup`) |
| fresh worktree, shared caches | 28.3 s (sccache: 14 hits, 0 misses) | 32.3 s (223 actions, all disk-cache hits; 28 of 29 test results cached) | — |
| fresh worktree, second run | — | 3.1 s | — |

Cargo reruns all 724 tests every time; the no-change floor is nextest itself. Bazel's no-change
floor is the one uncached test (~3 s); without it, under a second. Bazel's fresh worktree time is
setup, not work: a new output base re-runs crate_universe on the 634-crate lockfile and the
analysis; a restarted server on a warm output base takes 4.8 s. An xtask edit costs Bazel
slightly more than cargo: it relinks 13 test binaries and runs each test in its own process.
`--config=release-checked`, cold: 102 s, 30 of 30 pass. dylint, warm, no change: Bazel 0.4 s,
cargo 0.7 s.

## Collisions found

- **Tidy follows `bazel-*` symlinks.** Bazel's convenience symlinks at the root lead tidy's walk
  into the output base, and `workspace_is_tidy` fails. `.bazelrc` sets `--symlink_prefix=/`.
- **Tests assume nextest.** Under libtest's threads, the hook and clippy-fixture tests clash
  (pid-named scratch directories, process-wide state). Hence one process per test.
- **Exec configuration.** Bazel builds proc macros optimised, without debug assertions; cargo's
  dev profile builds them with. gpui needs `gpui_macros`' `inspector` feature (MODULE.bazel).
- **Paths.** The sandbox's deep `TMPDIR` overflows sccache's unix socket path; the output base
  inside a checkout lets `git` find the outer repository (`GIT_CEILING_DIRECTORIES`).

## Not mapped

`cargo xtask tidy`, `cargo deny`, cargo-mutants and `cargo xtask ratchet` stay on cargo. Tidy
and the ratchet read the checkout and git history, deny reads `Cargo.lock` and the advisory
database, mutants drives cargo builds; none gains from Bazel's action cache. They could become
`bazel run` targets wrapping the same binaries, or stay `just` recipes beside `bazel test`.

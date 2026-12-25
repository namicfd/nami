# ADR-20261222-2121: The gate runs on Bazel alone, and `just` is gone

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261217-0159 (point 3, "Forks are not an exception"; point 4, whose steps 4.2 and
  4.3 land here for the gate, before the lints' UI tests, the ratchet with the canonical diffs, and
  the test-integrity job have their Bazel forms; Enforcement, `ci_gate_recipes.rs`),
  ADR-20261203-0937 (Summary and points 1 and 2: of the seven jobs, `checks`, `tests` and
  `release-checked` are gone, and so is the aggregator `gate` on GitHub's runners; Consequences,
  "Two runner pools at once", the aggregator), ADR-20261204-1236 (Summary and point 1, the same
  three of the seven jobs; point 2, the caches `gate-checks`, `gate-tests` and `gate-checked`,
  which no job saves now; Consequences, "four jobs each": of the four, a push runs `lints`),
  ADR-20261204-0829 (Summary and point 1, the same three jobs; point 2, the same three caches),
  ADR-20261204-1907 (Summary and point 1, the two paths and `gate`'s choice between them; point 2,
  the job's `if:`; point 3, the 45 minutes, which are 90 on GitHub's runners; point 4, the fallback
  to the cargo path; Enforcement, `ci_gate_recipes.rs`; Consequences, the cargo path),
  ADR-20261205-0356 (Summary and points 1, 3 and 6, the two `if:`s, the fallback and `gate`'s own
  `if:`; point 2, the same three of the seven jobs; Enforcement, the same test; Consequences, the
  forks' cargo path with its three caches, and "Unset, everything returns to cargo"),
  ADR-20261205-1214 (point 1, "Deleting it returns every job to cargo"; point 2, the forms of the
  forks' gate and of check-pr, and the recipe for the lints' UI tests; point 8, the aggregator
  `gate`; point 11.1, the cargo steps of the macOS jobs; Enforcement, `ci_gate_recipes.rs`;
  Consequences, cargo as "the path back"), ADR-20261209-2357 (Enforcement, the determinism hash in
  `gate (tests)` and `gate (bazel)`: it is `//:determinism` in `gate`), ADR-20261217-0004
  (Enforcement, point 7: the viewer's render tests run in `gate`), ADR-20261204-1031 (point 5 and
  its Enforcement, `cargo xtask deny` and `just deny`; point 6, the `just` jobs and the stop hook's
  `just check dylint`), ADR-20261205-1211 (points 1 and 3, and Enforcement: a checkout without
  `MODULE.bazel` has no gate and fails), ADR-20261217-0827 (points 1 to 3, Enforcement and
  Consequences, the `bare metal` job), ADR-0003 (Enforcement, CI's `bare-metal` job and `just
  bare-metal`), ADR-20261129-1827 (point 7, how the acceptance tests run), ADR-0006 (the table of
  tools, the warnings policy and Enforcement: the gate's commands, `just check` and `just
  check-full`), ADR-0009 (the gate's commands, `just check`), ADR-0019 (the stop gate's command),
  ADR-0033 (points 6 and 8, `just fmt`, `just fmt-check` and `just check`), ADR-20261222-1807
  (point 2, the `just` recipes; Enforcement, `ci_gate_recipes.rs`, for whose test
  `ci_gate_runs_check_full` in `xtask/tests/workflows.rs` now stands)
- Summary: CI's gate is one job, `gate`, which runs `bazel/check-full.sh` for every pull request and
  merge group, forks included, and then check-pr, which runs a task's acceptance tests through
  Bazel. The determinism hash is the Bazel test `//:determinism`. The cargo gate jobs, the job
  `bare metal`, the `justfile` and the stop hook's `just` path are deleted. There is no way back to
  cargo but a revert.
- Changed: 2026-12-25, #1283, ruled by the maintainer: point 3 and Enforcement, the script has
  three parts and the macOS gate names the hash (ADR-20261222-1807)

## Context

ADR-20261217-0159 made Bazel the source of truth and ordered the removal of the cargo check path:
first the missing Bazel forms, then CI's cargo forms (#946), then the local ones (#947). Until
now every check of the gate was written twice, as `just` recipes in three cargo jobs and as Bazel
targets in `gate (bazel)`, with a variable to choose, an aggregator that accepted either path, and
about 3,500 lines of tests that kept the two in step. Two checks in the Bazel job still built with
cargo: the determinism hash (#945) and check-pr's acceptance run. The second used nextest, whose
120 s limit killed a test that the gate itself lets finish (#1085).

The maintainer ruled on 2026-12-22, in the work order that simplifies the project's tooling, that
the cargo path goes now and that the two checks move to Bazel. For #1085 they chose option 2: check-pr
runs the acceptance tests through Bazel, the limit in `.config/nextest.toml` does not change, and
ADR-0042's split gate is not built for this. The same work order leaves the lints' UI tests, the
ratchet and the nightly's cargo-gamma on cargo for now.

## Decision

1. **`gate` is one job, on Bazel alone.** It runs for every pull request and merge group:
   `bazel/check-full.sh --config=ci`, the check that `RESULTS_VERSION` follows the hashes
   (ADR-20261217-0324), and check-pr. It keeps the name `gate`, so the ruleset need not change for
   it. `gate (checks)`, `gate (tests)`, `gate (release-checked tests)` and the aggregator are
   deleted, and so are the cargo steps of `gate (macOS arm64)`, `taskui (macos)` and
   `viewer (macos)`.
2. **`NAMI_BAZEL_RUNNER` only names a runner.** While it is set, a pull request from this
   repository and a merge group run at home. Without it, and always for a fork's pull request, the
   same commands run on `ubuntu-latest`, without the host's cache. This is ADR-20261217-0159,
   point 5, in force: a fault in Bazel has no switch back. It is fixed or reverted.
3. **The determinism hash is a Bazel test.** `//:determinism` runs the canonical problem set twice
   with the examples that Bazel built, and compares both runs with `crates/solver/determinism.txt`.
   It lies in `//...`, so the stop gate and CI's gate run it; the macOS gate names it, in the dev
   and the release profile. `bazel run //:determinism_write` writes the file. The hashes did not
   change.
4. **check-pr runs a task's acceptance tests through Bazel.** It runs every Bazel test target that
   may hold a name, in the configuration of the gate's first part, and each must pass. It then
   looks in the targets' logs for the line that says that the test of exactly that name passed. A
   name that no test has, or whose test is ignored, fails, as before. The tests of `lints/` run
   through cargo until they have a Bazel form. `cargo xtask task test <id>` does the same.
5. **The bare-metal build has no job of its own.** `//bazel:bare_metal`, which
   `bazel/check-full.sh` names, builds `base` and `kernels` for the target without `std`
   (ADR-0003). `bare metal` leaves the ruleset's required checks before this change merges.
6. **`just` is gone:** the `justfile`, `cargo xtask way-out`, `cargo xtask test`, `cargo xtask
   deny`, and `just`, cargo-nextest and cargo-deny among the pins of
   `.github/actions/setup/action.yml`. The stop gate is `bazel/check.sh` in every checkout; one
   without `MODULE.bazel` fails. The sentence of ADR-0033, point 8, still ends each failure that
   the stop hook, tidy, the determinism check and test-integrity report.

## Enforcement

- Points 1, 2 and 4: `xtask/tests/workflows.rs`. `ci_gate_runs_check_full` pins the job's `if:`,
  its step to the letter and the script's three parts;
  `ci_gate_checks_the_passes_with_bazel_s_xtask` and
  `ci_gate_checks_the_results_version_increment` pin the two steps after it.
  `xtask/tests/workflow_runners.rs` pins the `runs-on:` line.
- Point 3: `ci_gate_reruns_the_determinism_hash`, in the same file, which pins the command of
  `//:determinism` and its data to the letter.
- Point 4: `xtask/tests/task_passes.rs`, with a fake Bazel, and the unit tests of
  `xtask/src/task/acceptance.rs`. That the wrappers print libtest's lines is what every acceptance
  run rests on: without them it fails.
- Point 5: `ci_gate_builds_the_no_std_crates_for_bare_metal`.
- Point 6: `a_missing_bazelisk_fails_the_stop` in `xtask/tests/checkout.rs`. Nothing refuses a new
  `justfile`; review does.

## Consequences

- **What is loosened:**
  - There is no way back to a cargo gate. If Bazel itself breaks, every pull request waits for the
    fix or the revert. ADR-20261217-0159 decided this.
  - No pull request's check builds the whole workspace with cargo, the known gap of
    ADR-20261217-0159, Consequences. Miri and cargo-gamma build with it after the merge.
  - A passing result that Bazel has cached counts for an acceptance test and for the determinism
    hash, as it does for the rest of the gate. Before, check-pr ran the tests anew each time, and
    each run of the gate ran the problem set twice. A cached result is of the same inputs, but
    the same-seed rerun now happens only when an input changes.
  - An acceptance test has Bazel's limit, not 120 s.
  - A format, clippy, rustdoc or test failure no longer ends with the sentence of ADR-0033,
    point 8, as it did under `just`. Under `bazel/check.sh` these failures do not; the stop hook,
    which runs that script, still ends with it (point 6).
  - Tidy's `cross-ref` no longer reports a citation, below `docs/`, of the three deleted commands
    and the three deleted files named at the end of this section.
  - `bare metal` is no longer a required check of its own (point 5).
  - `gpui-apps.yml` no longer runs for a change to `.config/**` or `.github/actions/setup/**` alone:
    both of its path filters, `pull_request` and `push`, drop the two. Only the deleted cargo
    steps read them. Neither of its jobs is a required check.
  - Tests of the tooling are deleted: `xtask/tests/ci_gate_recipes.rs` and most of
    `xtask/tests/workflows.rs`. They held the cargo jobs, the `justfile` and the Bazel job in
    step, and read which commands of a workflow, a recipe or a script run the tests, so that no
    such step could be skipped or fail unseen. For `gate` the pins under Enforcement stand in
    their place, and the macOS and mutation jobs keep checks of their own. No test looks any more
    for a step in another job, an action or a script that runs the workspace's tests.
- **`.config/nextest.toml` has no gate that reads it.** It stays as it is, by the ruling, for whoever
  runs nextest by hand.
- **On GitHub's runners the gate builds cold.** A fork's pull request, and every run while
  `NAMI_BAZEL_RUNNER` is unset, downloads the toolchains and builds from nothing, with 90
  minutes to do it. Nothing has measured that yet. A merge group must also end within the queue's
  60 minutes (ADR-20261206-1739).
- **What stays on cargo** in CI: `lints (UI tests)`, `test integrity`, the ratchet's jobs with
  the canonical diffs, Miri, cargo-gamma, the post-merge job
  `determinism (x86-64)`, which builds the problem set otherwise than the gate does, and the jobs
  that only run a tool of ADR-20261217-0159, point 3. #946 stays open for the checks among them.
- **One script more may be executable, and one less** (`xtask/src/tidy/executables.rs`,
  ADR-20261222-1448, point 3): `bazel/determinism_write.sh`, which `bazel run
  //:determinism_write` runs, is listed, and `bazel/measure.sh`, which compared the two paths, is
  deleted.
- **The rustdoc check keeps its Bazel form alone:** the `_rustdoc` targets, which `//...`
  builds. The recipe `just doc`, its cargo form, goes with the `justfile`.
- **A crate's, an app's and a tool's tests keep a `TMPDIR` that is a symbolic link,** as
  `cargo xtask test` gave them and their doctests: `bazel/crate_test.sh` gives it now
  (ADR-20261217-0423).
- **Other ADRs and the active plans still name the `justfile`, a recipe or a job of the cargo path
  in passing,** such as ADR-20261215-1734's `just check`. Where one says `gate (bazel)`, the job is
  now `gate`. Those names are of their time: `bazel/README.md`, Commands, lists the command of each
  check. Tidy's `cross-ref` lets every file below `docs/`, runbooks and playbooks included, go on
  naming the deleted commands `deny`, `test` and `way-out` of `cargo xtask`, and the deleted files
  `bazel/measure.sh`, `xtask/src/deny.rs` and `xtask/tests/ci_gate_recipes.rs`
  (`xtask/src/tidy/docs.rs`): the older ADRs cite them.
- **The runner image** no longer needs `just`, cargo-nextest or cargo-deny for any job.

## Alternatives considered

- **Wait until every check has its Bazel form,** as ADR-20261217-0159, step 4.2, had it. The gate
  would stay written twice for the sake of jobs that do not run it.
- **Keep an aggregator `gate` beside a Bazel job.** One job needs no job that sums it up, and the
  ruleset's name can be the job's own.
- **Raise nextest's limit, or split the gate** (#1085, options 1 and 3). The maintainer chose
  option 2: one runner and one limit for the same test.
- **Select the acceptance tests with `--test_arg`.** Each selection is a different action to Bazel,
  so the gate's results would not count and every test would run twice.

## Evidence

- The maintainer's rulings of 2026-12-22: the work order, and the comment on #1085.
- #1085: `//crates/solver:burgers_reference_test` took about 211 s in the gate and was killed at
  120 s by nextest in the same run.
- `bazel run //:determinism_write` on this change's tree left every hash line of
  `crates/solver/determinism.txt` as it was.

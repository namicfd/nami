# ADR-20261216-0922: The lint cases of one directory share a run of `xtask dylint`

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the End to end row, (b) and (c): each base UI case that reports an
  error no longer gets a run of the head's `cargo xtask dylint` of its own, but one with the other
  cases planted in its directory)
- Summary: The end-to-end check plants the base UI cases that report an error together, each at
  its drawn placement and never two at one path, one run of the head's `cargo xtask dylint` for
  each directory of a crate that they are planted in, such as `crates/solver/examples`, and
  judges each planting on what its run reports at its own path. The probe, alone in a crate's
  `tests/`, and each case that reports no error still get a run of their own. `cargo xtask
  dylint` passes `--keep-going`, so that a case that fails does not stop cargo before the
  others. Every placement and every comparison stays. Point 3 says what a run's exit still
  shows, and what it shows no longer.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends, the Context and point 1 cite
  ADR-0022's End to end row
- Changed: 2026-12-25, #1300, ruled by the maintainer: point 4, what
  `nami_recursion` does at a call into another crate

## Context

The end-to-end check (ADR-0022, point 3) plants each base UI case with a random name in a crate of
the head tree, and the probe in a crate's `tests/`. Until now it planted them one at a time in one
scratch copy, and after each planting ran the head's `cargo xtask dylint`, which checks the whole
workspace. On 54fed7a the base has 53 cases, so a ratchet run makes 54 whole-workspace dylint
runs, and the canonical lint diff's test, which makes two ratchet runs, makes 108. Every new case
adds two more. The same step runs in the required `ratchet` of every pull request that changes
something below `lints/` (#669).

ADR-20261204-1253, point 5 (#410, merged as #895), solved the same problem for the tidy
corpus: many plantings in one copy, one `tidy --root` per copy, and each planting judged on its
copy's runs at its own path. Nothing did the same for the lint cases. Changing how the ratchet
gathers its evidence is a policy change, so this ADR decides it.

## Decision

1. **The plantings of one directory that report an error share a run.** `observe` puts each base
   UI case that reports an error (point 3), and the probe, at the placement `plan` draws for it,
   in the first shared run whose plantings are all in its directory, such as
   `crates/solver/examples`, and none at its path, and opens a new one when none fits. It plants a
   run's plantings in the scratch copy of the head tree, runs the head's `cargo xtask dylint`
   once, and takes them out again, the last first. Each run records the plantings it held
   (`Run::covers`). The placements are drawn as before, so every placement stays. A planted name
   is `r` and 8 random hex digits, so two plantings share a path almost never, and there is one
   shared run for each directory that a case is planted in.
2. **Each planting is judged on its run, with today's comparisons.** The head's run must report
   at the planting's own path each diagnostic that the base's library reports on the case's own
   compilation in the case's own file, at the same line, column and level; on the probe, each
   one the base reports on it, as a finding at `xtask/src/dylint.rs`. A run whose exit code
   disagrees with the errors it printed shows nothing, and fails the step for each planting it
   holds. The judge also fails the step when a drawn planting has no run that holds it, or more
   than one; when a run holds a planting that the seed does not draw, plantings of two
   directories, or two at one path; when a case that reports no error is in a run that holds
   another planting; and when no drawn planting is judged on a recorded run.
3. **A run's exit is one directory's, and a case that reports no error runs alone.** A run's
   exit must agree with its errors: 0 with none, an error code with some. That check stands
   against output that reports an error and still exits 0, as from an `xtask dylint` that drops
   the status of a cargo call, or a lint that resets the compiler's error count (ADR-0022, the
   `reset_err_count` row). On its own run, each planting showed that its errors fail the run.
   - **A shared run shows that for each of its plantings** only while nothing splits their
     exits. Cargo selects targets by package, by kind, and by name or name pattern, so an
     `xtask dylint` that made a call of its own for the benchmarks and integration tests, or one
     per member, and dropped its status, would let the errors of another planting in the run
     explain the run's error exit. So a shared run holds the plantings of one directory of one
     crate only: one kind of one package, which a split by package or by kind never divides. The
     probe is the only planting in a crate's `tests/`, so it has a run of its own.
   - **What the shared exit no longer shows:** an `xtask dylint` that split the targets of one
     directory over calls of their own, by name or by a name pattern such as
     `--example 'r[0-7]*'`, and dropped the status of some of those calls but not of all, could
     hide one planting's error behind another's in its run, which the planting's own run would
     have shown. Today's `xtask dylint` makes one call with `--all-targets`, which
     `the_lints_skip_only_taskui` pins word for word. Likewise a lint that, in some planted
     crates but not in others, reset the error count or exited the compiler with 0 after its
     errors: that needs a name that ADR-0022 refuses in new lint code (`dcx`,
     `reset_err_count`, `process`), and is the deliberate kind. A lint that does it in every
     crate still makes every run exit 0 beside its errors, which fails the step.
   - **A case that reports no error runs alone.** A case reports an error when the base's
     `.stderr` locates one in the case's own file, the only file that is planted; the observer
     and the judge read the same base cases, so they agree. The probe always reports one: the
     judge gives no verdict on a base whose library reports no error on it. A case that reports
     no error showed on its own run that the run's exit agrees with what the head reports on
     that case alone: 0 when nothing there is an error, and an error code without an error
     diagnostic, which fails the step, when the run broke on it, as when a lint panics on the
     case. In a run with others that report errors, their errors would explain any error exit.
     So each such case keeps a run of its own: 11 of the 53 cases on 54fed7a.
4. **What a lint reports needs no run of its own.** Cargo compiles each planted case as a crate
   of its own: an example, a benchmark, or for the probe an integration test. Its only
   dependencies are the library of the crate it is planted in and that crate's dependencies and
   dev-dependencies, and no planting changes them, since nothing is planted in a `src/` or a
   manifest. So the compiler shows a lint only the case's own crate and those dependencies. From
   a call into another crate, `nami_recursion` goes on only to functions of the case's own crate,
   never to another planting. A `mod name;` in a case resolves beside its planting, and no module
   name is `r` and 8 hex digits. The tidy corpus has a test for a case that reads the tree
   (ADR-20261204-1253, point 5); no lint case reads another planting, and none needs such a
   test. A lint that read another planted file from disk is the deliberate kind (ADR-0022,
   point 4). If a shared run ever makes a case report something else, it fails hard as a
   finding, and is fixed then (ADR-20261204-1959).
5. **`cargo xtask dylint` passes `--keep-going`.** Without it, cargo starts no new target once
   one has failed, and most UI cases fail by design: their lints deny, and 42 of the 53 on
   54fed7a report an error. In a shared run most of a directory's cases would then not be
   compiled, and which ones would depend on the order of the jobs. The flag selects no other
   target and changes no diagnostic. With it, `just dylint` on code with errors checks every
   target and reports every error, instead of stopping at the first. A head that drops it fails
   end to end, with a finding at each case it no longer reports, which says that the PR changes
   which code dylint checks. That is true.
6. **What loosens or could loosen a safeguard,** in plain words:
   - **The shared run:** a planting is judged on a run over a tree that holds the other
     plantings. By point 4 the only way left for that to hide a loosening is head code whose
     report on one planted crate depends on another planting, which is deliberate.
   - **The shared exit:** by point 3, a run's exit is one directory's, and a case that reports
     no error keeps its own run. What it no longer shows is an `xtask dylint` that splits the
     targets of one directory over calls of their own, by name or name pattern, and drops some
     of their statuses, and a lint that resets the error count or exits the compiler with 0 in
     some crates only, which ADR-0022 refuses by name.
   - **Fewer runs:** no placement is thinned; every case is planted at its random placement
     and judged there, as before.
   - **A head without `--keep-going`:** fails; it never passes.

## Enforcement

- Points 1 to 3: `drawn_plantings`, `shared_runs`, `reports_an_error`, `observe`, `Dylint::run`,
  `cases_step`, `judge_plantings`, `run_problem` and `judge_dylint` in
  `xtask/src/ratchet/lint.rs`; `plan` is unchanged. Tests:
  `plantings_of_one_directory_share_a_run_unless_they_clash`,
  `a_case_without_an_error_runs_alone`, `a_case_reports_an_error_only_in_its_own_file` and
  `a_shared_run_judges_each_planting_at_its_own_path` in `lint.rs`; in `xtask/tests/ratchet.rs`,
  `the_judge_checks_the_plantings_each_dylint_run_covers`, which asserts one run for two examples
  of a crate and one for the probe, and that the judge refuses each kind of tampered record that
  point 2 names, except a case that reports no error beside another planting;
  `a_case_without_an_error_gets_a_dylint_run_of_its_own`, which asserts a run of its own for a
  case that reports no error, and that the judge refuses observations that plant it beside a case
  of its directory; and `a_dylint_that_drops_the_exit_of_integration_tests_is_no_verdict`, which
  gives no verdict on a head whose `xtask dylint` exits 0 beside the probe's errors while its
  examples' run exits with an error. The end-to-end tests that ADR-0022's Enforcement names run
  unchanged, but for `the_probe_is_judged_in_tests`, which builds its runs with `covers` and
  passes the planting to `judge_dylint`.
- Point 4: no mechanism; a shared run that changes a case's report is a finding, as the tidy
  corpus's shared copies are.
- Point 5: `arguments` in `xtask/src/dylint.rs`, pinned word for word by
  `the_lints_skip_only_taskui`. The fake cargo of `xtask/tests/ratchet.rs` stops after the
  first file it reports on unless `--keep-going` is given, as cargo does. With the flag taken
  out of `arguments`, 1 of the 57 tests of `xtask/tests/ratchet.rs` that run by default fails:
  `the_judge_checks_the_plantings_each_dylint_run_covers`, the only one whose base has two
  cases that report an error in one directory, and so the only one in which a run of
  `xtask dylint` holds two plantings.

## Consequences

- **At most 24 dylint runs instead of 54 per ratchet run** below `lints/` on 54fed7a: the 36
  example cases and 6 benchmark cases that report an error go in at most 12 runs over the 6
  crates, the probe in one, and the 11 cases that report no error in one each. The canonical
  lint diff's test went from 483 s to 372 s, run back to back on one loaded machine
  (Evidence). A new case that reports an error adds a run only when it is the first in its
  directory; one that reports none adds one.
- **Observations format 6.** A `dylint` run now records the plantings it held, so a judge
  refuses observations recorded before this change, and the other way round.
- **`just dylint` on code with errors takes longer and says more:** it checks to the end.
- **Known gaps:**
  - a head lint could now find the other planted files on disk while it lints a case, which it
    could not when each case was planted alone. Using them to report less is the deliberate
    kind (point 4), as for the tidy corpus's shared copies (ADR-20261204-1253, point 8); the
    random names and placements still harden against it.
  - what a shared run's exit no longer shows (point 3): an `xtask dylint` that splits the
    targets of one directory over calls of their own, by name or name pattern, and drops some
    of their statuses; and a lint that resets the error count or exits the compiler with 0 in
    some planted crates only, which ADR-0022 refuses by name.

## Alternatives considered

- **All cases in one run.** The errors of a case in one directory would explain an error exit
  that another directory's call dropped, and a case that reports no error would lose what its
  own run showed (point 3).
- **One run per kind of target** (examples, benchmarks, integration tests). Fewer runs, but a
  call of its own for each member, whose status it dropped, would hide behind another member's
  errors.
- **One shared run for the cases that report no error.** Its exit would show that each of them
  passes only while none of them reports an error once planted. Two of the 11 do on 54fed7a,
  `test_gate_in_macro_module` and `test_gate_limit_trace_at`: they declare a module whose file
  is not planted beside them, which rustc reports as E0583. That run would always exit with an
  error, and show nothing about the other 9.
- **A run of its own for every case, as before.** It shows each case's exit whatever the calls
  of `xtask dylint`, at 54 runs per ratchet run, the cost #669 is about.
- **A run of its own for the cases that read across items or crates,** as #669 proposed. No
  lint case reads another planting (point 4), and no mechanical test, like the tidy corpus's
  absent root, picks such a case out. Running the 19 `nami_recursion` cases alone would add
  runs for no evidence.
- **The ratchet passes `--keep-going` itself.** The ratchet runs the head's
  `cargo xtask dylint` as a developer does, and it takes no arguments. Cargo 1.100 has no
  configuration key or environment variable for keep-going, only the flag, so the ratchet would
  have to wrap cargo, and would then judge a command that is not the head's.
- **Cap the lints at `warn` in the shared run,** so that nothing fails. The judge compares
  levels, so that would drop the level from what the run shows.

## Evidence

- **Cargo without `--keep-going`:** a package with 12 examples that each fail to type-check:
  `cargo check --all-targets -j 1` reports an error in 1 of them, and with `--keep-going` in 12
  (cargo 1.100.0, 2026-12-16). With `CARGO_BUILD_KEEP_GOING=true`, or with
  `--config build.keep-going=true`, it reports 1, and the latter warns "unused config key
  `build.keep-going`".
- **Counts** on 54fed7a: 53 base UI cases, 19 of them for `nami_recursion`, 8 of all 53 test
  harnesses, and 11 that report no error in their own file, 2 of them test harnesses, plus the
  probe: 54 plantings, drawn over 6 crates. `rustc --edition 2024` on
  `test_gate_in_macro_module.rs` and `test_gate_limit_trace_at.rs` alone, each with `--test` as
  it is planted, reports E0583.
- **Times** of the canonical lint diff's test (`cargo test --locked -p xtask --test ratchet --
  --ignored canonical_new_lint_passes_as_additive`, `finished in`), on the maintainer's
  machine under `nice -n 19` with 8 build jobs and the test binary built, one run each, back
  to back at a load average of 19 to 23 from other work (2026-12-16): 483.3 s on 54fed7a (the
  pull request's ratchet run 246 s, the merge group's 236 s), and 371.7 s with this change
  (183 s and 188 s). Alone, at another hour of that day, 54fed7a took 370.1 s. Both give
  `ratchet: pass (additive)` twice, with the same summary line for line but the placement
  seed, which comes from the base and the head tree, and the heads differ. The rest of the
  ratchet (the head's build, the lint library's builds, the tidy corpus) is what remains.

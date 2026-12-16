# ADR-20261216-0922: The lint cases that report an error share one run of `xtask dylint`

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-20261203-0211 (point 1 (b) and (c): each base UI case that reports an error, and
  the probe, no longer gets a run of the head's `cargo xtask dylint` of its own)
- Summary: The end-to-end check plants every base UI case that reports an error, and the probe,
  in the one scratch copy of the head tree at once, each at its drawn placement and never two at
  one path, runs the head's `cargo xtask dylint` once, and judges each planting on what that run
  reports at its own path. Each case that reports no error still gets a run of its own, so that
  its run's exit shows what it showed before. `cargo xtask dylint` passes `--keep-going`, so
  that a case that fails does not stop cargo before the others. Every placement and every
  comparison stays.

## Context

The end-to-end check (ADR-0022, point 3, as ADR-20261203-0211, point 1, reads it) plants each
base UI case with a random name in a crate of the head tree, and the probe in a crate's
`tests/`. Until now it planted them one at a time in one scratch copy, and after each planting
ran the head's `cargo xtask dylint`, which checks the whole workspace. On 54fed7a the base has
53 cases, so a ratchet run makes 54 whole-workspace dylint runs, and the canonical lint diff's
test, which makes two ratchet runs, makes 108. Every new case adds two more. The same step runs
in the required `ratchet` of every pull request that changes something below `lints/` (#669).

ADR-20261204-1253, point 5 (#410, merged as #895), solved the same problem for the tidy
corpus: many plantings in one copy, one `tidy --root` per copy, and each planting judged on its
copy's runs at its own path. Nothing did the same for the lint cases. Changing how the ratchet
gathers its evidence is a policy change, so this ADR decides it.

## Decision

1. **The plantings that report an error share a run.** `observe` puts each base UI case that
   reports an error (point 3), and the probe, at the placement `plan` draws for it, in the first
   shared run that holds no planting at its path or at a directory above or below it, and opens
   a new one when none fits, as `corpus::copies` does. It plants a run's plantings in the
   scratch copy of the head tree, runs the head's `cargo xtask dylint` once, and takes them out
   again, the last first. Each run records the plantings it held (`Run::covers`). The placements
   are drawn as before, so every placement of ADR-20261203-0211 stays. A planted name is `r` and
   8 random hex digits, so two plantings share a path almost never, and there is one shared run.
2. **Each planting is judged on its run, with today's comparisons.** The head's run must report
   at the planting's own path each diagnostic that the base's library reports on the case's own
   compilation in the case's own file, at the same line, column and level; on the probe, each
   one the base reports on it, as a finding at `xtask/src/dylint.rs`. A run whose exit code
   disagrees with the errors it printed shows nothing, and fails the step for each planting it
   holds. The judge also fails the step when a drawn planting has no run that holds it, or more
   than one; when a run holds a planting that the seed does not draw, or two at one path; when
   a case that reports no error is in a run that holds another planting; and when no drawn
   planting is judged on a recorded run.
3. **A case that reports no error runs alone, as before.** A case reports an error when the
   base's `.stderr` locates one in the case's own file, the only file that is planted; the
   observer and the judge read the same base cases, so they agree. The probe always reports
   one: the judge gives no verdict on a base whose library reports no error on it. A run's exit
   must agree with its errors, 0 with none and an error code with some. For a planting that
   reports errors, a shared run shows what its own run showed: the comparison of point 2 asks
   for its errors at its own path, a crate with an error fails as it would alone, and a run
   with an error must exit with an error code, as its own run had to. A case that reports no
   error showed on its own run that the run's exit agrees with what the head reports on that
   case alone: 0 when nothing there is an error, and an error code without an error diagnostic,
   which fails the step, when the run broke on it, as when a lint panics on the case. In a
   shared run, the other plantings' errors would explain any error exit. So each such case
   keeps a run of its own: 11 of the 53 cases on 54fed7a.
4. **What a lint reports needs no run of its own.** Cargo compiles each planted case as a crate
   of its own: an example, a benchmark, or for the probe an integration test. Its only
   dependencies are the library of the crate it is planted in and that crate's dependencies and
   dev-dependencies, and no planting changes them, since nothing is planted in a `src/` or a
   manifest. So the compiler shows a lint only the case's own crate and those dependencies. A
   call into another crate, which `nami_recursion` reads as the end of a path, never reaches
   another planting. A `mod name;` in a case resolves beside its planting, and no module name
   is `r` and 8 hex digits. The tidy corpus has a test for a case that reads the tree
   (ADR-20261204-1253, point 5); no lint case reads another planting, and none needs such a
   test. A lint that read another planted file from disk is the deliberate kind (ADR-0022,
   point 4). If a shared run ever makes a case report something else, it fails hard as a
   finding, and is fixed then (ADR-20261204-1959).
5. **`cargo xtask dylint` passes `--keep-going`.** Without it, cargo starts no new target once
   one has failed, and most UI cases fail by design: their lints deny, and 42 of the 53 on
   54fed7a report an error. In a shared run most cases would then not be compiled, and which
   ones would depend on the order of the jobs. The flag selects no other target and changes no
   diagnostic. With it, `just dylint` on code with errors checks every target and reports every
   error, instead of stopping at the first. A head that drops it fails end to end, with a
   finding at each case it no longer reports, which says that the PR changes which code dylint
   checks. That is true.
6. **What loosens or could loosen a safeguard,** in plain words:
   - **The shared run:** a planting is judged on a run over a tree that holds the other
     plantings. By point 4 the only way left for that to hide a loosening is head code whose
     report on one planted crate depends on another planting, which is deliberate.
   - **The shared exit:** by point 3, a planting that reports errors shows in the shared run
     what its own run showed, and a case that reports none keeps its own run.
   - **Fewer runs:** no placement is thinned; every case is planted at its random placement
     and judged there, as before.
   - **A head without `--keep-going`:** fails; it never passes.

   None of these removes evidence that the ratchet gathers today.

## Enforcement

- Points 1 to 3: `drawn_plantings`, `shared_runs`, `reports_an_error`, `observe`,
  `Dylint::run`, `cases_step`, `judge_plantings`, `run_problem` and `judge_dylint` in
  `xtask/src/ratchet/lint.rs`; `plan` is unchanged. Tests:
  `plantings_share_a_run_unless_they_clash`, `a_case_without_an_error_runs_alone`,
  `a_case_reports_an_error_only_in_its_own_file` and
  `a_shared_run_judges_each_planting_at_its_own_path` in `lint.rs`;
  `the_judge_checks_the_plantings_each_dylint_run_covers` in `xtask/tests/ratchet.rs`, which
  asserts one run for the case and the probe, and that the judge refuses each kind of tampered
  record that point 2 names, except a case that reports no error beside another planting; and
  `a_case_without_an_error_gets_a_dylint_run_of_its_own` there, which asserts a run of its own
  for a case that reports no error, and that the judge refuses observations that plant it
  beside the others. The end-to-end tests that ADR-20261203-0211 names run on the shared run
  unchanged, but for `the_probe_is_judged_in_tests`, which builds its runs with `covers` and
  passes the planting to `judge_dylint`.
- Point 4: no mechanism; a shared run that changes a case's report is a finding, as the tidy
  corpus's shared copies are.
- Point 5: `arguments` in `xtask/src/dylint.rs`, pinned word for word by
  `the_lints_skip_only_taskui`. The fake cargo of `xtask/tests/ratchet.rs` stops after the
  first file it reports on unless `--keep-going` is given, as cargo does. With the flag taken
  out of `arguments`, 16 of the 55 tests there that run by default fail: those that expect the
  head's `xtask dylint` to report both the case and the probe.

## Consequences

- **12 dylint runs instead of 54 per ratchet run** below `lints/` on 54fed7a (one shared, and
  one for each of the 11 cases that report no error), and 24 instead of 108 in the canonical
  lint diff's test, which went from 370 s to 248 s (Evidence). A new case that reports an error
  no longer adds a run; one that reports none still does.
- **Observations format 6.** A `dylint` run now records the plantings it held, so a judge
  refuses observations recorded before this change, and the other way round.
- **`just dylint` on code with errors takes longer and says more:** it checks to the end.
- **Known gap:** a head lint could now find the other planted files on disk while it lints a
  case, which it could not when each case was planted alone. Using them to report less is the
  deliberate kind (point 4), as for the tidy corpus's shared copies (ADR-20261204-1253,
  point 8); the random names and placements still harden against it.

## Alternatives considered

- **All cases in one run.** A case that reports no error would then lose what its own run
  showed (point 3).
- **One shared run for the cases that report no error.** Its exit would show that each of them
  passes only while none of them reports an error once planted. Two of the 11 do on 54fed7a,
  `test_gate_in_macro_module` and `test_gate_limit_trace_at`: they declare a module whose file
  is not planted beside them, which rustc reports as E0583. That run would always exit with an
  error, and show nothing about the other 9.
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
- **One run per crate or per directory.** More runs, and no more evidence.

## Evidence

- **Cargo without `--keep-going`:** a package with 12 examples that each fail to type-check:
  `cargo check --all-targets -j 1` reports an error in 1 of them, and with `--keep-going` in 12
  (cargo 1.100.0, 2026-12-16). With `CARGO_BUILD_KEEP_GOING=true`, or with
  `--config build.keep-going=true`, it reports 1, and the latter warns "unused config key
  `build.keep-going`".
- **Counts** on 54fed7a: 53 base UI cases, 19 of them for `nami_recursion`, 8 of all 53 test
  harnesses, and 11 that report no error in their own file, plus the probe: 54 plantings,
  drawn over 6 crates. `rustc --edition 2024` on `test_gate_in_macro_module.rs` and
  `test_gate_limit_trace_at.rs` alone, each with `--test` as it is planted, reports E0583.
- **Times** of the canonical lint diff's test (`cargo test --locked -p xtask --test ratchet --
  --ignored canonical_new_lint_passes_as_additive`, `finished in`), on the maintainer's
  machine under `nice -n 19` with 8 build jobs, one run each: 370.1 s on 54fed7a (the pull
  request's ratchet run 208 s, the merge group's 162 s), and 247.7 s with this change (125 s
  and 122 s). Both give `ratchet: pass (additive)` twice, with the same summary line for line
  but the placement seed, which comes from the base and the head tree, and the heads differ.
  The rest of the ratchet (the head's build, the lint library's builds, the tidy corpus) is
  what remains.

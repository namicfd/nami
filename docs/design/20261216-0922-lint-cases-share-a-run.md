# ADR-20261216-0922: The lint cases are planted together, in one run of `xtask dylint`

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-20261203-0211 (point 1 (b) and (c): each base UI case, and the probe, no longer
  gets a run of the head's `cargo xtask dylint` of its own)
- Summary: The end-to-end check plants every base UI case and the probe in the one scratch copy
  of the head tree at once, each at its drawn placement and never two at one path, runs the
  head's `cargo xtask dylint` once, and judges each planting on what that run reports at its own
  path. `cargo xtask dylint` passes `--keep-going`, so that a case that fails does not stop
  cargo before the others. Every placement and every comparison stays.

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

1. **The plantings share a run.** `observe` puts each base UI case and the probe, at the
   placement `plan` draws for it, in the first run that holds no planting at its path or at a
   directory above or below it, and opens a new run when none fits, as `corpus::copies` does.
   It plants a run's plantings in the scratch copy of the head tree, runs the head's
   `cargo xtask dylint` once, and takes them out again, the last first. Each run records the
   plantings it held (`Run::covers`). The placements are drawn as before, so every placement
   of ADR-20261203-0211 stays. A planted name is `r` and 8 random hex digits, so two plantings
   share a path almost never, and there is one run.
2. **Each planting is judged on its run, with today's comparisons.** The head's run must report
   at the planting's own path each diagnostic that the base's library reports on the case's own
   compilation in the case's own file, at the same line, column and level; on the probe, each
   one the base reports on it, as a finding at `xtask/src/dylint.rs`. A run whose exit code
   disagrees with the errors it printed shows nothing, and fails the step for each planting it
   holds. The judge also fails the step when a drawn planting has no run that holds it, or more
   than one; when a run holds a planting that the seed does not draw, or two at one path; and
   when a recorded run holds no drawn planting.
3. **No case runs alone.** Cargo compiles each planted case as a crate of its own: an example,
   a benchmark, or for the probe an integration test. Its only dependencies are the library of
   the crate it is planted in and that crate's dependencies and dev-dependencies, and no
   planting changes them, since nothing is planted in a `src/` or a manifest. So the compiler
   shows a lint only the case's own crate and those dependencies. A call into another crate,
   which `nami_recursion` reads as the end of a path, never reaches another planting. A `mod name;` in a case resolves beside its planting,
   and no module name is `r` and 8 hex digits. The tidy corpus has a test for a case that
   reads the tree (ADR-20261204-1253, point 5); no lint case reads another planting, and none
   needs such a test. A lint that read another planted file from disk is the deliberate kind
   (ADR-0022, point 4). If a shared run ever makes a case report something else, it fails
   hard as a finding, and is fixed then (ADR-20261204-1959).
4. **`cargo xtask dylint` passes `--keep-going`.** Without it, cargo starts no new target once
   one has failed, and most UI cases fail by design: their lints deny, and 42 of the 53 on
   54fed7a report an error. In a shared run most cases would then not be compiled, and which
   ones would depend on the order of the jobs. The flag
   selects no other target and changes no diagnostic. With it, `just dylint` on code with errors
   checks every target and reports every error, instead of stopping at the first. A head that
   drops it fails end to end, with a finding at each case it no longer reports, which says that
   the PR changes which code dylint checks. That is true.
5. **What loosens or could loosen a safeguard,** in plain words:
   - **The shared run:** a planting is judged on a run over a tree that holds the other
     plantings. By point 3 the only way left for that to hide a loosening is head code whose
     report on one planted crate depends on another planting, which is deliberate.
   - **Fewer runs:** no placement is thinned; every case is planted at its random placement
     and judged there, as before.
   - **A head without `--keep-going`:** fails; it never passes.

   None of these removes evidence that the ratchet gathers today.

## Enforcement

- Points 1 and 2: `drawn_plantings`, `shared_runs`, `observe`, `Dylint::run`, `cases_step`,
  `judge_plantings`, `run_problem` and `judge_dylint` in `xtask/src/ratchet/lint.rs`; `plan` is
  unchanged. Tests:
  `plantings_share_a_run_unless_they_clash` and
  `a_shared_run_judges_each_planting_at_its_own_path` in `lint.rs`, and
  `the_judge_checks_the_plantings_each_dylint_run_covers` in `xtask/tests/ratchet.rs`, which
  asserts one run for the case and the probe, and that the judge refuses each kind of tampered
  record that point 2 names. The end-to-end tests that ADR-20261203-0211 names run on the
  shared run; only their `judge_dylint` calls name the planting now.
- Point 3: no mechanism; a shared run that changes a case's report is a finding, as the tidy
  corpus's shared copies are.
- Point 4: `arguments` in `xtask/src/dylint.rs`, pinned word for word by
  `the_lints_skip_only_taskui`. The fake cargo of `xtask/tests/ratchet.rs` stops after the
  first file it reports on unless `--keep-going` is given, as cargo does. With the flag taken
  out of `arguments`, 16 of the 55 tests there that run by default fail: those that expect the
  head's `xtask dylint` to report both the case and the probe.

## Consequences

- **One dylint run instead of 54 per ratchet run** below `lints/`, and two instead of 108 in
  the canonical lint diff's test, which went from 370 s to 228 s (Evidence). A new UI case no
  longer adds a run.
- **Observations format 6.** A `dylint` run now records the plantings it held, so a judge
  refuses observations recorded before this change, and the other way round.
- **`just dylint` on code with errors takes longer and says more:** it checks to the end.
- **Known gap:** a head lint could now find the other planted files on disk while it lints a
  case, which it could not when each case was planted alone. Using them to report less is the
  deliberate kind (point 3), as for the tidy corpus's shared copies (ADR-20261204-1253,
  point 8); the random names and placements still harden against it.

## Alternatives considered

- **A run of its own for the cases that read across items or crates,** as #669 proposed. No
  lint case reads another planting (point 3), and no mechanical test, like the tidy corpus's
  absent root, picks such a case out. Running the 19 `nami_recursion` cases alone would keep
  20 of the 54 runs for no evidence.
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
- **Counts** on 54fed7a: 53 base UI cases, 19 of them for `nami_recursion` and 8 of all 53 test
  harnesses, plus the probe: 54 plantings, drawn over 6 crates.
- **Times** of the canonical lint diff's test (`cargo test --locked -p xtask --test ratchet --
  --ignored canonical_new_lint_passes_as_additive`, `finished in`), on the maintainer's
  machine under `nice -n 19` with 8 build jobs, one run each, about two hours apart:
  370.1 s on 54fed7a (the pull request's ratchet run 208 s, the merge group's 162 s), and
  227.5 s with this change (115 s and 112 s). Both give `ratchet: pass (additive)` twice, with
  the same summary line for line, the placement seed included. The rest of the ratchet (the
  head's build, the lint library's builds, the tidy corpus) is what remains.

# Mutants C spike: mutant schemata and coverage-based test selection

The spike that #405 asks for, decided by the maintainer on 2026-12-04: build further only if it
shows at least a 5x saving. Measured on 2026-12-04 at `6e92148`. The throwaway prototype is on
the branch `research/mutants-c-spike` (commit `a15eabd`, never merged), with a README that
says how to reproduce every number here.

## Result in short

- **Build further: both ideas clear 5x.** Over the three samples (426 mutants), cargo-mutants
  spent 11,941 s. Schemata alone took 961 s end to end (**12.4x**). Schemata plus coverage-based
  selection took 1,369 s (**8.7x**). Both totals include the mutants the schema can't hold, at
  the time cargo-mutants spent on them. The lowest single result is 6.7x (selection on
  `lints.rs`), and the highest 20.8x (schemata on `kernels`).
- **The outcomes match, with one exception.** The 391 mutants in a schema were tested against
  the whole suite and against the selected tests. With the whole suite, all 391 matched
  cargo-mutants exactly. With selection, 390 matched. The exception is a mutant that
  cargo-mutants counts as caught only because its marker comment makes a line too long for
  tidy. With the text left alone, all 719 tests pass, so it is really a survivor (#414).
- **Most of the gain comes from not rebuilding.** At this load a cargo-mutants mutant costs
  about 31 s, nearly all of it build: on the `lints.rs` shard below, tests were 119 s of
  1,009 s. A mutant in a schema costs 0.1 to 0.9 s.
- **On xtask, selection adds 2 to 3x per mutant, but costs a fixed 3.5 to 5 min per crate**
  to trace the suite. On `kernels`, whose suite has 17 tests, it was slower per mutant. On
  these samples that trace is most of selection's time, so selection wins only on a whole
  crate. It is also the part whose evidence the maintainer has still to judge.
- **Stopping at the first failure matters for both ideas.** nextest's default fail-fast waits
  for tests that are already running. `--max-fail=1:immediate` cut the xtask schema runs 3.3x
  to 21x, with identical outcomes. Passed to today's cargo-mutants (`--cargo-test-arg`), it
  saved 1.35x.
- **An existing tool may already do this:** cargo-gamma (below). I could not measure it here.

## Method

Baseline: cargo-mutants 27.1.0 with CI's flags (`--test-tool nextest --cargo-arg=--locked
--minimum-test-timeout 120 --timeout-multiplier 0 --no-shuffle`) on three samples:

- `xtask/src/json.rs` and `xtask/src/hook.rs` (285 mutants, `-j 2`): a parser and the hooks,
  which spawn processes and clear their environment;
- `xtask/src/ratchet/dialect/lints.rs` (86 mutants, `-j 1`): the 12-03 nightly reported a
  survivor here, which the other samples lack;
- the `kernels` crate (55 mutants, `-j 1`): small, and `no_std` outside tests.

The prototype has three steps:

1. **Schema.** A syn `VisitMut` rewrites each file. It takes cargo-mutants' own list
   (`--list --json`), so both sides test the same mutants. A function-value mutant becomes
   `if crate::__spike::m(id) { return <value>; }` at the top of the body. An operator becomes
   `match crate::__spike::sel(&[ids]) { id => (l) op' (r), _ => (l) op (r) }`. A match arm
   gets a guard `!m(id)`, and a match guard a `match` like the operator's. The switch reads
   `off`, `run <id>` or `trace <dir>` once per process, from a control file whose absolute
   path is compiled in. That way the hooks' child processes, whose environment the tests
   clear, still see it. The copy is built once. A mutant that breaks the build is dropped,
   and the build runs again, until it passes (1 to 4 rounds).
2. **Trace.** Each test runs alone. Every mutation point a process reaches is recorded under
   that test. Unlike line coverage, this needs no instrumented build or LLVM tools. The pinned
   1.100.0 toolchain has no `llvm-tools` either.
3. **Run.** For each mutant: write its id to the control file, apply its cargo-mutants diff to
   the source on disk (tests read the tree, see the finding below), and run nextest on the
   prebuilt binaries (`--binaries-metadata`, which costs 0.15 s per call). It runs against
   either the whole suite or the tests that reach the mutant. A mutant no test reaches would
   count as missed without a run; none occurred.

The tables give one job's time: the sum of the per-mutant durations in cargo-mutants'
`outcomes.json` (its baseline build and test included), against the prototype's wall time,
one mutant at a time. The machine is shared: 32 cores at a load of 30 to 150, with the
baselines and the spike runs overlapping. Single numbers can be off by 2x, so the ratios
matter more than the seconds.

## Numbers

| | `json.rs` + `hook.rs` | `lints.rs` | `kernels` |
|---|---|---|---|
| Mutants | 285 | 86 | 55 |
| Baseline: caught / missed / unviable | 262 / 0 / 23 | 77 / 1 / 8 | 55 / 0 / 0 |
| Baseline time | 9,063 s (76 min wall at `-j 2`) | 2,587 s | 291 s |
| In the schema | 258 | 78 | 55 |
| Left out, unviable in the baseline | 23 | 8 | 0 |
| Left out, viable (`-> impl Iterator`) | 4 | 0 | 0 |
| Schema builds | 76 s, 4 rounds | 62 s, 2 rounds | 10 s, 1 round |
| Trace (719, 719 and 17 tests) | 292 s | 203 s | 3 s |
| Whole suite, immediate stop | 98 s (0.38 s per mutant) | 67 s (0.86 s) | 3.9 s (0.07 s) |
| Selected tests, immediate stop | 37 s (0.14 s) | 30 s (0.38 s) | 10 s (0.19 s) |
| Median tests selected per mutant | 12 of 719 | 56 of 719 | 3 of 17 |
| Left-out mutants at baseline cost | 555 s | 89 s | 0 s |
| **Schemata alone, end to end** | 729 s: **12.4x** | 218 s: **11.9x** | 14 s: **20.8x** |
| **Schemata plus selection** | 961 s: **9.4x** | 384 s: **6.7x** | 24 s: **12.2x** |
| Outcomes as baseline (whole suite) | 258 of 258 | 78 of 78 | 55 of 55 |
| Outcomes as baseline (selected) | 258 of 258 | 77 of 78 | 55 of 55 |

Notes on the table:

- The end-to-end rows charge every left-out mutant at cargo-mutants' price, so they run the old
  way. Most of them are unviable, and the schema build already showed that. If that verdict
  is trusted, only the 4 viable ones remain: `json.rs` + `hook.rs` then reach 24.8x (schemata)
  and 15.2x (with selection), and `lints.rs` 20x and 8.8x.
- With nextest's default fail-fast, which waits for running tests, the same runs took longer.
  The 208 mutants of the first xtask build took 516 s (whole suite) and 128 s (selected),
  against 75 s and 37 s with the immediate stop. The 55 of the first `lints.rs` build took
  184 s and 300 s, against 55 s and 14 s. Selection was probably slower there because each
  selected set starts the slow ratchet tests at once. On 29 `lints.rs` mutants (shard 0/3),
  cargo-mutants itself with `--cargo-test-arg=--max-fail=1:immediate` took 750 s against
  1,009 s, with the same outcomes.
- **The whole of xtask, projected:** 4,993 mutants at about 31 s each is about 43 h of one
  job at this load. With schemata, the builds are a few minutes, and 0.4 to 0.9 s per mutant
  makes 35 to 75 min. The 37 mutants that cannot go in (impl Trait, struct fields) take about
  20 min the old way. That comes to roughly 1 to 1.7 h, or 25x to 40x. If the unviable
  mutants (about 8%) are checked again with cargo-mutants instead of trusting the schema
  build, add about 3.5 h, which gives about 9x. These projections are not measured: a schema
  of the whole crate may need more build rounds, and takes longer to compile.

## Findings

1. **Tests read the source tree, so the text on disk must match cargo-mutants'.** Two tidy
   tests (`workspace_is_tidy`, `tidy_exit_code_follows_the_result`) check the tree on disk.
   With the schema alone and the original text, they would never see a mutant. Applying the
   mutant's diff on disk before each run (5 ms) made the whole-suite runs match the baseline
   exactly.
2. **Selection cannot see a catch that comes from text alone** (#414). `lints.rs:387:32`
   (`replace match guard self.root with true`) is caught in the baseline only because
   cargo-mutants' marker comment makes the line 104 columns long. No test reaches it in a way
   that changes the outcome. One of 391 mutants in the schemata, so the baseline overstates
   catches, by an amount not measured for the whole crate.
3. **An `-> impl Trait` function can't hold its function-value mutants.** The opaque type must
   be one concrete type, so `::std::iter::empty()` beside the body's `Filter` does not compile.
   That covers 20 of xtask's 4,993 mutants (0.4%). With the 17 struct-field mutants that the
   prototype does not handle, they fall back to cargo-mutants.
4. **Blaming build errors is the weak point.** The first version also read the locations of
   warnings. It dropped 23 viable `lints.rs` mutants, which cut that sample to 2.5x to 3x.
   Reading only errors fixed it: then every dropped mutant was unviable in the baseline,
   except the 4 impl Trait ones, where a type error lands on code next to the mutant. A
   production version needs exact attribution: re-admit dropped mutants in halves until the
   build passes, or fall back to cargo-mutants for every dropped mutant.
5. **The schema grows the source only moderately.** Nested operators are copied into each
   arm, which could blow up in theory. Measured on token text, the files grew 1.14x
   (`hook.rs`), 1.76x (`json.rs`) and 1.61x (`lints.rs`).
6. **One mutant at a time per copy.** The baked control path means two mutants can't run
   in the same copy at once. That was fine here, because nextest runs tests in parallel and a
   mutant takes under a second. For several jobs, give each job its own copy, or find the
   control file relative to `current_exe()`, so that each job's target directory has one.
7. **The trace must be redone for every tree.** Run serially, it takes 3.5 to 5 min for
   xtask's 719 tests. That is fine for a nightly run. For one PR's diff, it costs more than
   the mutants do, unless the trace is cached per test-binary hash.

## How each idea fits the rules

- **No `unsafe`.** The switch uses `OnceLock`, `Mutex` and `std::fs`.
- **No new runtime dependency.** The switch is generated into the scratch copy only and
  uses `std` alone. No crate's manifest changes. The generator uses syn, quote and proc-macro2,
  which are already in `Cargo.lock`. A production version in xtask would need syn's
  `visit-mut` feature (xtask already turns on proc-macro2's `span-locations`). That is a
  manifest change, which the code owner approves, but no new crate.
- **Dev tools:** cargo-mutants (the mutant list and diffs) and cargo-nextest (reuse-build,
  `--max-fail`), both already pinned. Also rustfmt, used only to give build errors line
  numbers.
- **`no_std`.** The switch needs `std`, so `kernels`' scratch copy declares `extern crate std`
  in the generated module. `kernels` is `no_std` only outside tests, and only the copy changes.
- **No recursion.** The rewrite walks the syntax tree with syn's `VisitMut`, which recurses
  inside syn. `nami_recursion` stops at another crate's functions, so it accepts this, as it
  accepts tidy's existing `Visit` impls.
- **Determinism.** The schema adds one file read per process. A selected run relies on the
  tests being deterministic, as ADR-0009 already requires.

## Existing tools

- **cargo-mutants 27.1.0** does neither. Mapping code to tests is its open
  [#427](https://github.com/sourcefrog/cargo-mutants/issues/427).
- **[mutagen](https://github.com/llogiq/mutagen)** does both: a proc-macro writes the schema,
  `MUTATION_ID` selects a mutant, and `--coverage` runs only the tests that reach it. It needs
  nightly and a `#[mutate]` attribute in the code under test. It calls itself an
  architecture preview. Its environment-variable switch is the one that the hook tests'
  cleared environments would hide (#403's notes).
- **[cargo-gamma](https://docs.rs/cargo-gamma)** 0.8.0 (Microsoft
  [ox-tools](https://github.com/microsoft/ox-tools/tree/main/crates/cargo-gamma), MIT,
  first released 2026-09-03, 0.8.0 on 2026-11-25) builds one schema per crate in a scratch
  copy, with a process-local selector. It orders tests by the reach it learns as it goes, and
  leaves the code under test unchanged. Its 146 mutation operators are its own, so its counts
  can't be compared with cargo-mutants'. Not measured: installing a new third-party tool was
  refused in this session, and installing it needs the maintainer's OK.

## Recommendation

Build further. Both ideas clear the 5x bar on every sample, even when every mutant the schema
can't hold runs the old way.

1. **First, schemata alone.** It needs no new evidence decision, because it runs the same
   tests as today. It needs: the source on disk to match cargo-mutants' text, nextest's
   immediate stop, exact blame for build errors, and a fallback to cargo-mutants for the
   mutants the schema can't hold.
2. **Then selection, if the maintainer accepts it as evidence.** On xtask it adds 2 to 3x per
   mutant, for a fixed trace cost. It cannot see catches made only by mutated text (#414), which
   argues for fixing #414 first, whatever is decided.
3. **Before building our own, try cargo-gamma** on xtask, if the maintainer approves
   installing it. It may already do step 1, but its operators differ from cargo-mutants', so
   comparing it with the baseline needs its own method.

Independent of all this: passing `--cargo-test-arg=--max-fail=1:immediate` to today's
cargo-mutants saved 1.35x on the measured shard, with identical outcomes.

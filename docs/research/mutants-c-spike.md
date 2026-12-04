# Mutants C spike: mutant schemata and coverage-based test selection

The spike that #405 asks for, decided by the maintainer on 2026-12-04: build further only if it
shows at least a 5x saving. Measured on 2026-12-04 at `6e92148`; file positions and mutant
names refer to that commit, and some have moved on `main` since. The throwaway prototype is on
the branch `research/mutants-c-spike` (never merged), with a README that gives the commands for
the baselines and the spike's runs.

## Result in short

- **Build further: schemata clear 5x with room to spare, selection on these samples too.**
  Over the three samples (426 mutants), cargo-mutants
  spent 11,941 s. Schemata alone took 983 s end to end (**12.1x**). Schemata plus
  coverage-based selection took 1,391 s (**8.6x**). Both totals include the whole preparation,
  and the mutants the schema can't hold at the time cargo-mutants spent on them. The lowest
  single result is 6.7x (selection on `lints.rs`), close enough to 5x that this machine's
  noise could move it either way. The highest is 13.0x (schemata on `kernels`).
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
   prebuilt binaries (`--binaries-metadata`), so nothing is compiled. It runs against
   either the whole suite or the tests that reach the mutant. A mutant no test reaches would
   count as missed without a run; none occurred.

The tables give one job's time: the sum of the per-mutant durations in cargo-mutants'
`outcomes.json` (its baseline build and test included), against the prototype's wall time,
one mutant at a time. The prototype's time includes its whole preparation: listing the
mutants, copying the tree, rewriting, the build rounds and reading the test lists. The
machine is shared: 32 cores at a load of 30 to 150 (sampled with `uptime`). The spike runs
in the table started after their baselines had finished, from a few minutes to about 80
minutes later, so the two sides did not run under the same load. Single timings can be off
by 2x, and so can the ratios: a ratio near 5x is not established by these runs.

## Numbers

| | `json.rs` + `hook.rs` | `lints.rs` | `kernels` |
|---|---|---|---|
| Mutants | 285 | 86 | 55 |
| Baseline: caught / missed / unviable | 262 / 0 / 23 | 77 / 1 / 8 | 55 / 0 / 0 |
| Baseline time | 9,063 s (76 min wall at `-j 2`) | 2,587 s | 291 s |
| In the schema | 258 | 78 | 55 |
| Left out, unviable in the baseline | 23 | 8 | 0 |
| Left out, viable (finding 4) | 4 | 0 | 0 |
| Preparation (of it, builds) | 85 s (76 s, 4 rounds) | 67 s (62 s, 2 rounds) | 18 s (10 s, 1) |
| Trace (719, 719 and 17 tests) | 292 s | 203 s | 3 s |
| Whole suite, immediate stop | 98 s (0.38 s per mutant) | 67 s (0.86 s) | 3.9 s (0.07 s) |
| Selected tests, immediate stop | 37 s (0.14 s) | 30 s (0.38 s) | 10 s (0.19 s) |
| Median tests selected per mutant | 12 of 719 | 56 of 719 | 3 of 17 |
| Left-out mutants at baseline cost | 555 s | 89 s | 0 s |
| **Schemata alone, end to end** | 738 s: **12.3x** | 223 s: **11.6x** | 22 s: **13.0x** |
| **Schemata plus selection** | 970 s: **9.3x** | 389 s: **6.7x** | 32 s: **9.1x** |
| Outcomes as baseline (whole suite) | 258 of 258 | 78 of 78 | 55 of 55 |
| Outcomes as baseline (selected) | 258 of 258 | 77 of 78 | 55 of 55 |

Notes on the table:

- The end-to-end rows charge every left-out mutant at cargo-mutants' price, so they run the old
  way. Most of them were unviable in the baseline, but that can't be known without running
  them: the generator skipped 10 by syntax (a `const` context or a `let` chain) without
  building them, and of the ones the build dropped, 4 were viable (finding 4). So every left-out mutant runs under
  cargo-mutants before it counts as unviable.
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
  20 min the old way. The other left-out mutants (about 8% in the xtask samples, so about 400,
  dropped by the build or skipped by the generator) also run under cargo-mutants (note
  above): about 1.6 h, since an unviable mutant stops at the build and cost 14.6 s on average
  in the baselines (11.2 s in `lints.rs`, 15.8 s in xtask's other sample). That comes to
  roughly 2.6 to 3.3 h, or about 13x to 16x. Leaving impl Trait mutants out before the build,
  blaming errors exactly and handling the syntactic skips would make most of
  that rerun unnecessary, which would approach 1 to 1.7 h, or 25x to 40x. These projections
  are not measured: a schema of the whole crate may need more build rounds, and takes longer
  to compile.

## Findings

1. **Tests read the source tree, so the text on disk must match cargo-mutants'.** Two tidy
   tests (`workspace_is_tidy`, `tidy_exit_code_follows_the_result`) check the tree on disk.
   With the schema alone and the original text, they would never see a mutant. Applying the
   mutant's diff on disk before each run (one `patch` call) made the whole-suite runs match
   the baseline exactly.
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
   Reading only errors helped: then every dropped mutant was unviable in the baseline, except
   4 in `hook.rs`'s `base_candidates`. Three of those are the impl Trait mutants of finding 3.
   The fourth (`hook.rs:1015:62: replace != with ==`) is an operator mutant that the schema
   could hold. It was dropped because the impl Trait mutants' type error lands on its line. A
   production version needs exact attribution: re-admit dropped mutants in halves until the
   build passes, or fall back to cargo-mutants for every dropped mutant.
5. **The schema grows the source only moderately.** Nested operators are copied into each
   arm, which could blow up in theory. Measured as the bytes of the tool's token text, without
   and with the final mutant sets, the files grew 1.14x (`hook.rs`), 1.63x (`json.rs`) and
   1.72x (`lints.rs`).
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
  `visit-mut` feature (xtask already turns on proc-macro2's `span-locations`). xtask depends
  directly on syn and proc-macro2 only, so it would also either add `quote` as a direct
  dependency (it is already in the lockfile, through syn) or build tokens without it. Either
  way that is a manifest change, which the code owner approves.
- **Dev tools:** cargo-mutants (the mutant list and diffs) and cargo-nextest (reuse-build,
  `--max-fail`), both already pinned. Also rustfmt, used only to give build errors line
  numbers.
- **`no_std`.** The switch needs `std`, so `kernels`' scratch copy declares `extern crate std`
  in the generated module. `kernels` is `no_std` only outside tests, and only the copy changes.
- **No recursion: the prototype does not fit this rule.** The rewrite walks the syntax tree
  with syn's `VisitMut`, which recurses: the visitor's methods call into syn, and syn calls
  them back. The rule covers xtask too (ADR-20261202-0649). `nami_recursion` stops at another
  crate's functions, so it does not see this cycle, but that is a gap in the lint (the planned
  `recursion-cross-crate` check, ADR-0018), not an exemption. A production version needs a
  walk without recursion (an explicit stack over the syntax tree), or the maintainer's policy
  decision in a `docs/design/` ADR.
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

Build further. Schemata alone clear the 5x bar on every sample with room to spare (11.6x to
13.0x), even when every mutant the schema can't hold runs the old way. Selection clears it on
these samples too, but its lowest result (6.7x on `lints.rs`) is close enough to 5x that the
noise of this machine could move it either way.

1. **First, schemata alone.** It runs the same tests as today, so it raises no new question
   of what counts as evidence. It needs: the source on disk to match cargo-mutants' text,
   nextest's immediate stop, exact blame for build errors, a fallback to cargo-mutants for the
   mutants the schema can't hold, and a walk without recursion (see the rules above). It
   changes protected paths (`xtask/`, `.github/workflows/`), so the code owner reviews it, and
   a change to the mutation evidence rules needs a policy ADR.
2. **Then selection, if the maintainer accepts it as evidence.** On xtask it adds 2 to 3x per
   mutant, for a fixed trace cost. It cannot see catches made only by mutated text (#414), which
   argues for fixing #414 first, whatever is decided.
3. **Before building our own, try cargo-gamma** on xtask, if the maintainer approves
   installing it. It may already do step 1, but its operators differ from cargo-mutants', so
   comparing it with the baseline needs its own method.

Independent of all this, a proposal for its own pull request: pass
`--cargo-test-arg=--max-fail=1:immediate` to today's cargo-mutants. On the one measured shard
(29 `lints.rs` mutants) it saved 1.35x, with identical outcomes. The flag goes in
`.github/workflows/`, a protected path, so the code owner approves it.

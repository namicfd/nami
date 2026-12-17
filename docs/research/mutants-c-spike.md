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
- **An existing tool may already do this:** cargo-gamma (below). I could not measure it here;
  the later trial at the end of this report did, and its recommendation (adopt cargo-gamma
  rather than build our own) replaces this report's "build further".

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
  building them, and of the ones the build dropped, 4 were viable (finding 4). So every
  left-out mutant runs under cargo-mutants before it counts as unviable.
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
  copy, with an environment-variable selector. It orders tests by the reach it learns as it
  goes, and leaves the code under test unchanged. Its 146 mutation operators are its own, so
  its counts can't be compared with cargo-mutants'. When the spike was written it was not
  measured: installing a new third-party tool was refused in the spike's session, and
  installing it needed the maintainer's OK. The trial at the end of this report later
  installed it outside the tracked files, and found that the selector is the environment
  variable `GAMMA_ACTIVE`, the hazard named for mutagen above.

## Recommendation

Superseded on 2026-12-04 by the cargo-gamma trial's recommendation (end of this report),
which did step 3 below. The spike's own recommendation, as written:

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

## cargo-gamma trial (2026-12-04)

Asked for by the maintainer on 2026-12-04, as relayed to this session by its supervisor
session: install cargo-gamma outside the tracked files, pinned, and compare it with
cargo-mutants on the spike's samples before anything is adopted. Nothing was committed for it
except this section and three edits above it: the pointer in "Result in short", the
selector's description under "Existing tools", and the note that this section's
recommendation supersedes the spike's.

### Result in short

- **Where both tools make the same mutant, the verdicts agree.** 335 of cargo-mutants' 426
  mutants have a counterpart in cargo-gamma whose mutated text matches (by the rules under
  Setup). Of those, 334 got the same verdict in
  every mode run (without and with selection, under nextest and under libtest). The one
  exception is #414's mutant (`lints.rs:387:32`), which cargo-mutants counts as caught only
  because its marker comment makes the line too long. cargo-gamma calls it a survivor, as
  the spike's selection did.
- **With four mutants in flight, every run but one measured above 5x, and those on
  `json.rs` plus `hook.rs` beat the spike.** The exception is the `lints.rs` nextest run at a load of up to 189 (1.9x). By the
  spike's Method (ratios can be off by 2x), 5x is established under libtest on both xtask
  samples (58x and 23x) and under nextest on `json.rs` plus `hook.rs` (30x and 45x); under
  nextest on `kernels` (8x to 9x; it had no libtest run) and on `lints.rs` (6.5x and 7.3x),
  it is measured but within that noise, so not established. The xtask runs above 5x ran at a
  load of up to about 80, `kernels` at 100 to 123; one mutant at a time is bounded in the
  recommendation. Against cargo-mutants' time on the same mutants, over all modes: 30x to
  58x on `json.rs` plus `hook.rs`, 6.5x to 23x on `lints.rs` (1.9x in one run at a load of up
  to 189), and 8x to 9x on `kernels`. The spike's schemata alone had 11.6x to 13x. Against
  that, with the same 2x bound applied to gamma's figure (a direction is established when
  gamma's figure, halved or doubled, is still on the same side of the spike's), gamma was
  faster on `json.rs` plus `hook.rs` in every mode (30x to 58x against 9.3x to 12.3x:
  established). On the other samples no direction is established: `lints.rs` under libtest
  (23x against 11.6x; halved, 11.5x is level with it), `lints.rs` under nextest (6.5x against
  11.6x, and 7.3x with selection against 6.7x) and `kernels` (8x to 9x against 9.1x to 13.0x)
  are all within the Method's 2x noise, not established. Only the 1.9x run of `lints.rs`, at
  a load of up to 189, is clearly slower than the spike, and the notes below put that
  mostly on the load. Its `--nextest`
  mode is the slow one: it runs one test process at a time per mutant. Under libtest (its
  default) the same verdicts came 1.9x to 3.6x sooner than under nextest (xtask: 120 s at a
  load of 33 to 39 against 232 s at 41 to 75; `lints.rs`: 95 s at 41 to 46 against 340 s at
  24 to 49). The spike's prototype ran at a load of 30 to 150 (its Method).
- **It makes a different set of mutants.** 1,626 against 426 on the three samples (3.8x).
  It does not make 91 of cargo-mutants' mutants, 60 of them caught today; with
  `--mutators all` that drops to 66, of which 35 are caught. It makes 1,291 that cargo-mutants
  does not: literals, conditions, deleted statements, `?` turned into a panic, and more.
  Its survivors among those are probably where its time goes (a survivor runs every
  reachable test; per-mutant times were not broken down): the one xtask run over a whole
  population (`lints.rs`, without selection) settled 72 of 316 mutants in 20 minutes at a
  load of 93 to 187, and was stopped.
- **It needs workarounds in nami:** 12 tests fail in its scratch copy, so the runs left 21
  out of its oracle (below).
- **Recommendation: adopt cargo-gamma rather than build our own, in two steps,** and keep
  cargo-mutants until a policy ADR accepts its mutant set (see the end of this section).

### Setup

- **Version and source:** crates.io `cargo-gamma` 0.8.0, published 2026-11-25 from
  `microsoft/ox-tools` commit `6650196cf0d06b9081dc6269a185c053376f6d0a`
  (`crates/cargo-gamma`, per the crate's `.cargo_vcs_info.json`).
- **Checksum:** the `.crate` file's sha256 is
  `7853749b06af500e831bec1fde5b7a90afebc7bab2056ac006569ed500b53312`, the same as the
  `cksum` of 0.8.0 in the crates.io index. Checked with `sha256sum` on the downloaded file;
  `cargo install` checks the same value itself.
- **Install:** `cargo install --locked --root <worktree>/target/tools cargo-gamma@=0.8.0`,
  2 min 20 s with the pinned 1.100.0 toolchain (its MSRV is 1.97). No manifest, `xtask` or
  workflow changed. 0.9.0 was published on the day of the trial and was not used.
- **Tree:** a detached checkout of `6e92148`, the spike's commit, so the spike's
  cargo-mutants baselines (`outcomes.json`, `mutants.json`) apply mutant by mutant.
- **Command:** `cargo gamma run --no-config --nextest -j 4 --cargo-arg=--locked
  --minimum-test-timeout 120 --incremental no --no-relaunch`, plus the sample's scope
  (`-p kernels`, or `-p xtask` with `--file`), with `--whole-test-binaries` for the runs
  without selection, and a fresh `CARGO_TARGET_DIR` for every run. The libtest runs leave out
  `--nextest`. `-j 4` keeps four mutants in flight, each running one test process at a time.
- **Which mutants:** on `kernels`, its whole population (80). On the two xtask samples, only
  the gamma mutants that match a cargo-mutants mutant (`--mutant <id>` for each), because the
  whole population did not finish in reasonable time at this load (above).
- **Matching:** each tool's mutation is applied to the file's text, and the texts are
  compared without whitespace, parentheses and cargo-mutants' marker comment. A few values
  that the tools spell differently count as equal: `.into()` and `.to_owned()`, `vec![]` and
  `Vec::new()`, `vec![x]` and `core::iter::once(x).collect()`, `::std::iter` and
  `core::iter`. A cargo-mutants "delete match arm" matches gamma's `match_arm.never_matches`
  on the same arm. Leaving out parentheses could in principle pair two different
  expressions; the agreement figures rest on these rules. The matcher and the baselines'
  copies stayed in the trial's worktree, under `target/`, uncommitted.
- **Times:** cargo-mutants' time is one job's sum of per-mutant durations from
  `outcomes.json`, its baseline included, as in the spike's tables. gamma's is its wall time,
  build and baseline included. The units differ: cargo-mutants ran two mutants at a time on
  `json.rs` plus `hook.rs` and one on the other samples, and the spike one, each with nextest's
  parallel tests; gamma ran four mutants at a time with one test each. All
  builds went through the machine's shared sccache, as the baselines' did. A run with
  selection builds the same instrumented crate as the run without selection before it, so it
  may have found that build in the cache.

### Numbers

| | `json.rs` + `hook.rs` | `lints.rs` | `kernels` |
|---|---|---|---|
| cargo-mutants mutants | 285 | 86 | 55 |
| gamma mutants (default set) | 1,230 | 316 | 80 |
| Matched by text (Setup) | 212 | 69 | 54 |
| gamma mutants run | the 212 | the 69 | all 80 |
| cargo-mutants on the same mutants | 6,920 s | 2,193 s | 291 s (its 55) |
| gamma, no selection, nextest | 232 s: **29.9x** | 1,129 s: **1.9x**; 340 s: **6.5x** | 32 s: **9.0x** |
| gamma, selection, nextest | 154 s: **45.1x** | 299 s: **7.3x** | 35 s: **8.3x** |
| gamma, no selection, libtest | 120 s: **57.8x** | 95 s: **23.0x** | not run |
| Host load (1-min) in those runs | 41-75, 33-52, 33-39 | 67-189, 24-49, 44-80, 41-46 | 123, 100 |
| Build, baseline, mutants (first run) | 31, 57, 139 s | 225, 258, 616 s | 21, 0.2, 4 s |
| Median time per mutant (first run) | 1.4 s | 13.3 s (7.7 s again) | 0.2 s |
| Spike, schemata alone, end to end | 738 s: 12.3x | 223 s: 11.6x | 22 s: 13.0x |
| Spike, schemata plus selection | 970 s: 9.3x | 389 s: 6.7x | 32 s: 9.1x |
| Verdicts as cargo-mutants (every run) | 212 of 212 | 68 of 69 | 54 of 54 |

Notes on the table:

- The spike's rows cover every mutant of a sample, and charge the ones its schema couldn't
  hold at cargo-mutants' price. On the two xtask samples, gamma's rows cover the matched
  mutants only, and gamma never made the other 91, so nothing is charged for them; on
  `kernels` they cover its whole population. Neither side's ratio is a projection of
  a whole crate.
- The two runs of `lints.rs` without selection under nextest differ 3.3x, with nothing
  changed but the load (up to 189, then up to 49). The baseline alone took 258 s and 42 s.
  The selection runs and the libtest runs ran at the lower loads, so the 1.9x is mostly load.
- gamma runs the oracle once without a mutant before the first one. On xtask that took 42 to
  258 s under nextest, and 7 to 9 s under libtest.
- `kernels` ran gamma's whole population, 25 more mutants than cargo-mutants made, in the
  time shown.

### Every difference, mutant by mutant

Among the matched mutants there is one, in every gamma run:

- `xtask/src/ratchet/dialect/lints.rs:387:32: replace match guard self.root with true`
  (gamma's `match_guard.always_true`): caught by cargo-mutants, survived in gamma. It is the
  catch by text alone of finding 2 (#414). gamma leaves no marker on disk, so tidy sees no
  long line. The spike's selection runs gave the same verdict.

Agreeing, but worth a note: `lints.rs:325:9: replace visit_stmt_macro with ()` survived in
both tools (it is the baseline's one missed mutant), and the hook tests' cleared environments
hid no mutant: all 117 matched `hook.rs` mutants were killed in every gamma run. gamma selects
a mutant with the `GAMMA_ACTIVE` environment variable, so a test that sees a mutant only
through a child whose environment it cleared would miss it. None did here.

Beyond the matched mutants, the runs that covered gamma's own mutants found survivors that
cargo-mutants cannot see, because it does not make them. They are candidates: the xtask ones
survived an oracle without the 21 tests left out below, and were not re-run with them.

- `crates/kernels/src/reduce.rs:47:12: replace sum.abs() >= value.abs() with (sum.abs()) >
  (value.abs())` (`relational.ge_to_gt`). Probably equivalent: when `|sum| = |value|`, both
  branches of the compensation add the same exact value.
- In the stopped `lints.rs` run (72 of 316 mutants settled): `lints.rs:58:37` and
  `lints.rs:218:26` (`?` replaced by a panic on error, `try.propagate_to_unwrap`), and
  `lints.rs:183:9` (`delete visit::visit_expr_return(self, node);`, `stmt.delete_call`),
  besides the `visit_stmt_macro` mutant that cargo-mutants also misses.

### Mutation operators

The 91 cargo-mutants mutants with no counterpart in gamma's default set, by kind (the
outcome is cargo-mutants'):

| Kind | Mutants | Caught | Unviable |
|---|---|---|---|
| `Some(_)` for a function returning `Option` | 31 | 30 | 1 |
| `Ok(Default::default())` | 16 | 5 | 11 |
| `&&` to `\|\|` in a `let` chain | 10 | 0 | 10 |
| `Default::default()` for a type gamma can't show has one | 10 | 6 | 4 |
| `+=` to `*=` on an integer | 9 | 9 | 0 |
| `Box::leak` / `Vec::leak` values | 7 | 2 | 5 |
| `>=` to `<`, and `<` to `==` | 4 | 4 | 0 |
| `-=` to `/=` on an integer | 2 | 2 | 0 |
| A `&str` literal for a function returning `&str` | 2 | 2 | 0 |

gamma types its replacement values from source only, so it leaves out a value it can't show
compiles. That is why none of cargo-mutants' 31 unviable mutants is in its set, and why it
withdrew no mutant at build time in any run. `--mutators all` adds `fn_value.some`, which
covers 25 of the 31 `Some(_)` mutants, and makes 1,707 mutants in all.

gamma's 1,291 mutants without a counterpart, by family: `literal` 491, `cond` 177, `stmt` 83,
`try` 72, `expr` 70, `logical` 56, `option` 54, `call` 51, `call_result` 46, `result` 40,
`parameter` 24, `fn_value` 24 (all `Err(Default::default())`), `iter` 19, `range` 14,
`match_arm` 14, `string` 12, `bool_expr` 9, `collection` 9, `match_guard` 8, `loop` 6,
`return_value` 5, `relational` 4, `arith` 2, `unary` 1.

### What it took to run here

1. **Ten tests fail in its scratch copy before any mutant runs.** gamma writes
   `--cap-lints=allow` into the copy's `.cargo/config.toml`. The builds that
   `clippy_fixtures` (all 8 of its tests) and `style_guide_examples` (2 of its 11) start
   inherit it, so no lint fires. Both binaries were left out of the oracle (`--exclude-test`),
   19 tests in all. No cargo-mutants catch in these samples depended on them.
2. **The two tidy tests that read the tree fail on the instrumented text**
   (`workspace_is_tidy`, `tidy_exit_code_follows_the_result`), as in finding 1. They were
   skipped (`-- --skip`). The only cargo-mutants catch that depended on them alone is #414's.
3. **Its baseline stops at each binary's first failure,** so finding those 12 tests took
   two failed runs and one nextest run without fail-fast in its copy.
4. **It refuses a `--cache-dir` below a directory that others may write to.**
   `.claude/worktrees/` itself is group-writable here, so the runs used `CARGO_TARGET_DIR`
   instead. Its memory control needs a cgroup of its own, which the sandbox can't give
   (`--no-relaunch`), so memory was neither measured nor limited in these runs.

### How it fits the rules

- **It needs no `unsafe` in our code.** gamma injects its runtime crate `cargo-gamma-rt`
  0.8.0 (`no_std`, about 79 `unsafe` uses, to read the startup environment) into the scratch
  copy's manifests and lockfile. Nothing in the repository changes.
- **It needs no runtime dependency.** It is a dev tool, like cargo-mutants: none of our
  manifests changes.
- **It needs no nightly.** It built and ran on the pinned 1.100.0.
- **It needs no recursion in our code.** We would write no code for it. The spike's own
  prototype needs a walk without recursion (above); gamma doesn't raise that question.
- **Adding it needs a policy ADR first.** ADR-0001 lists the pinned binaries, and adding
  anything to that list requires a new ADR approved by a human. The maintainer's OK covered
  this trial's install outside the tracked files only.
- **Installing it in CI** would then edit `.github/actions/setup/action.yml`: a
  `cargo install --locked cargo-gamma@0.8.0` line beside the others; the tool in its `known`
  list, its default set and the `tools` input's description; `~/.cargo/bin/cargo-gamma` in
  the `path:` lists of both "Restore the tool binaries" and "Save the tool binaries" (or a
  cache hit leaves the job without it); and the version in the tools cache key. cargo checks
  the `.crate` against the index's sha256 (the value above), and `--locked` uses the
  lockfile shipped in the crate. That file is protected, so the code owner approves it.
- **Maturity.** 11 releases since 0.1.0 on 2026-09-03, the latest (0.9.0) on the day of the
  trial, and 0.8.0 ships a `MIGRATION.md` of breaking changes to its flags and configuration.
  41 commits to the crate between 2026-08-28 and 2026-12-04, about 3,100 downloads in all.
  The `ox-tools` repository has 31 stars and 35 open issues and pull requests (all its
  tools); 11 closed issues mention gamma. I did not read the issues' text.

### Recommendation

**Adopt cargo-gamma rather than build our own schemata, in two steps.** It gives the verdicts
cargo-mutants gives on the mutants they share. With four mutants in flight, it is faster than
the spike's prototype on `json.rs` plus `hook.rs` (30x to 58x against 12.3x), established
even with gamma's figure halved: the lowest, 29.9x, halves to 14.95x, above 12.3x. On
`lints.rs` under libtest (23x against 11.6x), on `lints.rs` under nextest at 6.5x and 7.3x,
and on `kernels`, no direction against the spike is established: those are within the
Method's 2x noise. The one exception is the 1.9x run of `lints.rs`, clearly slower than the
spike and mostly load. The 5x verdict is the one in the result above: established under
libtest on both xtask samples and under nextest on `json.rs` plus `hook.rs` (30x and 45x);
measured above 5x but within the Method's 2x noise under nextest on `kernels` (8x to 9x; no
libtest run) and on `lints.rs` (6.5x and 7.3x); the `lints.rs` nextest run at a load of up to 189 gave 1.9x.
Had gamma run one mutant at a time, its mutant phase (the `sweep` phase in its
`gamma-diagnostics.json`, after the build and the baseline) could take up to four times as
long. At that bound, `json.rs` plus `hook.rs` stays at 10.7x to 19.3x and `lints.rs` under
libtest at 8.4x, `kernels` drops to 6.3x to 7.2x, the two `lints.rs` nextest runs at a load
of up to about 80 drop to 1.9x and 2.7x, and the one at a load of up to 189 to 0.7x. The
first step below measures that at CI's settings. It needs no code of ours, so most of the
prototype's open work (exact blame for build errors, a walk without recursion) goes away.
The fallback question stays: gamma does not make 35 to 60 of the mutants cargo-mutants
catches here, so the ADR below decides whether they still run under cargo-mutants.

1. **First, run it beside cargo-mutants, changing nothing that counts.** A nightly job that
   runs gamma over the whole of xtask, at the pinned version, under libtest (its default),
   without selection, at a stated `-j` on the nightly's runner, with the oracle exclusions
   above as a known gap, and reports its time and its survivors. That measures what this
   trial could not: a whole crate's population, with gamma's own survivors, at CI's load and
   cost. It needs the ADR-0001 policy ADR above, and touches `.github/`, so the code owner
   approves both.
2. **Then switch, with a policy ADR,** if the nightly holds up. Its mutant set is not
   cargo-mutants': on these samples it does not make 35 mutants that cargo-mutants catches
   (with `--mutators all`), and makes about three times as many others as cargo-mutants makes
   in all. So the ADR decides that set, whether its selection counts as evidence, and
   whether `clippy_fixtures`, `style_guide_examples` and the tree-reading tidy tests may stay
   out of the oracle. The ratchet's mutation check (ADR-0022) stays on
   cargo-mutants until that ADR says otherwise.

What argues against it: it is young and breaks its interface from one release to the next, so
every version bump is a change to check, its oracle lost 21 tests here, and memory was
neither measured nor limited in this sandbox. If the maintainer
rejects a third-party tool on those grounds, the spike's own plan still stands.

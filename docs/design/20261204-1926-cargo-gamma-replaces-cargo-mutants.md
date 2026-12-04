# ADR-20261204-1926: cargo-gamma replaces cargo-mutants

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0001 (Decision, the pinned binaries: cargo-gamma instead of cargo-mutants);
  ADR-0009 (Decision, the gate's line "`cargo mutants --in-diff` on the PR's changes", and the
  post-merge "full mutation testing"); ADR-0022 (point 3, the Mutants row, and the tool that
  point 5's carried mutation evidence comes from); ADR-20261202-1025 (points 1 and 2, how
  the nightly splits the mutants); ADR-20261203-1958 (point 1, the flag that sets the
  number of jobs); ADR-20261203-2351 (point 1, the tool that the advisory job runs);
  ADR-20261204-1241 (point 1, the tool whose pinned version the outcome key covers)
- Summary: Every mutation run (the ratchet's required evidence, the advisory `mutants (diff)`
  job and the nightly `mutants (full)`) uses cargo-gamma at a pinned version, installed by the
  setup action and baked into the home runner's image, and cargo-mutants is removed. Points
  3 to 8 are choices that the maintainer makes before the switch is built: the mutant set,
  whether test selection counts as evidence, the tests left out of gamma's oracle, the
  version, the test runner and in-source suppressions.

## Context

The maintainer decided on 2026-12-04, relayed by his supervisor session: "let's just get rid of
cargo-mutant and switch to cargo-gamma entirely." This ADR records that switch and the choices
it leaves open. It does not reopen the decision.

cargo-mutants builds every mutant on its own. At the spike's load, a mutant cost about 31 s,
nearly all of it build (`docs/research/mutants-c-spike.md`). The whole of `xtask`, 4,993
cargo-mutants mutants in the spike's count, comes to about 43 h of one job. That is why the
nightly rotates over seven nights (ADR-20261202-1025) and why an outcome store was built
(#435). cargo-gamma, from Microsoft's `ox-tools`, compiles all mutants of a crate into one
build (mutant schemata). It picks the active mutant at run time through the environment
variable `GAMMA_ACTIVE`.

The trial in `docs/research/mutants-c-spike.md` (section "cargo-gamma trial", PR #434) ran
cargo-gamma 0.8.0 against cargo-mutants 27.1.0 on the spike's three samples. Its findings:

- **Speed.** On the mutants both tools make, with four mutants in flight, gamma was 30x to 58x
  faster on `json.rs` plus `hook.rs`, 6.5x to 23x on `lints.rs` (1.9x in one run at a load of
  up to 189), and 8x to 9x on `kernels`. Under libtest it was 1.9x to 3.6x faster than under
  its `--nextest` mode.
- **Verdicts.** 334 of the 335 matched mutants got the same verdict. The exception is #414's
  mutant, which cargo-mutants caught only because its marker comment made a line too long.
- **Mutant set.** gamma makes 1,626 mutants where cargo-mutants made 426. It does not make 91
  of cargo-mutants' mutants (60 of them caught today). With `--mutators all`, 66 are missing,
  35 of them caught today.
- **Oracle.** 21 tests were left out of gamma's oracle. `--cap-lints=allow`, which gamma
  injects into its copy's builds, silences the clippy and lint fixture tests
  (`clippy_fixtures`, all 8 tests, and `style_guide_examples`, 2 of 11, so both binaries
  with their 19 tests were left out). And the two tidy tests that read the tree
  (`workspace_is_tidy`, `tidy_exit_code_follows_the_result`) read gamma's instrumented copy.
- **Not tried.** The trial did not run gamma on the `lints/` workspace (its pinned nightly and
  dylint's UI tests), did not run a whole xtask population to the end, and did not measure or
  limit memory (the sandbox gives no cgroup).

## Decision

1. **cargo-gamma replaces cargo-mutants in ADR-0001's list of pinned binaries.**
   - It is installed with `cargo install --locked cargo-gamma@=<version>` (point 6). cargo
     checks the `.crate` against the index's sha256. For 0.8.0 that is
     `7853749b06af500e831bec1fde5b7a90afebc7bab2056ac006569ed500b53312`, from
     `microsoft/ox-tools` commit `6650196c`. The ADR that bumps the version states the new one.
   - **The setup action** (`.github/actions/setup/action.yml`) installs it in place of
     cargo-mutants: the `cargo install` line, the `known` list, the default set, the `tools`
     input's description, `~/.cargo/bin/cargo-gamma` in the `path:` lists of both cache steps,
     and the version in the tools cache key.
   - **The home runner's image** holds it at the pinned version. The maintainer rebuilds the
     image when the pin changes. Until then a job there installs it itself, about 2 min 20 s
     in the trial (`docs/operations/self-hosted-runners.md`).
   - **Bazel** does not fetch it. Mutation testing stays on cargo under the Bazel ADR of
     #407, so `bazel/README.md`'s "What stays on cargo" names cargo-gamma instead of
     cargo-mutants.
   - `cargo xtask doctor` checks its version in place of cargo-mutants'.
   - It is a dev tool. No manifest of ours changes. gamma injects its runtime crate
     `cargo-gamma-rt` into its scratch copy's manifests and lockfile only, so `Cargo.lock`,
     `deny.toml` and ADR-0014's `unsafe` rule are untouched.
   - cargo-mutants, `.cargo/mutants.toml` and every cargo-mutants call go in the same pull
     request. No job runs both tools.
2. **Every mutation run uses gamma.**
   - **The ratchet's mutation check** (ADR-0022, point 3, the Mutants row) runs
     `cargo gamma run --in-diff` over the rule-path diff of each workspace, with `--no-config`
     and every setting passed by the base's ratchet code. That is a tightening: today
     cargo-mutants reads the head's `.cargo/mutants.toml`, so the head's exclusions shape the
     ratchet's run. Under gamma the head cannot choose any setting through a `gamma.toml`.
     The judge reads gamma's listing (`cargo gamma list mutants --in-diff`), its JSON report
     and its exit code, and they must agree. It maps the verdicts as follows:
     - `killed` is caught;
     - `survived` and `uncovered` are missed, and so are findings;
     - `timeout` and `outofmem` are neither caught nor missed, so the run gets no verdict, as a
       timeout does today. The JSON report writes them as `Survived` with a reason, and the
       judge reads that reason;
     - `flaky` and `pending` are missing evidence, so no verdict;
     - `unviable`, `ignored` and `notbuilt` count neither way;
     - exit status 3 (a baseline that fails, a tree that does not build) or 70 is no verdict.

     Coverage per changed hunk keeps its rule and takes each mutant's start line from the
     report. The null mutant stays: its run uses gamma's oracle, with the same test command and
     exclusions as the mutation run. Under schemata every mutant shares one source text, so a
     test that reads its file can no longer make every mutant look caught. A later ADR may
     retire the null mutant on that ground; this one does not.
   - **The number of jobs** (ADR-20261203-1958) keeps its constants and becomes gamma's `-j`:
     1 on a 4-vCPU runner, 2 on a 6-vCPU one. Under gamma one build serves every mutant, and
     under `--nextest` each job runs one test process at a time. So the load on each test is no
     greater than with cargo-mutants' two full suites, which were measured.
   - **The advisory `mutants (diff)`** (`mutants.yml`) runs `cargo gamma run --in-diff` on the
     pull request's diff. The rule paths that the ratchet tests stay left out
     (ADR-20261203-2351, with gamma's `--exclude-file`).
   - **The nightly `mutants (full)`** (`post-merge.yml`) runs gamma over the workspace in
     shards, with `--shard-count` and `--shard-index`. gamma assigns a mutant to a shard by a
     hash of its content-addressed identity, so a mutant keeps its shard while the code around
     it changes. The week's nightly reports merge into one picture with `cargo gamma merge`
     (point 9). Every other rule of ADR-20261202-1025 holds: at most four runners a night, a
     report per shard, and a miss fails its shard.
   - **Every run that counts starts cold:** a fresh target directory, no restored gamma cache,
     and `--incremental no`. The fresh state is what matters. gamma's run record and its
     compiler-exclusion inventory live in its cache below the target directory, and they can
     withdraw mutants as unviable without building them, even under `--incremental no`. The
     hints file (`gamma-hints.yaml`) also lists unviable mutants. Neither is committed.
3. **Choice (A), the mutant set.**
   - (A1) gamma's default set: 1,626 mutants on the samples. It misses 91 of cargo-mutants'
     mutants, 60 of them caught today.
   - (A2) `--mutators all`: 1,707. It misses 66, 35 of them caught today.
   - (A3) the default set plus the cargo-mutants operators that gamma lacks. Beyond what A2
     turns on, gamma has no such operators. The 91 are 31 `Some(_)` values (25 of them come
     back under A2), 25 operator mutants (`&&` to `||` in `let` chains, integer `+=` to `*=`
     and `-=` to `/=`, `>=` to `<` and `<` to `==`), 33 values that gamma cannot type-check
     from source and leaves out on purpose (`Ok(Default::default())`, `Default::default()`
     of unknown types, leaked values), and 2 `&str` literals. A3 therefore means an upstream
     change or our own mutator, which this ADR does not plan.

   **Recommendation: A2, `--mutators all`,** if the time allows. It costs 5% more mutants
   than A1, and it adds `fn_value.some`, which gives back 25 of the 31 `Some(_)` mutants (30
   of the 31 are caught today). The nightly's first nights measure whether the time allows.
   If it does not, A1.

   **Maintainer's pick:** open.
4. **Choice (B), whether test selection counts as evidence.**
   - (B1) Selection off (`--whole-test-binaries`) in the required ratchet and the nightly, so
     every test binary that can reach a mutant runs whole. Selection on only in the advisory
     diff job.
   - (B2) Selection on everywhere.

   On the matched mutants, selection changed no verdict. Under nextest it was 1.5x faster on
   `json.rs` plus `hook.rs` and 1.1x on `lints.rs` (against the run at a comparable load),
   and slower on `kernels`. It reports a mutant
   that no test reached as `uncovered` without running it. Its reach evidence comes from
   gamma's own observation, which our checks cannot verify.

   **Recommendation: B1.** Selection stays off wherever the result counts as evidence.

   **Maintainer's pick:** open.
5. **Choice (C), the tests left out of gamma's oracle.**
   - (C1) Make all 21 run under gamma: point #425's unmutated-root switch at gamma's copy, and
     find a gamma option, an upstream change or a change on our side for `--cap-lints`. One
     candidate on our side: the fixture tests give their nested builds their own rustflags,
     which would override the ones gamma injects. Whether that works is not tested.
   - (C2) Accept all 21 as a listed known limit.
   - (C3) A mix: the two tidy tests run under gamma through the switch now, and the 19
     clippy and lint-fixture tests are a known limit until gamma allows them to run.

   The tidy tests matter more. They read the tree, and the switch already exists. In the
   trial, no catch by cargo-mutants depended on the fixture tests. But they test the lint
   configuration, so mutants of the code that loads it lose those tests as an oracle while
   they are left out.

   **Recommendation: C3.** `tidy::unmutated` learns to recognise gamma's copy instead of
   cargo-mutants'. The fixture binaries are passed to `--exclude-test` with a
   comment that names this ADR and the upstream issue that we file.

   **Maintainer's pick:** open.
6. **Choice (D), the version.**
   - (D1) Pin 0.8.0, as tested.
   - (D2) Pin 0.9.0, published on the trial's day. Its changelog lists one bug fix, "keep
     large mutation schemas compilable (#430)", and no change to flags, reports or exit codes.

   The nightly builds one schema for the whole of xtask, which is larger than any of the
   trial's samples. The 0.9.0 fix may matter there.

   **Recommendation: D2, checked first.** The implementation pull request reruns the trial's
   `kernels` sample and the matched `lints.rs` mutants under 0.9.0 (minutes under gamma). It
   pins 0.9.0 if the verdicts are the same, and 0.8.0 otherwise. Each later bump is its own
   change under this ADR: it states the version and checksum and reruns the same check.

   **Maintainer's pick:** open.
7. **Choice (E), the test runner.** The trial found this choice; #405 did not ask it.
   - (E1) libtest (gamma's default): 1.9x to 3.6x faster. A test that hangs under a mutant is
     cut off by gamma's budget or its stall detector and gets `timeout`. In the ratchet that
     is no verdict.
   - (E2) `--nextest`: one process per test. nextest kills a test at 120 s
     (`.config/nextest.toml`), and a killed test fails. With gamma's own budget set above
     that, a mutant that hangs one test is caught. That matches today's ratchet, where a hang
     is caught when the hanging test starts within 180 s of the run (#428's ADR). In
     `mutants (diff)` and `mutants (full)` a hang is a timeout today: cargo-mutants' 120 s
     limit, counted from the run's start, comes before nextest's kill.
   - (E3) nextest in the ratchet, libtest in the nightly and the advisory job.

   Under E1, every mutant that makes a loop run without end blocks the rule-path pull request
   that touches it with no verdict. gamma's larger set (its `loop` family, deleted
   statements) makes those more common than with cargo-mutants.

   **Recommendation: E3.** It keeps each job's handling of a hang as it is today: caught in
   the ratchet, and a timeout, which fails the shard, in the nightly and the advisory job.
   The nightly and the advisory job get libtest's speed.

   **Maintainer's pick:** open.
8. **Choice (F), in-source suppressions.** gamma reads directives in the source, such as
   `// #[gamma::skip(<mutators>, reason = "…")]` and `// #[gamma::expect_survived]` (the
   attribute form does not compile without gamma). A directive in a rule path would take that
   code's mutants out of the ratchet's evidence. A mutant that cannot be killed (an equivalent
   mutant, such as the trial's `>=` to `>` in `kernels`' `reduce.rs`) needs some answer, since
   a missed mutant is a finding that no approval settles (ADR-0022).
   - (F1) Banned everywhere, by a row in tidy's ban table. An equivalent mutant is answered by
     rewriting the code.
   - (F2) Allowed with a `reason`, counted in the same budget as `#[expect]`. In a rule path,
     a new directive makes the ratchet class the change an edit, so the reviewer app or a code
     owner approves it.
   - (F3) Allowed freely.

   **Recommendation: F2.** It treats a suppression as `#[expect]` is treated today. The
   exclusions of `.cargo/mutants.toml` (process glue, matched by function name) move to
   directives under F2, or under F1 to `exclude-files` in a protected `gamma.toml` once the
   glue sits in its own files. gamma has no exclusion by mutant name.

   **Maintainer's pick:** open.
9. **The in-flight cargo-mutants work.**
   - **#417's outcome reuse (on `main`):** kept. Its key is per workspace and keeps its inputs.
     The pinned version that it covers through `.github/actions/setup/` becomes gamma's.
     Because the recorded runs change shape, the key's version becomes `outcome-key-2`, so no
     cargo-mutants run is ever reused as a gamma run. A key per mutant (#404) takes gamma's
     content-addressed mutant identity, which hashes the file, the item path, the mutator and
     the replacement.
   - **#435's nightly outcome store:** its key, plan and record code becomes unnecessary.
     gamma's identity, its hash shards and `cargo gamma merge --window 7` do the same work.
     A full gamma run of xtask probably does not fit one night (Consequences, the estimate),
     so the rotation stays. #435's trust rule carries over to the merged picture: only the
     nightly run on `main` writes it, into `main`'s cache scope. If #435 merges before the
     switch, the switch's pull request replaces its code.
   - **#428's `--max-fail=1:immediate`:** gamma stops a mutant's test run at the first failure
     by design ("Testing: test in parallel, stopping at first test failure", gamma's README),
     so the flag has no counterpart. The decision of #428's ADR, that a failure plus a hang
     counts as caught, carries over. `.cargo/mutants.toml` goes with cargo-mutants.
   - **#425's unmutated-root switch:** adapted under choice C. The variable
     `NAMI_UNMUTATED_ROOT` and its rules stay. The copy it recognises becomes gamma's scratch
     workspace.
   - **#356's surviving mutants:** fixed in #356 as the ratchet requires today, whatever this
     ADR decides.
   - **#426's 19 missed mutants:** they stay filed. They are gaps in the tests, not in the tool,
     and the trial's agreement on matched mutants says that gamma will report them too.
10. **Closing a route that the switch adds.** A test that reads `GAMMA_ACTIVE` could tell
    every mutant from the baseline and fail on all of them. It would make every mutant look
    caught without testing anything. A row in tidy's ban table refuses the names
    `GAMMA_ACTIVE` and `GAMMA_REACH` in our sources, as the names of ADR-0022 point 2 are
    refused.

## Enforcement

- **CODEOWNERS** (ADR-0015) on `.github/actions/setup/`, the workflows, `xtask/` and
  `bazel/` makes the code owner review the install, the flags and every call. The
  `gamma.toml`, if choice F creates one, is added to CODEOWNERS and to the ratchet's
  build-file list.
- **The ratchet's tests** (`ratchet::mutants`, `xtask/tests/ratchet.rs`, the canonical diffs
  end to end) are rewritten to run gamma. They pin the mapping of point 2: each gamma verdict,
  the exit codes, and a report whose counts disagree with the listing.
- **`cargo xtask doctor`** compares the local gamma with the pin (ADR-0019).
- **Tidy's ban table** holds point 10's names and, under F1, the directives. Under F2, the
  `#[expect]` budget counts the directives.
- **Not enforced:** the home image's version (the maintainer's, as today), and whether gamma
  keeps its documented behaviour from one version to the next. Point 6's check before each
  bump is the guard for the latter.

## Consequences

- **The mutant set changes.** On the trial's samples, cargo-mutants made 91 mutants that
  gamma's default set does not make (66 under `--mutators all`): 60 caught today, 35 under
  `--mutators all`. That is evidence that is lost, mostly `Some(_)`,
  `Ok(Default::default())`, integer `+=` to `*=` and leaked values. gamma adds about three
  times as many of its own, so most diffs get many more mutants, more survivors, and more
  ratchet findings to fix. The trial's candidates: three in `lints.rs` (`?` to a panic, a
  deleted call), and a probably equivalent one in `kernels`.
- **A mutant reached only by a doctest is a survivor** under gamma, which does not run
  doctests. Under cargo-mutants with nextest it was a survivor too. The lint library runs
  `cargo test` today, so its doctests stop counting.
- **The hook tests' cleared environments.** A mutant that only a child process with a cleared
  environment reaches is inactive there, and so survives. This is stricter, not looser. The
  trial found none among the 117 matched `hook.rs` mutants.
- **The lint library is untried.** If its UI tests cannot run under gamma (the injected
  `--cap-lints`, or gamma's warning on tests that run the compiler), the implementation stops
  and comes back to the maintainer before it switches `lints/`. Its mutation evidence is not
  dropped silently.
- **Memory.** gamma's default memory control needs a cgroup of its own. Where a runner cannot
  give one, the run uses `--memory off`. A mutant that exhausts memory then fails the job,
  which is no verdict, never a pass.
- **The nightly, an estimate.** Scaling the samples' ratio (4.2 gamma mutants per
  cargo-mutants mutant in xtask) gives about 22,000 gamma mutants in xtask, and about
  23,000 under A2. Per mutant, at four in flight on the trial's 32-thread host, the trial
  spans 0.57 s (matched mutants, libtest) to 16.7 s (the whole `lints.rs` population under
  nextest at a load of up to 187, stopped after 72 mutants). That puts a full run at about
  3.5 h to 100 h, with about 8.6 h at `lints.rs`' libtest rate of 1.4 s. These are estimates, not
  measurements. Survivors run every reachable test, and the trial did not split their cost
  out. A full run fits one night only at the fast end, so the rotation stays and the first
  nights measure. A seventh a night is about 3,100 mutants: 0.5 h to 15 h spread over the
  night's shards. The slow end does not fit four shards of 185 minutes. Then the shards per
  night or the nights rise, by the rule of ADR-20261202-1025.
- **The ratchet gets faster.** A rule-path pull request pays one build and one baseline per
  workspace (31 s plus 57 s for `json.rs` plus `hook.rs` in the trial, 225 s plus 258 s for
  `lints.rs` at a load of up to 189), then seconds per mutant instead of a rebuild each.
- **Maturity.** gamma had 11 releases in three months, and its `MIGRATION.md` lists breaking
  changes, so every bump is reviewed work (point 6). If gamma is abandoned, the spike's own
  plan (`research/mutants-c-spike`) is the fallback, and that would need a new ADR.

## Alternatives considered

- **Keep cargo-mutants beside gamma for the mutants gamma does not make.** The maintainer
  ruled this out ("switch to cargo-gamma entirely"). It would also keep two tools, two
  configurations and the slow path.
- **Build our own schemata (the spike).** The trial's recommendation replaced it: gamma
  matched cargo-mutants' verdicts and, under libtest, was faster than the prototype on both
  xtask samples,
  with no code of ours (no recursion-free walk, no blame for build errors).
- **The trial's step 1, a nightly beside cargo-mutants before the switch.** Superseded by the
  maintainer's decision. The nightly's first nights under gamma do that measuring instead.

## Evidence

- `docs/research/mutants-c-spike.md` on `req/cargo-gamma-trial` (PR #434): the trial's
  numbers, the matching rules, the 91 missing mutants by kind, the left-out tests, the setup
  and the checksum.
- cargo-gamma 0.8.0's `README.md` and `docs/CMDLINE.md` (from the installed crate): verdicts
  and their scoring, exit codes, `--in-diff`'s scope, hash sharding and `merge`, the stop at
  the first failure, the content-addressed identity, doctests not run, and that
  `.cargo/mutants.toml` is not read.
- cargo-gamma's `CHANGELOG.md` for 0.9.0 (GitHub and docs.rs, read 2026-12-04): one bug fix,
  "keep large mutation schemas compilable (#430)".
- Mutant counts of cargo-mutants: 5,288 in xtask (#425), 5,708 in the workspace (#435).

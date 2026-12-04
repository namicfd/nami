# ADR-20261204-1926: cargo-gamma replaces cargo-mutants

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0001 (Decision, the pinned binaries: cargo-gamma instead of cargo-mutants);
  ADR-0009 (Decision, the gate's line "`cargo mutants --in-diff` on the PR's changes": no
  mutation run on every pull request; and the post-merge "full mutation testing");
  ADR-0022 (point 3, the Mutants row: the tool, a time cap, and a run over the cap that the
  code owner settles; point 5, the tool that the carried mutation evidence comes from);
  ADR-20261202-1025 (points 1 and 2, how the nightly splits the mutants); ADR-20261203-1958
  (point 1, the flag that sets the number of jobs); ADR-20261203-2351 (the advisory job that
  it narrows no longer runs on pull requests); ADR-20261204-1241 (point 1, the tool whose
  pinned version the outcome key covers)
- Summary: cargo-gamma, pinned at 0.8.0, replaces cargo-mutants, which is removed. The
  ratchet runs gamma's mutants (all mutators, no test selection, nextest) only on a pull
  request that changes rule paths, under a time cap of at most 20 minutes, sized by one
  measured run before the switch. No other pull request runs mutants. The nightly is the
  full run (all mutators, no selection, libtest). Each per-PR run's time and catches are
  recorded and reviewed after two weeks or 20 rule-path pull requests.

## Context

The maintainer decided on 2026-12-04, relayed by his supervisor session: "let's just get rid of
cargo-mutant and switch to cargo-gamma entirely." This ADR records that switch. It does not
reopen it.

cargo-mutants builds every mutant on its own. At the spike's load, a mutant cost about 31 s,
nearly all of it build (`docs/research/mutants-c-spike.md`). The whole of `xtask`, 4,993
cargo-mutants mutants in the spike's count, comes to about 43 h of one job. That is why the
nightly rotates over seven nights (ADR-20261202-1025) and why an outcome store was built
(#435). It also makes mutation testing expensive on pull requests. One lint-heavy pull
request's `ratchet (head)` mutation run can hold a 6-vCPU home runner slot for up to 2 h
(#366: 37 minutes and 2.5 CPU-hours when it was relayed). On the same day the maintainer
gave his standing position, relayed by the runner session: **no mutation tests on every pull
request unless they get very cheap.**

cargo-gamma, from Microsoft's `ox-tools`, compiles all mutants of a crate into one build
(mutant schemata). It picks the active mutant at run time through the environment variable
`GAMMA_ACTIVE`.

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

The choices below were open in this pull request's first draft, each with a recommendation.
The maintainer took the recommendations ("yeah the recs sounds good", 2026-12-04), except for
the version, where he chose 0.8.0. He decided the per-PR question on the same day: "depends on
how fast mutants run and how good their expected signal is. 3 sounds good for now, but let's
monitor." Both were relayed by his proxy through the supervisor session. He then confirmed,
through the supervisor session on the same day: the advisory `mutants (diff)` leaves pull
requests; nextest in the ratchet and libtest in the nightly; gamma's skip comments are treated
as `#[expect]` is (a reason each, a budget, and listed for review); and the per-PR cap is twice
the condition run, at most 20 minutes, with a run over the cap as no verdict that the code
owner settles.

## Decision

1. **cargo-gamma replaces cargo-mutants in ADR-0001's list of pinned binaries.**
   - **The version is 0.8.0, as tested.** It is installed with
     `cargo install --locked cargo-gamma@=0.8.0`. cargo checks the `.crate` against the
     index's sha256, `7853749b06af500e831bec1fde5b7a90afebc7bab2056ac006569ed500b53312`, from
     `microsoft/ox-tools` commit `6650196c`. 0.9.0 is evaluated in a change of its own; any
     bump states the new version and checksum, and reruns the trial's `kernels` sample and its
     matched `lints.rs` mutants to show the same verdicts.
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
2. **No mutation tests on every pull request.** This is the maintainer's standing position:
   mutants run on every pull request only once they are very cheap, and that takes a new
   ADR.
   - The advisory `mutants (diff)` (`mutants.yml`) no longer runs on pull requests, so
     ADR-20261203-2351's exclusion has nothing left to narrow. An agent may run
     `cargo gamma run --in-diff` locally for feedback, with test selection on.
   - The ratchet runs mutants only on a pull request that changes rule paths (point 3). That
     scope is the ratchet's today: a pull request that changes no rule path skips mutation
     testing and the review check, and the other checks give its verdict (`ratchet.rs`,
     "no rule path changed"). A merge group runs no mutants and judges the carried evidence
     (ADR-0022, point 5), as today.
3. **The ratchet's per-PR mutants run under a cap (option iii).**
   - **The run.** For each workspace with a changed rule-path source, `ratchet observe` runs
     `cargo gamma run --in-diff` over the rule-path diff. It uses `--mutators all`,
     `--whole-test-binaries` (no selection) and `--nextest`. It passes `--no-config`, so gamma
     reads no `gamma.toml`, and its flags come from the base's ratchet code. The head still
     shapes the run in two ways. Its in-source directives apply (point 12), and a new one in a
     rule path makes the change an edit. Its `.config/nextest.toml` sets the 120 s kill of
     point 11, and `.config/` is code-owned. Today the head's `.cargo/mutants.toml` shapes the
     run in the same way, and its exclusions move into those directives.
   - **The judge.** It reads gamma's listing (`cargo gamma list mutants --in-diff`), its JSON
     report and its exit code, and they must agree. It maps the verdicts:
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
   - **The cap.** The mutation phase of a pull request's observation (gamma's build, baseline
     and mutants, for both workspaces, and the null runs) has a time limit, `CAP`, a
     constant of `ratchet::mutants`. It is twice the condition run's time (point 4), rounded
     up to whole minutes, and never more than 20 minutes. A run that reaches the cap is
     stopped and recorded as over the cap.
   - **Over the cap.** That run's mutants are not proven, so the verdict is no verdict, which
     the code owner's approval of the head settles (ADR-0022's allow-list of point 3). Then
     the nightly tests those mutants after the merge. This one kind of missing evidence
     becomes settleable; every other kind stays as ADR-0022 says. The other remedy is to split
     the pull request.
   - **The number of jobs** (ADR-20261203-1958) keeps its constants and becomes gamma's `-j`:
     1 on a 4-vCPU runner, 2 on a 6-vCPU one. Under gamma one build serves every mutant, and
     under `--nextest` each job runs one test process at a time. So the load on each test is no
     greater than with cargo-mutants' two full suites, which were measured.
   - **Additive rule pull requests** keep their proof: "mutation testing misses nothing" now
     means gamma's run within the cap.
4. **The condition run: measured before the switch.** Before gamma becomes the ratchet's
   required mutation check, the switch's pull request runs one full ratchet observation with
   gamma (all mutators, no selection, nextest, the jobs of point 3) on the home runner. It
   runs on a realistic rule-path diff: #366's, the lint-heavy case of Context, or, if that is
   gone, the largest rule-path diff merged in the week before. The pull request reports its
   build, baseline, mutant and total times, its mutant count and its verdicts, and derives
   `CAP` from them (point 3). If the run takes more than 10 minutes, so that `CAP` would exceed
   20, the switch goes back to the maintainer before it happens, with option (i) of point 5 as
   the alternative.
5. **The per-PR runs are monitored.**
   - **Recorded:** for each per-PR mutation run, its wall time per workspace, whether it hit
     the cap, its mutant count, and its missed mutants. The judge prints them in the ratchet's
     summary (the job summary of the `ratchet` job), and the observation records them in
     `observations.json`, which the `ratchet-observations` artifact keeps for 90 days.
   - **The signal:** a per-PR run that reports a missed mutant catches a gap before the merge.
     Without that run, the nightly would have found it only after the merge. So the measure is
     the number of rule-path pull requests whose runs reported at least one missed mutant,
     against all rule-path pull requests with a run.
   - **Review:** two weeks after the switch's pull request merges, or after 20 rule-path pull
     requests with a gamma run, whichever comes first. A session collects the records from the
     artifacts and reports them to the maintainer: the median and slowest times, the runs over
     the cap, and the signal.
   - **Back to the maintainer** if more than one run in five hits the cap, or the median run
     takes more than half the cap, or fewer than one rule-path pull request in ten had a
     missed mutant caught before its merge. The fallback is option (i): no per-PR mutants;
     additive rule pull requests lose the mutation part of their proof, and the nightly files
     each missed mutant as an issue. That needs a new ADR, which changes the judge so that a
     rule-path pull request without mutation evidence still gets a verdict. Today it gets
     none (`mutation testing was skipped (--no-mutants)` is missing evidence).
6. **The nightly `mutants (full)` is the full run.** It runs gamma over the workspace with
   `--mutators all`, `--whole-test-binaries` and libtest, in shards (`--shard-count`,
   `--shard-index`). gamma assigns a mutant to a shard by a hash of its content-addressed
   identity, so a mutant keeps its shard while the code around it changes. The week's reports
   merge into one picture with `cargo gamma merge --window 7`. Every other rule of
   ADR-20261202-1025 holds: at most four runners a night, a report per shard, and a miss
   fails its shard.
7. **Every run that counts starts cold:** a fresh target directory, no restored gamma cache,
   and `--incremental no`. The fresh state is what matters. gamma's run record and its
   compiler-exclusion inventory live in its cache below the target directory, and they can
   withdraw mutants as unviable without building them, even under `--incremental no`. The
   hints file (`gamma-hints.yaml`) also lists unviable mutants. Neither is committed.
8. **The mutant set is all of gamma's mutators (`--mutators all`).** On the trial's samples it
   made 1,707 mutants. It misses 66 of cargo-mutants' mutants, 35 of them caught today.
   cargo-mutants' remaining operators have no counterpart in gamma: 25 operator mutants
   (`&&` to `||` in `let` chains, integer `+=` to `*=` and `-=` to `/=`, `>=` to `<` and `<` to
   `==`), values that gamma cannot type-check from source and leaves out on purpose
   (`Ok(Default::default())`, `Default::default()` of unknown types, leaked values), and 2
   `&str` literals.
9. **Test selection.** It stays off wherever the result counts as evidence: in the ratchet
   and the nightly (`--whole-test-binaries`). It is allowed only in local runs for feedback,
   now that `mutants (diff)` no longer runs (point 2). Selection reports a mutant that no test
   reached as `uncovered` without running it. Its reach evidence comes from gamma's own
   observation, which our checks cannot verify.
10. **The tests left out of gamma's oracle.**
    - **Tidy's two tests run.** `tidy::unmutated` recognises gamma's scratch copy instead of
      cargo-mutants', and the tests read the checkout that `NAMI_UNMUTATED_ROOT` names, as
      #425 decided.
    - **The 19 clippy and lint-fixture tests are a known limit.** `--cap-lints=allow`, which
      gamma injects, silences them. Their binaries (`clippy_fixtures`, `style_guide_examples`)
      are passed to `--exclude-test`, with a comment that names this ADR and the upstream
      issue that we file. They come back when gamma allows them to run. In the trial no catch
      by cargo-mutants depended on them. They test the lint configuration, though, so the code
      that loads it loses them as an oracle meanwhile.
11. **The test runner.** nextest in the ratchet, and libtest (gamma's default) in the nightly.
    Each job keeps today's handling of a test that hangs:
    - **In the ratchet** nextest kills a test at 120 s (`.config/nextest.toml`), and a killed
      test fails, so the mutant is caught. gamma's own budget is set above 120 s. Today the
      same holds when the hanging test starts within 180 s of the run (#428's ADR).
    - **In the nightly** gamma's budget or its stall detector cuts the hang off as a
      `timeout`, which fails the shard. Today cargo-mutants' 120 s limit, counted from the
      run's start, does the same. libtest is 1.9x to 3.6x faster there.
12. **In-source suppressions are treated as `#[expect]` is.** gamma reads directives in
    comments, such as `// #[gamma::skip(<mutators>, reason = "…")]` and
    `// #[gamma::expect_survived]`. The attribute form does not compile without gamma.
    - A directive needs a `reason` and counts in the same budget as `#[expect]`.
    - A pull request that adds one lists it in its description, for review.
    - In a rule path, a new directive makes the ratchet class the change an edit, so the
      reviewer app or a code owner approves it.
    - This is how a mutant that cannot be killed (an equivalent mutant) is answered. A missed
      mutant is otherwise a finding that no approval settles.
    - The exclusions of `.cargo/mutants.toml` (process glue, matched by function name) become
      such directives. gamma has no exclusion by mutant name.
13. **A failing test catches the mutant.** gamma stops a mutant's test run at the first
    failure ("Testing: test in parallel, stopping at first test failure", gamma's README). So
    the rule of #428's ADR carries over: a mutant that makes one test fail while another hangs
    counts as caught. The switch's tests confirm this. If gamma does not stop at the first
    failure, that goes back to the maintainer. `.cargo/mutants.toml`, which carries #428's
    flag, goes with cargo-mutants.
14. **The in-flight cargo-mutants work.**
    - **#417's outcome reuse (on `main`):** kept. Its key is per workspace and keeps its inputs.
      The pinned version that it covers through `.github/actions/setup/` becomes gamma's.
      Because the recorded runs change shape, the key's version becomes `outcome-key-2`, so no
      cargo-mutants run is ever reused as a gamma run. A key per mutant (#404) takes gamma's
      content-addressed mutant identity, which hashes the file, the item path, the mutator and
      the replacement.
    - **#435's nightly outcome store:** its key, plan and record code becomes unnecessary.
      gamma's identity, its hash shards and `cargo gamma merge` do the same work. A full gamma
      run of xtask probably does not fit one night (Consequences, the estimate), so the
      rotation stays. #435's trust rule carries over to the merged picture: only the nightly
      run on `main` writes it, into `main`'s cache scope. If #435 merges before the switch, the
      switch's pull request replaces its code.
    - **#425's unmutated-root switch:** adapted (point 10).
    - **#356's surviving mutants:** fixed in #356 as the ratchet requires today, whatever this
      ADR decides.
    - **#426's 19 missed mutants:** they stay filed. They are gaps in the tests, not in the
      tool, and the trial's agreement on matched mutants says that gamma will report them too.
15. **Closing a route that the switch adds.** A test that reads `GAMMA_ACTIVE` could tell
    every mutant from the baseline and fail on all of them. It would make every mutant look
    caught without testing anything. A row in tidy's ban table refuses the names
    `GAMMA_ACTIVE` and `GAMMA_REACH` in our sources, as the names of ADR-0022 point 2 are
    refused.

## Enforcement

- **CODEOWNERS** (ADR-0015) on `.github/actions/setup/`, the workflows, `xtask/` and
  `bazel/` makes the code owner review the install, the flags, the cap and every call.
- **The ratchet's tests** (`ratchet::mutants`, `xtask/tests/ratchet.rs`, the canonical diffs
  end to end) are rewritten to run gamma. They pin point 3: each gamma verdict, the exit
  codes, a report whose counts disagree with the listing, and a run over the cap, which is
  no verdict that only the code owner's approval settles.
- **`CAP`** is a constant of `ratchet::mutants`. A unit test holds it at 20 minutes or less.
  Raising it above 20 minutes needs a new ADR.
- **`mutants.yml`** loses its `pull_request` trigger. `xtask/tests/workflows.rs` pins that no
  workflow triggered by pull requests runs gamma outside the ratchet.
- **`cargo xtask doctor`** compares the local gamma with the pin (ADR-0019).
- **Tidy's ban table** holds point 15's names. The `#[expect]` budget counts gamma's
  directives (point 12). That a pull request lists a new directive in its description rests
  on the review; no check enforces it.
- **The condition run** (point 4) and **the review** (point 5) are steps for the session that
  does them, reported on the pull request and to the maintainer. No check runs them.
- **Not enforced:** the home image's version (the maintainer's, as today), and whether gamma
  keeps its documented behaviour from one version to the next. Point 1's check before each
  bump is the guard for the latter.

## Consequences

- **Fewer mutation runs on pull requests.** Only rule-path pull requests run mutants, under
  at most 20 minutes, where one lint-heavy run held a home runner slot for up to 2 h. Every
  other pull request runs none. A pull request outside the rule paths that leaves a mutant
  uncaught is found only by the nightly, after the merge, as the advisory job's misses were
  never blocking.
- **The mutant set changes.** gamma does not make 66 of cargo-mutants' mutants on the trial's
  samples; 35 of them are caught today. That is lost evidence, spread over several kinds.
  The largest are integer `+=` to `*=` (9) and `Default::default()` of types that gamma
  cannot type-check (6), then `Ok(Default::default())` (5), the `Some(_)` values that
  `fn_value.some` does not cover, and `>=` to `<` and `<` to `==` (4). gamma adds about
  three times as many mutants of its own, so most diffs get many more mutants, more
  survivors, and more ratchet findings to fix. The trial's candidates: three in `lints.rs`
  (`?` to a panic, a deleted call), and a probably equivalent one in `kernels`.
- **A run over the cap is settleable missing evidence**, a narrow loosening of ADR-0022 that
  this ADR approves. The code owner's approval settles it, and the nightly tests the mutants
  after the merge.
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
  cargo-mutants mutant in xtask) gives about 22,000 gamma mutants in xtask, and about 23,000
  with all mutators, the set that the nightly runs. Per mutant, at four in flight on the
  trial's 32-thread host, the trial spans 0.57 s (matched mutants, libtest) to 16.7 s (the
  whole `lints.rs` population under nextest at a load of up to 187, stopped after 72
  mutants). For 23,000 mutants that puts a full run at about 3.6 h to 107 h, with about 8.9 h
  at `lints.rs`' libtest rate of 1.4 s. These are estimates, not measurements. Survivors run
  every reachable test, and the trial did not split their cost out. A full run fits one night
  only at the fast end, so the rotation stays and the first nights measure. A seventh a night
  is about 3,300 mutants: 0.5 h to 15 h spread over the
  night's shards. The slow end does not fit four shards of 185 minutes. Then the shards per
  night or the nights rise, by the rule of ADR-20261202-1025.
- **Maturity.** gamma had 11 releases in three months, and its `MIGRATION.md` lists breaking
  changes, so every bump is reviewed work (point 1). If gamma is abandoned, the spike's own
  plan (`research/mutants-c-spike`) is the fallback, and that would need a new ADR.

## Alternatives considered

- **Keep cargo-mutants beside gamma for the mutants gamma does not make.** The maintainer
  ruled this out ("switch to cargo-gamma entirely"). It would also keep two tools, two
  configurations and the slow path.
- **(i) No per-PR mutants; the nightly files misses as issues.** Additive rule pull requests
  would lose the mutation part of their proof. It is the fallback of point 5, if the per-PR
  runs prove slow or rarely useful.
- **(ii) Additive rule pull requests need the code owner while per-PR mutants are off.**
  Rejected: it adds the approvals that ADR-0022's additive class exists to save.
- **Selection on in the ratchet.** Rejected: its reach evidence is gamma's, and our checks
  cannot verify it (point 9).
- **libtest in the ratchet.** Rejected: a mutant that hangs a test would be a timeout, so no
  verdict, and block its pull request, where today it is caught.
- **Ban gamma's directives.** Rejected: it leaves an equivalent mutant without an answer but a
  rewrite of the code.
- **Pin 0.9.0 now.** Not chosen: it was not tested. Its only change is a fix for large
  schemas ("keep large mutation schemas compilable (#430)"), which the nightly's whole-xtask
  build may need. Its own change evaluates it.
- **Build our own schemata (the spike).** The trial's recommendation replaced it: gamma
  matched cargo-mutants' verdicts and, under libtest, was faster than the prototype on both
  xtask samples, with no code of ours (no recursion-free walk, no blame for build errors).
- **The trial's step 1, a nightly beside cargo-mutants before the switch.** Superseded by the
  maintainer's decision. The condition run (point 4) and the nightly's first nights under
  gamma do that measuring instead.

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
- `xtask/src/ratchet.rs` and `ratchet/mutants.rs` on `main`: a pull request without a changed
  rule path skips mutation testing; `--no-mutants` on one with a changed rule path is missing
  evidence, so no verdict.
- #366's `ratchet (head)`: 37 minutes and 2.5 CPU-hours of mutation run when the maintainer's
  position was relayed, 2026-12-04.

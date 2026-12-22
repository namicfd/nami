# ADR-20261204-1926: cargo-gamma replaces cargo-mutants

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0001 (Decision, the pinned binaries: cargo-gamma instead of cargo-mutants); ADR-0009
  (Decision, the post-merge "full mutation testing": its tool); ADR-0022 (Enforcement, the
  canonical diffs' end-to-end tests: no mutation testing and no carried evidence);
  ADR-20261204-2002 (point 5, the nightly now mutates the lint library too; point 6, the interim
  ends: no mutation tests on pull requests stays the rule)
- Summary: cargo-gamma, pinned at 0.8.0 by version and checksum, replaces cargo-mutants, which
  is removed. It runs only in the nightly `mutants (full)`: all mutators, no test selection,
  libtest, in hash shards over the root workspace and the lint library. No pull request runs
  mutation tests (ADR-20261204-2002 stays the rule); that can be revisited once mutation runs
  are much cheaper.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends, the Context and point 6 stand without
  the ADR on the rotation; point 13, the head job's time and the merge queue's 60 minutes

## Context

The maintainer decided on 2026-12-04, relayed by his supervisor session: "let's just get rid of
cargo-mutant and switch to cargo-gamma entirely." This ADR records that switch.

cargo-mutants builds every mutant on its own. At the spike's load, a mutant cost about 31 s,
nearly all of it build (`docs/research/mutants-c-spike.md`). That is why the nightly rotates over
seven nights. One lint-heavy pull request's mutation run held a 6-vCPU home runner slot for up to
2 h (#366: 37 minutes and 2.5 CPU-hours when it was relayed). On 2026-12-04 the maintainer gave
his standing position, relayed by the runner session: **no mutation tests on every pull request
unless they get very cheap.** ADR-20261204-2002 then turned mutation testing off on pull requests,
as an interim until this ADR.

cargo-gamma, from Microsoft's `ox-tools`, compiles all mutants of a crate into one build
(mutant schemata). It picks the active mutant at run time through the environment variable
`GAMMA_ACTIVE`.

The trial in `docs/research/mutants-c-spike.md` (section "cargo-gamma trial", PR #434) ran
cargo-gamma 0.8.0 against cargo-mutants 27.1.0 on the spike's three samples:

- **Speed.** On the mutants both tools make, with four mutants in flight, gamma was 30x to 58x
  faster on `json.rs` plus `hook.rs`, 6.5x to 23x on `lints.rs` (1.9x in one run at a load of
  up to 189), and 8x to 9x on `kernels`. Under libtest it was 1.9x to 3.6x faster than under
  its `--nextest` mode.
- **Verdicts.** 334 of the 335 matched mutants got the same verdict. The exception is #414's
  mutant, which cargo-mutants caught only because its marker comment made a line too long.
- **Mutant set.** gamma makes 1,626 mutants where cargo-mutants made 426. With
  `--mutators all`, it does not make 66 of cargo-mutants' mutants, 35 of them caught today.
- **Oracle.** `--cap-lints=allow`, which gamma injects into its copy's builds, silences the
  clippy and lint fixture tests (`clippy_fixtures`, `style_guide_examples`). The two tidy tests
  that read the tree (`workspace_is_tidy`, `tidy_exit_code_follows_the_result`) read gamma's
  instrumented copy.

The maintainer took the trial's recommendations ("yeah the recs sounds good", 2026-12-04),
with version 0.8.0, and first chose capped per-PR runs on rule-path pull requests, under the
condition that one full ratchet observation with gamma fit in 10 minutes. That condition run
did not fit. On #366's rule-path diff (`xtask/src/tidy/`, 491 mutants, all mutators, no
selection, nextest, two mutants at a time, on 6 cores of a host that other sessions loaded to
an average of 17 to 47), gamma took 5 min 10 s to build and run its baseline. After 11 min
19 s of mutants it had judged 78 of 491 (67 killed, 11 unviable, none survived), so the whole
run extrapolates to about 70 minutes. On 2026-12-05 the maintainer decided, relayed by his
proxy: "let's go with option 1 for now until we have the mutant under better control." Option
1 is no mutation tests on pull requests, and gamma in the nightly only.

## Decision

1. **cargo-gamma replaces cargo-mutants in ADR-0001's list of pinned binaries.**
   - **The version is 0.8.0, pinned by checksum too.** The setup action
     (`.github/actions/setup/action.yml`) checks that the crates.io index's sha256 for 0.8.0 is
     `7853749b06af500e831bec1fde5b7a90afebc7bab2056ac006569ed500b53312`, the one the trial
     tested (`microsoft/ox-tools` commit `6650196c`), and then runs
     `cargo install --locked cargo-gamma@0.8.0`, which checks the downloaded `.crate` against
     the index. 0.9.0 is evaluated in a change of its own; any bump states the new version and
     checksum.
   - The setup action installs it in place of cargo-mutants, only in the jobs that ask for it: its
     default tool set leaves it out, and only the nightly's two mutation jobs ask, so no other job
     builds it. `cargo xtask doctor` checks its version. The home runner's image holds it once the
     maintainer rebuilds the image; until then a mutation job there installs it itself, about 2 min
     20 s in the trial.
   - **Bazel** does not fetch it: mutation testing stays on cargo (`bazel/README.md`).
   - It is a dev tool. gamma injects its runtime crate `cargo-gamma-rt` into its scratch copy's
     manifests and lockfile only, so `Cargo.lock`, `deny.toml` and ADR-0014's `unsafe` rule are
     untouched.
   - cargo-mutants, `.cargo/mutants.toml` and every cargo-mutants call in CI go. No job runs
     both tools.
2. **No mutation tests on pull requests.** ADR-20261204-2002 stays the rule, no longer as an
   interim: no pull request and no merge group runs mutation tests, and the ratchet runs with
   `--no-mutants`. Per-PR runs can be revisited once mutation runs are much cheaper, by a new
   ADR. An agent may run `cargo gamma run --in-diff` locally for feedback.
3. **The ratchet's canonical diffs run without mutation testing,** as CI's ratchet does. The
   nightly `ratchet (canonical diffs)` ran them with the real cargo-mutants; that tool is gone.
   The ratchet's code for a run without `--no-mutants`, which still calls cargo-mutants, and
   #417's outcome reuse go in a follow-up (#465), or are ported to gamma by the ADR that brings
   per-PR runs back.
4. **The nightly `mutants (full)` is the full run, with gamma.** It runs `cargo gamma run` with
   all mutators (`--mutators all`), every test of each reachable test binary
   (`--whole-test-binaries`: no selection, whose reach evidence our checks cannot verify), and
   gamma's default runner, libtest.
5. **It covers the lint library.** The root workspace and `lints/`, its own workspace on a
   pinned nightly, are mutated in shards of their own. A local run on `lints/` passed gamma's
   baseline, and its UI tests killed mutants. This closes ADR-20261204-2002's gap that no
   dylint lint got mutation testing in CI.
6. **The rotation over seven nights stays, on gamma's shards.** gamma puts a mutant in a shard by
   a hash of its identity (`--shard-count`, `--shard-index`), which a merge elsewhere does not
   change, unlike cargo-mutants' slices. Each workspace has `7 * per_night` shards; `per_night` is
   the fewest that keep a shard at `PER_SHARD` mutants or fewer, at most 3 for the root workspace
   and 1 for `lints/`, so a night still holds at most four runners. `PER_SHARD` starts at 1,200, a
   guess that the first nights measure. A shard that runs out of time says so; then `PER_SHARD`,
   `PER_NIGHT_MAX` or `NIGHTS` changes in `post-merge.yml`.
7. **A shard fails on any mutant that is not detected.** `--min-score 100` fails it on a mutant that
   survived, timed out, ran out of memory or that no test reached, and `--max-flaky 0` on one that
   could not be judged. gamma's exit status 3 (a red baseline, a tree that does not build) fails it
   too. Both gates also fail on `pending` work, a mutant that gamma never judged (cargo-gamma 0.8.0,
   `docs/DESIGN.md`, "Verdicts, scoring, and exit behavior"), so a shard that passes has judged
   every mutant of its shard. That replaces the cargo-mutants shard's check that the mutants it
   tested matched its listing: the shard no longer lists its mutants. A mutant withdrawn without a
   test run counts as judged, outside the score: `unviable`, as in that check, and `notbuilt`. It
   reports gamma's summary line and the mutants not detected in the job summary, and uploads gamma's
   log, its JSON report and its progress log (a line per verdict, written as it goes, so a shard
   that runs out of time still shows what it tested), kept 14 days.
8. **Every shard starts cold:** it deletes gamma's state below `target/` and `lints/target/`
   before it runs, since on GitHub's runners the setup action restores a build cache, and it
   passes `--incremental no`, so no earlier run's record withdraws a mutant without building it. It
   saves no build cache: gamma's build would not fit beside the others. Each test binary gets at
   least 120 seconds (`--minimum-test-timeout 120`), and gamma's budget or stall detector cuts a
   hang off as a timeout, which fails the shard. `--memory off`: a runner gives gamma no cgroup of
   its own, so a mutant that exhausts memory fails the job, never passes.
9. **The tests left out of gamma's oracle.**
   - **Tidy's two tests run.** `tidy::unmutated` (#425) recognises gamma's scratch copy,
     `.../cargo-gamma/<16 hex digits>/workspace`, and in it the tests read the checkout that
     `NAMI_UNMUTATED_ROOT` names, which the nightly sets.
   - **The clippy and lint fixture tests are a known limit.** Their binaries
     (`clippy_fixtures`, `style_guide_examples`) are passed to `--exclude-test`, since gamma's
     `--cap-lints=allow` silences them. In the trial no catch by cargo-mutants depended on
     them. They test the lint configuration, so the code that loads it loses them as an oracle
     until gamma lets them run.
10. **In-source suppressions are treated as `#[expect]` is.** gamma reads directives in
    comments, such as `// #[gamma::skip(reason = "…")]`. The attribute form does not compile
    without gamma.
    - A directive needs a `reason`, counts in the same budget as `#[expect]`, and a pull
      request that adds one lists it in its description, for review.
    - This is how a mutant that cannot be killed (an equivalent mutant) is answered.
    - `.cargo/mutants.toml`'s exclusions become 17 such directives, on the process glue that it
      excluded by function name (gamma has none by name), and `--exclude-file
      xtask/src/main.rs`.
    - The budget's count of directives, the check for their `reason`, and a ban of the names
      `GAMMA_ACTIVE` and `GAMMA_REACH` in our sources (a test that read them could fail every
      mutant without testing anything) come in #464. Until then the review holds them.
11. **The in-flight cargo-mutants work.** #428 (stop a mutant's test run at its first failure,
    in `.cargo/mutants.toml`) and #435 (an outcome store for the cargo-mutants nightly) are
    superseded: the file and the slices go, and gamma's identity, hash shards and
    `cargo gamma merge` cover what the store did. #426's 19 missed mutants stay filed.
12. **`cargo-locked` covers gamma.** Tidy's rule asks a `cargo gamma` command for
    `--cargo-arg=--locked`, as it asks a `cargo mutants` run. gamma cannot keep a lockfile as it is:
    it adds its runtime to its scratch copy's manifest, so it turns `--locked` into `--offline` for
    its builds and test runs (cargo-gamma-lib 0.8.0, `adjust_lock_flags` in
    `src/exec/cargo_options.rs`). They then resolve nothing from the network, and the lockfile they
    change is the copy's. Its discovery runs `cargo metadata` in the checkout without these
    arguments, in `list` and `run` alike. So each shard first runs `cargo fetch --locked`, which
    fails if the checkout's `Cargo.lock` is not current and fetches the crates that the offline
    builds need. `cargo gamma list` is exempt: it refuses `--locked` (cargo-gamma 0.8.0 fails with
    "unexpected argument '--locked' found") and has no `--cargo-arg`, so no form of it could pass.
    Its `cargo metadata` may then update `Cargo.lock` in the checkout of the job that plans the
    shards, which builds nothing after it.
13. **`ratchet (head)` asks the setup action for `cargo-dylint` only,** the one pinned tool its
    observation runs. The tools cache is saved only on `main`, so after any pin change, as this
    ADR's, a merge group's job on GitHub's runners finds no tools cache and builds its tools from
    source. In this ADR's first merge-group run the default set, gamma included, took the setup
    step 11 min 48 s, and the observation did not finish within the job's 15 minutes. cargo-dylint
    and dylint-link took 1 min 46 s of that, so the job kept its 15 minutes. It has had 30 on
    GitHub's runners since ADR-20261206-1739, within the merge queue's 60.

## Enforcement

- **CODEOWNERS** (ADR-0015) on `.github/`, `xtask/` outside the rule paths, `docs/design/`
  and `docs/operations/` makes the code owner review the install, the flags and every call.
  Point 12's rule files are rule paths, an edit that the reviewer app or a code owner approves
  (ADR-0022).
- **The setup action** fails when the index's checksum for 0.8.0 is not the pinned one.
  `cargo xtask doctor` compares the local gamma with the pin (ADR-0019).
- **`xtask/tests/workflows.rs`** finds every job that runs `cargo gamma run` and holds it to
  the Vulkan install and no skipped step, as it held the cargo-mutants jobs; today only
  `mutants-full` runs it.
- **Tidy's `cargo-locked`** holds point 12, with its cases.
- **Not enforced yet:** point 10's count, reason and ban (#464), and the removal of the
  ratchet's dormant cargo-mutants path (#465). Not enforced at all: the home image's version
  (the maintainer's, as today), and whether gamma keeps its documented behaviour from one
  version to the next; each bump is reviewed work.

## Consequences

- **No mutation tests on pull requests,** as under ADR-20261204-2002. A change whose tests do
  not pin its code merges, and the nightly reports its mutants after merge, as a red shard.
- **The lint library is mutation-tested,** nightly, for the first time in CI.
- **More mutants, more survivors at first.** All of gamma's mutators make about 24,000
  unsuppressed mutants in the root workspace (24,436 listed, 408 of them suppressed) and 697
  in `lints/`, against about 5,700 cargo-mutants mutants. The first rotation will report many
  survivors that cargo-mutants never made. Each is a gap to fix in the tests, or an equivalent
  mutant to answer with a directive.
- **The mutant set changes.** gamma does not make 66 of cargo-mutants' mutants on the trial's
  samples (integer `+=` to `*=`, `Default::default()` of types it cannot type-check,
  `Ok(Default::default())`, some `>=`/`<` swaps). That is lost evidence.
- **Doctests do not count.** gamma does not run them, so a mutant reached only by a doctest is
  a survivor.
- **The nightly's time is unmeasured.** A seventh of the workspace a night is about 3,400 mutants
  over three shards. Under libtest the trial ran 0.57 s (`json.rs` plus `hook.rs`, 120 s for 212
  mutants) to 1.4 s (`lints.rs`, 95 s for 69) a mutant, which puts that at about 0.5 h to 1.3 h of
  runner time, before builds and survivors, which run every reachable test; under nextest at high
  load the median reached 13.3 s. The first nights measure it, and the limits in `post-merge.yml`
  move, not the set of mutants.
- **Maturity.** gamma had 11 releases in three months, and its `MIGRATION.md` lists breaking
  changes, so every bump is reviewed work. If gamma is abandoned, the spike's own plan
  (`research/mutants-c-spike`) is the fallback, and that needs a new ADR.

## Alternatives considered

- **Capped per-PR runs on rule-path pull requests (option iii).** First chosen, then dropped:
  the condition run took about 70 minutes where 10 was the limit.
- **Keep cargo-mutants beside gamma.** Ruled out by the maintainer ("switch to cargo-gamma
  entirely"); it would also keep two tools and two configurations.
- **Selection on in the nightly.** Rejected: its reach evidence is gamma's own, which our
  checks cannot verify.
- **nextest in the nightly.** Not chosen: libtest was 1.9x to 3.6x faster in the trial, and a
  hang fails the shard either way.
- **Ban gamma's directives.** Rejected: it leaves an equivalent mutant without an answer but a
  rewrite of the code.
- **Pin 0.9.0 now.** Not chosen: it was not tested. Its only change is a fix for large schemas
  ("keep large mutation schemas compilable (#430)"), which the nightly's whole-xtask build may
  need; its own change evaluates it.

## Evidence

- `docs/research/mutants-c-spike.md` (PR #434): the trial's numbers, the missing mutants by kind,
  the left-out tests and the checksum.
- cargo-gamma 0.8.0's `README.md`, `docs/CMDLINE.md` and `docs/CONFIG.md` (from the installed
  crate): verdicts and the score, `--min-score`, exit codes, hash sharding, directives, and
  that `.cargo/mutants.toml` is not read.
- The condition run (2026-12-04, on #443): #366's rule-path diff, the numbers in Context.
- Local runs on `main` with #443 applied (2026-12-05): `cargo gamma list mutants` (24,436
  mutants in the root workspace, 408 suppressed by the 17 directives, and 697 in `lints/`),
  and one `lints/` shard of 6 mutants (baseline passed, 4 killed by UI tests, 2 survived, 91 s).

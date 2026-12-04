# ADR-20261203-1958: Ratchet mutants jobs

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-0022 (point 3, the Mutants row: how many mutants cargo-mutants tests at once),
  ADR-20261202-0854 (Context: the ratchet's verdict reproducible from the seed, which the
  mutation run now meets only outside the window of Consequences)
- Summary: The ratchet's mutation run passes cargo-mutants `--jobs`, one job per 3 threads that
  `std::thread::available_parallelism` reports, at least 1 and at most 2: 1 on a 4-vCPU GitHub
  runner and 2 on a 6-vCPU home runner. The same mutants run, under the same limits; a mutant
  whose test comes near nextest's per-test limit can be judged differently under two jobs
  (Consequences).

## Context

`ratchet observe` (ADR-0022, point 3) runs `cargo mutants --in-diff` on the rule-path diff of
each workspace. It passed no `--jobs`, so cargo-mutants built and tested one mutant at a time.
On lint PRs that step is most of the ratchet's wall time (issue #290): #222 took 400 s on
GitHub's runner, and #237 2,277 s. A warm build cache barely changed either, so the time goes to
testing mutants, not to building. Under ADR-20261203-0937, while the repository variable
`NAMI_CHECKS_RUNNER` names it, `ratchet (head)` runs on the maintainer's runner, in virtual
machines with 6 vCPU and 12 GB each, so a second job has room.

Jobs that run at once slow each other's builds and tests. Two limits read the time a test takes:

- **cargo-mutants' own timeout** (`--timeout 300`, per mutant, both workspaces). A mutant that
  times out is neither caught nor missed, and the judge makes any timeout no verdict (ADR-0022,
  point 3). So contention there can cost a verdict, never fake one.
- **nextest's per-test limit** (`.config/nextest.toml`: `slow-timeout` of 30 s, terminated after
  4 periods, so 120 s). Only the `xtask` workspace runs under nextest; the lint library runs
  `cargo test`, which kills no test. nextest reports a killed test as failed, and cargo-mutants
  counts a failed test run as a caught mutant. That limit is what turns a mutant that hangs a
  test into a caught one, so it stays. But a test that passes 120 s because another job took
  its CPU makes the mutant look caught. Contention there can fake a catch.

So the number of jobs must leave the tests far inside 120 s.

## Decision

1. **`ratchet observe` runs cargo-mutants with `--jobs N`**, where N is the threads that
   `std::thread::available_parallelism` reports divided by 3, at least 1 and at most 2 (1 when
   the call fails). Nothing else in the command changes: the same diff, the same mutants, the
   same `--timeout` and the same tests. The judge's code does not change.
2. **The divisor and the cap are constants of `ratchet::mutants`** (`THREADS_PER_JOB`,
   `JOBS_MAX`). The cap is the most jobs that were measured. Raising N on a given machine, by a
   lower divisor or a higher cap, needs a new ADR with measurements like the ones below, since
   it shrinks the margin to nextest's limit.
3. **No environment variable or option chooses N.** cargo-mutants' `CARGO_MUTANTS_JOBS` does not
   apply when the explicit flag is passed.

## Enforcement

- `ratchet::mutants::tests::jobs_follow_the_threads` holds the mapping from 1 to 8 threads,
  and the cases that matter: 4 threads give 1 job, 6 give 2, and 32 give 2. It also holds the
  flags of a mutation run (`run_flags`), with `--jobs` and the same `--timeout`. That
  `run_mutants` passes those flags is not tested: the fake cargo of the ratchet's tests ignores
  flags it does not read.
- The divisor's safety rests on the measurements below, not on a check. A test that nextest
  killed shows only as a `TIMEOUT` line in that mutant's cargo-mutants log, in the work
  directory, which CI does not upload. That is the known limit of Consequences.

## Consequences

- A 4-vCPU GitHub runner, where the ratchet runs for a fork's PR or when `NAMI_CHECKS_RUNNER`
  is unset, runs one mutant at a time, as without this ADR.
- A 6-vCPU home runner runs two. On #237's diff the xtask workspace's mutation run took 23%
  less wall time locally (Evidence). The gain on the runner shows on the first rule-path PR
  after this ADR's PR merges, since CI runs the base's ratchet.
- **Residual risk: a mutant that slows a test without hanging it.** Under one job, a mutant
  that makes a test take, say, 90 to 120 s passes that test: if no other test fails, it is
  missed. Under two jobs, contention can push the same test past 120 s; nextest kills it and the
  mutant counts as caught. That window loosens the ratchet for such a mutant. It is narrow: the
  unmutated tests stay under a seventh of the limit locally with two jobs, and about a fifth on
  a runner (Evidence), so only a mutant that alone multiplies a test's time several times over
  and still lets it end falls in it. A mutant that makes a loop run without bound hangs the
  test, and nextest kills it under one job too. Two kinds of contention were not measured: the
  other job building its mutant while this one tests (cargo-mutants' jobserver caps the build
  tasks at the machine's threads, but not rustc's codegen threads, nor the tests), and the other
  job's mutant hanging a test at full CPU until its own kill. Either could slow a test more than
  the second test suite that was measured.
- **The same route, for a test that depends on time.** A test that fails when it is slowed, by
  its own window rather than nextest's limit, fails more often under contention, and a failure
  under a mutant counts as caught. Such a test is a bug in the test (ADR-0009: no retries for
  test failures), but no check finds it. The one known, `the_null_run_has_a_time_limit` in
  `ratchet::mutants`, which read a file that a shell had to write within 1 s, is fixed in this
  ADR's PR (#365): it gives the shell the same 5 s as its other run, checks that the process it
  starts did start, and then finds it by a marker in its command line. A host that cannot start
  a shell within 5 s still fails it, and fails it loudly, as it fails the other run.
- **Reproducibility.** ADR-20261202-0854 keeps the corpus's observations reproducible from the
  seed. The mutation run never was, fully: under one job its outcomes already depend on the
  machine's speed, through cargo-mutants' timeout and nextest's limit. Two jobs add a dependence
  on the thread count and on the other job's load, in the window above.
- **Merging.** This is a deliberate loosening, approved with this ADR, so the code owner's
  approval of its PR is the decision on it, and the maintainer merges it with the ruleset's
  admin bypass (ADR-0022, point 8).
- Each job builds in its own copy of the tree, with its own target directory: about 0.7 GB of
  disk and 0.7 GB of memory at peak more for the second job.
- A local `cargo xtask ratchet` on a large machine runs 2 jobs as well, like the home runner.

## Alternatives considered

- **Threads divided by 4, as first proposed in #290.** Rejected: it gives 1 job on the 6-vCPU
  runners too, so it changes nothing on the machines the checks run on, while the measurements
  show that 2 jobs there leave the tests far inside nextest's limit.
- **A cap of 4,** for machines with 12 threads or more. Rejected: neither runner has that many
  threads, and 3 or 4 jobs were not measured.
- **Give each job only its share of nextest's test threads** (`--test-threads`). Not needed at
  this divisor: the slowest test, which itself runs threads, slowed only 1.4 times with a second
  full suite on the same CPUs. It would also make the mutation runs' test command differ from
  the null mutant's.
- **Drop nextest's per-test limit for mutation runs,** so that only cargo-mutants' timeout
  applies, which closes the window above. Rejected: a mutant that hangs a test would then time
  out, which is no verdict for the whole PR, where today it is caught.
- **Note the caught mutants whose log shows a nextest `TIMEOUT`.** Not done here: it would only
  report the window, not close it, and it would read cargo-mutants' log format, which nothing
  else in the ratchet does. A later ADR can add it if a killed test is ever seen to decide a
  verdict.

## Evidence

Measured on the maintainer's 32-thread machine on 2026-12-03, pinned with `taskset`, while other
sessions kept the load average between 35 and 130, so the absolute times are noisy and the
comparisons ran side by side under the same load.

- **Outcomes.** cargo-mutants 27.1.0 on #237's diff (`488265d`), with the ratchet's flags, on 6
  CPUs: 53 xtask mutants, 48 caught and 5 unviable, and 5 lint mutants, all caught, at
  `--jobs 1` and at `--jobs 2`. The per-mutant outcome lists are identical. Wall time: 1,048 s at
  1 job and 837 s at 2 (xtask alone: 995 s and 763 s). Peak memory of the run 2.3 GB and 3.0 GB;
  peak disk of the copies 1.0 GB and 1.7 GB.
- **Margin to nextest's 120 s.** The xtask suite's per-test times: alone on 4 CPUs the slowest
  test (`no_failed_step_drops_another_step_s_finding`) took 11.8 s and the next ones 5 to 5.5 s;
  on 6 CPUs with a second full suite running there, as two jobs that test at once, 16.6 s and
  about 10 to 12 s. The suite took 41.7 s alone on 4 CPUs and 52.8 s per suite with two on 6.
- **Runner speed.** GitHub's 4-vCPU runner ran the whole workspace's tests, the xtask suite and
  32 tests of the other crates, in 64.9 s (`gate (tests)` of the queue run of #334), against
  41.7 s locally for the xtask suite alone on 4 CPUs: a runner is about 1.5 times slower. At
  that factor the slowest test takes about 25 s under two jobs, if a home runner's vCPU is no
  slower than GitHub's: under a quarter of nextest's limit.

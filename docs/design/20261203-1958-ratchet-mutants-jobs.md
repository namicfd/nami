# ADR-20261203-1958: Ratchet mutants jobs

- Date: 2026-12-03
- Deciders: maintainer
- Summary: The ratchet's mutation run passes cargo-mutants `--jobs`, one job per 3 threads that
  `std::thread::available_parallelism` reports, at least 1 and at most 4: 1 on a 4-vCPU GitHub
  runner, as before, and 2 on a 6-vCPU home runner. The same mutants run, under the same
  limits, and are judged the same way.

## Context

`ratchet observe` (ADR-0022, point 3) runs `cargo mutants --in-diff` on the rule-path diff of
each workspace. It passed no `--jobs`, so cargo-mutants built and tested one mutant at a time.
On lint PRs that step is most of the ratchet's wall time (issue #290): #222 took 400 s on
GitHub's runner, and #237 2,277 s. A warm build cache barely changed either, so the time goes to
testing mutants, not to building. Since ADR-20261203-0937 the required checks run on the
maintainer's runner, in virtual machines with 6 vCPU and 12 GB each, so a second job has room.

Parallel jobs carry two risks to the verdict:

- **cargo-mutants' own timeout** (`--timeout 300`, per mutant). A mutant that times out is
  neither caught nor missed, and the judge makes any timeout no verdict (ADR-0022, point 3). So
  contention there can cost a verdict, never fake one.
- **nextest's per-test limit** (`.config/nextest.toml`: `slow-timeout` of 30 s, terminated after
  4 periods, so 120 s). nextest reports a terminated test as failed, and cargo-mutants counts a
  failed test run as a caught mutant. That limit is what turns a mutant that hangs a test into a
  caught one, so it stays. But a test that runs past 120 s only because another job took its
  CPU would make a mutant look caught that no test catches. Contention there could fake a catch.

So the number of jobs must leave each test far inside 120 s.

## Decision

1. **`ratchet observe` runs cargo-mutants with `--jobs N`**, where N is the threads that
   `std::thread::available_parallelism` reports divided by 3, at least 1 and at most 4 (1 when
   the call fails). Nothing else in the command changes: the same diff, the same mutants, the
   same `--timeout` and the same tests, and the judge reads the results as before.
2. **The divisor and the cap are constants of `ratchet::mutants`** (`THREADS_PER_JOB`,
   `JOBS_MAX`). Raising N on a given machine, by a lower divisor or a higher cap, needs a new
   ADR with measurements like the ones below, since it shrinks the margin to nextest's limit.
3. **No environment variable or option chooses N.** cargo-mutants' `CARGO_MUTANTS_JOBS` is
   overridden by the explicit flag.

## Enforcement

- `ratchet::mutants::tests::jobs_follow_the_threads` holds the mapping from 1 to 16 threads,
  and the cases that matter: 4 threads give 1 job, 6 give 2, and 32 give 4.
- The divisor's safety rests on the measurements below, not on a check. A test that ran past
  120 s under contention would show only as a `TIMEOUT` line in that mutant's cargo-mutants log,
  which the ratchet does not keep. That is a known limit; the margin is wide (Evidence).

## Consequences

- A 4-vCPU GitHub runner, where the ratchet runs for a fork's PR or when `NAMI_CHECKS_RUNNER`
  is unset, still runs one mutant at a time: nothing changes there.
- A 6-vCPU home runner runs two. On #237's diff the xtask workspace's mutation run took 23%
  less wall time locally (below); the gain on the runner is measured on the first rule-path PR
  after this one merges, since CI runs the base's ratchet.
- Each job builds in its own copy of the tree, with its own target directory: about 0.7 GB of
  disk more per job for the xtask workspace, and about 0.7 GB more memory at peak.
- The cap keeps that bounded on a large machine: 4 jobs from 12 threads on.

## Alternatives considered

- **Threads divided by 4, as first proposed in #290.** Rejected: it gives 1 job on the 6-vCPU
  runners too, so it changes nothing on the machines the checks run on, while the measurements
  show 2 jobs there leave the slowest test far inside nextest's limit.
- **Give each job only its share of nextest's test threads** (`--test-threads`). Not needed at
  this divisor: the slowest test, which itself runs threads, slowed only 1.4 times with a second
  full suite on the same CPUs. It would also make the mutation runs' test command differ from
  the null mutant's.
- **Drop nextest's per-test limit for mutation runs,** so that only cargo-mutants' timeout
  applies. Rejected: a mutant that hangs a test would then time out, which is no verdict for the
  whole PR, where today it is caught.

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
- **GitHub's runner** ran the whole workspace's 728 tests in 64.9 s (`gate (tests)` of the
  queue run of #334). Taking a runner core as 1.5 times slower than a local one, the slowest test
  takes about 25 s under two jobs on a home runner: under a quarter of nextest's limit.

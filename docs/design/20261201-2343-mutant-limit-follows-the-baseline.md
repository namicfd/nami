# ADR-20261201-2343: Each mutant's time limit follows the baseline

- Date: 2026-12-01
- Deciders: maintainer
- Amends: ADR-0009 (mutation testing: how each mutant's test run is limited)
- Summary: In `mutants.yml`, each mutant's test run may take twice the unmutated baseline's
  test time on the same runner (`--timeout-multiplier 2`), not a fixed number of seconds. The
  job's fixed time budget is unchanged.

## Context

ADR-0009 caps `cargo mutants --in-diff` at a fixed time budget per job, and leaves the limit
on each mutant to the workflow. `mutants.yml` gave each mutant a fixed 120 seconds. xtask's
unmutated suite took 68 to 127 seconds on a runner (median about 100), so whenever a runner was
slow, a mutant that the tests missed ran past 120 seconds and was reported as timed out: 17 of
584 mutants after the limit was set, all in shards whose baseline took 120 seconds or more
(#207). A timeout fails the shard just as a miss does, but it names the wrong cause, and it
makes a runner's speed decide the outcome.

The same change builds the dependencies at `opt-level = 2`, which about halves the suite's
time. That alone moves the expected baseline to about 29 to 72 seconds, but it leaves the limit
fixed while the runners' speed varies by a factor of two.

## Decision

1. Each mutant's test run in `mutants.yml` may take twice the unmutated baseline's test time,
   measured by cargo-mutants on the same runner at the start of the shard, and at least
   cargo-mutants' minimum of 20 seconds. A run that takes longer is a timed-out mutant, which
   fails the shard as before.
2. The baseline itself has no limit apart from the step's, as before.
3. The time budget of each job and step, ADR-0009's cap, is unchanged.

## Enforcement

The flags of the `cargo mutants` step in `.github/workflows/mutants.yml`, which is a protected
path (CODEOWNERS). The nightly `mutants (full)` in `post-merge.yml` keeps its fixed 120 seconds.

## Consequences

- A missed mutant runs the suite once, about as long as the baseline, so it is reported as
  missed, whatever the runner's speed.
- Compared with 120 seconds, the limit is about 58 to 144 seconds with the faster suite: longer
  on the slowest runners, shorter on the rest. A mutant that slows a passing suite to more than
  twice the baseline is reported as timed out.
- A mutant that hangs a test is stopped by whichever comes first: this limit, which reports it
  as timed out, or nextest's `terminate-after` (4 × 30 seconds per test), which fails the test,
  so that the mutant counts as caught. With a fixed 120 seconds the limit always came first. A
  hang is never reported as missed either way.
- A shard holds fewer seconds of slack for timed-out mutants on a slow runner, since each takes
  twice that runner's baseline; the step's limit still ends the shard and says why.

## Alternatives considered

- **Keep the fixed 120 seconds.** With optimised dependencies the expected baseline is 29 to 72
  seconds, so the spurious timeouts would mostly stop. The limit would still be a guess about
  the runners, which caused #207, and would return as the suite grows.
- **A larger fixed limit.** It postpones the same problem, and costs more for each hang.
- **Leave slow tests out of the mutation runs.** A kill matrix (#212) shows that the slowest
  test is the only one to catch six mutants of `xtask/src/ratchet.rs`, so leaving it out would
  weaken the check.

## Evidence

- Runner baselines of 68 to 127 seconds and the 17 timeouts: the measurement behind #207.
- Local runs of `main`'s and this change's flags on the diffs of #143, #154 and #193: identical
  caught sets (37, 24 and 8 mutants), baselines of 17 to 23 seconds instead of 39 to 40, and
  limits of 35 to 47 seconds (#212).
- cargo-mutants 27.1.0 sets the limit to the larger of `--minimum-test-timeout` (20 seconds by
  default) and the multiplier times the baseline's test time, and gives the baseline no limit
  when `--timeout` is not set.

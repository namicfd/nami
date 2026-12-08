# ADR-20261208-0623: Mutants shards fit their time

- Date: 2026-12-08
- Deciders: maintainer
- Amends: ADR-20261202-1025 (point 2, the runners of a night), ADR-20261204-1926 (point 6,
  the shards a night and `PER_SHARD`)
- Summary: A nightly `mutants (full)` shard of the root workspace holds at most 590 mutants,
  about 60% of its 185-minute step on a 5-vCPU home runner. A night may test up to 12 such
  shards and the lint library's one, at most four at once, so the nightly still holds at most
  four runners. Every 5 minutes the gamma step logs how many verdicts it has so far.

## Context

The scheduled post-merge run of 2026-12-07 (run 47834485677, on `f70b540`) failed: its three
workspace shards ran out of the gamma step's 185 minutes (#663). The root workspace had grown to
30,816 unsuppressed mutants, from about 24,000 when ADR-20261204-1926 chose cargo-gamma. At
`PER_SHARD` 1,200 the plan wanted 4 shards a night, but ADR-20261204-1926 point 6 caps the root
workspace at 3, so each of its 21 shards held about 1,467 mutants. On the home pool's slots,
now 5 vCPU each, two shards judged 81% and 76% of their mutants before the limit.

Nothing showed where a shard stopped. gamma runs with `--progress never`, so the step's log and
`run.log` stay empty until gamma ends. The third shard's progress log was empty: it never
reached its first mutant, and nothing says whether the build, the baseline or something else
took its time.

The workspace keeps growing, and so does the cost of a mutant as the test suite grows, so
filling a shard close to its limit fails again within days.

## Decision

1. **A workspace shard fits in about 60% of its step's time.** `PER_SHARD` is set from the last
   measured night so that the fullest shard takes about 60% of the gamma step's 185 minutes on
   a 5-vCPU home runner: today 590. The step's 185 minutes and the job's 200 stay.
2. **More shards a night, at most four at once.** `PER_NIGHT_MAX` allows up to 12 shards of the
   root workspace a night, and 1 for `lints/`. The shards' matrix runs at most four jobs at
   once (`max-parallel: 4`); the others wait for one of the four to end. So the nightly never
   holds more than four runners, and the rest of the pool stays with pull requests and merge
   groups. This replaces "at most 3 for the root workspace" in ADR-20261204-1926 point 6 and
   "at most four runners" as a count of shards in ADR-20261202-1025 point 2: it is now a count
   of runners at once.
3. **The rotation stays seven nights,** as ADR-20261202-1025 decided.
4. **A shard's progress shows while it runs.** Every 5 minutes, the gamma step logs a line with
   the minutes so far and the verdicts in gamma's progress log by kind (killed, survived,
   skipped and so on). No verdict means gamma is still building or running the baseline. The
   shard's summary on running out of time points to these lines.
5. **A shard that runs out of time is still fixed by the limits,** as ADR-20261204-1926 point 6
   says: lower `PER_SHARD` while the workspace is below its cap of shards a night, else raise
   `PER_NIGHT_MAX` or `NIGHTS`, in `post-merge.yml`.

## Enforcement

The `mutants-full-shards` and `mutants-full` jobs of `.github/workflows/post-merge.yml`, which
are code-owned. GitHub enforces `max-parallel`. A shard that outgrows its time fails its job and
says so, as before.

## Consequences

- A night of today's size runs 8 workspace shards and the lints shard in about 4 hours of wall
  time on four runners, instead of 3 shards that each ran out after 185 minutes. A night now
  pays 8 cold builds and baselines instead of 3, about 20 minutes each.
- Up to about 49,500 root mutants fit (12 shards × 7 nights × 590). Past that, shards fill up
  and run out of time, and say so.
- A night takes longer: up to about 6 hours at the cap, holding four runners all that time.
  GitHub starts the scheduled run hours late anyway (ADR-20261202-1025, Evidence).
- The shards still fit GitHub's runners (ADR-20261202-2031, point 7): at 4 vCPU, the fullest
  shard takes about 130 of its 185 minutes.
- The change of shard count moves mutants between shards, so the first week may test some
  mutants twice and miss others (ADR-20261204-1926, point 6).

## Alternatives considered

- **A longer step limit.** Rejected: the job's 200 minutes already hold a runner for over three
  hours, and the next growth would need another raise.
- **Four workspace shards a night, all at once (28 shards).** Rejected: about 1,100 mutants a
  shard still take about 185 minutes at today's speed, with no room to grow, and a fifth runner
  at once takes a slot from pull requests.
- **More nights (14).** Rejected: a surviving mutant would show up two weeks after its merge
  instead of one.
- **A bigger runner shape for the nightly.** Rejected by the runner side: it costs the pool
  daytime slots.
- **gamma's progress display (`--progress always`).** Rejected: it is a live display for a
  terminal, which would fill the log with redraws; a line every 5 minutes is enough.

## Evidence

- Run 47834485677, 2026-12-07, on `f70b540`: the plan printed "workspace: 30816 mutants in 21
  shard(s); tonight tests 3". `cargo gamma list mutants` with each `--shard-index` gives 1,405
  to 1,517 unsuppressed mutants a shard (mean 1,467; the fullest is 3.4% over the mean).
  Shard 13/21 judged 1,156 of 1,423, shard 14/21 1,108 of 1,460, and shard 15/21 none of
  1,476, in 185 minutes: 6.0 to 6.25 mutants a minute over the whole step.
- The dispatched run of 2026-12-05 (47523792442), shard 9/21 on a 6-vCPU slot: 1,185 mutants
  judged in 2.2 hours, 120 minutes of them mutant time (the report's durations over
  `--jobs 2`), so about 12 minutes of cold build and baseline.
- Scaled to 5 vCPU and the larger suite, the build and baseline take about 20 minutes, and the
  mutants about 6.7 a minute (1,108 in the remaining 165 minutes). A shard of 590 × 1.034 = 610
  mutants then takes 20 + 610 / 6.7, about 111 minutes: 60% of 185. At today's count the
  shards hold about 550 each (30,816 over 56), about 105 minutes.

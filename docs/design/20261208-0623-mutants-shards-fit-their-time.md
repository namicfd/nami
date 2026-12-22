# ADR-20261208-0623: Mutants shards fit their time

- Date: 2026-12-08
- Deciders: maintainer
- Amends: ADR-20261204-1926 (point 6, the shards a night and `PER_SHARD`), ADR-20261202-2031
  (point 7, the sizing now rests on the home runner's speed)
- Summary: A nightly `mutants (full)` shard of the root workspace holds 550 mutants or fewer
  on average, so that the fullest takes about 60% of its 185-minute step on a 5-vCPU home
  runner. A night may test up to 12 such shards and the lint library's one, at most four at
  once, so the nightly still holds at most four runners. Every 5 minutes the gamma step logs
  how many verdicts it has so far.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends and the scheduled runs' start times
  stand without a deleted ADR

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
   a 5-vCPU home runner, counting gamma's hash spread (the fullest shard holds up to 10.2%
   more than the mean): today 550. The step's 185 minutes and the job's 200 stay.
2. **More shards a night, at most four at once.** `PER_NIGHT_MAX` allows up to 12 shards of the
   root workspace a night, and 1 for `lints/`. The shards' matrix runs at most four jobs at once
   (`max-parallel: 4`); the others wait for one of the four to end. So the nightly never holds
   more than four runners, and the rest of the pool stays with pull requests and merge groups.
   This replaces "at most 3 for the root workspace" in ADR-20261204-1926 point 6, and the limit of
   four runners is now a count of runners at once, not of shards.
3. **The rotation stays seven nights.**
4. **A shard's progress shows while it runs.** Every 5 minutes, the gamma step logs a line with
   the minutes so far, the mutants tested by verdict (killed, survived, timed out and so on),
   and apart from them the ones withdrawn untested (`skipped`, which a directive suppressed;
   `unviable`; and `notbuilt`), from gamma's progress log, and the three busiest processes
   with their CPU share and age. No verdict means gamma is still building or running the
   baseline; the busiest processes tell which (`rustc` or a test binary), and show a test
   binary that spins. The shard's summary on running out of time points to these lines.
5. **A shard that runs out of time is still fixed by the limits,** as ADR-20261204-1926 point 6
   says: lower `PER_SHARD` while the workspace is below its cap of shards a night, else raise
   `PER_NIGHT_MAX` or `NIGHTS`, in `post-merge.yml`.
6. **The sizing rests on the home runner's speed.** ADR-20261202-2031 point 7 asks a change
   that relies on that speed to change it first: this one does, since point 1's numbers come
   from the home runner. The fallback to GitHub's runners stays: by estimate, a 4-vCPU GitHub
   runner takes the fullest shard at the cap in about 140 of its 185 minutes, scaling the
   5-vCPU estimate by 5/4, which no run has measured. A fallback night whose shards run out of
   time says so, and point 5's limits apply.

## Enforcement

The `mutants-full-shards` and `mutants-full` jobs of `.github/workflows/post-merge.yml`, which
are code-owned. GitHub enforces `max-parallel`. A shard that outgrows its time fails its job and
says so, as before.

## Consequences

- A night of today's size runs 9 workspace shards (63 in all, 452 to 539 mutants each, at
  most about 100 minutes) and the lints shard in about 5 hours of wall time on four runners,
  instead of 3 shards that each ran out after 185 minutes. A night now pays 9 cold builds and
  baselines instead of 3, 12 to 20 minutes each (12 to 13 measured, 20 the estimate).
- Up to about 46,000 root mutants fit (12 shards × 7 nights × 550). Past that, shards fill up
  and run out of time, and say so.
- A night takes longer: up to about 5.5 hours at the cap, holding four runners all that time.
  GitHub starts the scheduled run hours late anyway: those of 2026-11-28 to 2026-12-01 started
  between 11:58 and 21:29 UTC, against a cron of 03:17.
- The shards are estimated to still fit GitHub's runners (point 6): at 4 vCPU, scaled from the
  5-vCPU estimate and not measured, the fullest shard at the cap takes about 140 of its 185
  minutes.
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
- Smaller shards spread more: at the same commit, 56 shards hold 506 to 606 (mean 550, the
  fullest 10.1% over it) and 63 shards 452 to 539 (mean 489, 10.2% over).
- The dispatched run of 2026-12-05 (47523792442), shard 9/21 on a 6-vCPU slot: 1,185 mutants
  judged in 2.2 hours, 120 minutes of them mutant time (the report's durations over
  `--jobs 2`), so about 12 minutes of cold build and baseline.
- Shard 15/21's selection at `f70b540`, run locally as the nightly runs it (`--jobs 2`, held
  to 5 cores with `taskset`, no compiler cache, on a shared host) up to its first verdict: the
  cold build took 11.7 minutes, the baseline 49 seconds (1,186 tests in 32 test binaries), and
  the first verdict came at 12.6 minutes. Its processes held at most 3.9 GB together (the
  largest, a rustc, 1.8 GB), and its `target/` grew to 6.2 GB. No baseline test spun.
- The sizing takes 20 minutes for the build and baseline, an estimate: the 12-05 shard and the
  local run took 12 to 13, while on 2026-12-07 shard 15/21 stayed in its build or baseline
  for all 185 minutes. That stall is unexplained: the local run shows only that this
  selection's build and baseline are not slow in themselves, on another host. The progress
  lines of point 4 show whether the next one is before the first verdict, and which process
  it is in if that process uses CPU. With 20 minutes the mutants run at about 6.7 a minute
  (1,108 in the remaining 165 minutes). A full shard at the cap, 550 × 1.102 = 606 mutants,
  then takes 20 + 606 / 6.7, about 110 minutes: 60% of 185. With 12.6 minutes instead, the
  same night gives 6.4 a minute and about 107 minutes. Today's fullest shard, 539, takes about 100.

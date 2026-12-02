# ADR-20261202-1025: Full mutation testing rotates over seven nights

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0009 (Post-merge checks: "full mutation testing")
- Summary: The nightly `mutants (full)` tests one seventh of the workspace's mutants each night,
  in shards that rotate, so every mutant is tested about once in seven nights. A night holds at
  most four runners. Each shard reports what it tested, caught and missed, and uploads its
  results.

## Context

ADR-0009 lists full mutation testing among the post-merge checks, which run on `main` or
nightly. `post-merge.yml` ran it as one job of 90 minutes over the whole workspace, about 4,700
mutants. At about 15 seconds a mutant, that takes about 20 runner-hours, so the job was
cancelled every night (#227). A cancelled job reports nothing about how far it got, and the
next night started again from the same first mutants. The nightly signal was empty.

One job cannot hold the whole set: a GitHub-hosted job may run 6 hours at most. Testing the
whole set every night needs about ten runners for two hours, while the repository's runners are
shared with the pull requests' CI, which agents keep busy at all hours, and GitHub starts
scheduled runs hours late.

## Decision

1. **The full set rotates.** `mutants (full)` splits the listing of the workspace's mutants
   into `7 * per_night` consecutive slices (`cargo mutants --shard k/n --sharding slice`). Each
   night tests `per_night` of them side by side: on night `d` (days since 03:17 UTC, the
   cron's time, on 1970-01-01, modulo 7), shards `d * per_night` to
   `d * per_night + per_night - 1`. Every mutant of an unchanged workspace is tested once in
   seven nights, while no shard runs out of time.
2. **A night holds at most four runners.** `per_night` is the fewest that keep each shard at
   250 mutants or fewer (about 60 to 85 minutes), and at most 4. A workspace too large for
   that gets fuller shards, which may run out of time; the fix is to raise the limits in
   `post-merge.yml`, not to drop mutants.
3. **Each shard reports what it did.** It says which night and shard it ran and at which
   commit, how many of its mutants it tested, caught, missed, timed out or found unviable, and
   lists the missed and timed-out ones, in the job summary. It uploads `outcomes.json`, the
   lists and the shard's own listing as an artifact, kept 14 days. A shard that runs out of
   time reports the same, from the results written so far, and says that it ran out. The
   summary names the result: all caught, missed, timed out, the baseline failed, out of time,
   or, after a clean exit, an `outcomes.json` that does not match the listing (N of M tested),
   which fails the shard.
4. **A miss fails its shard,** as it failed the whole job before.
5. **The maintainer can dispatch any night** (`workflow_dispatch` input `night`, 1 to 7), for
   example to repeat a night whose scheduled run GitHub dropped. Agents only re-run, as
   AGENTS.md's rule on Actions write says. A re-run of a dispatch that set `night` keeps that
   night. A dispatch without `night`, a re-run of one, and a re-run of a scheduled run test
   the night of the last 03:17 UTC before the count step runs.

## Enforcement

The `mutants-full-shards` and `mutants-full` jobs of `.github/workflows/post-merge.yml`, which
are code-owned. Nothing checks that the scheduled runs happen; a dropped night leaves its
shards untested until the same night of the next week, or a dispatch.

## Consequences

- A surviving mutant shows up within seven nights of its merge instead of the next night, and
  the weekly report of surviving mutants (ADR-0012) needs the last seven nights' shards. When
  the bisect-and-revert bot of ADR-0009 is built, it bisects over that span.
- The workspace changes during the week. cargo-mutants makes each slice `ceil(count / n)`
  long and starts slice `k` at `k` times that. A merge that adds or removes mutants moves the
  edges after it by that many, and when it changes the slice length (about every `n` mutants
  added or removed), it moves edge `k` by up to `k`, at most `n - 1`. So a mutant near an edge
  may be tested twice in a week, or not at all and then the next week. When the count crosses
  a multiple of `7 * 250`, the number of shards changes, and that week's coverage has larger
  holes.
- A scheduled run that GitHub starts more than a day late, or its re-run on a later day, tests
  a later night, and the night it should have tested waits a week.
- A shard that runs out of time leaves the tail of its slice untested, and the same tail every
  week, until its limits are raised. Its job fails and its summary says so each time.
- A night costs three runners for about an hour today, about 20 runner-hours a week. The
  repository is public, so the minutes are free.

## Alternatives considered

- **The whole set every night.** Rejected: about ten runners for two hours a night, on runners
  that the pull requests need, for a signal that changes little from one night to the next.
- **One long job a night, resuming where the last stopped.** Rejected: cargo-mutants has no
  resume, so the position would live in a cache or an artifact that a later run must find and
  trust; fixed shards need no state.
- **Round robin instead of slices.** Rejected: it spreads slow files over the shards, but any
  merge that adds or removes a mutant moves almost every later mutant to another shard. With
  `xtask` changing every day, each night would test a fresh seventh, and about a third of the
  mutants ((6/7)^7) would go a week untested. Slices move by at most the mutants added or
  removed plus `n - 1`, and take the slow files' risk instead, which the step's time limit
  covers.

## Evidence

- At `488265d`, `cargo mutants --list` lists 4,686 mutants: 4,599 in `xtask`, 87 in the
  crates. In 21 slices, that is 206 to 224 mutants each.
- The nightly dispatched on 2026-12-02 (run 46819378840) tested about 300 mutants in the 54
  minutes after its baseline (22 seconds build, 45 seconds test), with each missed mutant
  taking about 57 seconds; about 12 to 15 seconds a mutant in `xtask`. `mutants.yml`'s shards
  on the same day: 27 mutants in 6 minutes 15 seconds and 26 in 6 minutes 2 seconds (about 14
  seconds each), and 14 in 10 minutes (about 43 seconds each, on slower tests).
- GitHub started the scheduled runs of 2026-11-28 to 2026-12-01 between 11:58 and 21:29 UTC,
  against a cron of 03:17.

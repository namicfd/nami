# ADR-20261204-1032: The macOS post-merge gate checks the newest main

- Status: Superseded by ADR-20261231-1643
- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0009 (Post-merge checks: they "run on `main` or nightly"; the macOS gate now runs
  on the newest `main`, not on every push), ADR-0042 (Consequences: a bug "can reach `main` for
  one post-merge run", for the macOS job only)
- Summary: On `main`, `post-merge.yml`'s `gate (macOS arm64)` runs in one concurrency group
  that never cancels a running job: at most one runs and one waits, and a newer run replaces
  the waiting one. It checks the newest `main`, not every merge, so the range that a macOS
  failure is bisected over may hold several merges after any push, not only across a night.

## Context

ADR-0009 runs the slow and cross-platform checks after merge, on `main` or nightly, and says
that when one fails, the merge that caused it is found and reverted. `post-merge.yml` had no
concurrency group, so every push to `main` started its own `gate (macOS arm64)` job, and every
pull request that touches `xtask/**` or `apps/**` starts `taskui (macos)` besides. On busy
days that is dozens of macOS jobs, all competing for GitHub's macOS arm64 runners.

Between 2026-12-01 and 2026-12-03, 13 `gate (macOS arm64)` jobs on `main` ended after 15
minutes without ever getting a runner: no steps ran, and each check run reads "The job was not
acquired by Runner of type hosted even after multiple attempts", with GitHub's notice that
macOS arm64 runners are short of capacity (#389). A job that never ran checked nothing, and its
red result was noise beside the real ones.

The maintainer decided on 2026-12-04, as relayed by the chief-of-staff session, that the macOS
post-merge gate checks only the newest `main`.

## Decision

1. **One macOS gate on `main` at a time.** The job `macos` (`gate (macOS arm64)`) of
   `post-merge.yml` has a job-level `concurrency:` with `cancel-in-progress: false`, whose
   group is `post-merge-macos-main` for every run on `refs/heads/main`. A running job is never
   cancelled. At most one more waits; when a newer run of the workflow on `main` (a push, the
   nightly schedule or a dispatch) reaches the job, GitHub cancels the waiting one and the
   newer one waits instead. So the gate checks the newest `main` that was waiting when the
   running job finished, not every merge. A dispatch from any other branch gets a group of its
   own, `post-merge-macos-<run ID>`, so it never replaces `main`'s waiting job.
2. **A macOS failure's range may hold several merges.** ADR-0009's rule still holds: the merge
   that caused a failure is found by bisecting, and reverted, not fixed forward. Before, a
   failing macOS job after a push named one merge, its own; now the failing commit may
   contain several merges that no macOS job checked, so the bisect runs over them (on a macOS
   runner, or locally on Apple Silicon), as it already does for a nightly check.
3. **Only the macOS gate.** The other post-merge jobs, and the pull requests' `taskui (macos)`,
   keep running as before.

## Enforcement

The `concurrency:` key of the `macos` job in `.github/workflows/post-merge.yml`, which is
code-owned. Rule 2 has no mechanism: the bisect-and-revert bot of ADR-0009 is not built yet,
and whoever triages a macOS failure bisects by hand.

## Consequences

- At most two `gate (macOS arm64)` jobs on `main` exist at a time, one running and one
  waiting, instead of one per merge. Fewer jobs wait for GitHub's macOS arm64 runners, so fewer end without
  one. A job can still fail to get a runner when GitHub has none; that remains noise, now
  rarer.
- A replaced job shows as cancelled in its run. That is not a failure: a newer commit, which
  contains the cancelled one's, was checked instead.
- A macOS regression is found later on busy days, at the next commit whose job runs, and its
  cause is a range of merges rather than one. The bisect-and-revert bot, when it is built,
  needs to handle that range for this job.
- ADR-0042's statement that a bug only a rare combination shows "can reach `main` for one
  post-merge run" holds for the Linux post-merge jobs only. A bug that only macOS shows can
  stay on `main` for several merges, until a macOS job on a commit that contains it finishes.

## Alternatives considered

- **Keep one job per push.** Rejected: on busy days the jobs that never get a runner are
  noise beside the real failures, and they compete with the pull requests' `taskui (macos)`.
- **`cancel-in-progress: true`.** A busy day would cancel every job before it finished, so
  `main` might go a whole day without a finished macOS check.
- **Run the macOS gate only nightly.** Simpler, but a regression would surface up to a day
  later, even on quiet days when every merge could have been checked.

## Evidence

- #389: the 13 runs whose macOS job never got a runner, 46684028435 to 47192402216, between
  2026-12-01 and 2026-12-03.
- GitHub's concurrency semantics, at most one running and one pending job per group, a newer
  pending one replacing the older:
  [GitHub docs](https://docs.github.com/en/actions/writing-workflows/choosing-what-your-workflow-does/control-the-concurrency-of-workflows-and-jobs).
- The maintainer's decision of 2026-12-04, as relayed by the chief-of-staff session.

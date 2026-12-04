# ADR-20261204-0829: Merge groups run their checks on GitHub's runners

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261203-0937 (point 4, the merge queue's exception), ADR-20261204-1236 (point
  1, the `runs-on` of the seven jobs, which replaced ADR-20261203-0937's point 1)
- Summary: The seven jobs behind `NAMI_CHECKS_RUNNER` ask for `ubuntu-latest` on every event
  but a pull request, so on a `merge_group` event as well as on a push to `main`
  (ADR-20261204-1236), whatever the variable holds. Pull requests from `namicfd/nami` still run
  them at home while the variable is set.

## Context

ADR-20261203-0937 sends the required checks home for pull requests and merge groups, and
ADR-20261204-1236 keeps only the pushes to `main` on GitHub's runners. The pool has 6 slots.
When the agents open many pull requests at once, a job waits 8 to 11 minutes for a slot, and a
merge group's job waiting behind them can use up the merge
queue's 30 minutes: #375's merge group timed out that way on 2026-12-04 (Evidence). A merge
group's checks are what merges, so a wait there costs more than a wait on a pull request.

On GitHub's runners a merge group restores the setup action's caches, but since #390 only a
run on `main` saves them, and a merge group's own cache is visible to no other merge group.
`main`'s runs of these jobs are its pushes, and at home those save nothing (ADR-20261203-0937,
point 7). So with only the merge groups moved, `main` held no Linux build cache, and every
merge group built from nothing: #393's own merge group spent 8 to 9 minutes in the setup
action in each job, and its three `gate` jobs ran out of their 15 minutes (Evidence).
ADR-20261204-1236 moves `main`'s pushes to GitHub's runners to seed those caches. A merge
group runs the workflows of its own merged tree, so the merge group of the change that sends
merge groups to GitHub's runners already runs there, and needs `main`'s caches before it runs.

## Decision

1. **Only a pull request runs the seven jobs at home.** This replaces the line of
   ADR-20261204-1236's point 1, which replaced ADR-20261203-0937's. Each of the seven jobs
   takes its `runs-on` from

   ```text
   ${{ ((github.event_name != 'pull_request' || github.event.pull_request.head.repo.fork)
        && 'ubuntu-latest')
       || fromJSON(vars.NAMI_CHECKS_RUNNER || '"ubuntu-latest"') }}
   ```

   (one line in the workflows). Every event but a pull request, so a `merge_group` event and a
   push to `main`, and a fork's pull request always ask for `ubuntu-latest`; a pull request from
   `namicfd/nami` asks for what `NAMI_CHECKS_RUNNER` names, as before. An event that the
   workflows gain later also runs on GitHub's runners until an ADR sends it home. The required
   check names do not change.
2. **`main`'s pushes seed the merge groups' caches, and this lands after the seed.** As
   ADR-20261204-1236's point 2 says, `ci.yml`'s push run on `main`, on GitHub's runners, saves
   each cache that a merge group's jobs restore: the build cache of each job of `ci.yml`
   (`gate-checks`, `gate-tests`, `gate-checked`, `lints`), the tools of the set they install,
   and any other cache a job of `ci.yml` saves on `main`, such as the packages of Mesa's
   software Vulkan once #372 adds them. `ratchet (head)` restores the shared build cache, which the nightly
   `ratchet (canonical diffs)` saves on GitHub's runners; between two nights it falls back to a
   build cache of the same files that a push saved. A job that restores a cache in a merge
   group runs on GitHub's runners when `main` pushes, or has another job on `main` there that
   saves its key. This change (#393) merges only after ADR-20261204-1236's (#408) has landed
   and `main`'s Linux build cache shows in the repository's Actions cache list, since its own
   merge group already runs on GitHub's runners. Both held on 2026-12-04 (Evidence).
3. **No merge group's code runs at home through these jobs.** This narrows ADR-20261203-0937's
   point 4: its exception, a fork's approved pull request whose merge group runs at home, no
   longer happens through the checks. That code still reaches the home runner after the merge,
   through the nightly shards, as before.
4. **The gatekeeper's rules stay, partly unused.** Point 3 of ADR-20261203-0937 is unchanged.
   With these workflows no merge group asks for the runner, so its `merge_group` rule admits
   nothing, and of `main`'s runs only `post-merge.yml`'s nightly shards ask for it, not
   `ci.yml`'s pushes. Keeping the rules means sending those runs home again needs only a
   workflow change and an ADR, not an image rebuild; the maintainer may narrow them at the next
   rebuild instead. A merge group or push that asked for the runner would run code the code
   owner approved for `main`, as ADR-20261203-0937's point 4 describes.

## Enforcement

- **The test `xtask/tests/workflow_runners.rs`**, which `just check` runs, pins the line of
  point 1 in each of the seven jobs, as ADR-20261203-0937's enforcement describes. Dropping
  or narrowing the event guard fails it.
- **CODEOWNERS on `.github/`** (ADR-0015): every change to the workflows waits for the code
  owner.
- **Point 2 is checked in review.** No test reads which job saves which cache key.

## Consequences

- **The merge queue no longer depends on the home pool.** Home queueing cannot time out a merge
  group. Its checks take GitHub's time instead: `ci` at about 4.6 minutes and the ratchet's
  chain at about 7.1 at the median, as the maintainer's session reported them
  (ADR-20261203-0937, Evidence), within the 30 minutes, as ADR-20261203-0937's point 8 already
  requires. They assume warm caches, which point 2 provides. The ratchet's merge-group
  timeouts, 15 minutes for `ratchet (head)` and 10 for the judge, were set for GitHub's runners
  (ADR-0022, point 5) and are unchanged: in a merge group the ratchet carries the pull
  request's mutation evidence over instead of mutating again, which took 106 and 132 seconds
  on the canonical diffs, measured on the maintainer's machine with cold builds (ADR-0022,
  point 5; `docs/operations/github-setup.md`, the merge queue's row).
- **Merge groups restore warm caches,** saved by `main`'s last push (point 2). A merge group
  whose pull request changes the files that key the build cache (the manifests, lockfiles and
  toolchains) starts from the newest older cache, as before #390.
- **The pool serves pull requests only,** besides the nightly shards, so it has the merge
  groups' slots for them.

## Alternatives considered

- **More slots at home.** Not chosen: the host's size limits it, and a full pool would still
  hold the merge queue hostage.
- **A longer merge queue timeout.** Not chosen: it hides the wait instead of removing it, and
  lets a stuck merge group hold the queue longer.
- **Delete `NAMI_CHECKS_RUNNER` when the pool is busy.** Not chosen: it gives up the faster
  pull request checks too, and needs the maintainer each time.
- **Merge groups stay at home, with GitHub's runners as a fallback.** Not chosen: a job's
  `runs-on` picks one runner label set when the job is queued, and GitHub has no fallback to
  another set when that one is busy.
- **Merge groups save their own caches.** Not chosen: a cache saved in a merge group's ref is
  restored only by that ref, and every merge group has a ref of its own.
- **Only the merge groups on GitHub's runners, `main` at home.** This ADR's first draft. Not
  chosen: `main` then saves no cache, and every merge group builds from nothing (Context).
- **Merge groups and `main`'s pushes in one change.** This ADR's second draft. Not chosen: its
  own merge group runs on GitHub's runners before any push has saved a cache, and times out, so
  ADR-20261204-1236 seeds the caches first.

## Evidence

As the maintainer's runner session reported on 2026-12-04: jobs waited 8 to 11 minutes for a
home slot while agents had many pull requests open, and #375's merge group timed out in the
merge queue. The merge queue runs 15 to 35 merge groups a day, few against the pull requests'
runs, so moving them adds little to GitHub's runner minutes.

#393's merge group on 2026-12-04, `ci` run 47322881444, the first draft of this ADR on GitHub's
runners: the setup action took from 8 minutes 8 seconds (`lints (UI tests)`) to 9 minutes 19
seconds (`gate (checks)`), and `gate (checks)`, `gate (tests)` and `gate (release-checked
tests)` were cancelled at their 15 minutes. At that time the caches saved on `main` held no
Linux build cache, and no Linux tools cache under the key the setup action has used since #390.

After #408 (ADR-20261204-1236) merged, `main`'s first push on GitHub's runners, `ci` run
47366944137, started cold, as that ADR's Consequences expected: in its first attempt `lints (UI
tests)` passed in 13 minutes, and `gate (checks)`, `gate (tests)` and `gate (release-checked
tests)` were cancelled at their 15 minutes. A re-run of the failed jobs, with the tools then
cached, passed in 8 to 10 minutes each. By 16:06 UTC the build caches `gate-tests`,
`gate-checks`, `gate-checked` and `lints` were saved from `refs/heads/main`.

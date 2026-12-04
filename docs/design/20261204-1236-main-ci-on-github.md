# ADR-20261204-1236: Pushes to `main` run their checks on GitHub's runners, to seed the caches

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261203-0937 (point 1, the `runs-on` of the seven jobs; and where its Summary
  and points 4 and 10 say that pushes to `main` run the checks at home)
- Summary: The seven jobs behind `NAMI_CHECKS_RUNNER` ask for `ubuntu-latest` on a `push`
  event, whatever the variable holds, so that `main`'s pushes save on GitHub's runners the
  caches that runs there restore. Pull requests from `namicfd/nami` and merge groups still run
  them at home while the variable is set.

## Context

Since #390, only runs on `main` save the setup action's caches (the Linux build caches and the
tools), and pull requests and merge groups only restore them. A run on the home runner restores
and saves no cache (ADR-20261203-0937, point 7). While `NAMI_CHECKS_RUNNER` is set, `ci.yml`'s
push run on `main` runs at home, so `main` saves no Linux build cache at all: on 2026-12-04 the
caches saved on `main` held none (Evidence).

Every run of these jobs on GitHub's runners then builds from nothing: a merge group sent there,
as #393 proposes, and every check while the variable is unset, as it is whenever the pool is
down. #393's own merge group did: the setup action took 8 to 9 minutes in each job, and its
three `gate` jobs ran out of their 15 minutes.

A merge group runs the workflows of its own merged tree, so #393's merge group already runs on
GitHub's runners, and fails the same way until `main` holds the caches. So the caches come
first, from a change whose own merge group still runs where it does today.

## Decision

1. **A push runs the seven jobs on `ubuntu-latest`.** This replaces the line in
   ADR-20261203-0937's point 1. Each of the seven jobs takes its `runs-on` from

   ```text
   ${{ ((github.event_name == 'push' || github.event.pull_request.head.repo.fork)
        && 'ubuntu-latest')
       || fromJSON(vars.NAMI_CHECKS_RUNNER || '"ubuntu-latest"') }}
   ```

   (one line in the workflows). A `push` event and a fork's pull request always ask for
   `ubuntu-latest`; a pull request from `namicfd/nami` and a merge group ask for what
   `NAMI_CHECKS_RUNNER` names, as before. Only `ci.yml` runs on `push`, for `main`;
   `guardrails.yml` has no push event and carries the same line so that the seven jobs keep one.
   The required check names do not change.
2. **`main`'s pushes save every cache a job of `ci.yml` restores.** On GitHub's runners the push
   run saves the build caches of `gate-checks`, `gate-tests`, `gate-checked` and `lints`, the
   tools of the set they install, and any other cache a job of `ci.yml` saves on `main`, such as
   the packages of Mesa's software Vulkan once #372 adds them. `ratchet (head)` restores the
   shared build cache, which the nightly `ratchet (canonical diffs)` already saves on GitHub's
   runners; between nights it falls back to a build cache of the same files that a push saved.
3. **This lands before any merge group is sent to GitHub's runners.** #393, which
   sends merge groups there, is stacked on this change and merges only after it has landed and
   `main`'s Linux build cache shows in the repository's Actions cache list.

## Enforcement

- **The test `xtask/tests/workflow_runners.rs`**, which `just check` runs, pins the line of
  point 1 in each of the seven jobs, as ADR-20261203-0937's enforcement describes. Dropping the
  push guard fails it.
- **CODEOWNERS on `.github/`** (ADR-0015): every change to the workflows waits for the code
  owner.
- **Points 2 and 3 are checked in review** and by the supervisor who queues #393. No test reads
  which job saves which cache key.

## Consequences

- **`main` holds warm Linux caches again,** saved by its last push, whether or not the variable
  is set. A check on GitHub's runners, a merge group sent there or a run after the variable is
  deleted, restores them.
- **The first pushes after this lands may start cold and time out.** The setup action saves
  the tools straight after installing them, so the first push on GitHub's runners saves those
  even if its job then runs out of time; the build cache is saved only when the job succeeds.
  In #393's cold merge group, installing the tools took 8 minutes and left the build too
  little of the 15 (Evidence). With the tools cached, a later push has about 14 minutes for a
  cold build and the tests. If that is still too little, the nightly `ratchet (canonical
  diffs)`, with 45 minutes, saves the shared build cache, from which each job's own cache then
  starts (the setup action's restore keys), and the next push saves its own. Point 3 waits for
  `main`'s Linux build cache to exist, so a cold `main` never reaches the merge queue.
- **`main`'s code no longer runs at home through `ci.yml`.** It still does through the nightly
  shards (ADR-20261202-2031). The gatekeeper's rule for `push` on `main` stays; `ci.yml` simply
  no longer asks for the runner on a push.
- **The pool serves pull requests and merge groups,** besides the nightly shards, so it has
  `main`'s pushes' slots for them.
- **`main`'s pushes cost GitHub's runner minutes again,** four jobs each, as they did before
  ADR-20261203-0937. There is one push for each merge group that lands.

## Alternatives considered

- **Keep `main` at home and save caches from somewhere else on GitHub's runners,** such as a
  scheduled job that builds each cache. Not chosen: it duplicates the four jobs' builds, and
  their caches would lag `main` by up to a day.
- **Merge groups save their own caches.** Not chosen: a cache saved in a merge group's ref is
  restored only by that ref, and every merge group has a ref of its own.
- **Send the merge groups to GitHub's runners in the same change (#393 alone).** Not chosen:
  its own merge group runs on GitHub's runners before `main` holds any cache, and times out
  (Context).

## Evidence

On 2026-12-04 at about 11:50 UTC, the repository's caches saved on `refs/heads/main` were five:
four macOS caches (one build, three tools) and one Linux tools cache under the key the setup
action used before #390, without the tool set. There was no Linux build cache.

#393's merge group the same day, `ci` run 47322881444, on GitHub's runners: the setup action
took from 8 minutes 8 seconds (`lints (UI tests)`) to 9 minutes 19 seconds (`gate (checks)`),
and `gate (checks)`, `gate (tests)` and `gate (release-checked tests)` were cancelled at their
15 minutes. In `gate (tests)` the tools cache missed, and installing the five tools took from
11:30:00 to 11:38:02 UTC; the build cache missed too, and the build was cancelled at 11:44:40,
before the tests started.

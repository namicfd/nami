# ADR-20261205-1214: CI phase 3 moves the last cargo checks to Bazel, behind the one switch

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 6.3: the cache it leaves open is chosen in point 5 here);
  ADR-20261204-1907 (point 1: `lints (UI tests)` runs on both paths); ADR-20261205-0356
  (point 1: a fork's pull request stays on the cargo path, and `lints (UI tests)` runs on
  both paths; point 6: `lints (UI tests)` still runs on a push; Consequences: a bypass merge
  is checked by `lints (UI tests)` on its push); each only while
  `NAMI_BAZEL_RUNNER` is set, and only once the maintainer has decided point 5
- Summary: Proposal, decision pending: while `NAMI_BAZEL_RUNNER` is set, no check of the
  gate runs on cargo. A fork's pull request runs `gate (bazel)` on GitHub's runner with no
  cache; the lints' UI tests join `bazel/check-full.sh`; `taskui (macos)` and `gate (macOS
  arm64)` run Bazel on macOS with a disk cache in GitHub's cache action that only runs on
  `main` save. The home cache stays Linux-only and private. Deleting the variable switches
  everything back to cargo.

## Context

ADR-20261204-1031 planned CI's move to Bazel in three phases. Phase 2 (ADR-20261204-1907,
ADR-20261205-0356) runs the gate of every pull request from `namicfd/nami` and every merge
group through `gate (bazel)` on the home runner, reading a cache that only the host's cache
builder writes, from commits of `main`. Its point 6.3 leaves phase 3: "The jobs that run on
GitHub's runners (macOS, the merge-queue checks) move to Bazel with a remote cache or a cache
action, once its cost and trust are measured; a cache that a fork's PR can write to is never
read by the gate." Issue #402 records it. The maintainer decided on 2026-12-04, on #402, to go
ahead after phase 2, and to see the cache options with their cost and trust before choosing
one.

**What still runs cargo**, on `main` at b76e0b5 with `NAMI_BAZEL_RUNNER` set:

| Job | Workflow | Runner | Events | Cargo work |
|---|---|---|---|---|
| `gate (checks)`, `gate (tests)`, `gate (release-checked tests)` | `ci.yml` | `ubuntu-latest` | a fork's pull request only | `just check-full`'s recipes |
| `lints (UI tests)` (required) | `ci.yml` | home for a pull request from `namicfd/nami`, else `ubuntu-latest` | every pull request, merge group and push | `cargo test` in `lints/` |
| check-pr, inside `gate (bazel)` | `ci.yml` | home | pull request, merge group | builds xtask, runs a task's acceptance tests with nextest |
| `base gate`, `ratchet (head)`, `ratchet` (required) | `guardrails.yml` | home for a pull request from `namicfd/nami`, else `ubuntu-latest` | pull request, merge group (`base gate`: pull request only) | `cargo xtask tidy`, `ratchet observe`, `ratchet judge`, `cargo dylint` |
| `taskui (macos)` | `taskui.yml` | `macos-latest` | pull request (forks too) and push, on `apps/`, `xtask/` and build files | nextest and a build of `taskui` |
| `gate (macOS arm64)` | `post-merge.yml` | `macos-latest` | push to `main` (newest only), schedule, dispatch | `just check-full` |
| `ratchet (canonical diffs)` | `post-merge.yml` | `ubuntu-latest` | schedule, dispatch | `cargo test -p xtask` of the cargo ratchet |
| `mutants (full) shards`, `mutants (full)` | `post-merge.yml` | `ubuntu-latest`; shards at home behind `NAMI_NIGHTLY_RUNNER` | schedule, dispatch | `cargo gamma` |
| `pr body`, `adr clashes`, `file queue failure`, `ratchet review`, `review (select)`, `review (model)`, `review (post)` | `pr-body.yml`, `queue.yml`, `ratchet-review.yml`, `review.yml` | `ubuntu-latest` | pull request, `workflow_run`, review | build and run xtask; `ratchet review` also installs dylint |

Only the first two rows, and the two macOS jobs, run checks that `bazel/check-full.sh` also
runs or could run. The rest run tools: xtask's own commands, the ratchet, which compares a
base's tools with a head's on purpose (point 4 of the rule against side-by-side runs
proposed in #467), and cargo-gamma, which has no Bazel form.

Three facts shape the choice of cache:

- **A Bazel cache hit needs the same environment.** ADR-20261204-1907, point 6, runs the home
  job in the cache builder's exact environment because an action's key holds its tools and
  variables; point 7 caches machine-dependent results per image. The home image is not
  GitHub's, so entries the home builder writes would miss on GitHub's runners for much of the
  graph, and macOS entries can only come from a macOS machine. Whatever the cache, its writer
  on GitHub's runners must be a job on `main`, on the same runner image as its readers.
- **No fork has opened a pull request.** Of the repository's 233 pull requests, none came
  from a fork (Evidence). A fork's merge group already runs `gate (bazel)` at home with the
  home cache (ADR-20261205-0356, point 5).
- **Bazel fails a build whose remote cache it cannot reach**, unless `--remote_local_fallback`
  and `--incompatible_remote_local_fallback_for_remote_cache` are set (Bazel #27996, from
  8.5.1; Evidence). A disk cache restored from a file has no such failure: a missing file is
  an empty cache.

## Decision

This is a proposal. Points 1 to 4 follow from the rules in force; point 5, the cache, is the
maintainer's choice of cost and trust, and is pending. Nothing here is built until the
maintainer approves this pull request.

1. **One switch for every job.** `NAMI_BAZEL_RUNNER` decides Bazel or cargo for every job
   below, as it does for the gate today; no new variable (ADR-20261204-1959, point 2). Its
   value names the home runner for the jobs that run at home; for the jobs on GitHub's runners
   only its being set counts. Deleting it puts every job back on cargo at once. No job runs
   both, and no job falls back from Bazel to cargo by itself (points 1 and 3 of the rule
   against side-by-side runs proposed in #467).
2. **A fork's pull request runs `gate (bazel)` on `ubuntu-latest`, with no cache.** The job's
   `if:` drops its fork guard, and its `runs-on:` sends a fork to `ubuntu-latest`, as the
   seven jobs' line of ADR-20261204-0829 does. A fork's pull request never runs at home:
   the gatekeeper still refuses it (ADR-20261203-0937, point 4). The job installs the bazelisk
   that `bazel/README.md` pins, which `bazel/bazel.sh` insists on whatever the image holds, and
   builds from nothing. The cargo path's three jobs then run only while the variable is unset. The
   switch is set for forks only once a cold run of `gate (bazel)` has passed on
   `ubuntu-latest` within the job's timeout and the runner's 14 GB of disk.
3. **The lints' UI tests join `just check-full` and `bazel/check-full.sh`.** A new `just`
   recipe for them joins `check-full`, and a Bazel test target runs them as that recipe's
   part of `bazel/check-full.sh`, so that `gate (bazel)` covers them. `lints (UI tests)`
   becomes a part of the cargo path: it runs the new recipe, takes the cargo path's `if:`,
   and `gate` needs it. While the variable is set it is skipped, on a push to `main` too,
   where no gate runs since ADR-20261205-0356, point 6; the merge group has run the tests
   through `gate (bazel)`, and the host's cache builder runs them on `main`. The maintainer
   then removes it from the required checks, as `gate` covers it. If such a
   target cannot be built simply, `lints (UI tests)` stays as it is: Bazel does not run those
   tests, so it runs beside nothing.
4. **The macOS jobs run Bazel.** `gate (macOS arm64)` runs `bazel/check-full.sh --config=ci`
   and `taskui (macos)` runs the Bazel targets of `taskui`, and then the app's binary that
   renders the board, as today. This needs a pinned bazelisk for `darwin-arm64` and a Bazel
   build that passes on macOS, which nobody has tried yet; the switch covers them only once
   both exist. Both jobs stay on `macos-latest`.
5. **The cache (pending; the maintainer's choice).** The home cache stays as it is: Linux,
   on the host, written only by the cache builder, read only by home jobs. GitHub's runners
   get a cache only for macOS, and forks get none (point 2). For macOS this ADR recommends
   option B below: GitHub's cache action holds Bazel's disk cache, which only
   `gate (macOS arm64)`'s run on `main` saves, with Bazel's disk-cache size limit set so that
   it fits beside the other caches; every macOS job restores it, and no other job saves it.

### The options for point 5

**A. A hosted remote cache** (for example BuildBuddy; a bucket behind bazel-remote is the
self-run form).

- *Cost:* BuildBuddy's free plan includes 100 GB of cache transfer a month; above it, the
  Team plan's price per GB is not published (Evidence). `taskui (macos)` started 433 runs
  between 2026-12-03, when its workflow was added, and 2026-12-05, well over 100 a day: at
  even 1 GB a run that is over 3 TB a month, so a paid plan at an unknown price. No load on
  the home host.
- *Trust:* a write key lives in an environment that only `main` may use, given to
  `gate (macOS arm64)`'s run on `main`; a pull request from `namicfd/nami` reads with a
  read-only key (whether BuildBuddy's keys can be read-only is to be confirmed). A fork gets no
  secret, so it reads nothing, unless a read key is made public, which anyone could then
  spend. Writers: `main`'s macOS job, and the provider. Readers: pull requests from
  `namicfd/nami`. The provider becomes part of the trust chain: whoever controls the cache
  controls the results every reader takes.
- *Machinery:* an account, two keys, an environment, a `--config` in `.bazelrc`, the two
  fallback flags, and a provider to watch.
- *Down:* without the fallback flags, every macOS job fails; with them, Bazel builds what it
  cannot fetch: slower, not wrong.

**B. GitHub's cache action** for Bazel's disk cache (recommended).

- *Cost:* no money within the repository's 10 GB; above it, $0.07 per GB a month, and only if
  the maintainer raises the limit (Evidence). The repository used 11.5 GB on 2026-12-05.
  Three of its four Linux build caches, 2.4 to 2.8 GB each, are `gate-checks`, `gate-tests`
  and `gate-checked`, which no job saves while the switch is set (ADR-20261205-0356), so
  GitHub evicts them after 7 days unused; the macOS cargo cache, 1.1 GB, goes the same way
  once the macOS jobs run Bazel. No load on the home host.
- *Trust:* GitHub scopes each cache to the ref that saved it. A run may restore caches of its
  own ref and of `main`; a pull request's run, a fork's included, saves only to
  `refs/pull/<n>/merge`, which neither `main` nor any other pull request reads; and
  `workflow_run`, `pull_request_target` and `issue_comment` runs only read `main`'s
  (Evidence). Writers to what other runs read: runs on `main` from a push, the schedule or a
  dispatch, which run `main`'s code, and of those only `gate (macOS arm64)` saves this cache.
  Readers: every macOS job. A pull request's own later runs could read what its own earlier
  runs saved, if it changed a workflow to save one; that reaches only its own non-required
  `taskui (macos)`, never `main`, a merge group or another pull request. No Linux gate reads
  this cache: Linux gates run at home, or, for a fork, cold.
- *Machinery:* a restore step in both macOS jobs and a save step on `main`, as the setup
  action already has for cargo; one key scheme; Bazel's disk-cache size limit. No service, no
  secret, no account.
- *Down:* a miss, an eviction or an outage of the cache service leaves an empty disk cache,
  and Bazel builds from nothing: slower, not wrong. Restoring a disk cache of some GB costs a
  minute or two in each job.

**C. nami-home serves a cache** (a remote-cache endpoint on the host, or its disk-cache
snapshot published).

- *Cost:* no money; the host's bandwidth, disk and the maintainer's upkeep. Every macOS run
  would download its cache over the home connection, at the volume estimated in A.
- *Trust:* the host is Linux and cannot build macOS entries, so `main`'s macOS job would
  upload them over the internet into the host, through a write credential and an endpoint
  that the internet can reach. Its Linux entries would mostly miss on GitHub's image (the
  first fact in Context). A fork's job could read only through an endpoint without a
  credential, which fork code on GitHub's runners could flood. No fork code runs on the host,
  but the host gains an internet-facing service.
- *Machinery:* the most: an endpoint, TLS, credentials, a tunnel or open port, its upkeep, and
  the two fallback flags.
- *Down:* as A: a failed build without the fallback flags, a slower one with them. The host
  being down would then also slow macOS CI, not only the home jobs.

## Enforcement

- Points 1 to 4: when built, `xtask/tests/ci_gate_recipes.rs` and
  `xtask/tests/workflow_runners.rs` pin the new `if:` and `runs-on:` lines, as they do for the
  gate's paths today. Point 3's new recipe joins `check-full`, so `ci_gate_recipes` fails
  until a cargo-path job runs it and its table `BAZEL_PARTS` names its part of
  `bazel/check-full.sh`. CODEOWNERS on `.github/`, `.bazelrc`,
  `bazel/` and `MODULE.bazel` makes every change wait for the code owner.
- Point 5: the cache's save step runs only on `main`, as the setup action's does today; no
  test reads which job saves which key, so review checks it, as for ADR-20261204-1236.
- The switch is the maintainer's setting; nothing in the repository checks it.

## Consequences

- **With the variable set, no gate runs on cargo:** not a fork's pull request, not the
  merge queue, not macOS. Cargo stays in `ci.yml`, `taskui.yml` and `post-merge.yml` only as
  the path that deleting the variable switches back to.
- **These stay on cargo, and none of them runs beside a Bazel copy of itself:** the ratchet's
  three jobs and `base gate` (ADR-20261204-1907, point 9, sets the rules for moving them; it is
  a step of its own); xtask's commands in `pr-body.yml`, `queue.yml`, `ratchet-review.yml` and
  `review.yml`, which build only xtask and some of which hold keys; check-pr inside
  `gate (bazel)` (`bazel/README.md`); and the nightly, whose `cargo gamma` and canonical diffs
  test cargo-based tools.
- **A fork's pull request builds cold,** with neither a cache nor the cargo caches it has
  today. That is slower for a case that has not happened yet; its merge group runs at home
  with the home cache.
- **The macOS cache lags `main`** by up to the newest-main wait of ADR-20261204-1032, since
  only `gate (macOS arm64)` saves it. Today the macOS cargo cache is saved by
  `taskui (macos)` on each push that its paths match, which does not wait.
- **The lints' UI tests no longer run on a push to `main`** while the variable is set
  (point 3), so a bypass merge, which skips the merge queue, gets no CI run of them; the
  host's cache builder still runs them, as no CI check.
- **One switch moves everything,** so a Bazel failure on macOS can only be undone by sending
  every job back to cargo. That is the trade ADR-20261204-1959, point 2, asks for; the macOS
  jobs block no merge, so such a failure can also wait for a fix.
- **Known gap until built:** the Bazel build on macOS and the lints' UI-test target do not
  exist; each lands, as its own pull request, before the switch covers it.

## Alternatives considered

- **Keep the fork's cargo path.** It works, but keeps a second implementation of the gate in
  use while the switch is set, for a case with no instance so far.
- **A Linux cache on GitHub's runners for forks,** saved by a Bazel build of `main` on
  `ubuntu-latest`. It would build each commit of `main` twice with Bazel, at home and on
  GitHub, to serve pull requests that have not been opened.
- **The home cache for GitHub's runners** (option C for Linux). Its entries mostly miss on
  another image, and it exposes the host.
- **A switch per job group** (forks, lints, macOS). More switches than the step needs
  (ADR-20261204-1959, point 2).
- **The ratchet and `base gate` on Bazel in this phase.** In a merge group they would take two
  more home slots beside `gate (bazel)` within the queue's 30 minutes, which ADR-20261204-0829
  moved them off; and the ratchet's base and head builds have rules of their own
  (ADR-20261204-1907, point 9). A separate step.

## Evidence

Read on 2026-12-05:

- GitHub's cache rules, size limit, eviction and scope:
  https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching
  ("10 GB per repository", raised at "additional costs"; entries unused "in over 7 days" are
  removed; a pull request's cache "cannot be restored by the base branch or other pull
  requests"; 200 uploads and 1,500 downloads a minute per repository).
- GitHub's price for cache storage above the allowance, $0.07 per GB a month:
  https://docs.github.com/en/billing/concepts/product-billing/github-actions
- GitHub-hosted runners for public repositories: `ubuntu-latest` 4 CPUs, 16 GB RAM, 14 GB
  SSD; `macos-latest` 3 CPUs (M1), 7 GB RAM, 14 GB SSD:
  https://docs.github.com/en/actions/reference/runners/github-hosted-runners. The Ubuntu 24.04
  image lists bazelisk 1.28.1, not the pinned 1.31.0 (which image `ubuntu-latest` names now
  was not checked):
  https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md
- BuildBuddy's plans: free with 100 GB of cache transfer; Team at "$X / GB" over 100 GB, no
  published price: https://www.buildbuddy.io/pricing/
- Bazel's fallback for an unreachable remote cache, `--remote_local_fallback` with
  `--incompatible_remote_local_fallback_for_remote_cache`, both off by default; without them
  "the build fails with a message saying that the remote cache is not available":
  https://github.com/bazelbuild/bazel/pull/27996 and
  https://bazel.build/reference/command-line-reference. That Bazel 9.3.3, which
  `.bazelversion` pins, has both flags is to be confirmed when built.
- The repository's caches, from GitHub's API at about 12:15 UTC: 11.5 GB in use; on `main`,
  four Linux build caches of 2.4 to 2.8 GB, one macOS build cache of 1.1 GB, and tool and
  Mesa caches of under 0.1 GB.
- Runs created since 2026-11-28, from GitHub's API: `taskui.yml` 433 (the workflow was added
  on 2026-12-03, #324), `post-merge.yml` 183.
- Pull requests: 233 in all, none from a fork (`gh pr list --state all`).
- Not measured: a cold `gate (bazel)` on `ubuntu-latest`, any Bazel build on macOS, and the
  size of a macOS disk cache. Point 2's switch waits for the first; point 4's for the others.

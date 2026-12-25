# ADR-20261205-1214: CI phase 3: every check on Bazel, and the cache for GitHub's runners

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 6.3: the cache it leaves open is chosen here);
  ADR-20261204-1907 (point 1: a fork's pull request takes the cargo path, `lints (UI tests)`
  runs on both paths and check-pr stays on cargo; point 2: the Bazel job runs only at home);
  ADR-20261205-0356 (point 1: a fork's pull request stays on the cargo path, and
  `lints (UI tests)` runs on both paths; point 2: in a merge group the seven jobs behind
  `NAMI_CHECKS_RUNNER`, `ratchet (head)` and `ratchet` among them, ask for `ubuntu-latest`;
  point 5: a merge group's code runs at home only
  through `gate (bazel)`; point 6: `lints (UI tests)` still runs on a push and saves its
  cache); ADR-20261204-0829 (point 1: a merge group's `ratchet (head)` and
  `ratchet` run on GitHub's runners; point 2: the nightly `ratchet (canonical diffs)` saves on
  GitHub's runners the build cache that `ratchet (head)` restores; point 3: no merge group's
  code runs at home through these jobs; point 4 and Consequences: of `main`'s runs only the
  nightly shards ask for the home runner); ADR-20261204-1236 (point 2: `main`'s pushes save
  the `lints` build cache, and the canonical diffs save the shared one); ADR-20261203-0937
  (points 1 and 2: the list of jobs that may run at home gains `ratchet (canonical diffs)`);
  each only while `NAMI_BAZEL_RUNNER` is set
- Summary: While `NAMI_BAZEL_RUNNER` is set, every check runs on Bazel and none on cargo,
  except the nightly's cargo-gamma. For now, only the macOS jobs get a cache on GitHub's
  runners: Bazel's disk cache in GitHub's cache action, keyed by runner image and saved only
  by `gate (macOS arm64)` on a push to `main`. Every Linux check that can run at home does so
  on the host's cache, a merge group's ratchet jobs included, a fork's merge group's too;
  forks' pull requests build without a cache. The lints' UI tests leave `main`'s pushes.
  A remote cache on R2, written only by `main`'s push jobs, is the plan if Linux checks leave
  the home pool. Revisited after step 3's measurements.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Consequences, the merge queue's 60 minutes
  and its 2 groups at once
- Changed: 2026-12-25, #1283, ruled by the maintainer: points 2 and 11, what `gate (macOS arm64)`
  runs (ADR-20261222-1807)

## Context

ADR-20261204-1031 planned CI's move to Bazel in three phases. Phase 2 (ADR-20261204-1907,
ADR-20261205-0356) runs the gate of every pull request from `namicfd/nami` and every merge
group through `gate (bazel)` on the home runner, reading a cache that only the host's cache
builder writes, from commits of `main`. Its point 6.3 leaves phase 3: the jobs on GitHub's
runners "move to Bazel with a remote cache or a cache action, once its cost and trust are
measured; a cache that a fork's PR can write to is never read by the gate" (#402).

The maintainer decided on 2026-12-05, relayed by the supervisor session: every check on Bazel,
nothing left on cargo, cargo-gamma probably the one exception; forks get no cache; and building
`main` with Bazel twice, by the host's cache builder and by a job on GitHub's runners, each
filling its own cache, is not side by side under ADR-20261205-0442, as both are the same Bazel
path on different machines. He first proposed a remote cache on Cloudflare R2 through a pinned
bazel-remote beside each job, written only by `main`'s push jobs, then asked for the free
options and for a simpler design to be weighed against it. He then chose, the same day, the
simpler design (option A of point 5) for now, keys per runner image, and Bazel's fallback
flags for a remote cache. This ADR records those decisions.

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
| `mutants (full) shards`, `mutants (full)` | `post-merge.yml` | `ubuntu-latest`; the matrix `mutants (full) <label>` at home behind `NAMI_NIGHTLY_RUNNER` | schedule, dispatch | `cargo gamma` |
| `pr body`, `adr clashes`, `file queue failure`, `ratchet-review.yml`'s judge, `review (select)`, `review (model)`, `review (post)` | `pr-body.yml`, `queue.yml`, `ratchet-review.yml`, `review.yml` | `ubuntu-latest` | pull request, `workflow_run`, review | build and run xtask; the judge also installs dylint when `lints/` or `xtask/src/dylint.rs` changed |

**How much a cache must hold,** measured on this branch on 2026-12-05 (Evidence): one cold run
of `bazel/check-full.sh --config=ci` puts 3.06 GB into an empty Bazel disk cache, in 2,841
action results and 7,684 blobs, about 10,500 objects; `taskui`'s targets alone put 1.05 GB, in
about 4,100 objects. A macOS build is not measured; these Linux numbers stand in for it. The
downloads of toolchains and crates are not in that cache: a remote cache never holds them.

**The free options for GitHub's runners** (sources in Evidence):

| Option | Free tier | Over it | Read-only and read-write keys | What nami would own |
|---|---|---|---|---|
| GitHub's cache action, Bazel's disk cache as one archive | 10 GB per repository, shared with every other cache; unused entries go after 7 days | $0.07 per GB a month, only if the limit is raised | none needed: GitHub scopes caches by ref, and only runs on `main` write what others read | a restore and a save step |
| Cloudflare R2, through bazel-remote | 10 GB storage, 1 million writes and 10 million reads a month, egress free | $0.015 per GB a month, $4.50 per million writes, $0.36 per million reads | yes, per bucket | an account, a bucket, two tokens, an environment, a pinned bazel-remote beside each job |
| Backblaze B2, through bazel-remote | 10 GB storage; egress free up to 3 times the stored data a month; reads and writes free | $0.01 per GB of egress beyond that | yes, per bucket | as for R2 |
| BuildBuddy (hosted) | 100 GB of cache transfer a month, for open source | price per GB not published | yes, read-only keys | an account, two keys, an environment; a third party in the trust chain |
| NativeLink | no hosted tier: self-hosted only | | | a server |
| Proxies that make GitHub's cache a remote cache | free | | GitHub's scoping | a young tool on an undocumented GitHub protocol |

## Decision

Points 1 to 7 are the maintainer's decisions of 2026-12-05; point 5's choice is for now, and
is revisited after step 3's measurements (point 11). Nothing is built by this pull request.

1. **One switch, and every check on Bazel.** `NAMI_BAZEL_RUNNER` decides Bazel or cargo for
   every job that checks the code; there is no other variable (ADR-20261204-1959, point 2).
   While it is set, no check runs on cargo, and no job runs both or falls back from Bazel to
   cargo by itself (ADR-20261205-0442, points 1 and 3). Deleting it returns every job to
   cargo. Each job's cargo form stays in the workflows only as that way back.
2. **Each cargo check gets its Bazel form:**
   - **The cargo gate for forks:** `gate (bazel)`'s `if:` drops its fork guard, and its
     `runs-on:` gains a fork clause, so that a fork's pull request asks for `ubuntu-latest`,
     as the cargo jobs' `runs-on:` does today; it never runs at home, where the
     gatekeeper would refuse it (ADR-20261203-0937, point 4). The three cargo jobs' `if:`
     loses its fork clause, so that a fork's pull request runs one path, not both.
     `xtask/tests/workflow_runners.rs` and `ci_gate_recipes.rs` pin both lines.
   - **The lints' UI tests:** a new `just` recipe joins `check-full`, and a Bazel test target
     runs them as that recipe's part of `bazel/check-full.sh`. `lints (UI tests)` joins the
     cargo path, and `gate` needs it. So, while the switch is set, they no longer run on a
     push to `main`, which runs no gate path (ADR-20261205-0356, point 6). That removes the
     check that ADR-20261205-0356 names for a bypass merge: the merge group still runs them
     through `gate (bazel)`, and the host's cache builder runs `bazel/check-full.sh` on
     `main`, which is no CI check. This removal waits for the code owner's decision on this
     pull request.
   - **check-pr:** it runs a task's acceptance tests with `bazel test`, each test's nextest
     binary ID mapped to its Bazel target as `bazel/cargo_package.bzl` names it, and the test
     selected by name; xtask comes from Bazel. The setup action and nextest leave
     `gate (bazel)`.
   - **The ratchet and `base gate`:** xtask, base's and head's, comes from Bazel, and so do
     the head's lint library and its dylint runs, through `bazel/dylint/`. The rules of
     ADR-20261204-1907, point 9, hold: the head builds without a cache it could write that
     the base reads; `bazel/ratchet.sh` already has no cargo fallback (#478).
   - **xtask's commands** in `pr-body.yml`, `queue.yml`, `ratchet-review.yml` and
     `review.yml`: xtask is built by Bazel. A job that holds a key runs Bazel with no cache
     at all, local or remote, as ADR-0023, rule 5, asks of every cache.
   - **macOS:** `gate (macOS arm64)` runs the product's tests and the determinism hash with
     Bazel (ADR-20261222-1807, point 4), and
     `taskui (macos)` the Bazel targets of `taskui`, then the binary's render, as today. This
     needs a pinned bazelisk for `darwin-arm64` and a Bazel build that passes on macOS.
     `taskui (macos)` keeps its events, pushes to `main` included, as its render is a check
     that the macOS gate does not run (ADR-20261201-2115, point 5).
   - **`ratchet (canonical diffs)`** runs the Bazel ratchet, as a Bazel test.
   - **The exception, cargo-gamma:** `mutants (full) shards` and `mutants (full)` stay on
     cargo whatever the switch. Mutation testing edits the source and builds and tests each
     mutant with cargo, and no Bazel driver for it exists; writing one would be a mutation
     tool of nami's own. They run nightly only (ADR-20261204-2002), no other job checks what
     they check, so they run beside nothing, and they read and write no Bazel cache.
3. **Forks get no cache.** A fork's jobs build without any Bazel cache: slower, not wrong.
   Nothing is built for forks to read one.
4. **Two machines building `main` with Bazel is not side by side.** The host's cache builder
   and a job on GitHub's runners may both build each commit of `main`, each filling its own
   cache: both are the same Bazel path on different machines, so ADR-20261205-0442's rule,
   which is about an old and a new path, does not apply.
5. **The cache for GitHub's runners: option A, for now.** The maintainer chose it on
   2026-12-05, to unblock the work, and revisits it after step 3's measurements; option B is
   the plan if Linux checks ever leave the home pool.
   - **Option A: only macOS gets a cache, from GitHub's cache action; Linux stays at home.**
     - *Jobs:* every Linux check that may run at home runs there on the host's cache: the
       gate with the lints' UI tests and check-pr, as today; `base gate`; `ratchet (head)`
       and `ratchet`, a merge group's too, which moves them home from ADR-20261204-0829's
       point 1; and `ratchet (canonical diffs)`, nightly. A merge group names no pull
       request, so a fork's merge group's `ratchet (head)` runs the fork's code at home too,
       as its `gate (bazel)` already does under ADR-20261205-0356, point 5, whose reason
       holds here: only a fork pull request that the code owner approved reaches the queue.
       The maintainer chose the merge groups' ratchet jobs at home on 2026-12-05; that this
       covers forks' merge groups waits for the code owner's decision on this pull request. The Linux jobs that must stay on
       GitHub's runners are point 8's; they build without a cache.
     - *Writer:* `gate (macOS arm64)`, on a push to `main` only, saves Bazel's disk cache
       with GitHub's cache action. Every macOS job but a fork's restores it.
     - *Trust:* GitHub scopes caches by ref. A run restores its own ref's caches and
       `main`'s; a pull request's run, a fork's included, saves only into its own merge ref,
       which neither `main` nor another pull request reads; `workflow_run`,
       `pull_request_target` and `issue_comment` runs only read `main`'s. So only runs on
       `main` write what others read, and of those only the macOS gate saves this cache. A
       pull request could save into its own ref by changing its workflow; that reaches only
       its own non-required `taskui (macos)`. The Linux gate reads only the host's cache, as
       today.
     - *The ratchet at home only reads the host's cache.* Each job's machine gets the cache
       as a copy-on-write layer that is thrown away with it (ADR-20261204-1907, point 5), so
       nothing `ratchet (head)`, `ratchet` or `base gate` builds there reaches another job.
       Within `ratchet (head)`, the head's xtask builds with no disk cache in an output base
       of its own (`bazel/ratchet.sh`; ADR-20261204-1907, point 9); the judge `ratchet`
       builds only the base, in a machine of its own: `main`'s code for a pull request, and
       for a merge group the group's parent commit, the entry ahead in the queue or `main`,
       which may hold queued code not yet on `main`, a fork's included, admitted as for
       `gate (bazel)` (ADR-20261205-0356, point 5). What leaves a job is the
       `ratchet-observations` artifact, which the judge and `ratchet-review.yml` read as data
       with the base's code (ADR-0022), never as a cache. The host's cache builder alone
       writes the cache, from `main`.
     - *Machinery:* a restore step in both macOS jobs, a save step in the macOS gate, and
       Bazel's disk-cache size limit (`--experimental_disk_cache_gc_max_size`, from Bazel 7.4)
       so that the archive stays well inside the 10 GB. No account, key, environment or
       service.
     - *Cost:* nothing. The measured 3 GB, as one archive, fits beside the other caches; each
       macOS job downloads the archive whole, at no charge.
     - *What it costs in time:* each macOS job restores the whole archive first, and the
       cache lags `main` by the macOS gate's newest-main wait (ADR-20261204-1032).
   - **Option B, not taken now: a remote cache on R2, written only by `main`'s push jobs.**
     - *Jobs:* as A, plus `gate (bazel)` on `ubuntu-latest` on each push to `main`, which
       writes the Linux part. It is needed only if Linux checks leave the home pool. Taking it
       would amend ADR-20261205-0356, point 6 (a push would run a gate again, now the Bazel
       one), and ADR-20261204-1031, point 2 (bazel-remote would join the pinned tools).
     - *Writers:* the push runs on `main` of that job and of `gate (macOS arm64)`, with an
       "Object Read & Write" token for the bucket, a secret of an environment that admits
       only `main`.
     - *Readers:* pull requests from `namicfd/nami` and the GitHub jobs without a key, with an
       "Object Read only" token, a repository secret, and Bazel's
       `--remote_upload_local_results=false`. Forks read nothing (point 3).
     - *Machinery:* a pinned bazel-remote (a release binary, checked by sha256) on
       `localhost` beside each job, with a small local `--dir`, `--s3.auth_method access_key`
       and R2's S3 endpoint; the account, bucket, two tokens and the environment.
     - *Cost:* from the measured volume, a reader makes at most about as many reads as the
       cache holds objects for its targets (about 4,100 for `taskui`, 10,500 for the full
       gate) and a writer writes only what changed. At about 200 `taskui (macos)` runs a day,
       cancelled runs included, that is up to about 25 million reads a month, about $5
       above the free 10 million; storage stays within the free 10 GB per image. Every pull
       request's gate on GitHub's runners as well would add about 10,500 reads a run.
     - B2 instead of R2 would make reads and writes free and charge egress above three times
       the stored data; BuildBuddy would need no sidecar but adds a third party.
6. **Keys per runner image, for now.** The maintainer accepted them on 2026-12-05. Under
   option A the macOS cache's key, and under option B the remote cache's prefix, holds the
   runner's OS, architecture, `ImageOS` and `ImageVersion`, as `.github/actions/mesa-cache`
   already does, because ADR-20261204-1907, point 7, caches machine-dependent results per
   image. The cost: GitHub updates its images about weekly, a rollout takes 2 to 3 days, and
   each new image starts with an empty cache.
7. **A cache that is down slows a build and never fails it.** The maintainer decided this on
   2026-12-05. With option A, a failed or missed restore leaves an empty disk cache, which
   only slows the build, and nothing is set. With option B, Bazel fails a build whose remote
   cache it cannot reach unless `--remote_local_fallback` and
   `--incompatible_remote_local_fallback_for_remote_cache` are set, so both are set for the
   remote cache: building locally is not a fallback to the old path, which
   ADR-20261205-0442, point 3, forbids, but what ADR-20261204-1959, point 3, asks of a cache.
8. **The Linux jobs that stay on GitHub's runners,** whichever option, and why:
   - **A fork's jobs** of `ci.yml` and `guardrails.yml`: the gatekeeper refuses forks
     (ADR-20261203-0937, point 4). They build with no cache (point 3).
   - **`review (select)`, `review (model)`, `review (post)` and `file queue failure`:** they
     run on `workflow_run`, which the gatekeeper refuses (ADR-20261203-0937, point 3), and
     `review (model)`, `review (post)` and `file queue failure` hold a key, which no job at
     home may (point 5 there); a job with a key uses no cache (ADR-0023, rule 5).
   - **`adr clashes`:** it comments on the pull request with a token that can write, while a
     job at home holds only read-only tokens (ADR-20261203-0937, point 5), and its workflow
     is not one the gatekeeper admits.
   - **`ratchet-review.yml`'s judge and `pr body`:** their workflows are not ones the
     gatekeeper admits (ADR-20261203-0937, point 3). Neither holds a key, so admitting them at
     home is a host change and an amendment of that point, which would let them read the
     host's cache; until then they build without a cache.
   - **`ratchet (pull request head)` and the aggregator `gate`:** they build nothing.
   - **`mutants (full) shards`:** cargo-gamma's listing (point 2).
9. **Open checks, to settle while building, before each part switches over:** that Bazel
   builds and passes on macOS; that the disk-cache size limit holds the archive under its
   budget (option A); and, for option B, that bazel-remote's S3 backend works with R2's
   endpoint (`access_key` auth, region `auto`, the bucket lookup R2 accepts), that a refused
   upload with the read-only token is only logged, that the writer's background uploads
   finish before its job ends, that an action result whose outputs were deleted is a miss,
   and that a run of a pull request or merge group that names the writers' environment is
   refused.
10. **Measuring the volume.** Each Bazel job on GitHub's runners writes to its summary what
    the cache gave it: the restored archive's size (option A), or bazel-remote's counts of
    reads, writes and bytes (option B). Before a step switches more jobs onto a cache, these
    and the runs a month give its cost.
11. **The order, each step its own pull request or pull requests, each switched by point 1's
    variable:**
    1. **macOS on Bazel, with its cache.** A pinned bazelisk for `darwin-arm64`, a Bazel
       build that passes on macOS, `gate (macOS arm64)` on Bazel (point 2)
       saving the disk cache on a push to `main`, and `taskui (macos)` on its Bazel targets,
       on its present events, restoring it.
    2. **The remaining cargo checks on Bazel,** each when its Bazel form passes: the lints'
       UI tests; check-pr; the ratchet and `base gate`, with a merge group's ratchet jobs
       moved home; `ratchet (canonical diffs)`, moved home; forks' `gate (bazel)` on
       `ubuntu-latest`; and xtask's commands in the jobs of point 8. At home the canonical
       diffs keep clear of the host's own nightly work, its image builds from 00:30 to
       01:30 UTC and its cold run and image switch from 02:00 to 03:30 UTC, which
       `post-merge.yml`'s one cron, `17 3 * * *`, falls in: they get a cron of their own,
       `17 4 * * *`, and an `if:` on `github.event.schedule`, while the mutants keep 03:17,
       from which their rotation counts its nights.
    3. **Measure, then revisit point 5:** the macOS jobs' warm and cold times and restored
       archive, the cold times of the Linux jobs that stay on GitHub's runners, and the home
       pool's load with the merge groups' ratchet jobs on it.

## Enforcement

- Points 1 and 2: when built, `xtask/tests/ci_gate_recipes.rs` and
  `xtask/tests/workflow_runners.rs` pin each job's `if:` and `runs-on:` for both paths, as
  they do for the gate today; the lints' new recipe joins `check-full`, so `ci_gate_recipes`
  fails until a cargo-path job runs it and its table `BAZEL_PARTS` names its part of
  `bazel/check-full.sh`.
- Point 5: the save step runs only on a push to `main` (option A), as the setup action's
  saves run only on `main` today; under option B, the environment's rule and the tokens'
  scopes are the maintainer's settings. CODEOWNERS on `.github/` makes every workflow change
  wait for the code owner.
- Points 3, 4 and 6 to 11: review, and the pull request of each step.

## Consequences

- **While the switch is set, cargo checks nothing but the mutants.** Cargo stays the source
  of truth for what is built (ADR-20261204-1031, point 1) and the path back.
- **The merge queue leans more on the home pool:** a merge group's `ratchet (head)` and `ratchet`
  wait for home slots beside `gate (bazel)`, within the queue's 60 minutes. ADR-20261205-0356
  already made the queue depend on the pool; this adds two jobs to each group. A group's `ratchet`
  starts only once its `ratchet (head)` ends, so a group holds at most 2 home slots at a time, and
  two merge groups building at once hold 4 of the pool's 6; pull requests' jobs wait for the rest.
  The runner side watches first; if pull requests wait more than about 5 minutes, its levers are
  one merge group building at a time, `ratchet (head)` back on GitHub's runners, or 8 slots.
  Nothing is built for this in advance.
- **The jobs that stay on GitHub's Linux runners build xtask with Bazel from nothing,** each
  run, toolchains and crates included. Today the key jobs, `review (select)` and
  `ratchet-review.yml`'s judge build cold with cargo already, while `pr body` and
  `adr clashes` restore `main`'s cargo caches through the setup action: those two lose a warm
  cache.
- **The lints' UI tests no longer run on a push to `main`,** as the rest of the gate has not
  since ADR-20261205-0356, point 6: the merge group runs them through `gate (bazel)`, and the
  host's cache builder runs them on `main`, which is no CI check. A bypass merge, which skips
  the merge queue, gets no CI run of them, as it already gets none of the gate. The code
  owner decides this on this pull request (point 2).
- **No job builds `main` on GitHub's Linux runners** for now; under option B one would,
  beside the host's builder (point 4).
- **The macOS cache goes cold on each new runner image** (point 6).
- **This is for now.** Step 3's measurements decide whether point 5 stays.

## Alternatives considered

- **Option B as the first step** (the maintainer's first direction). It serves Linux jobs on
  GitHub's runners that option A sends home, and needs an account, two secrets and a sidecar
  for what GitHub's cache action does for free for macOS. It stays the plan if the home pool
  is given up.
- **Forks reading a public copy of the bucket.** Decided against (point 3); bazel-remote also
  has no anonymous S3 method, and its HTTP proxy reads another key layout than its S3
  backend writes.
- **BuildBuddy, NativeLink, B2 and the proxies over GitHub's cache:** see the table in
  Context. BuildBuddy's free 100 GB of transfer a month is about 17 MB a run at 200 macOS runs a
  day, likely too little,
  NativeLink has no hosted tier, B2 needs the same machinery as R2, and the proxies rely on a
  protocol GitHub does not document.
- **cargo-gamma through Bazel:** no driver exists (point 2).

## Evidence

Read on 2026-12-05:

- GitHub's cache: https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching
  (10 GB per repository, raised at a cost; entries unused for 7 days removed; a pull
  request's cache "cannot be restored by the base branch or other pull requests"); price
  https://docs.github.com/en/billing/concepts/product-billing/github-actions ($0.07 per GB a
  month).
- R2: https://developers.cloudflare.com/r2/pricing/ and
  https://developers.cloudflare.com/r2/api/tokens/
- Backblaze B2: https://www.backblaze.com/cloud-storage/pricing ("First 10GB storage is always
  free", "Free 3x monthly egress", overage "$0.01 per GB", "Class A, B, and C API calls are
  free for pay-as-you-go customers") and
  https://www.backblaze.com/docs/cloud-storage-application-keys (keys for one bucket, read
  only).
- BuildBuddy: https://www.buildbuddy.io/pricing/ ("100 GB of cache transfer"; the Team price
  per GB is a placeholder) and https://www.buildbuddy.io/docs/guide-auth (read-only keys).
- NativeLink: https://www.nativelink.com/pricing and
  https://docs.nativelink.com/getting-started/shared-cache (self-hosted only).
- Proxies over GitHub's cache: https://github.com/cre4ture/bazel-github-actions-cache-v2,
  https://github.com/thii/bazel-gha-remote-cache and
  https://github.com/tstapler/bazel-cache-proxy (each says it relies on an undocumented
  protocol or is experimental).
- bazel-remote's flags and S3 keys: https://github.com/buchgr/bazel-remote
  (`utils/flags/flags.go`, `cache/s3proxy/s3proxy.go`, `cache/httpproxy/httpproxy.go`).
- Bazel's disk-cache size limit: https://bazel.build/remote/caching ("Starting with Bazel 7.4,
  you can use `--experimental_disk_cache_gc_max_size`"); the remote cache fallback:
  https://github.com/bazelbuild/bazel/pull/27996
- Runner images, "weekly updates", deployment "2-3 days": https://github.com/actions/runner-images
- The volume, on this branch on 2026-12-05: `bazel/bazel.sh test --config=ci
  //apps/taskui/...`, then `bazel/check-full.sh --config=ci`, with `NAMI_BAZEL_JOBS=8`, a fresh
  output base and disk cache, and the shared repository cache: after `taskui` the disk cache
  held 1,054,869,656 bytes in 1,032 action results and 3,050 blobs; after check-full,
  3,061,731,692 bytes in 2,841 and 7,684. Both passed, in about 6 minutes together.
- Runs: `taskui.yml` ran 433 times between 2026-12-03, when it was added (#324), and
  2026-12-05. Pull requests: 233, none from a fork.
- Not measured: a Bazel build on macOS, a cold run on GitHub's runners, and any run against
  R2.

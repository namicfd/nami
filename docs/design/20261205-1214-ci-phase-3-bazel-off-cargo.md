# ADR-20261205-1214: CI phase 3: every check on Bazel, with an R2 cache that only main writes

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1031 (point 2: bazel-remote joins the pinned tools; point 6.3: the
  cache it leaves open is chosen here); ADR-20261204-1907 (point 1: a fork's pull request
  takes the cargo path, `lints (UI tests)` runs on both paths and check-pr stays on cargo;
  point 2: the Bazel job runs only at home); ADR-20261205-0356 (point 1: a fork's pull
  request stays on the cargo path; point 6: a push to `main` runs no gate path; Consequences:
  a bypass merge gets no Linux gate on `main`); each only while `NAMI_BAZEL_RUNNER` is set
- Summary: Proposal, not yet built. While `NAMI_BAZEL_RUNNER` is set, every check runs on
  Bazel and none on cargo, except the nightly's cargo-gamma. Jobs on GitHub's runners share a
  remote cache in a Cloudflare R2 bucket, through a pinned bazel-remote beside each job, keyed
  by runner image. Only `main`'s push jobs write it, with a key from a `main`-only
  environment; pull requests from `namicfd/nami` read with a read-only key; forks read the
  public bucket or build without a cache. Order: the cache and its writer, then macOS, forks
  and the remaining cargo checks, then measure and decide about the home pool.

## Context

ADR-20261204-1031 planned CI's move to Bazel in three phases. Phase 2 (ADR-20261204-1907,
ADR-20261205-0356) runs the gate of every pull request from `namicfd/nami` and every merge
group through `gate (bazel)` on the home runner, reading a cache that only the host's cache
builder writes, from commits of `main`. Its point 6.3 leaves phase 3: the jobs on GitHub's
runners "move to Bazel with a remote cache or a cache action, once its cost and trust are
measured; a cache that a fork's PR can write to is never read by the gate" (#402).

The maintainer chose the direction on 2026-12-05, relayed by the supervisor session: every
check on Bazel, nothing left on cargo, cargo-gamma probably the one exception; a remote cache
on Cloudflare R2 through a pinned bazel-remote beside each job, at a rough cost of $75 a
month; `main`'s push job the only writer; one key prefix per runner image; and the order of
point 6. This ADR writes that direction down as rules, and lists what is still to verify.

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

Facts that shape the design (sources in Evidence):

- **A Bazel cache hit needs the same machine.** ADR-20261204-1907, points 6 and 7: an
  action's key holds its tools and environment, and machine-dependent results are cached per
  image. The home image is not GitHub's, and macOS entries come only from macOS, so the
  writer of a cache that GitHub's runners read must run on their images.
- **GitHub updates its runner images about weekly,** and a new image takes 2 to 3 days to
  reach every runner. The runners name their image in `ImageOS` and `ImageVersion`, which
  `.github/actions/mesa-cache` already puts in its key.
- **bazel-remote** keeps a local disk cache (`--dir` and `--max_size` are required) and
  proxies to S3 (`--s3.endpoint`, `--s3.bucket`, `--s3.prefix`, `--s3.auth_method`, one of
  `iam_role`, `access_key` and `aws_credentials_file`). It uploads to S3 in the background,
  logs a refused upload and drops it, and has no read-only mode: only read-only credentials
  make it one. Its S3 keys are `<prefix>/ac/<xx>/<hash>` and `<prefix>/cas.v2/<xx>/<hash>`;
  its HTTP proxy backend reads `<url>/ac/<hash>` and `<url>/cas.v2/<hash>`, without the
  two-character level.
- **R2** charges $0.015 per GB a month of storage, $4.50 per million Class A operations
  (writes, lists) and $0.36 per million Class B (reads, heads), and nothing for egress; the
  first 10 GB, 1 million Class A and 10 million Class B each month are free. A token can be
  "Object Read only" or "Object Read & Write", scoped to one bucket. A public bucket is read
  over plain HTTPS, through a custom domain or a rate-limited `r2.dev` address meant for
  development only. Lifecycle rules delete objects a set number of days after upload, by
  prefix.
- **A remote cache holds action results, not Bazel's downloads.** The Rust toolchains, the
  crates and the other repositories of `MODULE.bazel` are fetched by every job that has no
  repository cache, whatever the remote cache holds.
- **No fork has opened a pull request:** none of the repository's 233.

## Decision

This is the maintainer's direction of 2026-12-05 as rules, proposed for the code owner's
approval. Nothing is built by this pull request.

1. **One switch, and every check on Bazel.** `NAMI_BAZEL_RUNNER` decides Bazel or cargo for
   every job that checks the code; there is no other variable (ADR-20261204-1959, point 2).
   While it is set, no check runs on cargo, and no job runs both or falls back from Bazel to
   cargo by itself (ADR-20261205-0442, points 1 and 3).
   Deleting it returns every job to cargo. Each job's cargo form stays in the workflows only
   as that way back, until step 3 of point 6 decides otherwise.
2. **Each cargo check gets its Bazel form:**
   - **The cargo gate for forks:** `gate (bazel)` drops its fork guard; a fork's pull request
     runs it on `ubuntu-latest` (point 5) and never at home: the gatekeeper still refuses it
     (ADR-20261203-0937, point 4).
   - **The lints' UI tests:** a new `just` recipe joins `check-full`, and a Bazel test target
     runs them as that recipe's part of `bazel/check-full.sh`. `lints (UI tests)` joins the
     cargo path, and `gate` needs it.
   - **check-pr:** it runs a task's acceptance tests with `bazel test`, each test's nextest
     binary ID mapped to its Bazel target as `bazel/cargo_package.bzl` names it, and the test
     selected by name; xtask comes from Bazel. The setup action and nextest leave
     `gate (bazel)`.
   - **The ratchet and `base gate`:** xtask, base's and head's, comes from Bazel, and so do
     the head's lint library and its dylint runs, through `bazel/dylint/`. The rules of
     ADR-20261204-1907, point 9, hold: the head builds without a cache it could write that
     the base reads; `bazel/ratchet.sh` already has no cargo fallback (#478).
   - **xtask's commands** in `pr-body.yml`, `queue.yml`, `ratchet-review.yml` and
     `review.yml`: xtask is built by Bazel, reading the remote cache with the read-only key,
     except in a job that holds a key: there Bazel runs with no cache at all, local or
     remote, as ADR-0023, rule 5, asks of every cache, so such a job builds xtask from
     nothing.
   - **macOS:** `gate (macOS arm64)` runs `bazel/check-full.sh --config=ci`, and
     `taskui (macos)` the Bazel targets of `taskui`, then the binary's render, as today. This
     needs a pinned bazelisk and bazel-remote for `darwin-arm64` and a Bazel build that
     passes on macOS. `taskui (macos)` runs on pull requests only: on a push the macOS gate
     builds `taskui` too.
   - **`ratchet (canonical diffs)`** runs the Bazel ratchet, as a Bazel test.
   - **The exception, cargo-gamma:** `mutants (full) shards` and `mutants (full)` stay on
     cargo whatever the switch. Mutation testing edits the source and builds and tests each
     mutant with cargo, and no Bazel driver for it exists; writing one would be a mutation
     tool of nami's own. They run nightly only (ADR-20261204-2002), no other job checks what
     they check, so they run beside nothing, and they never touch the remote cache.
3. **The remote cache is an R2 bucket behind bazel-remote.** Each Bazel job on GitHub's
   runners starts a pinned bazel-remote (a release binary, checked by sha256, as bazelisk is)
   on `localhost`, with a small local `--dir`, `--s3.auth_method access_key` and the bucket's
   S3 endpoint `https://<account>.r2.cloudflarestorage.com`; Bazel talks only to it.
   `bazel/bazel.sh` gains the setting, as it has the disk cache's. The jobs at home keep the
   host's read-only cache (ADR-20261204-1907, point 5) and never use R2.
4. **Trust: only `main`'s push jobs write; nothing a pull request can write is read.**
   - **Writers:** the push runs on `main` of `ci.yml`'s `gate (bazel)` on `ubuntu-latest`
     and of `gate (macOS arm64)` on `macos-latest`. Their key is an "Object Read & Write"
     token for this bucket, a secret of a GitHub environment whose deployment rule admits only
     `main`, which only these two jobs name, and only on a push.
   - **Pull requests from `namicfd/nami`, merge groups' GitHub jobs, `workflow_run` and
     review runs:** an "Object Read only" token for this bucket, a repository secret. A pull
     request that changes its workflow can read with it, never write. Readers also run Bazel
     with `--remote_upload_local_results=false`, so they send nothing.
   - **Forks:** they get no secret. They read the bucket's public copy, through a custom
     domain, if bazel-remote can read it (point 7); otherwise they build without a cache,
     which is slower, not wrong.
   - **So no pull request, fork or merge group holds a credential that writes,** and the gate
     reads only what `main`'s code wrote. Whoever controls the R2 account controls the cache:
     the maintainer.
5. **Keys: one prefix per runner image.** `--s3.prefix` is the runner's OS, architecture,
   `ImageOS` and `ImageVersion`, as ADR-20261204-1907, point 7, asks for machine-dependent
   results. A new image starts an empty prefix, which the next push on that image fills. A
   lifecycle rule deletes objects some days after upload, so that old images' prefixes go
   away; the number of days is set from the measurements of point 8.
6. **The order, each step its own pull request, each switched by point 1's variable:**
   1. **The R2 cache and its writer.** The pinned bazel-remote, the settings, and `gate
      (bazel)` on `ubuntu-latest` on each push to `main`, writing. This reverses
      ADR-20261205-0356, point 6: a push runs a gate path again, now the Bazel one, so `gate`
      runs on a push too and needs no push exception. The home cache builder keeps building
      `main` for the home image; the push job builds it for GitHub's. Both are the Bazel path
      on different images, each serving its own readers. ADR-20261205-0442, point 2, counts the cache
      builder as a CI path, and defines old and new as two paths that do the same job, the
      new meant to replace the old. Here neither replaces the other: both run the same
      path, Bazel's check-full, for readers on two images, and each serves only its own.
      It is still the same commit built twice, which step 3 ends by deciding which machines
      stay.
   2. **macOS, forks and the remaining cargo checks on Bazel,** reading R2: the macOS gate
      becomes the macOS writer; forks run `gate (bazel)` on `ubuntu-latest`; the lints' UI
      tests, check-pr, the ratchet, `base gate`, xtask's commands and the canonical diffs move
      as point 2 says. Each lands when its Bazel form passes.
   3. **Measure, then decide about the home pool.** Warm and cold times of `gate (bazel)` on
      GitHub's runners against R2, beside the home times, and R2's measured volume and cost
      (point 8). The maintainer then decides whether the home pool keeps the gate, which
      matters little to him, and which of the two builders of `main` stays.
7. **Open checks, to settle while building, each before its step switches over:**
   - bazel-remote's S3 backend against R2's endpoint, with `access_key` auth, region `auto`
     and the bucket lookup that R2 accepts; that with the read-only token a refused upload is
     only logged; and whether R2 being down stops bazel-remote from starting.
   - That Bazel 9.3.3, with R2 unreachable behind the local bazel-remote, still builds and
     passes, only slower; if not, `--remote_local_fallback` and
     `--incompatible_remote_local_fallback_for_remote_cache` are set. A cache must never fail
     a build (ADR-20261204-1959, point 3).
   - That the writer's background uploads finish before its job ends, so that the cache is
     not left partly written.
   - That an action result whose outputs a lifecycle rule deleted is a miss, not a failure
     (bazel-remote checks an action result's outputs on gRPC lookups by default).
   - Forks' public read: bazel-remote has no anonymous S3 method, and its HTTP proxy's layout
     is not the S3 backend's, so a fork's job may not be able to read the public copy as it
     is. If no plain setting does it, forks build without a cache, and nothing is built to
     bridge the layouts.
   - That a pull request's or merge group's run that names the writers' environment is
     refused by its deployment rule.
   - Whether bazel-remote can serve Bazel's downloads (toolchains, crates), so that GitHub's
     jobs do not fetch them from the internet each time; if not, they do, as today's cargo
     jobs fetch crates.
8. **Measuring the volume.** Each job's bazel-remote access log is counted at the end of the
   job into its summary: reads, heads, writes and bytes. R2's dashboard gives the bucket's
   daily operations and storage. These, times the runs a month, give the cost before step 3
   decides, and set point 5's lifecycle days.

## Enforcement

- Points 1 and 2: when built, `xtask/tests/ci_gate_recipes.rs` and
  `xtask/tests/workflow_runners.rs` pin each job's `if:` and `runs-on:` for both paths, as
  they do for the gate today; the lints' new recipe joins `check-full`, so `ci_gate_recipes`
  fails until a cargo-path job runs it and its table `BAZEL_PARTS` names its part of
  `bazel/check-full.sh`.
- Point 4: the environment's deployment rule and the tokens' scopes are the maintainer's
  settings, which nothing in the repository can check. CODEOWNERS on `.github/` makes every
  workflow change, including which job names the environment, wait for the code owner.
- Points 3 and 5: `bazel/bazel.sh` and the workflows, under CODEOWNERS, with the pinned
  sha256s of bazel-remote.
- Points 6 to 8: review, and the pull request of each step.

## Consequences

- **While the switch is set, cargo checks nothing but the mutants.** Cargo stays the source
  of truth for what is built (ADR-20261204-1031, point 1) and the path back.
- **Every push to `main` runs a gate again, now the Bazel one on GitHub's Linux runner,**
  and on macOS for the newest `main`. A bypass merge is then checked on `main` too, which closes
  ADR-20261205-0356's known limit.
- **The cache goes cold on each new runner image,** about weekly, and during the 2 to 3 days
  of a rollout readers and the writer can sit on different images, so reads miss more. The
  measurements of point 8 show how much.
- **Cost, estimated, not measured.** `bazel/check-full.sh` runs three invocations of at most about
  11,800 actions together (`bazel aquery`, Evidence); an action result is an object, and its
  outputs one to a few more. A reader that finds everything makes some tens of thousands of Class B
  operations a run; a writer makes Class A operations only for what changed, a full build's
  worth on a new image. With GitHub's Linux jobs only the writer and forks, and the macOS
  jobs the main readers, that is about $10 to $25 a month. If every pull request's gate ran
  on GitHub (step 3), it is of the order of the maintainer's $75 a month, mostly reads;
  storage stays a few dollars. Public reads by anyone are likely billed as Class B too.
- **The home pool and the GitHub runners each have a builder of `main`** until step 3 decides.
- **A failure of the remote cache is slower builds, never red ones,** once point 7's checks
  hold; a failure of a check is red, as before.

## Alternatives considered

- **GitHub's cache action for Bazel's disk cache,** saved only on `main`. Simple and free
  within 10 GB, but a whole-cache archive per job, evicted after 7 days unused, and shared
  with the other caches in 10 GB. Not chosen by the maintainer.
- **A hosted Bazel cache service,** such as BuildBuddy: a third party in the trust chain and
  a price per GB above a free 100 GB a month that is not published.
- **nami-home serving the cache to GitHub's runners:** it cannot build macOS, its entries miss
  on GitHub's images, and it would put an internet-facing service on the host.
- **The home cache builder writing R2:** it builds on the home image, whose entries GitHub's
  runners cannot use, and it would be a second writer.
- **A Cloudflare Worker that maps bazel-remote's HTTP layout onto its S3 keys,** for forks.
  Machinery for pull requests that have not been opened.
- **cargo-gamma through Bazel:** no driver exists (point 2).

## Evidence

Read on 2026-12-05:

- bazel-remote's flags, S3 keys and uploads: https://github.com/buchgr/bazel-remote (README),
  `utils/flags/flags.go`, `cache/s3proxy/s3proxy.go`, `cache/httpproxy/httpproxy.go` on its
  `master` branch.
- R2 pricing: https://developers.cloudflare.com/r2/pricing/; tokens:
  https://developers.cloudflare.com/r2/api/tokens/; public buckets ("rate-limited and should
  only be used for development purposes"):
  https://developers.cloudflare.com/r2/buckets/public-buckets/; lifecycle rules:
  https://developers.cloudflare.com/r2/buckets/object-lifecycles/
- GitHub environments' deployment branches:
  https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments;
  no secrets for forks' runs:
  https://docs.github.com/en/actions/security-for-github-actions/security-guides/using-secrets-in-github-actions;
  image cadence ("weekly updates", deployment "2-3 days"): https://github.com/actions/runner-images
- Bazel's fallback for an unreachable remote cache: https://github.com/bazelbuild/bazel/pull/27996
  and https://bazel.build/reference/command-line-reference
- `bazel/bazel.sh aquery --output=summary 'deps(//...)'` on this branch, for the three configs
  that `bazel/check-full.sh` runs: 3,728 actions with `--config=check`, 4,443 with
  `--config=dylint` (whose build leaves out `//apps/...`, so fewer run) and 3,664 with
  `--config=release-checked`; the three share some.
- Pull requests: 233 in all, none from a fork (`gh pr list --state all`). `taskui.yml` ran
  433 times between 2026-12-03, when it was added (#324), and 2026-12-05.
- Not measured: any run against R2, a Bazel build on macOS, a cold `gate (bazel)` on
  `ubuntu-latest`, and the size of a full build's cache.

# ADR-20261205-1817: The macOS Bazel cache's size: a budget that fails the save, not Bazel's limit

- Status: Superseded by ADR-20261231-1643
- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261205-1214 (point 5, option A's machinery: Bazel's disk-cache size limit;
  point 9: the open check that the limit holds the archive under its budget)
- Summary: The macOS gate fails, and saves nothing, when the Bazel disk cache it would save is
  over 5 GiB; no job sets `--experimental_disk_cache_gc_max_size`.
- Changed: 2026-12-25, #1283, ruled by the maintainer: Context and Enforcement, the macOS gate's
  Bazel runs and the test's name (ADR-20261222-1807)

## Context

ADR-20261205-1214 chose option A for the macOS jobs: Bazel's disk cache in GitHub's cache action,
saved only by `gate (macOS arm64)` on a push to `main`. Its point 5 names, as part of the
machinery, Bazel's disk-cache size limit, `--experimental_disk_cache_gc_max_size`, "so that the
archive stays well inside the 10 GB" of the repository's caches, and its point 9 leaves open, to
settle while building, that the limit holds the archive under its budget.

Building step 1 (#523) showed that the flag cannot do that in a CI job. Bazel collects garbage in
the disk cache only once its server has been idle for `--experimental_disk_cache_gc_idle_delay`,
5 minutes by default. The gate is a few Bazel runs back to back, and the
job ends straight after them, so no collection would ever run, and the flag would hold nothing.

The archive is bounded another way. Step 1 saves the cache once per runner image, under a key that
only that image restores, from an empty cache: one cold build. On Linux a cold `check-full` put
3.06 GB into an empty disk cache (ADR-20261205-1214, Context).

## Decision

1. **No job sets `--experimental_disk_cache_gc_max_size`** for the macOS cache. This replaces
   that part of ADR-20261205-1214, point 5's machinery.
2. **The budget is 5 GiB, and the macOS gate checks it before it saves.** A step under the save
   step's own condition (a push to `main`, the switch set, no cache restored) fails the job when
   the disk cache is over 5 GiB, and the save step then does not run. It fails hard; it never
   trims the cache. This settles point 9's open check for option A.
3. **A run that does not save never fails for the cache's size.** The gate's other runs, a
   dispatch's, a scheduled run's or a push's on a restored cache, write the size to their
   summary when the gate passes (ADR-20261205-1214, point 10), and the size fails none of them.
   Only the cache a run would save has to fit the budget.

## Enforcement

- Point 2: the step `The Bazel disk cache to save is within its budget of 5 GiB` in
  `.github/workflows/post-merge.yml`, pinned by `xtask/tests/workflows.rs`
  (`the_macos_gate_runs_the_product_s_tests_and_only_main_pushes_save_its_cache`), which checks its
  condition, its place before the save step and its limit.
- Point 1: no check; a job that set the flag would only add a collection that never runs.
- Point 3: the same test checks that the budget step has the save step's condition.

## Consequences

- An oversized cold build fails every push to `main` on that image, as nothing is saved, so the
  next push builds cold again, until the budget or the build changes. Meanwhile the image's
  macOS jobs build from nothing, as on a cache miss. The failure says so in the gate's log.
- The repository holds one macOS Bazel cache per runner image in use, each at most 5 GiB. An
  image rollout takes 2 to 3 days (ADR-20261205-1214, point 6), and GitHub evicts an entry
  after 7 days unused, so two can exist for the rollout and 7 days after the old image's last
  use. Two at the budget would hold about 10.7 GB, over the repository's 10 GB, and GitHub
  would then evict the least recently used entries, cargo's caches among them, which slows
  those builds and fails none. At the measured 1.85 GiB, two hold about 4 GB. A lower budget
  would rule that out, but would leave less room for the build to grow.

## Alternatives considered

- **The flag with a zero idle delay:** collection would start between the gate's runs only if the
  server sat idle, and the job may end first. A limit that holds only sometimes is a quiet
  failure (ADR-20261204-1959).
- **Trimming the cache before the save** (deleting the oldest entries): more machinery, and a
  trimmed cache is a partial one, which hides the growth that the budget is there to show.
- **No budget:** nothing would stop a cache that crowds cargo's caches out of the 10 GB.

## Evidence

- Bazel's documentation of `--experimental_disk_cache_gc_max_size` and
  `--experimental_disk_cache_gc_idle_delay`: collection runs in the background once the server has
  been idle for the delay, 5 minutes by default.
- The macOS gate on #523: run 47550268861, a cold `check-full` from an empty cache, left
  1,936,468 KiB (about 1.85 GiB) in the disk cache, so the 5 GiB budget leaves room for the
  build to grow by more than half again.

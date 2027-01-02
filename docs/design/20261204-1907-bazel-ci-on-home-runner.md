# ADR-20261204-1907: A switch sends pull requests' gate to Bazel at home, on a read-only cache

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-20261203-0937 (point 1, a job at home behind its own variable; point 6, the
  cache disk is the one mount a job's virtual machine shares with the host; point 7, that disk
  is the one cache a job there reads; point 10, `NAMI_CHECKS_RUNNER` is the variable set
  last); ADR-20261204-1031 (point 6, the week of agreeing runs
  before a phase replaces the earlier one's checks; point 6.2, how phase 2 shares its cache and
  when the `just` jobs leave); ADR-0009 ("Only infrastructure failures ... are retried,
  automatically and once"), for the downloads of `--config=ci` in point 8 only
- Summary: the repository variable `NAMI_BAZEL_RUNNER` switches the gate between two paths,
  and only one runs. Set, a pull request from `namicfd/nami` runs `gate (bazel)` at home,
  `bazel/check-full.sh --config=ci`, with Bazel in the cache builder's exact environment, on a
  read-only cache that only a build of `main` writes, in place of the three `just` jobs; every
  other run, and every run while the variable is unset, takes the `just` jobs as before. A
  failure fails `gate`; the cache only saves time; deleting the variable is the fallback.
- Changed: 2026-12-22, #1103, ruled by the maintainer: points 6 and 7, what reads the environment
  and what depends on the image; the merge queue's 60 minutes
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `.bazelrc` and `bazel/` have no
  code owner (ADR-20261222-1353)
- Changed: 2026-12-24, #1251, ruled by the maintainer: point 7, `bazel/c_tool.sh` no longer runs
  `realpath`
- Changed: 2026-12-25, #1307, ruled by the maintainer: point 7, nor does it run `env`
- Changed: 2026-12-25, #1283, ruled by the maintainer: Evidence, the part `test-checked` is gone
  (ADR-20261222-1807)
- Changed: 2026-12-31, #1344, ruled by the maintainer: point 7, no job runs on
  macOS (ADR-20261231-1643)

## Context

ADR-20261204-1031 adopted Bazel and planned CI's move to it in three phases. Its phase 2 runs
the gate's checks on the maintainer's runner `nami-home` (ADR-20261203-0937), with a cache
that the jobs share, so that a job whose inputs `main` already built reruns nothing (#401).
Phase 2 was to keep the `just` jobs as a shadow until it had a week of agreeing runs.

ADR-20261203-0937 gives each job a fresh virtual machine that shares no folder or mount with
the host (point 6) and restores and saves no cache (point 7), so that no job's files reach
another job. A cache that every job writes would break both: a pull request's job would write
entries that the next pull request's job reads as its own build.

The runner's project manager, a separate session that builds the host side (its design is
`docs/bazel.md` in the host's repository, revision 3), measured two designs on the host: a
plain shared cache, and a read-only cache disk written by a cache builder that builds `main`
(Evidence). The read-only disk was the fastest, and it keeps points 6's and 7's aim: nothing a
job writes reaches another job. A cached result is reused only when every input of its action
is the same, so the job must run in the same environment as the cache builder.

The maintainer decided, through a proxy session on 2026-12-04, against a shadow period, a
trial and any special handling of the cache: "the simple solution is to not build anything
special and just let it fail hard and flip the toggle". The two paths are that toggle, and
ADR-20261204-1959 makes the principle general: fail hard with one plain switch back, caches
only as optimisations, and a switch over rather than old and new side by side.

Merge groups and pushes to `main` run the gate's jobs on GitHub's runners: a merge group waiting
for a home slot behind the pull requests could run out of the merge queue's 60 minutes
(ADR-20261204-0829), and `main`'s pushes there save the caches that the merge groups restore
(ADR-20261204-1236).

The ratchet (ADR-0022) has a rule of its own: the base's tools never come from a cache that the
pull request's code could have written. `bazel run //:ratchet` (`bazel/ratchet.sh`) builds the
head's xtask with Bazel beside the base's, and the question is what the two builds may share.

## Decision

1. **`NAMI_BAZEL_RUNNER` switches between two paths of the gate, and only one runs.**
   - **The Bazel path** is one job, `ci.yml`'s `bazel` (`gate (bazel)`). It runs
     `bazel/check-full.sh --config=ci`, which is `just check-full` (ADR-20261204-1031, point
     6.1), from the default checkout path, then the setup action (the pinned toolchain and
     cargo-nextest) and the same step as `gate (tests)`'s `A PR sets only its own task's
     passes`, as check-pr stays on cargo (`bazel/README.md`).
   - **The cargo path** is the three jobs it replaces, `gate (checks)`, `gate (tests)` and
     `gate (release-checked tests)`, exactly as before this ADR.
   - **The switch:** the Bazel job's `if:` holds when the variable is set and the run is a
     pull request from `namicfd/nami`; each cargo job's `if:` is its negation. So a merge
     group, a push to `main` and a fork's pull request always take the cargo path, on the
     runners they ask for today, and with the variable unset every run does.
   - **`gate` accepts whichever path ran:** it passes only when every job of one path
     concluded `success` and every job of the other `skipped`. A failure, a cancellation or a
     skip on the path that ran fails it, and so does a run where both paths, or neither, ran.
   - **The required checks keep reporting on both paths.** They are `gate`, `lints (UI
     tests)` and `ratchet` (a setting of the maintainer's). `lints (UI tests)` is not replaced
     and runs on both paths, because Bazel does not run the lints' UI tests
     (`bazel/README.md`); `ratchet` is in `guardrails.yml`, which this ADR does not change.
2. **The Bazel job runs at home, on its own variable.** Its `runs-on:` is the runner that
   `NAMI_BAZEL_RUNNER` names, `["self-hosted","nami-home"]`; its `if:` keeps forks, merge
   groups and pushes away. This adds a job to ADR-20261203-0937's point 1, behind its own
   variable, so that it can be switched without moving the other jobs. The workflow names no
   cache: the image sets `NAMI_BAZEL_CACHE` (`/home/runner/bazel-cache`) and `NAMI_BAZEL_JOBS`
   and puts the pinned bazelisk on `PATH`, and `bazel/bazel.sh` reads them.
   `NAMI_BAZEL_RUNNER` is set last: after the host side of ADR-20261203-0937's point 10, after
   `NAMI_CHECKS_RUNNER`, and once the host's cache builder of this ADR's point 5 runs. So
   ADR-20261203-0937's point 10, "`NAMI_CHECKS_RUNNER` is set last", now reads
   "`NAMI_CHECKS_RUNNER`, then `NAMI_BAZEL_RUNNER`, are set last"; the rest of that point
   stands.
3. **It fails hard, and the cache only saves time.** Nothing in the job checks the cache: a
   missing, stale or empty cache means Bazel builds what it cannot find, and a failure fails
   the job and `gate`. Its `timeout-minutes`, 45, allows for a build from nothing: one cold
   run of `bazel/check-full.sh --config=ci` took 12.3 minutes (Evidence), and check-pr's
   build adds a few more. The variable is set only once that measurement exists, as it now
   does.
4. **The fallback is deleting the variable.** It switches every run back to the cargo path at
   once, and unblocks every pull request that the Bazel job or the host holds up. Only the
   maintainer can do it, as with every repository variable. The cargo path stays in `ci.yml`
   while the switch exists; removing it is a later step, which changes this ADR.
5. **The host's cache is written only by a build of `main`.** A cache builder on the host
   builds commits of `main` of `namicfd/nami` at the job's checkout path, `_work/nami/nami`,
   with the job's command, and only it writes the cache disk. It never builds a pull request,
   a merge group or a fork. Each job's virtual machine gets the disk as a copy-on-write layer
   over a read-only snapshot, writable inside the machine and thrown away with it. So no job,
   and no pull request's code, writes anything another job reads. This amends
   ADR-20261203-0937's point 6 (the disk is the one mount a job shares with the host) and
   point 7 (it is the one cache a job there reads). GitHub's caches stay off at home.
6. **Bazel runs in the cache builder's exact environment.** The job's check runs under `env -i`
   with only `PATH` (the builder's, `/home/runner/.cargo/bin` then the system directories, as
   `ci.yml` spells it), `HOME`, `LANG=C.UTF-8`, `NAMI_BAZEL_CACHE`, `NAMI_BAZEL_JOBS` and, when
   the image sets it, `CARGO_TARGET_DIR`: the builder's list, but for `CHECK_FULL_STATUS_FILE`,
   which the builder adds and `bazel/check-full.sh` unsets before Bazel starts. The image's values
   pass through; the builder must run with the same values. What reads the environment:
   - **Actions:** `.bazelrc`'s own lines set `--incompatible_strict_action_env` and pass nothing
     through: no `--action_env`, `--host_action_env` or `--test_env`, and one `--repo_env`,
     `common:linux --repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`, a fixed value that passes
     nothing of the environment through. No bazelrc of the checkout, and no text of a script,
     workflow or composite action, passes a variable through. The machine's flags can: those on a
     command line or in a bazelrc of the machine or a home directory, such as `~/.bazelrc` and
     `.bazelrc.local` (ADR-20261207-0215, Enforcement). So no test inherits a variable except
     through the machine's flags, and except `USER`, which Bazel itself sets in a test's
     environment, on Linux to the name of the account that runs the test, and which
     `bazel/crate_test.sh` passes on to the unit and integration tests of every package but xtask
     (ADR-20261217-0423). It is not in a test's key, so a result cached under one value serves a
     run under another.
   - **Repository rules** see the client's environment. crate_universe's Starlark reads only its
     `CARGO_BAZEL_*` variables and `REPIN`, unset on both sides, and runs cargo-bazel, and through
     it cargo, with `CARGO`, `RUSTC` and `CARGO_HOME` set and the rest inherited; `--config=ci`
     refuses a stale `MODULE.bazel.lock`. The deny rule (`bazel/deny/crate_sources.bzl`) runs
     `git` and `cargo metadata` with `CARGO_HOME` and `RUSTC` set and the rest inherited: its
     output records `target_directory`, which `CARGO_TARGET_DIR` changes. On Linux rules_cc
     detects no C toolchain, and the pinned one's repository rule, `deb_c_toolchain`, reads no
     variable: it downloads its packages and extracts them. On macOS rules_cc's detection searches
     `PATH`.
   - **`bazel/bazel.sh`** reads:
     - `NAMI_BAZEL_CACHE`, for the cache's directory. When it is empty or unset, `XDG_CACHE_HOME`,
       and `HOME` when that is empty or unset too. The directory goes into `--output_user_root`,
       `--disk_cache`, `--repository_cache` and `BAZELISK_HOME`, which say where Bazel and bazelisk
       keep their files.
     - `NAMI_BAZEL_JOBS`, for `--jobs`, `--local_resources=cpu` and `--local_test_jobs`, which say
       how many cores Bazel uses.
     - `NAMI_AGENT_SANDBOX`: set to `1`, the script refuses a cache on a tmpfs or ramfs. It adds
       no flag. The job's `env -i` does not pass it, so it is unset there.
     - `PATH`, for `bazelisk`, which runs only with the pinned sha256, and for `sha256sum`, else
       `shasum`, which computes that sha256. Neither lookup adds a flag. The script also runs the
       `git`, `stat`, `uname` and other programs that `PATH` finds. `git rev-parse --git-common-dir`
       finds the main checkout, since the script refuses a cache inside it, and git reads its own
       variables, such as `GIT_DIR`, which the job's `env -i` does not pass.

     The script writes the cache's directory and `NAMI_BAZEL_JOBS` into `.bazelrc.local`, which
     `.bazelrc` imports into every run (`try-import %workspace%/.bazelrc.local`). It refuses, with
     exit code 1 and before it creates the cache or writes that file, a cache directory, wherever
     it comes from, or a `NAMI_BAZEL_JOBS` that holds ASCII whitespace or control characters, or
     one of `#`, `'`, `"` and `\`. It matches them in the C locale, so in every locale it refuses
     those bytes and no other. So each value stays one word of its line, and neither adds a flag
     or reaches a key; Bazel checks `NAMI_BAZEL_JOBS` itself.

     The script ends with `exec "$bazelisk" "$@"`, so bazelisk gets its whole environment, with
     the `BAZELISK_HOME` and `BAZEL` that the script exports, and on darwin-arm64
     `BAZELISK_VERIFY_SHA256`. Bazelisk reads `USE_BAZEL_VERSION` before `.bazelversion`, and its
     `BAZELISK_*` variables, such as `BAZELISK_VERIFY_SHA256` and `BAZELISK_BASE_URL`, before
     `.bazeliskrc`. Through `HOME` it also reads `~/.bazeliskrc`, below the variables and the
     workspace's `.bazeliskrc`; a `USE_BAZEL_VERSION` there wins over `.bazelversion`. These
     choose which Bazel runs, and so reach every action's key. The job's `env -i` passes none of
     the variables; it passes `HOME`. While neither the environment nor `~/.bazeliskrc` sets
     `USE_BAZEL_VERSION` or a `BAZELISK_*` setting that the script does not export, bazelisk runs
     the Bazel of `.bazelversion`, checked against `.bazeliskrc`'s sha256 on linux-amd64, and on
     darwin-arm64 against the one the script exports.

     Bazel itself also gets `PATH` and `HOME`, from the job's `env -i` list: through them it finds
     programs such as the `git` that the deny repository rule runs, and reads `~/.bazelrc`,
     Bazel's user rc file.
   - **`bazel/check-full.sh`** reads `CHECK_FULL_STATUS_FILE` (point 8), which the builder
     sets and the job does not, and unsets it before it starts Bazel, so that no flag or
     repository rule can pass it into a key.

   A change that makes an action or a repository rule read another variable changes this list,
   in the same PR, and the host's builder with it.
7. **Machine-dependent results are cached per runner image.** Some results depend on the image, not
   on a declared input: what build-script probes (`pkg-config`) find, the host's glibc, which the
   pinned C toolchain's programs load like every program of the build, the base's `bash`, which its
   wrapper `bazel/c_tool.sh` runs (`bazel/README.md`, Known limits). Their results are cached,
   because the builder and the jobs run the same image and every change of the image starts an empty
   cache. No test is tagged `no-remote`, `external` or any other tag that ADR-20261207-0215, point
   1, bans, and every result is cached as any other. Locally, a system update does not empty the
   agents' shared cache, a known limit of the local gate, which CI's checks back.
8. **`--config=ci` retries downloads.** It sets Bazel's downloader retries and HTTP attempts above
   Bazel's defaults and doubles its HTTP timeouts, for the Bazel Central Registry, GitHub
   releases, `static.rust-lang.org` and `static.crates.io`, which a cold cache or a new pin
   fetches; a transient DNS failure while fetching the nightly once failed a whole run. This
   amends ADR-0009's "once" for these downloads alone: when the last attempt fails, the run fails.
   Every other retry rule of ADR-0009 stands. `bazel/check-full.sh` reports each part's exit code
   to the file `CHECK_FULL_STATUS_FILE` names, so that the builder tells a failing test (Bazel's
   exit code 3, after which the build and the passing tests are still cached, and the failing test
   reruns) from a broken build or download.
9. **The ratchet's base never reads what the head's build wrote, locally and in CI.**
   `bazel/ratchet.sh` copies the base's xtask, the judge, out of Bazel's output base before the
   head builds, and builds the head's xtask with no disk cache, in an output base of its own
   (Bazel derives one per tree). So no action result of the head's build is stored where a
   build of the base looks it up, and the head's build cannot overwrite the judge in place.
   The judge `ratchet` in CI never builds the head's code, and may read the host's cache of
   point 5, which only `main`'s code wrote. When the ratchet's jobs move to Bazel, the base
   stays at the job's checkout path where it can, because the cache builder's output base was
   built there (177 s against 56 s for a build with nothing to do, Evidence), and seeds from
   the host's disk cache, `/home/runner/bazel-cache/disk`; the head never reads it.

## Enforcement

- Points 1 to 3: `xtask/tests/ci_gate_recipes.rs`, which `just check` runs, checks `gate`'s
  script to the letter (`GATE_SHAPE`), that each job it needs has exactly the cargo path's or
  the Bazel path's `if:` (`CARGO_PATH_IF`, `BAZEL_PATH_IF`, each other's negation), that one
  part, `gate (bazel)`, is the Bazel path and its job runs no `just` and has the step that
  runs `bazel/check-full.sh --config=ci` to the letter (`BAZEL_STEP`: the command under
  `env -i` with point 6's list, and nothing else), that every other part is on the cargo
  path, and that the cargo path's `run: just` lines run every recipe of `just check-full`
  once, with no `continue-on-error`. Its table `BAZEL_PARTS` names the part of
  `bazel/check-full.sh` that covers each recipe of `check-full`, and the test checks that the
  table lists every recipe and that the script runs each of the table's parts once, so a
  recipe added to `check-full` fails until the table names a part for it. That the part
  really runs the recipe, through its `--config` in `.bazelrc`, is for review.
  `xtask/tests/workflow_runners.rs` pins the Bazel job's `runs-on:` line, `BAZEL_RUNS_ON`,
  and `xtask/tests/workflows.rs` lets a job that runs the tests have no job-level `if:` but the
  cargo path's. CODEOWNERS on `.github/` makes every change to the jobs wait for the code
  owner. `.bazelrc` and the scripts in `bazel/` have no owner: a change to them waits for the
  reviewer app's approval (ADR-20261222-1353).
- Point 4: the variable is the maintainer's setting; nothing in the repository checks it.
- Point 5: the cache builder, the snapshot and the machine's layer are the host's, which the
  maintainer keeps: nothing in the repository can check them, as for ADR-20261203-0937's
  point 6.
- Point 6: `ci_gate_recipes` pins the job's side of the list (`BAZEL_STEP`); the builder's side is
  the host's. The checks in `bazel/bazel.sh`, tested by `xtask/tests/bazel_sh.rs`, keep the values
  it writes from adding a flag. For the rest, review: apart from the machine's flags (point 6, the
  bullet on actions), a passthrough needs an edit of `.bazelrc`, `MODULE.bazel`, `bazel/`, the
  custom BUILD files of `xtask/` and `lints/` (an `env_inherit`, a repository rule's `environ`),
  or `ci.yml`. The machine's flags need no edit, and no review or check sees them.
- Point 7: the host empties the cache when the image changes; nothing in the repository checks
  it.
- Point 8: `.bazelrc` and `bazel/check-full.sh`, which the reviewer app reviews.
- Point 9: `bazel/ratchet.sh`, which the reviewer app reviews; no test runs it.

## Consequences

- **A pull request runs one Bazel job in place of three cargo jobs** while the switch is on,
  and a failure blocks the merge. Its Bazel check takes about 40 s when its inputs match
  `main`'s build (Evidence); check-pr's cargo build, which no cache serves at home, comes on
  top.
- **The merge queue still runs the cargo path**, on GitHub's runners. A pull request that the
  Bazel path passed is checked again by cargo before it merges, so a difference between the
  two builds shows there, as a failed merge group.
- **A broken host or cache fails pull requests, visibly.** A missing cache makes the job slow,
  up to the cold time, not wrong; a broken host fails or times out the job. Either way the
  fallback of point 4 restores the cargo path in one step.
- **The cache lags `main`.** A job reads the builder's last build of `main`; what changed
  since is rebuilt in the job. Every download is checked by its sha256 (ADR-20261204-1031,
  point 2).
- **Cached test results come from `main`.** A test whose inputs did not change is not rerun;
  its result is `main`'s. That is Bazel's model, accepted in ADR-20261204-1031.
- **The environment is part of the cache key.** A job whose environment differs from the
  builder's still passes or fails correctly, but rebuilds what it cannot match: a lost cache,
  not a wrong result.
- **Trust rests on the cache builder and on `main`.** Whoever controls what the builder builds
  controls the cache that every job reads. It builds only `main`, which changes only through
  the merge queue, whose entries the reviews approved, except for the code owner's admin bypass
  of the ruleset, which repairs a broken `main` (#186 merged by it, ADR-20261202-1304,
  Context): a change only the code owner can make.
- **The ratchet's head builds without a disk cache**, so its Bazel build of xtask is slower
  than the base's. A separate output base for the base in CI reuses only the disk and
  repository caches, not the builder's output base; that cost is accepted.
- **Known limit of point 9:** the head's build runs the pull request's code as the same user,
  and Bazel's sandbox on these machines does not isolate it, so code that sets out to tamper
  with the judge's copy or the shared repository cache can. The judge's own machine in CI,
  which runs no code of the pull request, is what guards against that (ADR-0022), as with
  cargo.

## Alternatives considered

- **No cache at home.** Every job builds Bazel's whole graph from scratch, three
  configurations of it, where the read-only disk serves an unchanged job's Bazel check in
  40 s (Evidence).
- **One cache that every job writes.** A pull request's job would write entries that the next
  job reads, which ADR-20261203-0937's points 6 and 7 rule out, and the ratchet's rule could no
  longer be kept on that cache. It was also slower in the measurement: 256 s against 40 s.
- **The `just` jobs as a shadow beside the Bazel job** (ADR-20261204-1031, point 6.2), or an
  advisory trial before it is required. Rejected by the maintainer as more than the step
  needs: the switch and its fallback cover a Bazel path that goes wrong (ADR-20261204-1959,
  points 2 and 4).
- **A job that skips its check, with a warning, when the cache is missing or old.** It would
  let `gate` pass with nothing checked; failing hard and the fallback are simpler.
- **The Bazel job behind `NAMI_CHECKS_RUNNER`.** It could not be switched off alone, and the
  other jobs would move with it.
- **Bazel in merge groups at home.** A merge group would wait for a slot behind the pull requests
  and could run out of the queue's 60 minutes, which ADR-20261204-0829 avoids for the other jobs.
- **Tagging every machine-dependent test `external`,** as one was when this was decided. The tag
  is now banned (point 7). They would rerun in every job, taskui's gpui renders among them, for no gain while the
  builder and the jobs share the image. (`no-remote-cache` would change nothing here: it does
  not reach the disk cache.)
- **A shared disk cache for the ratchet's head and base.** The head's build runs the pull
  request's code: build scripts, proc macros, and its own `.bazelrc`, BUILD files and
  repository rules. With one disk cache, an action of the head's build can store a result
  under a key that the base's build then looks up, and Bazel does not check that a stored
  result came from that action. The judge would then come from the pull request. Not shown to
  be safe, so not chosen, locally either.

## Evidence

The runner's project manager measured on the host, 2026-12-04, as the chief-of-staff session
relayed it: a job whose inputs `main` had built took 40 s with the read-only cache disk,
against 256 s with a plain shared cache; an edit to xtask took 236 s with the read-only disk;
a build with nothing to do took 56 s at the builder's checkout path and 177 s elsewhere. This
ADR's author did not repeat these measurements.

The cold time was measured by this ADR's author on 2026-12-04, not on a home slot: one run of
`bazel/check-full.sh --config=ci` with `NAMI_BAZEL_JOBS=6` and an empty `NAMI_BAZEL_CACHE`,
so every download, toolchain and crate included, on the maintainer's 32-core workstation while
other sessions kept its load average between 27 and 37. It took 739 s and passed: `check and
deny` 286 s, `dylint` 185 s and `test-checked`, a part that the script no longer has
(ADR-20261222-1807), 261 s by Bazel's own count, the rest starting Bazel's server. A home slot may
be slower; the 45-minute timeout leaves room for that, about
3.6 times the measured time.

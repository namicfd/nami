# ADR-20261205-0356: Merge groups take the Bazel switch, and main's pushes skip the gate

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1907 (point 1, the switch's third bullet, "So a merge group, a push to `main`
  and a fork's pull request always take the cargo path"; point 2, "its `if:` keeps forks, merge
  groups and pushes away"; Consequences, "The merge queue still runs the cargo path");
  ADR-20261204-0829 (point 3, "No merge group's code runs at home through these jobs"; point 4, "no
  merge group asks for the runner, so its `merge_group` rule admits nothing"; Consequences, "The
  merge queue no longer depends on the home pool" and "The pool serves pull requests only, besides
  the nightly shards"); ADR-20261204-1236 (point 2, `main`'s pushes save every cache a job of
  `ci.yml` restores: the three cargo gate jobs no longer run on a push), each while
  `NAMI_BAZEL_RUNNER` is set
- Summary: While `NAMI_BAZEL_RUNNER` is set, a merge group runs `gate (bazel)` at home in place
  of the three cargo jobs, as a pull request from `namicfd/nami` does, so the merge queue checks
  with Bazel the tree it merges; a push to `main` runs neither path, and `gate` is skipped on
  it, and a fork's pull request stays on the cargo path. The merge queue then depends on the
  home pool, and deleting the variable is the one fallback for every event.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the merge queue's 60 minutes
- Changed: 2026-12-25, #1283, ruled by the maintainer: Consequences, what `gate (macOS arm64)`
  runs (ADR-20261222-1807), where a failure that only cargo would show appears, and the `gpui
  apps` jobs on a push

## Context

Two pull requests merged into a `main` that failed Bazel (#454): #399 made
`xtask/tests/workflows.rs` read `lints/Cargo.toml`, and #407, which added Bazel, declared that
test's Bazel data against a base without #399's change, so without the file. No check in CI
ran Bazel then, on pull requests or in the merge queue, so `main` at 7d02249 failed
`bazel/check.sh` while `just check` passed (#454). The next agent's stop hook was the first to
see it.

ADR-20261204-1907 runs the gate through Bazel for pull requests only. Merge groups stayed on
the cargo path on GitHub's runners (ADR-20261204-0829), so the race stayed open: a pull
request's Bazel run sees its base at the time of the run, not the `main` it merges into. Any
Bazel-only break, such as a test reading a file its target does not declare, can arrive through
a merge that neither pull request's Bazel run saw.

The maintainer decided on 2026-12-05, relayed by a proxy session, for option A of #455 as a
switch: "catch it BEFORE merge, with the same either/or switch that PRs already use". The
switch is the one ADR-20261204-1907 already has, with no new variable (ADR-20261204-1959).
What follows from it, that merge groups replace the cargo gate with
`gate (bazel)` and that the merge queue depends on the home pool while the variable is set,
is this ADR's proposal, which the code owner's approval of its pull request decides. On that
pull request the code owner decided on 2026-12-05 that forks' merge groups may run `gate
(bazel)` at home, as "only a code-owner-approved fork PR can be queued", and accepted the
merge queue's cargo-gate replacement and home-pool dependence (point 5;
https://github.com/namicfd/nami/pull/463#issuecomment-7436603698).

The maintainer then asked, relayed by the same proxy session, that a push to `main` run no
cargo gate while the variable is set: the merge queue already checked the commit, and the
host's cache builder builds it with Bazel. So each event runs one path, or, on a push while
the variable is set, none. This rests on that decision, which the code owner decides on this
pull request, not on ADR-20261204-1959, whose point 8 does not justify a skipped check.

## Decision

1. **Merge groups take the switch.** While `NAMI_BAZEL_RUNNER` is set, a `merge_group` event
   runs `gate (bazel)` at home, on the runner the variable names, and skips `gate (checks)`,
   `gate (tests)` and `gate (release-checked tests)`, exactly as a pull request from
   `namicfd/nami` does. While it is unset, a merge group runs the cargo path on GitHub's
   runners, as before. The Bazel job's `if:` becomes

   ```text
   ${{ vars.NAMI_BAZEL_RUNNER != ''
       && (github.event_name == 'pull_request' || github.event_name == 'merge_group')
       && github.event.pull_request.head.repo.fork != true }}
   ```

   and each cargo job's `if:`

   ```text
   ${{ vars.NAMI_BAZEL_RUNNER == ''
       || (github.event_name != 'pull_request' && github.event_name != 'merge_group'
           && github.event_name != 'push')
       || github.event.pull_request.head.repo.fork == true }}
   ```

   (one line each in `ci.yml`), the Bazel job's negation on every event but a push (point 6).
   A merge group and a push name no pull request, so their `fork` is null, which is not
   `true`. A fork's pull request stays on the cargo path, and so does an event that the
   workflow gains later, until an ADR names it. `lints (UI tests)` runs on both paths. On a
   pull request and a merge group, `gate` keeps its rule of ADR-20261204-1907's point 1: it
   passes only when every job of one path passed and every job of the other was skipped.
2. **The merge queue depends on the home pool while the variable is set.** A merge group's Bazel
   job waits for a home slot, behind the pull requests, and must finish within the merge queue's
   60 minutes; a merge group that runs out of them, or fails on a broken host, leaves the queue,
   as any failed merge group does. This undoes, while the variable is set, ADR-20261204-0829's
   consequence that the merge queue no longer depends on the home pool, by the maintainer's
   choice. The seven jobs behind `NAMI_CHECKS_RUNNER` keep ADR-20261204-0829's point 1: in a merge
   group they still ask for `ubuntu-latest`.
3. **The fallback is deleting the variable,** as ADR-20261204-1907's point 4 says, now for pull
   requests and merge groups alike. Every run that starts after it, the merge queue's included,
   takes the cargo path; a merge group's job that already waits at home is not moved, and leaves
   the queue if the queue's 60 minutes run out first. There is no separate switch for merge
   groups.
4. **Reading the read-only cache is safe for a merge group.** A merge group's job reads the
   host's Bazel cache as a pull request's job does: only the host's cache builder writes it,
   and only from commits of `main` (ADR-20261204-1907, point 5); each job's virtual machine
   gets it as a copy-on-write layer that is thrown away with the machine, so a job cannot write
   it. The builder still never builds a merge group.
5. **Merge groups' code runs at home again, through `gate (bazel)`, a fork's included.** This
   narrows ADR-20261204-0829's point 3 while the variable is set: a merge group names no pull
   request, so no `if:` can tell a fork's merge group apart, and the gatekeeper admits merge
   groups by event (ADR-20261204-0829, point 4, kept that rule). ADR-20261203-0937's point 4
   applies again for this job: a fork's pull request reaches the queue only with an approval
   of its last push, in practice the code owner's, which is the code owner's reason on this
   pull request ("only a code-owner-approved fork PR can be queued"). That GitHub's enqueue
   itself refuses a head without that approval is still to be confirmed on GitHub; when it is,
   the result is recorded here. With it, a
   fork's code runs at home before the merge only once the code owner has approved it for
   `main`, as it would after the merge through the nightly shards. The code owner decided
   this point on this ADR's pull request: forks' merge groups may run `gate (bazel)` at home.
6. **A push to `main` runs no gate path while the variable is set.** The three cargo jobs skip
   (point 1), `gate (bazel)` never runs on a push, and `gate`'s own `if:`,
   `${{ always() && (vars.NAMI_BAZEL_RUNNER == '' || github.event_name != 'push') }}`, skips
   `gate` too, so that its rule "exactly one path ran and passed" is not asked of a run where
   no path runs. A push has no required check, so a skipped `gate` there blocks nothing; on a
   pull request and a merge group the `if:` is `always()`, as before. The merge queue checked
   the commit before it reached `main`, and the host's cache builder builds it with Bazel.
   `lints (UI tests)` still runs on a push, on GitHub's runners, and saves its cache. While
   the variable is unset, a push runs the cargo path on GitHub's runners and saves every cache
   that a job of `ci.yml` restores, as ADR-20261204-1236's point 2 says.

## Enforcement

- Point 1: `xtask/tests/ci_gate_recipes.rs` pins the two `if:` lines to the letter
  (`CARGO_PATH_IF`, `BAZEL_PATH_IF`) for every job that `gate` needs, and `gate`'s script
  (`GATE_SHAPE`); `xtask/tests/workflows.rs` lets a test job have only the cargo path's `if:`
  (its `CARGO_PATH_IF`); `xtask/tests/workflow_runners.rs` pins the Bazel job's `runs-on:` and
  keeps the seven jobs' event and fork guard. `just check` runs all three.
- Points 2 and 3: the variable is the maintainer's setting; nothing in the repository checks
  it.
- Point 4: the host's, as ADR-20261204-1907's point 5; nothing in the repository can check it.
- Point 5: the gatekeeper and the ruleset on `main`, as ADR-20261203-0937's point 4.
- Point 6: `ci_gate_recipes` pins `CARGO_PATH_IF`, which skips the cargo jobs on a push
  while the variable is set, and `gate`'s `if:` (`GATE_IF`, part of `GATE_SHAPE`);
  `workflow_runners` (`CHECKS_RUNS_ON`) still sends a push's jobs to `ubuntu-latest`.
- CODEOWNERS on `.github/` (ADR-0015): every change to the workflows waits for the code owner.

## Consequences

- **The merge queue checks with Bazel what it merges** while the variable is set, so a
  Bazel-only break that two pull requests make together fails their merge group, not the next
  agent's stop hook.
- **No CI run takes the cargo gate for this repository's own changes** while the variable is
  set: not the pull request, which ADR-20261204-1907's Consequences counted on, not the merge
  group and not `main`'s push. A failure that only cargo would show, and Bazel would not,
  shows before the merge only where a pull request's job still builds that code with cargo, such
  as `lints/` in `lints (UI tests)` and the tools in `ratchet (head)`. Otherwise it shows only
  after the merge, in the post-merge and nightly jobs that build with cargo (`bazel/README.md`,
  What stays on cargo). `post-merge.yml`'s `gate (macOS arm64)` is not one of them: it runs the
  product's tests with Bazel (ADR-20261222-1807, point 4).
- **Forks' pull requests build colder.** They are the only runs left on the cargo path, and they
  restore the caches that `main`'s pushes saved (ADR-20261204-1236, point 2). While the variable is
  set no push saves `gate-checks`, `gate-tests` or `gate-checked`, so a fork's jobs restore an older
  cache of their own name, or, once GitHub evicts it after 7 days unused, the setup action's
  fallback: the newest other Linux build cache, such as `lints`'s, which pushes still save. Mesa's
  packages stay saved on `main` by the nightly `mutants (full)` shards while they run on GitHub's
  runners. No merge group runs those three jobs then, so their caches matter only for forks' pull
  requests. The maintainer accepted that cost, which the code owner decides on this pull request.
  `ratchet (head)` restores the shared cache that the nightly saves, and its fallback to a cache
  that a push saved finds `lints (UI tests)`'s. After the variable is deleted, the merge groups
  restore the same aged caches until `main`'s next push saves new ones: slower, not wrong.
- **A merge group can wait for the pool.** When many pull requests are open, a merge group's
  Bazel job waits behind them, as #375's merge group did on 2026-12-04 (ADR-20261204-0829,
  Evidence), and may time out. The code owner's decision on this pull request accepts that
  dependence for catching the break before the merge; deleting the variable ends it.
- **Known limit: a bypass merge gets no Linux gate on `main`.** Nobody can push to `main`
  directly; the maintainer can merge a pull request past the rules with the bypass
  (`docs/operations/github-setup.md`, the Bypass row), so its commit skips the merge queue.
  While the variable is set, its push then runs no gate job on Linux: it is checked by its
  pull request's own checks, if they ran, by `lints (UI tests)` on the push, by the macOS gate's
  tests of the product, late and only if no newer push replaces its job, by the `gpui apps` jobs'
  tests of the apps on macOS, if the push changes one of their paths, and by the host's cache
  builder's Bazel run of `main`, which fills the cache and is no CI check. Nothing is built for
  this.
- **Unset, everything returns to cargo:** pull requests, merge groups and pushes to `main`
  run the cargo path, on the runners ADR-20261204-0829 gives them, and Bazel runs only in the agents' stop hooks, so
  #455's race is open again, as before this ADR. The host's cache builder may go on building
  `main`; that changes nothing for CI, as it only fills the cache that `gate (bazel)` reads.

## Alternatives considered

- **Bazel on every push to `main`, with an issue filed when it fails** (#455's option B). Not
  chosen by the maintainer: it finds the break after the merge, when `main` is already broken
  for every agent.
- **Bazel in merge groups beside the cargo path, or behind a variable of its own.** More than
  the step needs (ADR-20261204-1959): one switch covers pull requests and merge groups, and its
  fallback is the same.
- **Keep merge groups on cargo** (ADR-20261204-1907's choice). It leaves #455's race open.
- **Keep the cargo gate on `main`'s pushes.** It saved the caches for forks' pull requests,
  but checked again with cargo a commit that the merge queue had already checked with Bazel;
  the maintainer asked to drop it.
- **`gate` accepts a run where neither path ran.** It would weaken `gate`'s rule for pull
  requests and merge groups, where neither path running is a fault; skipping `gate` on a push
  leaves that rule as it is.

## Evidence

#454: `main` at 7d02249 failed `bazel/check.sh` after #399 and #407 merged, each with its own
checks passing, while `just check` passed. #455 records the class and the two options; the
maintainer chose option A, as a switch, on 2026-12-05.

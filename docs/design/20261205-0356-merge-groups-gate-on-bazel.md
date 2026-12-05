# ADR-20261205-0356: The switch sends merge groups' gate to Bazel at home too

- Date: 2026-12-05
- Deciders: maintainer
- Amends: ADR-20261204-1907 (point 1, the switch's third bullet, which kept merge groups on the
  cargo path; point 2, "its `if:` keeps forks, merge groups and pushes away"; Consequences, "The
  merge queue still runs the cargo path"); ADR-20261204-0829 (point 3, "No merge group's code
  runs at home through these jobs"; point 4, "no merge group asks for the runner, so its
  `merge_group` rule admits nothing"; Consequences, "The merge queue no longer depends on the
  home pool" and "The pool serves pull requests only, besides the nightly shards"), each while
  `NAMI_BAZEL_RUNNER` is set
- Summary: While `NAMI_BAZEL_RUNNER` is set, a merge group runs `gate (bazel)` at home in place
  of the three cargo jobs, as a pull request from `namicfd/nami` does, so the merge queue checks
  with Bazel the tree it merges; a push to `main` and a fork's pull request stay on the cargo
  path. The merge queue then depends on the home pool, and deleting the variable is the one
  fallback for pull requests and merge groups alike.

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
switch: "catch it BEFORE merge, with the same either/or switch that PRs already use". As
relayed, the decision also names what follows from it: while the variable is set, merge groups
replace the cargo gate with `gate (bazel)`, the merge queue depends on the home pool, and
deleting the variable is the one fallback. The switch is the one ADR-20261204-1907 already has:
no new variable, and no skip logic (ADR-20261204-1959). The code owner confirms the decision on
this ADR's pull request.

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

   and each cargo job's `if:` its negation (one line each in `ci.yml`). A merge group names no
   pull request, so its `fork` is null, which is not `true`. A push to `main` and a fork's pull
   request stay on the cargo path, and so does an event that the workflow gains later, until an
   ADR names it. `lints (UI tests)` runs on both paths, and `gate` keeps its rule of
   ADR-20261204-1907's point 1: it passes only when every job of one path passed and every job
   of the other was skipped.
2. **The merge queue depends on the home pool while the variable is set.** A merge group's
   Bazel job waits for a home slot, behind the pull requests, and must finish within the merge
   queue's 30 minutes; a merge group that runs out of them, or fails on a broken host, leaves
   the queue, as any failed merge group does. This undoes, while the variable is set,
   ADR-20261204-0829's consequence that the merge queue no longer depends on the home pool, by
   the maintainer's choice. The seven jobs behind `NAMI_CHECKS_RUNNER` keep ADR-20261204-0829's
   point 1: in a merge group they still ask for `ubuntu-latest`.
3. **The fallback is deleting the variable,** as ADR-20261204-1907's point 4 says, now for pull
   requests and merge groups alike. Every run that starts after it, the merge queue's included,
   takes the cargo path; a merge group's job that already waits at home is not moved, and
   leaves the queue if the queue's 30 minutes run out first. There is no separate switch for
   merge groups.
4. **Reading the read-only cache is safe for a merge group.** A merge group's job reads the
   host's Bazel cache as a pull request's job does: only the host's cache builder writes it,
   and only from commits of `main` (ADR-20261204-1907, point 5); each job's virtual machine
   gets it as a copy-on-write layer that is thrown away with the machine, so a job cannot write
   it. The builder still never builds a merge group.
5. **Merge groups' code runs at home again, through `gate (bazel)`, a fork's included.** This
   narrows ADR-20261204-0829's point 3 while the variable is set: a merge group names no pull
   request, so no `if:` can tell a fork's merge group apart, and the gatekeeper admits merge
   groups by event (ADR-20261204-0829, point 4, kept that rule). ADR-20261203-0937's point 4
   applies again for this job, with its open question: a fork's pull request reaches the queue
   only with an approval of its last push, in practice the code owner's, and that GitHub's
   enqueue refuses a head without that approval is still to be confirmed on GitHub. With it, a
   fork's code runs at home before the merge only once the code owner has approved it for
   `main`, as it would after the merge through the nightly shards. The code owner decides this
   point on this ADR's pull request.
6. **`main`'s pushes stay on the cargo path on GitHub's runners.** They keep saving the caches
   that merge groups restore while the variable is unset (ADR-20261204-0829, point 2;
   ADR-20261204-1236). The host's cache builder, not the push run, builds `main` with Bazel.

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
- Point 6: `ci_gate_recipes` (`CARGO_PATH_IF` keeps a push on the cargo path) and
  `workflow_runners` (`CHECKS_RUNS_ON` sends it to `ubuntu-latest`).
- CODEOWNERS on `.github/` (ADR-0015): every change to the workflows waits for the code owner.

## Consequences

- **The merge queue checks with Bazel what it merges** while the variable is set, so a
  Bazel-only break that two pull requests make together fails their merge group, not the next
  agent's stop hook.
- **A difference between cargo and Bazel shows after the merge.** While the variable is set,
  no run before the merge takes the cargo path for a pull request from `namicfd/nami`, which
  ADR-20261204-1907's Consequences counted on. `main`'s push run still does, so a cargo-only
  failure shows on `main`, and is fixed there.
- **A merge group can wait for the pool.** When many pull requests are open, a merge group's
  Bazel job waits behind them, as #375's merge group did on 2026-12-04 (ADR-20261204-0829,
  Evidence), and may time out. The relayed decision accepts that dependence for catching
  the break before the merge; deleting the variable ends it.
- **Unset, nothing changes:** the merge queue runs the cargo path on GitHub's runners, and
  Bazel runs only in the agents' stop hooks, so #455's race is open again, as before this ADR.

## Alternatives considered

- **Bazel on every push to `main`, with an issue filed when it fails** (#455's option B). Not
  chosen by the maintainer: it finds the break after the merge, when `main` is already broken
  for every agent.
- **Bazel in merge groups beside the cargo path, or behind a variable of its own.** More than
  the step needs (ADR-20261204-1959): one switch covers pull requests and merge groups, and its
  fallback is the same.
- **Keep merge groups on cargo** (ADR-20261204-1907's choice). It leaves #455's race open.

## Evidence

#454: `main` at 7d02249 failed `bazel/check.sh` after #399 and #407 merged, each with its own
checks passing, while `just check` passed. #455 records the class and the two options; the
maintainer chose option A, as a switch, on 2026-12-05.

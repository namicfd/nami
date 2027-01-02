# ADR-20261203-0937: The required checks of same-repository pull requests may run on the maintainer's runner

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-20261202-2031 (points 1 and 2, which jobs run on `nami-home` and what its
  gatekeeper admits; points 3 to 5, extended to the checks; points 7 and 8, the fallback and
  the new ADR that point 8 asked for)
- Summary: While the repository variable `NAMI_CHECKS_RUNNER` names the `nami-home` runner,
  the jobs behind the required checks `gate`, `lints (UI tests)` and `ratchet`, and `base
  gate`, run there, each in a throwaway virtual machine, for the events their workflows run
  on: pull requests from `namicfd/nami`, merge groups, and (`ci.yml` only) pushes to `main`.
  A fork's pull request, the aggregator `gate`, `ratchet (pull request head)` and every job
  that holds a key stay on GitHub's runners. Deleting the variable is the fallback, so the
  checks keep fitting GitHub's runners.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 8 and Consequences, the queue's 60
  minutes; no workflow enqueues a pull request
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, the test of the runners has no
  code owner (ADR-20261222-1353)
- Changed: 2026-12-31, #1344, ruled by the maintainer: Enforcement, the labels of
  GitHub's runners that the test allows (ADR-20261231-1643)

## Context

ADR-20261202-2031 put the nightly mutants shards on the maintainer's self-hosted runner,
`nami-home`, and deferred "every CI job at home", because it would make the runner a required
part of merging. The pull requests' checks are now the slow part of the agents' loop: on
GitHub's runners, `ci` takes about 4.6 minutes at the median and the ratchet's chain about 7.1,
as the maintainer's session reported (Evidence). The host has room for 6 jobs at once, each
with more CPUs than a GitHub runner.

The difference from the nightly shards is whose code runs. The shards run `main`'s code. The
checks run a pull request's code before any review has read it, and the merge queue's code
before it reaches `main`. On this repository only those who can push a branch to
`namicfd/nami` open a pull request from it: the maintainer and the agents, as `nami-agent[bot]`.
The agents already run the same code on the same machine, in their sandboxes (ADR-0032), which
isolate less than a virtual machine and have the `nami-agent` key in reach by design. A
pull request from a fork is code from anyone, and must not run there before the code owner has
approved it (point 4). The maintainer decided to run the checks at home on these terms.

## Decision

1. **Seven jobs may run at home, behind `NAMI_CHECKS_RUNNER`.** This replaces
   ADR-20261202-2031's point 1, "only the nightly shards run there", with a second list. In
   `ci.yml`: `checks` (`gate (checks)`), `tests` (`gate (tests)`), `release-checked` (`gate
   (release-checked tests)`) and `lints` (`lints (UI tests)`). In `guardrails.yml`:
   `base-gate` (`base gate`), `ratchet-head` (`ratchet (head)`) and the judge `ratchet`. Each
   takes its `runs-on` from

   ```text
   ${{ (github.event.pull_request.head.repo.fork && 'ubuntu-latest')
       || fromJSON(vars.NAMI_CHECKS_RUNNER || '"ubuntu-latest"') }}
   ```

   (one line in the workflows): set to `["self-hosted","nami-home"]`, the variable sends them
   home; unset, they run on `ubuntu-latest`, as before. A fork's pull request always asks for
   `ubuntu-latest`. On `push` and `merge_group` events `github.event.pull_request` is null, so
   the variable decides. The required check names do not change.
2. **These stay on GitHub's runners:** the aggregator `gate`, `ratchet (pull request head)`
   (which reads GitHub and runs no code of the pull request), and every job of `mutants.yml`,
   `queue.yml`, `review.yml`, `ratchet-review.yml` and `pr-body.yml`. The nightly shards keep
   their own switch, `NAMI_NIGHTLY_RUNNER` (ADR-20261202-2031). Sending any other job home
   changes this ADR.
3. **The gatekeeper admits only these workflows and events.** This replaces
   ADR-20261202-2031's point 2. The gatekeeper, the runner's job-started hook, admits a job
   only from `ci.yml`, `guardrails.yml` or `post-merge.yml` of `namicfd/nami`, and only for:
   - `pull_request`, when the pull request's head repository is `namicfd/nami`;
   - `merge_group`, on a ref `refs/heads/gh-readonly-queue/main/*`;
   - `push`, `schedule` and `workflow_dispatch`, on `refs/heads/main`.

   It refuses everything else: forks, `pull_request_target`, `workflow_run`, and every other
   workflow, `queue.yml` and `review.yml` among them. The refused job fails in "Set up runner"
   with `nami-home runner refused this job: <reason>`, before any step runs. A workflow's
   `env:` does not reach the hook.
4. **The gatekeeper, not the expression, keeps forks out.** A pull request runs the workflow
   files of its own head, so a fork could change its `runs-on` to ask for the runner. The
   gatekeeper refuses it before its first step, and workflows from forks wait for the
   maintainer's approval before they run at all (`docs/operations/github-setup.md`, step 1);
   agents never approve one (ADR-0023). The expression's fork guard only keeps an honest
   fork's checks from failing on a refusal. A pull request whose head repository was deleted
   has no `head.repo`, so it asks for the runner and is refused: it fails closed.

   **The exception is the merge queue.** A `merge_group` event names no pull request, so the fork
   guard does not apply, and the gatekeeper admits every merge group on
   `refs/heads/gh-readonly-queue/main/*`. A fork's pull request reaches the queue only with an
   approval of its last push by someone other than its pusher (the ruleset on `main`,
   `docs/operations/github-setup.md`, step 3). The reviewer app reviews only the pull requests of
   `nami-agent[bot]` and the code owners, so for a fork's pull request that approval is in
   practice the code owner's. No workflow enqueues a pull request (ADR-20261205-1116, point 4).
   That GitHub's enqueue also refuses a head without the approval is GitHub's rule, to be
   confirmed on GitHub. Its merge group's code then runs at home, as it would after the merge
   anyway, through `ci.yml`'s `push` run on `main` and the nightly shards (ADR-20261202-2031). So
   fork code runs at home only once the code owner has approved it for `main`.
5. **No job that holds a key runs there**, as ADR-20261202-2031's point 3 says. The jobs that
   run there hold only the workflow's own `GITHUB_TOKEN`, with the read-only permissions their
   `permissions:` blocks grant, as on GitHub's runners.
6. **Each job gets a fresh virtual machine that holds no key**, as ADR-20261202-2031's point 4
   says, now for the checks too. The machine starts from the image and is thrown away after one
   job, so no job sees another's files, pull request or merge group. It holds no app key and
   only its own one-time runner registration. It shares no folder or mount with the host. On
   the host it reaches DHCP and DNS from the host's VM-network service and nothing else, and
   beyond the host only public TCP ports 80 and 443. The maintainer confirms these by approving
   this ADR.
7. **No cache is restored or saved there**, as ADR-20261202-2031's point 5 says: the setup
   action's two cache steps run only when `runner.environment == 'github-hosted'`, and the
   judge `ratchet` uses no cache. So a job at home cannot write a cache that a job on GitHub's
   runners restores.
8. **The checks still fit GitHub's runners.** This extends ADR-20261202-2031's point 7. Deleting
   `NAMI_CHECKS_RUNNER` is the fallback, so every job's `timeout-minutes`, and the ratchet's
   budget in the merge queue's 60 minutes (ADR-20261206-1739, point 2), keep fitting a
   GitHub-hosted runner. A change that relies on the home runner's speed, CPUs or time changes
   this ADR first.
9. **The infrastructure is the maintainer's**, as ADR-20261202-2031's point 8 says. Its last
   sentence, "required checks on the home runner would need a new ADR", is this ADR.
10. **The host side comes first, and `NAMI_CHECKS_RUNNER` is set last.** The maintainer first
    deploys the host side of this ADR: its configuration installed, the image rebuilt with the
    gatekeeper's policy of point 3, and the pool restarted with its 6 slots (Evidence). Only
    then is the variable set. Set while the pool still runs an image whose gatekeeper admits
    only `post-merge.yml` (ADR-20261202-2031, point 2), it would send the required checks of every
    same-repository pull request, merge group and push to `main` home, the gatekeeper would
    refuse them all, and those checks would fail; a fork's pull request asks for
    `ubuntu-latest` and is not affected. Merging this ADR and its workflow changes first is harmless: with
    the variable unset, no check asks for the runner. The first pull request by
    `nami-agent[bot]` with its checks at home is the live test.

## Enforcement

- **The gatekeeper** (points 3 and 4) is a hook on the maintainer's machine. Nothing in the
  repository can check it: it is the maintainer's to keep.
- **The test `xtask/tests/workflow_runners.rs`**, which `just check` runs, pins points 1 and 2:
  each listed job's `runs-on` is exactly the line above, fork guard included; the nightly
  shards' is theirs; every other job of every workflow asks for `ubuntu-latest` or
  `ubuntu-24.04-arm`. A job that moves home, or a guard that is dropped, fails it. It stops such a
  change from merging, not from running: a same-repository pull request runs its own workflow
  files once, so the gatekeeper's list of workflows and events is the control at run time.
- **CODEOWNERS on `.github/`** (ADR-0015): every change to a workflow or the setup action waits
  for the code owner. The test has no owner: a change to it waits for the reviewer app's approval
  (ADR-20261222-1353).
- **The variable** (points 1 and 8): only the maintainer can set or delete repository
  variables. With it unset, no check asks for the runner.
- **GitHub's fork approval** (point 4): the repository's setting makes every external
  contributor's workflow wait for approval.
- **Not enforced in the repository:** the virtual machine's isolation and network rule
  (point 6), the host's slot count and sizes, and the order of point 10. They rest on the
  maintainer's setup.

## Consequences

- **Merging depends on the maintainer's machine** while the variable is set. When the pool is down
  or full, a check's jobs wait for a runner: a pull request's checks wait, and a merge queue entry
  whose checks have not finished in 60 minutes times out and leaves the queue. The remedy is to
  delete `NAMI_CHECKS_RUNNER`: the next runs go to GitHub's runners. A job already waiting for the
  home runner keeps waiting until a new push to its pull request replaces its run (both workflows
  cancel a pull request's older run), its merge queue entry times out, or the maintainer cancels
  it.
- **Memory.** A slot has 12 GB, against 16 GB on GitHub's runners. A job killed for lack of
  memory (a step that ends with exit code 137, or a runner that loses contact mid-job) means
  the host's slot memory must be raised, or the variable deleted meanwhile; it is not a flaky
  test (ADR-0009).
- **Faster checks, by estimate:** `ci` in about 1 to 1.5 minutes instead of 4.6 at the median,
  and the ratchet's chain, for a typical pull request, in about 1 to 1.5 instead of 7.1
  (Evidence); a lint pull request's observation alone took 163 s at home. Every job builds from
  scratch at home, and the judge still installs `cargo-dylint` into `RUNNER_TEMP` on a lint
  pull request, never from a cache.
- **Two runner pools at once.** The aggregator `gate` and `ratchet (pull request head)` run on
  GitHub's runners and wait for, or feed, the jobs at home. A run's log names where each job ran
  (`Runner name: nami-home-…`).
- **The `nami-runners` key now guards the required checks.** Its holder can register a runner
  with the same labels, and while the variable is set, such a runner could take a check's job
  and report it as passed. The key stays where ADR-20261202-2031's point 6 puts it; if it leaks,
  the maintainer deletes it and both variables first (`docs/operations/github-setup.md`,
  step 12).
- **Code from same-repository pull requests runs on the maintainer's machine**, inside a
  virtual machine, before a review has read it. What it reaches there is what point 6 lists.
- **ADR-0009's rejected "local serial merge script"** feared a queue that stops when a machine
  is off. That holds here only while the variable is set; deleting it restores GitHub's
  runners.

## Alternatives considered

- **Keep every check on GitHub's runners.** Not chosen: the agents' loop waits on the checks,
  and larger GitHub runners cost money.
- **Only `ci` at home, the ratchet on GitHub's runners.** Not chosen: the ratchet's chain is the
  slower of the two, and its jobs run the same kind of code (the pull request's tools, built and
  run by the base's `observe`).
- **Fork pull requests' own runs at home too.** Rejected: their code is anyone's until the code
  owner approves it. Their merge groups run at home (point 4), once approved.
- **A gatekeeper that also refuses a fork's merge group.** Not chosen: the event does not name
  the pull request's head repository, so the hook would have to ask GitHub, and the code it
  would keep out is already approved for `main`, where it runs at home after the merge.
- **A persistent runner with a warm `target/`, or GitHub's caches at home.** Rejected, as in
  ADR-20261202-2031: a job's files would reach the next job, and a cache is code another job
  wrote.

## Evidence

Measured by the maintainer's session on the host, and on GitHub's runners:

| Step | At home (measured) | On GitHub's runners (measured) |
|---|---|---|
| `just check-full` | 69 to 96 s, cold | 33 s of setup + 179 s |
| `lints` tests | 20 s | 86 s |
| `base gate` | 10 s | about 60 s |
| `ratchet (head)` observe, a typical pull request | 14 s | 63 s |
| `ratchet (head)` observe, a lint pull request | 163 s | 400 s |
| the judge's judging step, a lint or rule pull request | about 20 s | 131 to 135 s |

The judge's figures are for #222 and #237, both lint or rule pull requests: the GitHub column
comes from their runs there, which predate any check at home, and the at-home figure is the
maintainer's session's measurement of the same pull requests on the host. The judging step was
about 6 to 7 times faster at home. Both figures leave out the judge's build of `cargo-dylint`
from source into `RUNNER_TEMP`, which it runs on both pools when a change touches `lints/` or
`xtask/src/dylint.rs` (both #222 and #237 touch `lints/`), and which was not measured at home. The judge of a typical pull request, one that does not change
the rules, was not measured at home. The medians on GitHub's runners, `ci` at 4.6 minutes and the ratchet's
chain at 7.1, are as the maintainer's session reported them, without a stated sample. The
end-to-end figures at home, `ci` at about 1 to 1.5 minutes and the ratchet's chain at about 1
to 1.5 for a typical pull request, are estimates.

**Sizing.** The pool has 6 slots, each a virtual machine with 6 vCPUs and 12 GB; GitHub's
runners have 4 vCPUs and 16 GB. The maintainer's session replayed the busiest 4 hours of
2026-12-02 (341 jobs) against the pool; the estimated wait for a runner at 6 slots is 0 s at the median, 23 s at p90 and 53 s at p99. At
4 slots p90 would be 114 s, and at 8 slots 0 s.

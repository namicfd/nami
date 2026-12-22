# Self-hosted runners

nami's CI runs on GitHub's hosted runners, except for the jobs listed here, which may run on a self-hosted runner on the maintainer's machine. The host, its image, the pool of runners, the gatekeeper's policy, the `nami-runners` app and the repository variables all belong to the maintainer. The host's own runbook is in the maintainer's local repository, not here. The policy is ADR-20261202-2031 (the nightly mutants shards), ADR-20261203-0937 (the required checks), ADR-20261204-1236 (`main`'s pushes on GitHub's runners), ADR-20261204-0829 (merge groups on GitHub's runners), ADR-20261204-1907 (the Bazel job and its cache) and ADR-20261205-0356 (merge groups on the Bazel path), ADR-20261207-0230 (merge groups' ratchet jobs at home); this page says what contributors need, and how to set up and check the GitHub side is in [github-setup.md](github-setup.md), step 12.

## The `nami-home` runner

- **Labels:** `self-hosted`, `linux`, `x64`, `nami-home`.
- **One job per runner.** Each runner is a virtual machine registered as a one-time (just-in-time) runner, named `nami-home-<slot>-<UTC time>`. It takes one job, powers off, and is replaced. A runner that stays idle for 6 hours is replaced too. A pool on the maintainer's machine keeps runners ready, up to 8 at once, each with 5 vCPUs and 8 GB of memory (GitHub's `ubuntu-latest` has 4 vCPUs and 16 GB).
- **The image** is Ubuntu 26.04, matching GitHub's `ubuntu-latest` and its tools, such as `jq`, with the pinned toolchains and cargo tools installed and the crates fetched ahead. It holds no `target/`, so every cargo job builds from scratch (the Bazel job reads the cache below), and the cold build counts against each job's `timeout-minutes`. The maintainer rebuilds it by hand when a pin changes (`rust-toolchain.toml`, `lints/rust-toolchain.toml`, the tool versions in `.github/actions/setup/action.yml`). Until then, a job there installs the new pins itself, which is slower but correct.
- **Network:** the runners reach only DHCP and DNS from the host's VM-network service, and public TCP ports 80 and 443.

## What a job there cannot reach

A job on the home runner runs the code of `main`, or of a pull request from `namicfd/nami`, build scripts and tests included, on the machine where the agents work. So the virtual machine is the boundary (ADR-20261202-2031, point 4; ADR-20261203-0937, point 6):

- it holds no app key: not `nami-agent`'s (where it lives: [github-setup.md](github-setup.md), step 5), not the `nami-runners` key, and none of the keys of `nami-ci` and `nami-reviewer`, which live only in their GitHub environments;
- it shares no folder or mount with the host but the Bazel cache disk below, a read-only snapshot under a throwaway layer, so neither the maintainer's home directory nor the agents' checkouts are in it;
- it holds only its own one-time runner registration, which is good for that runner alone and ends with it, and the workflow's own `GITHUB_TOKEN`, with the read-only permissions of the job's `permissions:` block, as on GitHub's runners;
- it reaches only DHCP and DNS from the host's VM-network service, and public TCP ports 80 and 443; nothing else on the host, the local network or the tailnet;
- it starts from the image and is thrown away after one job, so no job sees another's files.

These hold by the maintainer's setup of the host, which nothing in this repository can check.

## Which jobs use it

Three repository variables, each read as a job's `runs-on`, send three sets of jobs home. Set to `["self-hosted","nami-home"]`, a variable sends its jobs there; deleted, they run on `ubuntu-latest`, as before the runner existed. `NAMI_BAZEL_RUNNER` is the exception: deleted, its job `gate (bazel)` does not run at all, and the cargo jobs it replaces run instead ("The Bazel path" below); a merge group's `ratchet (head)` and `ratchet`, which it also sends home, then run on `ubuntu-latest` (ADR-20261207-0230). Only the maintainer can change repository variables.

| Variable | Jobs | Workflow |
|---|---|---|
| `NAMI_NIGHTLY_RUNNER` | `mutants (full) <workspace> <k>/<n>` (`mutants-full`), the nightly shards of the full mutation run, with cargo-gamma | `post-merge.yml` |
| `NAMI_CHECKS_RUNNER` | `gate (checks)`, `gate (tests)`, `gate (release-checked tests)` and `lints (UI tests)` (`checks`, `tests`, `release-checked`, `lints`) | `ci.yml` |
| `NAMI_CHECKS_RUNNER` | `base gate`, `ratchet (head)` and `ratchet` (`base-gate`, `ratchet-head`, `ratchet`) | `guardrails.yml` |
| `NAMI_BAZEL_RUNNER` | `gate (bazel)` (`bazel`), for pull requests from `namicfd/nami` and merge groups (ADR-20261205-0356), in place of `gate (checks)`, `gate (tests)` and `gate (release-checked tests)`; see "The Bazel path" below | `ci.yml` |
| `NAMI_BAZEL_RUNNER` | `ratchet (head)` and `ratchet` (`ratchet-head`, `ratchet`), for merge groups only (ADR-20261207-0230) | `guardrails.yml` |

The jobs behind `NAMI_CHECKS_RUNNER` run at home only for pull requests from `namicfd/nami`. Every other event, a merge group or a push to `main`, and a pull request from a fork always ask for `ubuntu-latest` (ADR-20261204-1236, ADR-20261204-0829), except that a merge group's `ratchet (head)` and `ratchet` ask for the runner that `NAMI_BAZEL_RUNNER` names while it is set, with `gate (bazel)` (ADR-20261207-0230). So while `NAMI_BAZEL_RUNNER` is unset, home queueing cannot time out the merge queue; while it is set, a merge group's `gate (bazel)` and ratchet jobs wait for the pool (ADR-20261205-0356). `main`'s pushes save on GitHub the caches that the merge groups restore on GitHub's runners, which a run at home never saves. Their `runs-on` is

```text
${{ ((github.event_name != 'pull_request' || github.event.pull_request.head.repo.fork) && 'ubuntu-latest') || fromJSON(vars.NAMI_CHECKS_RUNNER || '"ubuntu-latest"') }}
```

The ratchet jobs' `runs-on` puts `(github.event_name == 'merge_group' && fromJSON(vars.NAMI_BAZEL_RUNNER || '"ubuntu-latest"')) || ` in front of it. At home, a merge group's `ratchet (head)` has 15 minutes, and 30 on GitHub's runners (ADR-20261206-1739). Neither ratchet job uses the Bazel cache: they build with cargo into `RUNNER_TEMP`, so at most they could read the cache's snapshot through the throwaway layer, and what leaves them is the `ratchet-observations` artifact, which the judge reads as data.

The required checks keep their names.

**Set it up in this order** (ADR-20261203-0937, point 10; the steps are in [github-setup.md](github-setup.md), step 12). First the host side: its configuration installed, the image rebuilt with the gatekeeper's policy below, and the pool restarted with its 8 slots (ADR-20261207-0230). Then `NAMI_CHECKS_RUNNER`, and last, once the host's Bazel cache builder runs, `NAMI_BAZEL_RUNNER` (ADR-20261204-1907, point 2). Set while the pool still runs an image whose gatekeeper admits only `post-merge.yml`, `NAMI_CHECKS_RUNNER` sends the required checks of every same-repository pull request home, the gatekeeper refuses them all, and those checks fail (a fork's pull request is not affected). Merging the workflows first is harmless while the variables are unset. The first pull request by `nami-agent[bot]` with its checks at home is the live test.

Everything else stays on GitHub's runners: the aggregator `gate`, `ratchet (pull request head)`, the job that counts the shards, `ratchet (canonical diffs)`, `gate (macOS arm64)`, and every job of `queue.yml`, `review.yml`, `ratchet-review.yml` and `pr-body.yml`. The test `xtask/tests/workflow_runners.rs` pins this: it fails if any other job asks for anything but `ubuntu-latest` or `macos-latest`, or if a listed job's `runs-on` changes.

The setup action, `.github/actions/setup`, restores and saves its two caches only on GitHub's runners (`runner.environment == 'github-hosted'`). At home the image already holds the tools and the crates, and restoring a cached `target/` would download gigabytes over the maintainer's connection. Its step "Install pinned tools" then runs there and finds each tool already installed at its pinned version. Only runs on `main` save the caches, and the merge groups restore them, so the jobs of `ci.yml` run `main`'s pushes on GitHub's runners (ADR-20261204-1236; ADR-20261204-0829, point 2): at home they would save nothing, and every merge group would build from nothing. While `NAMI_BAZEL_RUNNER` is set, a push to `main` skips `gate (checks)`, `gate (tests)` and `gate (release-checked tests)`, so their build caches are not saved then; only forks' pull requests restore them meanwhile, and build colder as the caches age, down to the setup action's fallback to the newest other Linux build cache (ADR-20261205-0356). Mesa's packages are still saved on `main` by the nightly `mutants (full)` shards while they run on GitHub's runners. `lints (UI tests)` still runs on a push and saves its cache. The judge `ratchet` uses no cache anywhere; on a pull request that changes `lints/`, it installs `cargo-dylint` into `RUNNER_TEMP`, at home too.

**The Bazel path** (ADR-20261204-1907, ADR-20261205-0356). `NAMI_BAZEL_RUNNER` is a switch between two paths of the gate, and at most one runs. While it is set, a pull request from `namicfd/nami` and a merge group run one job, `gate (bazel)`, at home, and `gate (checks)`, `gate (tests)` and `gate (release-checked tests)` are skipped; a push to `main` runs neither path, and `gate` is skipped too, as the merge queue checked the commit and the host's cache builder builds it with Bazel; a fork's pull request, and every run while the variable is unset, runs the three jobs and skips `gate (bazel)`. So while it is set, the merge queue waits for the home pool, and deleting it is the fallback for pull requests and merge groups alike. `gate` passes only when every job of the path that ran passed. `lints (UI tests)` runs on both paths. The job's timeout allows for a build with no cache at all.

**The Bazel cache.** The job `gate (bazel)` runs `bazel/check-full.sh --config=ci` and names no cache. The image sets `NAMI_BAZEL_CACHE=/home/runner/bazel-cache` and `NAMI_BAZEL_JOBS` and puts the pinned bazelisk on `PATH`; `bazel/bazel.sh` keeps Bazel's caches below `$NAMI_BAZEL_CACHE` (`out/`, `disk/`, `repo/` and `bazelisk/`). That directory is a copy-on-write layer over a read-only snapshot, writable in the job and thrown away with the virtual machine. Only the host's cache builder, which builds commits of `main` at `_work/nami/nami` with the same command, writes the snapshot; it never builds a pull request, a merge group or a fork, and an image change starts an empty cache. The job's check runs under `env -i` with exactly the builder's environment (ADR-20261204-1907, point 6). The cache only saves time: nothing checks it, and a missing or stale cache makes the job build what it cannot find. A failure, from the code or from the host, fails the job and `gate`.

**The fallback** is to delete `NAMI_BAZEL_RUNNER`: every run that starts after it takes the three cargo jobs again, and a merge group's `ratchet (head)` and `ratchet` run on `ubuntu-latest`, which unblocks the pull requests and merge groups that the Bazel job or the host holds up, and the merge groups that the ratchet jobs hold up, from their next run on (a run already waiting at home is not moved; see "When something goes wrong"). Only the maintainer can do it, as with every repository variable; setting the variable again switches pull requests and merge groups back to the Bazel path, and sends a merge group's ratchet jobs home again.

## What may run there

A gatekeeper runs as the runner's job-started hook, before the job's first step. It admits a job only from `ci.yml`, `guardrails.yml` or `post-merge.yml` of `namicfd/nami`, and only for these events:

- `pull_request`, when the pull request's head repository is `namicfd/nami`;
- `merge_group`, on a ref `refs/heads/gh-readonly-queue/main/*`;
- `push`, `schedule` and `workflow_dispatch`, on `refs/heads/main`.

It refuses everything else: a fork's `pull_request` runs, `pull_request_target`, `workflow_run`, other branches, and every other workflow, `queue.yml` and `review.yml` among them. A workflow's `env:` does not reach the hook, so a workflow cannot change its decision.

A refused job fails in its step "Set up runner", with the line:

```text
nami-home runner refused this job: <reason>
```

So the jobs that hold an app's key, in `queue.yml` and `review.yml`, never run at home, and neither do a fork's pull request's own runs. A fork's pull request runs its own workflow files, so it could ask for the runner's labels; the gatekeeper refuses it, and before that its workflows wait for the maintainer's approval (github-setup.md, step 1). The fork guard in `runs-on` only spares an honest fork that refusal.

A `merge_group` event names no pull request, so the gatekeeper still admits merge groups (ADR-20261203-0937, point 4). The jobs behind `NAMI_CHECKS_RUNNER` send merge groups to `ubuntu-latest` (ADR-20261204-0829), but while `NAMI_BAZEL_RUNNER` is set, a merge group's `gate (bazel)`, `ratchet (head)` and `ratchet` run at home (ADR-20261205-0356, point 5; ADR-20261207-0230): a fork's pull request that the code owner approved then runs at home in its merge group, as it would after the merge through the nightly shards.

## Registration: the `nami-runners` app

The runners register through a GitHub App of their own, `nami-runners`, separate from `nami-agent`, `nami-ci` and `nami-reviewer` (ADR-0023, one app per role). Its only permission is the organisation permission **Self-hosted runners: write**; it has no repository permission beyond `metadata: read`, which GitHub adds to every app, and it never acts on the repository. Its key is with the pool on the maintainer's machine, outside every runner's virtual machine, readable only by the pool's own system user, not by the maintainer's user, so by no agent. It is installed with only `nami` selected; its organisation permission still reaches all of the organisation's runners and runner groups.

The runners join the organisation's **Default** runner group. That group allows public repositories, which `namicfd/nami` is, and has only `nami` selected, so no other repository can send it jobs.

## When something goes wrong

- **Look at the run's log first.** The job's first lines say where it ran: `Runner name: nami-home-…` for the home runner. The step "Set up runner" shows the gatekeeper's verdict, and a refusal's reason.
- **A job waits for a runner and never starts:** the pool is down or full. A pull request's checks wait, and so do a merge group's `gate (bazel)`, `ratchet (head)` and `ratchet` while `NAMI_BAZEL_RUNNER` is set, until the merge queue's 60 minutes run out (ADR-20261205-0356, ADR-20261222-1617); a push to `main`, and a merge group while that variable is unset, never wait for the pool, because they run on GitHub's runners (ADR-20261204-0829); GitHub cancels any job that waits more than 24 hours. The maintainer looks at the host, or deletes the variable.
- **A job is killed for lack of memory** (a step ends with exit code 137, or the runner loses contact in the middle of a job): a slot has 8 GB, less than GitHub's 16 GB. The host's slot memory needs raising; meanwhile delete `NAMI_CHECKS_RUNNER`, and `NAMI_BAZEL_RUNNER` if the job was `gate (bazel)` or a merge group's `ratchet (head)` or `ratchet`. It is not a flaky test.
- **A refusal for a job that should run there:** compare the run's workflow, ref and event with the rules above. A job that should not run there must not ask for the labels.
- **Anything on the host itself** (the pool, the virtual machines, the gatekeeper's own logs) is in the maintainer's local runbook.
- **The quick fallback** is to delete the variable. Without `NAMI_CHECKS_RUNNER`, the next runs of the checks go to GitHub's runners, with their caches, as before; a job already waiting for the home runner keeps waiting until a new push to its pull request replaces its run (both workflows cancel a pull request's older run) or the maintainer cancels it. Without `NAMI_NIGHTLY_RUNNER`, the next night's shards run on GitHub's runners. Without `NAMI_BAZEL_RUNNER`, pull requests take the cargo path again, at home while `NAMI_CHECKS_RUNNER` is set and on GitHub's runners otherwise, and merge groups take it, and run their ratchet jobs, on GitHub's runners; a merge group whose `gate (bazel)` or ratchet job already waits at home is not moved, and leaves the queue if the queue's 60 minutes run out first (ADR-20261204-1907, ADR-20261205-0356, ADR-20261222-1617).

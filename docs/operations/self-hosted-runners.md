# Self-hosted runners

nami's CI runs on GitHub's hosted runners, except for the jobs listed here, which may run on a self-hosted runner on the maintainer's machine. The host, its image, the pool of runners, the gatekeeper's policy, the `nami-runners` app and the repository variables all belong to the maintainer. The host's own runbook is in the maintainer's local repository, not here.

## The `nami-home` runner

- **Labels:** `self-hosted`, `linux`, `x64`, `nami-home`.
- **One job per runner.** Each runner is a virtual machine registered as a one-time (just-in-time) runner, named `nami-home-<slot>-<UTC time>`. It takes one job, powers off, and is replaced. A runner that stays idle for 6 hours is replaced too. A pool on the maintainer's machine keeps one ready.
- **The image** is Ubuntu 26.04, matching GitHub's `ubuntu-latest`, with the pinned toolchains and cargo tools installed and the crates and the RustSec advisory database fetched ahead. It holds no `target/`, so every job builds from scratch. The maintainer rebuilds it by hand when a pin changes (`rust-toolchain.toml`, `lints/rust-toolchain.toml`, the tool versions in `.github/actions/setup/action.yml`). Until then, a job there installs the new pins itself, which is slower but correct.
- **Network:** the runners reach only DNS and public TCP ports 80 and 443.

## Which jobs use it

Only `mutants (full) <k>/<n>`, the job `mutants-full` of `.github/workflows/post-merge.yml`, which tests the nightly shards of the full mutation run. The job that counts the shards, `ratchet (canonical diffs)` and `gate (macOS arm64)` stay on GitHub's runners.

The switch is the repository variable `NAMI_NIGHTLY_RUNNER`, which the job reads as its `runs-on`:

- set to `["self-hosted","nami-home"]`, the shards run at home;
- deleted, they run on `ubuntu-latest`, as before the runner existed.

Only the maintainer can change repository variables.

The setup action, `.github/actions/setup`, restores and saves its two caches only on GitHub's runners (`runner.environment == 'github-hosted'`). At home the image already holds the tools and the crates, and restoring a cached `target/` would download gigabytes over the maintainer's connection. Its step "Install pinned tools" then runs there and finds each tool already installed at its pinned version.

## What may run there

A gatekeeper runs as the runner's job-started hook, before the job's first step. It admits only `post-merge.yml` on `refs/heads/main`, from `namicfd/nami`, for the events `schedule`, `workflow_dispatch` and `push`. It refuses everything else: forks, other workflows, other branches, `pull_request_target` and `workflow_run`. A workflow's `env:` does not reach the hook, so a workflow cannot change its decision.

A refused job fails in its step "Set up runner", with the line:

```text
nami-home runner refused this job: <reason>
```

So the jobs that hold an app's key, in `queue.yml` and `review.yml`, never run at home, and neither does a pull request from a fork. Required checks on the home runner may come later; today none of `gate`, `lints (UI tests)` and `ratchet` runs there.

## Registration: the `nami-runners` app

The runners register through a GitHub App of their own, `nami-runners`, separate from `nami-agent`, `nami-ci` and `nami-reviewer` (ADR-0023, one app per role). Its only permission is the organisation permission **Self-hosted runners: write**; it has no repository permissions.

The runners join the organisation's **Default** runner group. That group allows public repositories, which `namicfd/nami` is, and has only `nami` selected, so no other repository can send it jobs.

## When something goes wrong

- **Look at the run's log first.** The job's first lines say where it ran: `Runner name: nami-home-…` for the home runner. The step "Set up runner" shows the gatekeeper's verdict, and a refusal's reason.
- **A shard waits for a runner and never starts:** the pool is down. GitHub cancels a job that waits more than 24 hours for a runner; the maintainer looks at the host, or deletes the variable.
- **A refusal for a job that should run there:** compare the run's workflow, ref and event with the rule above. A job that should not run there must not ask for the labels.
- **Anything on the host itself** (the pool, the virtual machines, the gatekeeper's own logs) is in the maintainer's local runbook.
- **The quick fallback** is to delete `NAMI_NIGHTLY_RUNNER`. The next night's shards run on GitHub's runners, with their caches, as before.

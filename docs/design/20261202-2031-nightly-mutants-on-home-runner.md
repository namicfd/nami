# ADR-20261202-2031: The nightly mutants shards may run on the maintainer's runner

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0023 (One GitHub App per role: the table of apps, and "each app is installed on
  `namicfd/nami` only")
- Summary: The `mutants (full)` shards of `post-merge.yml` run on the self-hosted `nami-home`
  runner while the repository variable `NAMI_NIGHTLY_RUNNER` names it, and on GitHub's runners
  otherwise. Its gatekeeper admits only `post-merge.yml` on `main`. Each job gets a fresh
  virtual machine that holds no key and reaches only DHCP and DNS from the host's VM-network
  service, and public TCP ports 80 and 443. A fourth app, `nami-runners`, registers the
  runners and nothing else.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Context, point 7 and Consequences: every
  mutant runs every night, and what a shard takes is as measured since; Evidence holds the first
  estimates itself
- Changed: 2026-12-31, #1344, ruled by the maintainer: point 1, the macOS gate is
  gone and `determinism (aarch64)` runs on GitHub's runners

## Context

The nightly full mutation run needed about 20 runner-hours for all mutants, 20 to 26 by the estimate
that `post-merge.yml` gave on 2026-12-02, and spread them over a week. On GitHub's runners it shared
the pool with the pull requests' CI, which agents keep busy at all hours, so it held at most four
runners a night. The maintainer set up a self-hosted runner on his own machine, live since
2026-12-02 19:51 UTC, to take that load.

A self-hosted runner is a new place where CI code runs. On this repository it runs `main`'s
code, including build scripts and tests that only the AI review read (ADR-0008), on the
machine where the agents work and where the `nami-agent` key is in reach by design
(ADR-0032, point 4). ADR-0023 says that a key on an agent's machine never reaches CI. The rules
for which jobs may run there, and what such a job can reach, are policy.

## Decision

1. **Only the nightly shards run there.** The `mutants-full` job of
   `.github/workflows/post-merge.yml` (`mutants (full) <k>/<n>`) takes its `runs-on` from the
   repository variable `NAMI_NIGHTLY_RUNNER`: set to `["self-hosted","nami-home"]`, it runs on
   the home runner; unset, on `ubuntu-latest`. Every other job, including the job that counts
   the shards, `ratchet (canonical diffs)` and `determinism (aarch64)`, stays on GitHub's runners.
   Sending another job there changes this ADR.
2. **The gatekeeper admits only `post-merge.yml` on `main`.** It runs as the runner's
   job-started hook, before the job's first step, and admits a job only from the workflow
   `post-merge.yml` of `namicfd/nami` on `refs/heads/main`, for the events `schedule`,
   `workflow_dispatch` and `push`. It refuses everything else, forks, other workflows, other
   branches, `pull_request_target` and `workflow_run` among them, and the refused job fails in
   "Set up runner" with `nami-home runner refused this job: <reason>`. A workflow's `env:`
   does not reach the hook.
3. **No job that holds a key runs there.** The jobs of ADR-0023, in `queue.yml` and
   `review.yml`, never ask for the runner and the gatekeeper refuses them. No pull request from
   a fork runs there.
4. **Each job gets a fresh virtual machine that holds no key.** Each runner is a one-time
   (just-in-time) runner in a virtual machine started from the image. It takes one job, powers
   off and is replaced, so no job sees another's files. The machine holds no app key, neither
   `nami-agent`'s nor the `nami-runners` key. It holds only its own one-time runner
   registration, which is good for that runner alone and ends with it. It shares no folder or
   mount with the host, so neither the maintainer's home directory nor the agents' checkouts
   are in it. On the host it reaches two services, DHCP and DNS from the host's VM-network
   service, and nothing else. Beyond the host it reaches only public TCP ports 80 and 443:
   nothing on the local network or the tailnet. The maintainer confirms these by approving
   this ADR.
5. **No cache is restored there.** The setup action restores and saves its caches only on
   GitHub's runners (`runner.environment == 'github-hosted'`). The image holds the pinned tools,
   the crates and the RustSec database, and every job builds from scratch. A cache is code
   that another job wrote (ADR-0023, rule 5), and restoring `target/` there would download
   gigabytes over the maintainer's connection.
6. **A fourth app, `nami-runners`, registers the runners.** This amends ADR-0023's table:

   | App | Bot | Role | Where its key lives |
   |---|---|---|---|
   | `nami-runners` | none: it never acts on the repository | Registers the one-time runners. | The pool on the maintainer's machine, outside every runner's virtual machine. Readable only by the pool's own system user, not by the maintainer's user, so by no agent. Never CI, never an agent's sandbox. |

   It is installed on the organisation account, with only `nami` selected, like the other
   apps. Its only permission, "Self-hosted runners: write", is an organisation permission, so
   its reach is the organisation's runners and runner groups, not limited by the
   installation's repository selection; that is the exception to ADR-0023's "each app is
   installed on `namicfd/nami` only". It has no repository permission beyond `metadata: read`,
   which GitHub adds to every app. The runners join the organisation's Default runner group,
   which allows public repositories and has only `nami` selected.
7. **The shards still fit GitHub's runners.** Deleting the variable is the fallback, so the shards'
   sizing keeps fitting a GitHub-hosted runner. Every mutant of `crates/` and `apps/` runs every
   night (ADR-20261222-1311). A change that relies on the home runner's speed or time limit changes
   this ADR first.
8. **The infrastructure is the maintainer's.** The host, the image, the pool, the gatekeeper's
   policy, the `nami-runners` app and the repository variables are his to change, and the
   host's runbook lives outside this repository. `docs/operations/self-hosted-runners.md` says
   what contributors need. Required checks on the home runner would need a new ADR.

## Enforcement

- **The gatekeeper** (point 2) is a hook on the maintainer's machine. Nothing in the repository
  can check it (as ADR-0032, point 3): it is the maintainer's to keep.
- **The variable** (points 1 and 7): only the maintainer can set or delete repository
  variables. With it unset, no job asks for the runner.
- **CODEOWNERS on `.github/`** (ADR-0015): every change to a workflow or to the setup action
  waits for the code owner, so no job starts to ask for the runner's labels, and no cache step
  loses its condition, without his approval. This is the only check of points 1, 3 and 5 in the
  repository.
- **GitHub's runner group** keeps every other repository's jobs off the runners (point 6),
  while the `nami-runners` key stays secret: its holder can change the group.
- **Not enforced in the repository:** the virtual machine's isolation and its network rule
  (point 4), and where the app's key lives and that the agents' sandbox cannot read it
  (point 6). They live on the maintainer's machine and rest on his setup.

## Consequences

- The nightly shards no longer use GitHub's runners while the variable is set, which leaves
  those to the pull requests.
- Every job on the home runner builds from scratch, which adds a cold build to each shard's time.
  The shard step's limit of 185 minutes includes it. ADR-20261222-1311, Evidence, estimates a shard
  at about 80 minutes on the home runner, from nights measured there. A shard that runs out of time
  says so; then lower `PER_SHARD`, or delete the variable.
- A change of a pinned toolchain or tool makes the jobs there install it until the maintainer
  rebuilds the image: slower, but correct.
- When the pool is down, the shards wait for a runner; GitHub cancels a job that waits 24
  hours. Deleting the variable sends the next night to GitHub's runners.
- Code merged to `main` runs on the maintainer's machine, inside the virtual machine. What it
  can reach there is DHCP and DNS from the host's VM-network service, and public TCP ports 80
  and 443; no key or file of the host is inside.

## Alternatives considered

- **More GitHub-hosted runners a night.** Not chosen: they compete with the pull requests' CI,
  and larger runners cost money.
- **A persistent runner with a warm `target/`.** Rejected: a job's files would reach the next
  job, and a runner that outlives its job can be changed by one.
- **Restoring GitHub's caches at home.** Rejected: the caches are written by jobs that run pull
  requests' code (ADR-0023, rule 5), and they are gigabytes over a home connection.
- **Every CI job at home.** Deferred: it would make the home runner a required part of merging.

## Evidence

- The runner has been live since 2026-12-02 19:51 UTC, as the maintainer reported through his
  supervisor session.
- The maintainer's session checked the host facts of points 4 and 6 on the live machine on
  2026-12-02.
- At `488265d`, `cargo mutants --list` listed 4,686 mutants, at about 15 seconds each about 20
  runner-hours for the full set. On GitHub's runners on 2026-12-02 a mutant took 12 to 15 seconds,
  43 seconds on slower tests, and a missed one about 57 (post-merge run 46819378840 and
  `mutants.yml`'s shards); the comment in `post-merge.yml` then estimated 20 to 26.

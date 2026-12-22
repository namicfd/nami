# GitHub setup

How `namicfd/nami` is configured on GitHub, and how to set up the same thing again for another repository. The reasons are in the ADRs:

- ADR-0008: the human review model and the agents' identity;
- ADR-0009: hosting and the merge gate;
- ADR-0015: protected paths gated at review;
- ADR-0022: rule paths that merge on the ratchet's proof;
- ADR-0023: one GitHub App per role, and the rules for a CI job that holds an app's key;
- ADR-20261202-2031: the nightly mutants shards on the maintainer's self-hosted runner, and its `nami-runners` app.

The commands of steps 1 to 10 were run against `namicfd/nami` on 2026-11-25, or on the date their step gives. Steps 11 and 12 give their own dates; step 12's commands have not been run as written.

## What lives where

| In the repository | Only on GitHub, or on the agents' machines |
|---|---|
| `.github/workflows/`, `.github/actions/setup/` | Repository and Actions settings (step 1) |
| `.github/CODEOWNERS` | The ruleset (step 3) |
| The `agent-token` crate, `xtask/agent-token/` | The GitHub App and its installation (step 5) |
| `.claude/settings.json` (`env`): the bot's git identity (step 6) | The app's private key on each machine, at `$NAMI_AGENT_KEY` or `~/.config/nami/nami-agent.pem` |
| `.github/workflows/queue.yml`: the job that acts as `nami-ci[bot]` in CI | The `nami-ci` app, its environment `nami-ci` with the secret `NAMI_CI_PRIVATE_KEY`, and the repository variable `NAMI_CI_CLIENT_ID` (step 8) |
| `.github/workflows/review.yml`: the CI-hosted AI review, which posts and approves as `nami-reviewer[bot]` | The `nami-reviewer` app, its environment `nami-reviewer` with the secrets `NAMI_REVIEWER_PRIVATE_KEY` and `CLAUDE_CODE_OAUTH_TOKEN`, the repository variable `ANTHROPIC_FEDERATION_RULE_ID`, Anthropic's federation rule and its service account in the Claude Console, and the repository variables `NAMI_REVIEWER_CLIENT_ID` and `NAMI_REVIEWER_LOGIN` (step 11) |
| `runs-on` of the `mutants-full` job in `.github/workflows/post-merge.yml`, and of the jobs behind the required checks in `ci.yml` and `guardrails.yml`, and of `gate (bazel)` in `ci.yml` | The self-hosted `nami-home` runner, its `nami-runners` app and the repository variables `NAMI_NIGHTLY_RUNNER`, `NAMI_CHECKS_RUNNER` and `NAMI_BAZEL_RUNNER`, all the maintainer's: step 12, and [self-hosted-runners.md](self-hosted-runners.md) |

When you change a setting on GitHub, update this file.

## 1. Repository and Actions settings

- **Organisation.** The repository must belong to an organisation, because merge queues are only available there. A free organisation needs the repository to be public.
- **Permissions.** You need admin rights on the repository. `gh` needs the `repo` scope.

```sh
REPO=namicfd/nami

# Merging: squash only, auto-merge for the queue, delete merged branches. Deleting a task's
# branch `task/<id>` on merge is what ends its claim (ADR-20261129-1827).
gh api -X PATCH "repos/$REPO" -F allow_squash_merge=true -F allow_merge_commit=false \
  -F allow_rebase_merge=false -F allow_auto_merge=true -F delete_branch_on_merge=true

# The squash commit is the PR's title and description, so that a merge closes exactly the
# issues that they name, which the CI review checks (ADR-20261203-1940, point 7). Applied on
# 2026-12-04.
gh api -X PATCH "repos/$REPO" -f squash_merge_commit_title=PR_TITLE \
  -f squash_merge_commit_message=PR_BODY

# Workflow tokens are read-only, and Actions may not approve PRs.
gh api -X PUT "repos/$REPO/actions/permissions/workflow" \
  -f default_workflow_permissions=read -F can_approve_pull_request_reviews=false

# Workflows from forks wait for approval. The repository is public, so CI must not run for
# anyone who opens a PR.
gh api -X PUT "repos/$REPO/actions/permissions/fork-pr-contributor-approval" \
  -f approval_policy=all_external_contributors
```

## 2. Push `main` once, before the ruleset

- The ruleset requires three status checks: `gate` and `lints (UI tests)`, job names in `.github/workflows/ci.yml`, and `ratchet`, a job in `.github/workflows/guardrails.yml` (ADR-0022).
- Both workflows must keep their `merge_group:` trigger. Without it, the queue waits for checks that never run.
- Push `main` and let CI run once, so that `gate` and `lints (UI tests)` exist when the ruleset refers to them. Do it while `NAMI_BAZEL_RUNNER` is unset: while it is set, a push to `main` skips `gate` (ADR-20261205-0356). After step 3, nobody without bypass rights can push to `main` directly.
- `ratchet` runs only on pull requests and merge groups: `guardrails.yml` has no push trigger, so pushing `main` never creates it. Its name first appears with the first pull-request run of a `guardrails.yml` that has the job, which for this repository was #57's own. Add it in step 10, not here. **On a rebuild of this setup** for a repository whose `main` already has the ratchet, require `ratchet` in step 3 at once, with the other two; the name appears with the first pull request.

## 3. Ruleset on the default branch

Go to Settings → Rules → Rulesets → New ruleset → New branch ruleset, and set the following:

- **Name:** `main`, with enforcement **Active**.
- **Target:** the default branch.
- **Rules:** as in the table below.

| Rule | Setting | Why |
|---|---|---|
| Restrict deletions; block force pushes | on | `main` is shared state for the whole swarm. |
| Require linear history | on | Each commit on `main` is one PR that passed the gate, so bisect and `git revert` stay simple (ADR-0009). |
| Require a pull request | approvals: 1 | Every PR needs one approval (ADR-20261222-1353). PRs that touch no owned path need no human (ADR-0008): the reviewer app's approval counts (step 11). |
| | code-owner review: on | Human sign-off on protected paths (ADR-0015). |
| | dismiss stale approvals: on | An agent cannot push again after it has been approved: the push dismisses the approval. |
| | approve the last push: **on** | It asks for one approval of every PR by someone other than its last pusher, whatever the count above ("at least one other authorized reviewer has approved", GitHub's docs). Every PR's last push is a bot's: `nami-agent[bot]`'s, or `nami-ci[bot]`'s for `bot/passes`. The reviewer app pushes nothing, so its approval of the head satisfies the rule, and proves that the AI review ran on exactly that commit (#59). Until the app is set up, every PR needs the maintainer's approval (the maintainer's decision, 2026-11-28). |
| | additional approval for unattributed Copilot PRs: on | GitHub's default. No PR here is Copilot's. |
| | conversation resolution: on | Blocking AI-review comments must be resolved. |
| | merge methods: squash | |
| Required status checks | `gate`, `lints (UI tests)`, `ratchet`, `test integrity`, `bare metal`; "up to date" is off | The merge queue tests the combined result anyway. `ratchet` is what lets rule paths merge without the code owner; it is added in step 10 (ADR-0022). `test integrity` is added in step 13 (ADR-0033, point 7), `bare metal` in step 14 (ADR-0003). |
| Merge queue | squash; build 5; group of 1–5; wait 5 min; all green; timeout 30 min | ADR-0009. In a merge group the ratchet's two jobs have 30 and 10 minutes; the queue's 30 bound the chain, which leaves `ratchet (head)` about 27 beside the judge's 2, or about 25 when the judge installs dylint for a change to `lints/` or `xtask/src/dylint.rs` (ADR-20261206-1739). Neither they nor the ratchet's pull-request run do mutation testing (ADR-20261204-2002, amending ADR-0022, point 5, which amends ADR-0009 for them). |
| Bypass | Repository admin, **pull requests only** | The maintainer can merge PRs past the rules: their own, since GitHub never allows approving your own PR, and, as an exception, a PR that reopens a task by setting its `passes` back to `false`, which `check-pr` refuses (ADR-20261129-1827). Nobody can push to `main` directly, not even with the maintainer's credentials. In an emergency, open a PR and merge it with the bypass. |

To check the live ruleset against this table, print it with `gh api "repos/$REPO/rulesets"`, then `gh api "repos/$REPO/rulesets/<id>"`.

**"Approve the last push" stays on** (the maintainer's decision, 2026-11-28). An earlier version of this step asked for it to be turned off, because it held #84, the first `passes` PR, and #47, both green and touching only unowned paths, until the maintainer approved them. Do not turn it off. The reviewer app's approval of the head is what clears it (step 11, #59). To check it and the approval count, this must print `true` and `1`:

```sh
gh api "repos/$REPO/rules/branches/main" \
  --jq '.[] | select(.type == "pull_request") | .parameters | .require_last_push_approval, .required_approving_review_count'
```

## 4. CODEOWNERS

- **Owner handle.** `.github/CODEOWNERS` names the maintainer (`@cxkoda`). In another repository, replace the handle.
- **Write access.** The owner needs write access. Otherwise GitHub silently ignores the line.
- **Syntax check.** Open the file on GitHub. Syntax errors are shown above its contents.
- **Keep in sync.** The list must match the protected paths in `AGENTS.md`.
- **Most of the tooling has no owner** (ADR-20261222-1353): no line names it, and the approval that every PR needs (step 3) comes from the reviewer app. Keep the approval count at 1.
- **Rule paths have lines without an owner.** They mark the rule paths (ADR-0022), and free a manifest among them from the `**/` lines above; on GitHub the last matching line wins. They must equal `RULE_PATHS` in `xtask/src/ratchet/scope.rs`, which a test checks. No other line may lack an owner: `cargo xtask pr-body` refuses it. Never add a rule path while `ratchet` is not a required check (step 10).

## 5. The agents' GitHub App

Agents act as `nami-agent[bot]`, never as the maintainer. GitHub does not let anyone approve their own PR, so code-owner review only works when the author is someone else.

### Create the app

1. Go to Organisation → Settings → Developer settings → GitHub Apps → **New GitHub App**.
2. Fill in the basics:
   - **Name:** `nami-agent`. The name must be unique on GitHub, and the bot is called `<name>[bot]`.
   - **Homepage URL:** the repository.
   - **Webhook:** uncheck **Active**.
3. Set the **repository permissions**:

   | Permission | Access | Why |
   |---|---|---|
   | Contents | read and write | Push branches. |
   | Pull requests | read and write | Open and update PRs. |
   | Workflows | read and write | Pushes that touch `.github/workflows/` need it. Agents may change protected paths (ADR-0015). |
   | Issues | read and write | Read and answer intake issues. |
   | Actions | read and write | Read CI results, and re-run or dispatch a workflow run that failed for a passing reason (granted 2026-11-28, ADR-0023). |
   | Checks | read | Read CI results. |
   | Metadata | read | Set automatically. |

4. **Where can this app be installed:** only on this account. Then **Create GitHub App**.
5. **Generate a private key** and store it on every machine that runs agents. Never put it in a repository. `agent-token` reads it from `$NAMI_AGENT_KEY`, or from `~/.config/nami/nami-agent.pem` when that is unset:

   ```sh
   mkdir -p ~/.config/nami
   mv ~/Downloads/<app>.<date>.private-key.pem ~/.config/nami/nami-agent.pem
   chmod 600 ~/.config/nami/nami-agent.pem
   ```

   On a machine that manages secrets differently, such as an orchestrator, put the file wherever its secrets live and set `NAMI_AGENT_KEY` to that path in the agents' environment.

6. **Install App** → the organisation → **Only select repositories** → this repository.
7. Give the app **no** bypass in the ruleset, and do **not** make it a code owner.
8. **Check it.** The installation's permissions must match the table above, and nothing more. On a machine with the key:

   ```sh
   # The JWT goes through stdin, as agent-token sends it, so it never shows in the process list.
   printf 'Authorization: Bearer %s\n' "$(cargo run -q --locked -p agent-token -- jwt)" |
     curl -sf -H @- -H "Accept: application/vnd.github+json" \
       https://api.github.com/app/installations | jq -c '.[] | {account: .account.login, permissions}'
   # Installed on this repository only: must print ["namicfd/nami"].
   GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api installation/repositories --jq '[.repositories[].full_name]'
   ```

   On 2026-11-28 it printed `actions: write`, `checks: read`, `contents: write`, `issues: write`, `metadata: read`, `pull_requests: write` and `workflows: write`, for `namicfd`. A permission raised later takes effect only once the installation accepts it (organisation settings → GitHub Apps → the app → review the request).

### Point agent-token at the app

`agent-token` has defaults for `nami-agent` on `namicfd/nami`. For another app or repository, change the constants at the top of `xtask/agent-token/src/lib.rs`, or set the environment variables. The values are public:

```sh
gh api apps/<app-slug> --jq .client_id              # NAMI_AGENT_CLIENT_ID
gh api 'users/<app-slug>%5Bbot%5D' --jq .id         # the number in BOT_EMAIL
# NAMI_AGENT_REPO=<owner>/<name>; NAMI_AGENT_KEY=<path to the .pem>
```

The bot's commit email is `<bot user id>+<app-slug>[bot]@users.noreply.github.com`. GitHub uses that address to attribute commits to the bot. For another app, change the name and email in `.claude/settings.json` as well (step 6).

### Rotate or revoke the key

- **To rotate:** generate a new key in the app's settings, replace the file, then delete the old key there.
- **If a key leaks:** delete it in the app's settings first. Tokens already issued expire within an hour.

## 6. Running something as the bot

Agents act as the bot, never with a human's credentials. A maintainer's key reaches every repository they can access and is the ruleset's bypass actor; the bot's token reaches this repository only and expires within an hour.

### Claude Code sessions

The `env` block in `.claude/settings.json` makes every Claude Code session in this repository act as the bot for git, on any machine and in any worktree. Nothing is configured per clone, and nothing names a path on a particular machine. It sets:

- the bot as author and committer of every commit;
- an empty `credential.helper` first, which switches off the user's own helpers such as the macOS keychain, then the `agent-token` crate's `git-credential`, run with `cargo run` in the checkout that `git rev-parse --show-toplevel` finds at run time, which hands git a fresh token for each operation. The first use in a new worktree builds the crate, which takes a while; later uses cost cargo's up-to-date check, a fraction of a second;
- a rewrite of `git@github.com:` remotes to HTTPS, so a clone made over SSH pushes as the bot too;
- `rerere.enabled=false`, because every worktree shares the common `.git/rr-cache`, and while it exists git turns rerere on: a resolution recorded in one session would replay silently in another's merge (#332);
- `GIT_TERMINAL_PROMPT=0`, so a missing key fails at once instead of waiting for a password.

Agents therefore run plain commands: `git push origin <branch>`. Claude Code refuses git commands that inject configuration, such as `git -c credential.helper=...`, in worktree-isolated sessions, and plain commands are what it accepts. For gh, which reads no git configuration, agents prefix each command: `GH_TOKEN=$(cargo run -q --locked -p agent-token) gh ...`.

The only thing a machine provides is the private key (step 5). The settings apply from the next session that starts; a running session keeps its environment. They need git 2.31 or newer for `GIT_CONFIG_COUNT`.

**If a push or a token is refused, stop and ask the maintainer.** Do not retry with another spelling of the command, and never fall back to a human's SSH key or keychain.

### Other launchers

Agent tools other than Claude Code, or orchestrators that set their own environment, do not read `.claude/settings.json`. Give them the same variables. In a shell:

```sh
eval "$(cargo run -q --locked -p agent-token -- env)"   # this shell and its children now act as nami-agent[bot]
claude -p "..."
```

`env` exports exactly the variables above, the helper as the settings write it, so git must run inside a nami checkout, plus a `GH_TOKEN` that expires after an hour. Run it again for longer sessions. An orchestrator that cannot run a command at launch can copy the `env` block from `.claude/settings.json` as it stands, and set `NAMI_AGENT_KEY` if the key is not at the default path.

`cargo run -q --locked -p agent-token` alone prints one token, and `-- jwt` prints the app's own JWT for debugging. In CI it refuses to act as `nami-agent` at all, and it refuses `jwt` for the CI app (step 8).

## 7. Issue labels

Agents file what they find outside their task as issues, and work on the ones that `cargo xtask task ready` lists (ADR-0021). The labels are the kinds and the maintainer's flag. `--force` updates a label that exists already.

```sh
gh label create guardrail-gap  --repo "$REPO" --force --color d93f0b --description "A check should have caught it (ADR-0020)"
gh label create bug            --repo "$REPO" --force --color b60205 --description "Something is broken"
gh label create docs           --repo "$REPO" --force --color 0075ca --description "A document is wrong or missing"
gh label create needs-decision --repo "$REPO" --force --color fbca04 --description "Waits for the maintainer; only a code owner removes it"
```

Which issues agents act on depends on who opened them, never on labels: only the bot and the users in `.github/CODEOWNERS`. To hand an outsider's report to the agents, file it again in your own words, with one kind label.

## 8. The CI app, `nami-ci`

**Done on 2026-11-26, by the maintainer.** The bot cannot read environments, secrets or variables, so nothing in this step was verified by the bot. Run "Check it" below to verify it.

Workflow tokens act as `github-actions[bot]`, whom agents do not trust (ADR-0021). A CI job whose output agents must act on therefore acts as a GitHub App. CI has its own app, `nami-ci`, separate from the agents' `nami-agent` (step 5): one app per role, each with the least permissions its role needs (ADR-0023). The agents' key is never in CI.

One job uses it. `file queue failure` in `.github/workflows/queue.yml`: when the required checks fail on a merge-queue branch and the PR has really left the queue, it files an issue `PR #<n> failed in the merge queue (run <id>)` of kind `bug`, so that `cargo xtask task ready` lists it (issue #51, ADR-0021, point 6). Agents trust `nami-ci[bot]` for an issue with that title and the body that `queue failed` writes for it, linking only into this repository, and work on it only while the PR was opened by `nami-agent[bot]` with its branch here. Until ADR-20261129-1827, a second job, `open passes PR`, opened a PR from `bot/passes` that set `passes`; now each task's own PR sets it. The CI-hosted reviewer (#59) gets an app of its own.

ADR-0023 sets the rules for every CI job that holds an app's key. Read it before you add one. The queue-failure job follows them:

- it runs on `workflow_run`, which takes the workflow file and xtask from `main`, never from a PR, and its checkout has no `ref:`;
- the key is in an environment that only `main` may use, so a PR that edits a workflow to read it is refused;
- the key is in the environment of one step only, which writes it to a file. The next step mints the token from the file and deletes it before xtask starts, and a last step that always runs deletes it if anything failed in between;
- it files only for runs of `.github/workflows/ci.yml` and `.github/workflows/guardrails.yml`, which holds the `ratchet` check, so a workflow that a PR adds under the name `ci` or `guardrails` triggers nothing. Each failed merge group gets one issue: when both workflows fail for one merge group, the run handled second finds the first one's open issue, whose run tested the same queue branch and commit, and files nothing;
- every read, of the open issues and their runs too, uses the workflow's own token, with `actions`, `contents`, `issues` and `pull-requests` read. The `nami-ci` token is narrowed to `issues: write`, only creates the issue, and expires within an hour;
- it restores no cache, and builds xtask and `agent-token` from a clean checkout.

The other job in that workflow, `adr clashes`, comments with the workflow's own token and needs no setup. It fails a PR that must move its ADR to a free minute (ADR-20261128-1856), but it is not a required check: it does not run in the merge queue, where tidy's `adr-number` rule fails the clash instead.

### What was set up

| What | Value |
|---|---|
| GitHub App | `nami-ci`, client ID `Iv23ctUmyQzRCojbV2Em`, webhooks off |
| Bot | `nami-ci[bot]`, user ID 361707243 |
| Installation | `namicfd/nami` only |
| Repository permissions | Contents: read and write. Issues: read and write. Pull requests: read and write. Metadata: read. No job asks for contents or pull requests write, so both can be removed (ADR-20261129-1827, ADR-20261205-1116). No Actions permission: jobs read runs and logs with the workflow's own token. |
| Environment | `nami-ci`, deployment branches limited to `main`, no required reviewers |
| Environment secret | `NAMI_CI_PRIVATE_KEY`: the full contents of a private key of `nami-ci` |
| Repository variable | `NAMI_CI_CLIENT_ID`: `Iv23ctUmyQzRCojbV2Em` |

There is no `nami-agent` environment, and there must not be one. A job that names a missing environment makes GitHub create it with no branch rule, so that every branch may use any secret added to it later. Create an environment, and limit it to `main`, before any job names it. Until ADR-0023's PR (#64) merged, `main`'s `queue.yml` named `environment: nami-agent`, so a merge-queue failure before then may have created one. After that merge, run "Check it" below, and delete any `nami-agent` environment it lists.

### Retired: the `bot/passes` ruleset and the `claims` branch

ADR-20261129-1827 removed the `bot/passes` PR and the `claims` branch. Once its PR has merged, as the maintainer, delete the ruleset that only let `nami-ci` push `bot/passes`, and the two branches:

```sh
gh api -X DELETE "repos/$REPO/rulesets/28302351"   # the ruleset named `bot/passes`
git push origin --delete claims bot/passes          # if they still exist
```

`gh api "repos/$REPO/rulesets" --jq '.[].name'` must then list `main` only.

### Set it up again

For another repository, or after the app is lost:

1. Create a GitHub App as in step 5, named `nami-ci`, with webhooks off and the repository permissions in the table above, and no others. Install it on this repository only. Give it no bypass in the ruleset, and do not make it a code owner.
2. Go to Settings → Environments → **New environment**, named `nami-ci`. Under **Deployment branches and tags**, choose **Selected branches and tags** and add the rule `main`. Add no required reviewers: the job runs unattended.
3. Generate a private key in the app's settings and add it as the environment secret `NAMI_CI_PRIVATE_KEY`, then delete the downloaded file.
4. Add the repository variable `NAMI_CI_CLIENT_ID` with the app's client ID.

With `gh`, as the maintainer:

```sh
gh api -X PUT "repos/$REPO/environments/nami-ci" --input - <<'EOF'
{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
EOF
gh api -X POST "repos/$REPO/environments/nami-ci/deployment-branch-policies" \
  -f name=main -f type=branch
gh secret set NAMI_CI_PRIVATE_KEY --repo "$REPO" --env nami-ci < nami-ci.private-key.pem
gh variable set NAMI_CI_CLIENT_ID --repo "$REPO" --body "$(gh api apps/nami-ci --jq .client_id)"
rm nami-ci.private-key.pem
```

### Check it

Run these as the maintainer. They print names and settings, never a secret's value:

```sh
gh api apps/nami-ci --jq '{client_id, permissions}'
gh api 'users/nami-ci%5Bbot%5D' --jq .id
gh api "repos/$REPO/environments" --jq '[.environments[].name]'
gh api "repos/$REPO/environments/nami-ci" \
  --jq '{deployment_branch_policy, rules: [.protection_rules[].type]}'
gh api "repos/$REPO/environments/nami-ci/deployment-branch-policies" \
  --jq '[.branch_policies[] | {name, type}]'
gh secret list --repo "$REPO" --env nami-ci
gh variable list --repo "$REPO"
```

Expect:

- the client ID `Iv23ctUmyQzRCojbV2Em`, and the permissions `contents`, `issues` and `pull_requests` `write` and `metadata` `read`, with no `actions`;
- the user ID 361707243;
- an environment list with `nami-ci` and without `nami-agent`;
- `{"protected_branches":false,"custom_branch_policies":true}`, and the rules `["branch_policy"]` only, with no `required_reviewers`;
- the one branch policy `{"name":"main","type":"branch"}`;
- `NAMI_CI_PRIVATE_KEY` in the environment's secrets, and `NAMI_CI_CLIENT_ID` among the variables.

In the app's settings, **Install App** shows one installation, on this repository only. The first failed merge-queue run should leave an issue `PR #<n> failed in the merge queue (run <id>)` by `nami-ci[bot]`, labelled `bug`. If the job fails instead, its log says which step: a missing secret points here, and a missing variable says `NAMI_CI_CLIENT_ID is not set`.

### Rotate or revoke the key

- **To rotate:** generate a new key in the `nami-ci` app's settings and replace the secret with it (`gh secret set NAMI_CI_PRIVATE_KEY --repo "$REPO" --env nami-ci < <the new key's file>`). Delete the downloaded file, then delete the old key in the app's settings. No agent's machine is touched.
- **If the key leaks:** delete it in the app's settings first, then set a new one as above. Tokens already issued expire within an hour. Close any issue by `nami-ci[bot]` that the queue did not file. The key's `issues: write` also lets it edit any issue or comment without changing its author, and agents trust that text by its author (ADR-0023, issue #76). So check the edit history of the open issues and comments by `nami-agent[bot]` and the code owners, and of the descriptions of open PRs by `nami-agent[bot]`, where `cargo xtask task` reads `Fixes #<n>` for queue failures; and check the pushes and PRs by `nami-ci[bot]`.

## 9. Check that it works

```sh
GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api installation/repositories --jq '[.repositories[].full_name]'
(eval "$(cargo run -q --locked -p agent-token -- env)"; gh auth status; git var GIT_AUTHOR_IDENT)
gh api "repos/$REPO/rulesets" --jq '.[] | {name, enforcement}'
```

In a new Claude Code session, check that the settings reached the shell. The username must be `x-access-token`; anything else means a human's credentials would be used:

```sh
git var GIT_AUTHOR_IDENT
printf 'protocol=https\nhost=github.com\n\n' | git credential fill | grep '^username'
```

Then try the flow end to end:

1. **Protected path.** As the bot, push a branch that touches a protected path (any path listed in `.github/CODEOWNERS`) and open a PR. It must show "Review required" from the code owner, and must not enter the queue until that review is given.
2. **Unowned path.** A PR touching only unowned paths, for example `crates/kernels/src/`, must enter the queue once `gate` and `lints (UI tests)` pass and the reviewer app has approved its head (step 11), with no review by you. A PR that the app has not approved shows "Review required", because "approve the last push" is on.
3. **Direct push.** A direct `git push origin main` by the bot must be rejected.
4. **Rule path** (only once the policy flip of step 10 has merged; before that, CODEOWNERS owns the rule paths and point 1 applies). A PR that changes only rule paths, for example a new UI case in `lints/ui/` with its `.stderr` (a new case in `xtask/fixtures/tidy/` alone cannot pass `gate`, which allows exactly the two fixtures of each source rule), must show no "Review required", must show `ratchet` as required, and must enter the queue only once `ratchet` passes. An additive PR, such as that new UI case, passes `ratchet` with no review, its summary saying `(additive)`. For a PR that edits existing rule code, for example a changed fixture, the summary says `(edit)`. While only a review or an approval is missing (a request for changes or an open thread by the reviewer app that `NAMI_REVIEWER_LOGIN` names, or an edit whose head commit neither the app nor you approved), `ratchet` is green on the PR and its summary says `review pending`; in the merge queue it fails until that is settled (ADR-20261222-1448). GitHub does not request your review for it, because the rule paths have no owner; the agent requests it (AGENTS.md, protected paths).

## 10. Turning on the ratchet (ADR-0022)

The ratchet PR (#57) adds the ratchet in shadow mode: both jobs run and show their verdict in the job summary, and CODEOWNERS still owns every guardrail path. The policy PR (#55) then frees the rule paths in `.github/CODEOWNERS`. GitHub applies the base branch's CODEOWNERS, so the rule paths lose their owner the moment that PR merges. So `ratchet` must be required before #55 merges, and it can only be required once its name exists, which #57's own pull-request runs give it. Steps 1 and 2 are done: on 2026-11-28 `ratchet` was made a required check, and #57 merged as 3706935. Do these steps in this order:

1. **Add `ratchet` as a required check, immediately before merging #57** (done). Do points 1 and 2 of this step back to back: from the moment it is required until #57 merges, every other PR is blocked, because no base has a `ratchet` job that reports. Settings → Rules → Rulesets → `main` → Require status checks to pass → Add checks → type `ratchet` → choose the GitHub Actions source → Save changes. The name is offered because #57's runs reported it. Only `ratchet` is required; `ratchet (head)` is the job that runs the PR's code, and `ratchet` judges its output. The bot cannot do this: it has no administration permission, and must not have one. No review and no resolved thread runs `ratchet` again: on a pull request it leaves them pending, and the merge queue reads them again and enforces them (ADR-20261222-1448).
2. **Merge #57** (done). On #57, `ratchet` passes with "The base branch has no ratchet yet; skipped." in its summary, because its base cannot judge yet. The PR touches the trusted core, so it waits for your review in any case.
3. **Rebase #55 onto `main`, let its `guardrails` run, then merge it.** #57 lands as one squashed commit, so rebase only #55's own commits: `git fetch origin && git rebase --onto origin/main <#57's head SHA> task/issue-50`, then push with `--force-with-lease`. Its run is the first that `main`'s ratchet judges. #55 changes CODEOWNERS and other core files, so it waits for your review as well. From its merge on, the rule paths have no owner, and the checks of step 9, point 4, hold.
4. **Rebase or close stale PRs.** A PR whose branch predates the ratchet has no `ratchet` job, so the required check never reports; it waits until it is rebased onto `main`.
5. **Set up the reviewer app** as step 11 says. It reviews in CI (#59), and the variable `NAMI_REVIEWER_LOGIN` that step 11 sets makes the ratchet count it. Until you do, an additive PR that only changes rule paths passes `ratchet` alone, but still waits for your approval of its last push (step 3), and an edit cannot merge unless you approve its head commit: `ratchet` says `review pending` on the PR, and gives no verdict in the merge queue. GitHub no longer requests that review, because the rule paths have no owner: the agent requests it with `gh pr edit --add-reviewer` when the summary says `(edit)` (AGENTS.md), and the PR waits for your approval of its head commit. Your approval of the head commit settles a "no verdict" only when each reason is unprovable though the evidence is complete: an edit without the app's approval, a build file, a cut that the PR's policy ADR lists (below), or a form the ratchet refuses (a file outside the dialect, a symbolic link, a name that is not valid UTF-8, a rule path whose name holds a `\` or a character outside printable ASCII, or two names with one key). It becomes a pass that lists the reason (ADR-0022, point 3). Missing or broken evidence (a tool that failed, a failed phase of `observe`, missing observations, a skipped check) is never settled, and the verdict line says "fix the PR or re-run". An honest PR's remedy is a change to the PR, or a re-run. Findings fail even with your approval, except the cuts that the PR's policy ADR lists: a PR the ratchet finds a loosening in is fixed, or lists it as a deliberate loosening (below). A manifest or build file in a rule path needs your approval, whatever the app says. The app must be able to submit `APPROVE`: an edit to existing rule code merges only on its approval of the head commit, or yours (ADR-0022, point 2).
6. **Check it** with step 9, point 4.

To print what the ruleset requires:

```sh
id=$(gh api "repos/$REPO/rulesets" --jq '.[] | select(.name == "main") | .id')
gh api "repos/$REPO/rulesets/$id" --jq '.rules[] | select(.type == "required_status_checks") | .parameters.required_status_checks[].context'
```

The list must contain `gate`, `lints (UI tests)` and `ratchet`.

**A deliberate loosening.** A PR that loosens a rule on purpose lists every cut in its policy ADR, in a block that opens with three backticks and `ratchet-cuts`. The ratchet fails it unless the list and its findings match exactly. Read the list in the ADR, and approve the head commit if every line is meant: the PR then merges through the queue like any other. Your approval of the exact head is what settles it; the reviewer app's is not enough, and a push dismisses yours (ADR-20261222-1448, point 2). The admin bypass is not needed.

**Turning it off.** Give the owner-less lines of `.github/CODEOWNERS` an owner first (removing them leaves the rule paths unowned, ADR-20261222-1353), in a PR of its own, and only then remove the required check. That PR must change the tests of `xtask/src/pull_request.rs` that expect the rule paths to have no owner: `real_codeowners_unowns_exactly_the_rule_paths`, `the_real_codeowners_is_the_ratchets_flip` and `real_codeowners_leaves_the_rest_without_an_owner`.

## 11. The reviewer app, `nami-reviewer`

**Set up on 2026-11-29, by the maintainer.** The bot cannot read the app's settings, the environment's secrets or the federation rule; run "Check it" below to verify them. The review has run end to end: on #101, `nami-reviewer[bot]` reviewed, resolved its fixed thread and approved the head (review runs 46234798357 and 46241603790).

`.github/workflows/review.yml` runs the AI review of ADR-0008 in CI, after `ci` passes on a pull request from this repository, and posts it as `nami-reviewer[bot]` (ADR-0023, one app per role):

- **A PR by `nami-agent[bot]` or a code owner** is reviewed by Claude Code, with the `tigerstyle-reviewer` and `numerics-verifier` definitions from `main`'s `.claude/agents/`, the lead's prompt from `main`'s `.claude/skills/review-pr/ci.md` and read-only tools. The app approves the head when nothing blocks and none of its earlier threads stays open. Otherwise it comments, with a thread per blocking finding. Its next run, on the next head, reads the replies by `nami-agent[bot]` and the code owners on its threads, never anyone else's, and resolves the ones that head fixes, or that a reply shows to be wrong. A thread that a code owner resolved is settled, except on a PR that the owner opened. One that anyone else resolved stays open, and the app opens it again: only it and the code owners resolve its threads (ADR-20261129-2029). A resolution starts no `ratchet` run, and none is needed: the merge queue reads the threads again (ADR-20261222-1448). It gives no verdict when files under `crates/` or `tools/` changed and `numerics-verifier` did not run. It reviews only PRs into `main`.
- **Every other PR** gets nothing: an outsider's PR never costs a model run.

The approval satisfies "approve the last push" (step 3), because the app never pushes. A push dismisses it, and the new head is reviewed again. The ratchet counts the same app's reviews for rule paths (ADR-0022, `NAMI_REVIEWER_LOGIN`).

### What the separate app protects, and what it does not

- **The app's key is out of the authoring machines' reach.** It is a secret of the environment `nami-reviewer`, which only `main` may use, and the one job that holds it runs no PR code. No agent can post, resolve or approve as the reviewer.
- **The model reads the PR, and can be misled by it.** A PR written to deceive the reviewer could be approved. The review runs only for PRs by the agents' app or a code owner, its tools only read, and `post` reads its answer as data: known reviewers, places in the PR's files, bounded text, mentions broken. Protected paths still need your approval, rule-path edits still need the ratchet's checks, and the sampled audits of ADR-0008 stand behind the rest.
- **Contents: write, for two reasons.** The installation needs it, because third-party tests report that GitHub counts an app's approval only when the app has write access to the repository's contents. The token of the model's review needs it too, because GitHub lets only a PR's author or an account with write access resolve a review thread. Neither pushes anything, but a leaked key can mint contents write and push to any branch that the rulesets leave open, open PR branches included. `main` stays behind the ruleset. A push by the app makes the app the last pusher, so its own approval of that head never counts.
- **Two sign-ins for the model job, chosen by hand** (ADR-20261205-0519). The default is Anthropic's workload identity federation, used whenever the repository variable `ANTHROPIC_FEDERATION_RULE_ID` is set. GitHub gives the job an OIDC token, which Anthropic exchanges for a token that lives at most ten minutes, as a Console service account. The job names the environment `nami-reviewer`, and the repository uses GitHub's immutable OIDC subject, so the token's subject is `repo:namicfd@360887709/nami@1470964610:environment:nami-reviewer`; the rule's condition also pins `environment`, `repository_id`, `ref`, `event_name` and `job_workflow_ref`. A PR's run has another subject (`…:pull_request`), since only `main` may deploy to `nami-reviewer`, a run on another branch cannot reach that subject, and another workflow has another `job_workflow_ref`, so none of them can use the rule. The other federation IDs are written in `review.yml`: they name things, and grant nothing. **The alternative** is your Claude subscription, used when that variable is unset or empty: the OAuth token of `claude setup-token`, as the secret `CLAUDE_CODE_OAUTH_TOKEN` of `nami-reviewer`. With neither, the job fails. A run never tries the other sign-in after one fails: you switch, by deleting or setting the variable (below).
- **One environment for both jobs** (your decision, 2026-12-05, ADR-20261205-0519). The model job names `nami-reviewer` too, so the app's key and the subscription's token are open to the same jobs: any job on `main`, in any workflow, that names `nami-reviewer`. What keeps other jobs from naming it is the code owner's review of `.github/`. The model job names only `CLAUDE_CODE_OAUTH_TOKEN`, and the post job only `NAMI_REVIEWER_PRIVATE_KEY`. On the subscription, Claude Code holds the token in its environment while the model reads the PR; the model has no tool that runs a command, and its file tools stay inside the review's two directories. The job fails, and uploads nothing, if the answer contains the token.
- **The subscription's limits.** Its 5-hour and weekly limits are shared with your own sessions: a run refused at one gives no verdict ("subscription usage limit reached, re-run later"), and the PR waits for a re-run or for your review. `--max-budget-usd` still stops a run on the subscription, but at Claude Code's own estimate of its cost at API prices: it bounds a run's size, and the subscription bills no run.

### Set it up, in one sitting before #98 merges

A job that names a missing environment makes GitHub create it with no branch rule (ADR-0023), so the environment comes before `review.yml` reaches `main`.

1. **The GitHub App.** Create it as in step 5, named `nami-reviewer`: webhooks off, only on this account. Repository permissions: Pull requests read and write, to review and approve; Contents read and write, without which GitHub does not count its approval and which resolving its threads needs (above); Metadata read. Install it on this repository only. Give it no bypass in any ruleset, and do not make it a code owner. Generate a private key.
2. **The environment `nami-reviewer`.** Settings → Environments → New environment. Under **Deployment branches and tags**, choose **Selected branches and tags** and add `main`; no required reviewers. Add the secret `NAMI_REVIEWER_PRIVATE_KEY`: the full contents of the app's private key. Delete the downloaded file.
3. **The repository variables.** `NAMI_REVIEWER_CLIENT_ID`, the app's client ID; and `NAMI_REVIEWER_LOGIN`, `nami-reviewer[bot]`, which also makes the ratchet count the app (step 10). Setting the login before #98 merges changes nothing until the app posts.
4. **The Anthropic federation rule.** In the Claude Console, as an admin: Settings → Workload identity → **Connect workload** → **GitHub Actions**, or the existing rule's page. Its issuer is GitHub's, `https://token.actions.githubusercontent.com`. The rule must match exactly what the model job's token carries:

   | Field | Value |
   |---|---|
   | Audience | `https://api.anthropic.com` |
   | Subject and claims | none: leave `subject_prefix` and `claims` empty. Every matcher that is set must hold, so an old exact subject left there would refuse the new one. |
   | Condition (CEL) | the expression below |
   | Service account | one in a single workspace that has a monthly spend limit |
   | Scope | `workspace:developer` |
   | Token lifetime | 600 seconds. Set it: the job refreshes its identity token every 2 minutes, so a longer lifetime gains nothing. |

   The condition, which is the whole match beside the audience:

   ```cel
   claims.sub == "repo:namicfd@360887709/nami@1470964610:environment:nami-reviewer" &&
   claims.environment == "nami-reviewer" &&
   claims.repository_id == "1470964610" &&
   claims.ref == "refs/heads/main" &&
   claims.event_name == "workflow_run" &&
   claims.job_workflow_ref == "namicfd/nami/.github/workflows/review.yml@refs/heads/main"
   ```

   The model job names the environment `nami-reviewer`, so GitHub's subject ends in `:environment:nami-reviewer`; until ADR-20261205-0519 it named none, and the subject ended in `:ref:refs/heads/main`. The repository uses GitHub's immutable subject (`gh api "repos/$REPO/actions/oidc/customization/sub"` prints `"use_immutable_subject":true`), so the owner and the repository appear with their IDs. `claims` is the token's decoded claim set, the one variable of the Console's CEL (Anthropic's workload identity reference, `condition`). GitHub writes `repository_id` as a string. Anthropic's GitHub page shows no CEL example, so the claim names above are GitHub's own: the model job's log prints each of them for every run on federation, and they must equal the values here.

   The rule's ID is the repository variable `ANTHROPIC_FEDERATION_RULE_ID`, which also selects federation. The service account's, the workspace's and the organization's go in the `env:` of `review.yml`'s step "Review with Claude Code", as `ANTHROPIC_SERVICE_ACCOUNT_ID`, `ANTHROPIC_WORKSPACE_ID` and `ANTHROPIC_ORGANIZATION_ID`. For a new rule, change them there, in a PR.
5. **The subscription's token, the alternative.** Run `claude setup-token` on your machine, signed in to your Claude subscription; it prints an OAuth token that is good for a year. Add it to `nami-reviewer` as the secret `CLAUDE_CODE_OAUTH_TOKEN`. It is used only while `ANTHROPIC_FEDERATION_RULE_ID` is unset.
6. **Approve #98.**

With `gh`, as the maintainer, for points 2, 3, 4 and 5 (`gh secret set` asks for the value):

```sh
gh api -X PUT "repos/$REPO/environments/nami-reviewer" \
  -F 'deployment_branch_policy[protected_branches]=false' \
  -F 'deployment_branch_policy[custom_branch_policies]=true'
gh api -X POST "repos/$REPO/environments/nami-reviewer/deployment-branch-policies" \
  -f name=main -f type=branch
gh secret set NAMI_REVIEWER_PRIVATE_KEY --repo "$REPO" --env nami-reviewer < nami-reviewer.private-key.pem
rm nami-reviewer.private-key.pem
gh variable set NAMI_REVIEWER_CLIENT_ID --repo "$REPO" --body "$(gh api apps/nami-reviewer --jq .client_id)"
gh variable set NAMI_REVIEWER_LOGIN --repo "$REPO" --body 'nami-reviewer[bot]'
gh variable set ANTHROPIC_FEDERATION_RULE_ID --repo "$REPO" --body '<the rule ID>'
gh secret set CLAUDE_CODE_OAUTH_TOKEN --repo "$REPO" --env nami-reviewer
```

### Switch the sign-in

- **To the subscription:** `gh variable delete ANTHROPIC_FEDERATION_RULE_ID --repo "$REPO"`, with the secret `CLAUDE_CODE_OAUTH_TOKEN` in `nami-reviewer` (point 5). The next review run uses it.
- **Back to federation:** `gh variable set ANTHROPIC_FEDERATION_RULE_ID --repo "$REPO" --body '<the rule ID>'`. The token may stay in the environment; the model job does not pass it on.

The model job's log says which sign-in a run used (`Sign-in: …`).

### Check it

As the maintainer, after the setup. These print names and settings, never a secret's value:

```sh
gh api apps/nami-reviewer --jq '{client_id, permissions}'
gh api "repos/$REPO/environments" --jq '[.environments[].name]'
gh api "repos/$REPO/environments/nami-reviewer" \
  --jq '{deployment_branch_policy, rules: [.protection_rules[].type]}'
gh api "repos/$REPO/environments/nami-reviewer/deployment-branch-policies" \
  --jq '[.branch_policies[] | {name, type}]'
gh secret list --repo "$REPO" --env nami-reviewer
gh variable list --repo "$REPO"
gh api "repos/$REPO/actions/oidc/customization/sub"
```

Expect, with keys in any order:

- the permissions `contents` and `pull_requests` `write` and `metadata` `read`, and nothing else;
- `nami-reviewer` in the list, with `custom_branch_policies` `true` and `protected_branches` `false`, the rules `["branch_policy"]` only, and the one branch policy `{"name":"main","type":"branch"}`. An environment without that rule is open to every branch (ADR-0023): fix it before anything else;
- the secret `NAMI_REVIEWER_PRIVATE_KEY` in `nami-reviewer`, and `CLAUDE_CODE_OAUTH_TOKEN` if you use the subscription;
- `NAMI_REVIEWER_CLIENT_ID` and `NAMI_REVIEWER_LOGIN` among the repository variables, and `ANTHROPIC_FEDERATION_RULE_ID` while federation is the sign-in;
- `"use_default":true`, `"use_immutable_subject":true` and the prefix `repo:namicfd@360887709/nami@1470964610`, with which the subject in the rule's condition starts. A changed subject template changes what the rule must match.

Then the first PR by `nami-agent[bot]` after #98 merges is the end-to-end test. Once `ci` passes, the `review` workflow's three jobs run, and `nami-reviewer[bot]` reviews it.

- **If the first app-approved PR that touches no owned path stays BLOCKED after the reviewer approves, the app's permissions are wrong.** A PR that touches an owned path, such as an ADR or a workflow, stays BLOCKED until the code owner approves it too, whatever the app does.
- If the review says that it could not reach the model, the log of `review (model)` says which sign-in it used. On the subscription, check the secret `CLAUDE_CODE_OAUTH_TOKEN`: an expired or revoked token fails the sign-in (point 5); a no verdict that says the usage limit was reached needs only a re-run after the limit resets. On federation, it shows the token's `sub`, `ref`, `event_name`, `repository_id`, `job_workflow_ref` and `environment`: the rule's condition must accept each of them.
- A missing variable or secret is named in the failed job's log, with a pointer here.

### Rotate or revoke

- **The app's key:** generate a new key in the app's settings, replace the secret, delete the file, then delete the old key there. If it leaks, delete it first; tokens already issued expire within an hour. Then check the reviews, approvals and pushes by `nami-reviewer[bot]`.
- **The subscription's token:** run `claude setup-token` again and replace the secret. If it leaks, delete the secret and revoke the token in your Claude account.
- **The federation:** there is no key to rotate. To cut it off, disable the federation rule or the service account in the Console. The model job fails, and uploads nothing, if an answer contains any identity token written during the run, or GitHub's request token.

## 12. The self-hosted runner, `nami-home`

**Set up on 2026-12-02, by the maintainer, by hand.** The commands below were written afterwards for a rebuild, and have not been run as written: run "Check it" to verify the setup. What the runner is, which jobs use it and what a job there cannot reach are in [self-hosted-runners.md](self-hosted-runners.md); the policy is ADR-20261202-2031 (the nightly shards), ADR-20261204-1236 (`main`'s pushes on GitHub's runners), ADR-20261204-0829 (merge groups on GitHub's runners) and ADR-20261203-0937 (the required checks, added on 2026-12-03). The host, its image, its pool and its gatekeeper are set up from the maintainer's local runbook, not from this file. This step covers the GitHub side.

### Set it up

1. **The GitHub App `nami-runners`.** Create it as in step 5: webhooks off, only on this account. **Organisation** permission: Self-hosted runners, read and write. **No repository permission**, beyond `metadata: read`, which GitHub adds to every app. Install it on the organisation, with **Only select repositories** and only `nami`; its organisation permission still reaches all of the organisation's runners and runner groups. Give it no bypass in any ruleset. Generate a private key and give it to the pool on the maintainer's machine, outside every runner's virtual machine, readable only by the pool's own system user; it never goes into a GitHub secret, a runner or an agent's sandbox.
2. **The runner group.** Settings of the organisation → Actions → Runner groups → **Default**: allow public repositories, and under repository access choose **Selected repositories** with only `nami`.
3. **The host side, before any switch.** From the maintainer's local runbook: for the required checks, install the host side's configuration, rebuild the image with the gatekeeper's policy that admits `ci.yml` and `guardrails.yml` as [self-hosted-runners.md](self-hosted-runners.md) says, and restart the pool with its 8 slots (ADR-20261203-0937 sized it at 6; ADR-20261207-0230 records the 8).
4. **Fork approval** stays as step 1 sets it, `all_external_contributors`: a fork's workflows wait for your approval before they run, and the gatekeeper refuses a fork's `pull_request` job that asks for the runner; its merge group runs on GitHub's runners (ADR-20261204-0829), and its code reaches the runner only after the merge, except while `NAMI_BAZEL_RUNNER` is set: then its merge group's `gate (bazel)` runs at home, once the pull request is in the queue, which takes an approval of its last push, in practice the code owner's: "only a code-owner-approved fork PR can be queued", as the code owner put it when deciding this; that GitHub's enqueue itself refuses a head without that approval is still to be confirmed on GitHub (ADR-20261203-0937, point 4; ADR-20261205-0356, point 5).
5. **The switches, last.** Three repository variables, each set to `["self-hosted","nami-home"]` once a runner of the pool is online. Deleting the first two sends their jobs back to GitHub's runners; deleting the third skips its job and sends pull requests and merge groups back to the cargo path:
   - `NAMI_NIGHTLY_RUNNER`, for the nightly mutants shards (ADR-20261202-2031);
   - `NAMI_CHECKS_RUNNER`, for the jobs behind the required checks of pull requests from `namicfd/nami` (ADR-20261203-0937, point 10); merge groups and pushes to `main` always run these jobs on GitHub's runners (ADR-20261204-1236, ADR-20261204-0829). Set it only after point 3 is done. Set while the pool still runs an image whose gatekeeper admits only `post-merge.yml`, it sends the required checks of every same-repository pull request home, the gatekeeper refuses them all, and those checks fail (a fork's pull request is not affected). Merging the workflows before this point is harmless: with the variable unset, no check asks for the runner.
   - `NAMI_BAZEL_RUNNER`, which switches the gate of pull requests from `namicfd/nami` and of merge groups from the cargo path to the job `gate (bazel)` at home (ADR-20261204-1907, ADR-20261205-0356). While it is set, the merge queue depends on the home pool, and a push to `main` runs no gate job but `lints (UI tests)`; deleting it is the fallback. Set it only after `NAMI_CHECKS_RUNNER`, once the host's Bazel cache builder runs ([self-hosted-runners.md](self-hosted-runners.md), "The Bazel cache"); without a cache the job still passes or fails correctly, only more slowly.

With `gh`, as the maintainer, for point 2 (`<id>` is the Default group's ID, which the first command prints):

```sh
ORG=namicfd
gh api "orgs/$ORG/actions/runner-groups" --jq '.runner_groups[] | {id, name}'
gh api -X PATCH "orgs/$ORG/actions/runner-groups/<id>" \
  -F allows_public_repositories=true -f visibility=selected
gh api -X PUT "orgs/$ORG/actions/runner-groups/<id>/repositories" \
  -F "selected_repository_ids[]=$(gh api "repos/$REPO" --jq .id)"
```

For point 5, last, once point 3 is done and a runner of the restarted pool is online:

```sh
gh variable set NAMI_NIGHTLY_RUNNER --repo "$REPO" --body '["self-hosted","nami-home"]'
gh variable set NAMI_CHECKS_RUNNER --repo "$REPO" --body '["self-hosted","nami-home"]'
```

Then, once the host's Bazel cache builder runs:

```sh
gh variable set NAMI_BAZEL_RUNNER --repo "$REPO" --body '["self-hosted","nami-home"]'
```

### Check it

```sh
gh api "orgs/$ORG/installations" \
  --jq '.installations[] | select(.app_slug == "nami-runners") | {permissions, repository_selection}'
gh api "orgs/$ORG/actions/runner-groups" \
  --jq '.runner_groups[] | select(.default) | {name, visibility, allows_public_repositories}'
gh api "orgs/$ORG/actions/runner-groups/<id>/repositories" --jq '[.repositories[].full_name]'
gh api "orgs/$ORG/actions/runners" --jq '[.runners[] | {name, status, labels: [.labels[].name]}]'
gh variable list --repo "$REPO"
gh api "repos/$REPO/actions/permissions/fork-pr-contributor-approval" --jq .approval_policy
```

Expect:

- the installation's permission `organization_self_hosted_runners` `write`, with `metadata` `read`, which GitHub adds to every app, and nothing else, and `repository_selection` `selected`;
- the group `Default` with `visibility` `selected` and `allows_public_repositories` `true`, and only `namicfd/nami` in its repositories;
- while the pool runs, a runner named `nami-home-…` with the labels `self-hosted`, `linux`, `x64` and `nami-home`, in any case (GitHub matches labels without regard to case);
- `NAMI_NIGHTLY_RUNNER` among the variables while the shards should run at home, `NAMI_CHECKS_RUNNER` while the checks should, and `NAMI_BAZEL_RUNNER` while pull requests' gate should take the Bazel path (ADR-20261204-1907);
- the fork approval policy `all_external_contributors`.

Then the next nightly run of `post-merge.yml`, or a dispatch of it, is the end-to-end test of the shards: the log of each `mutants (full)` job starts with `Runner name: nami-home-…`, and "Set up runner" shows the gatekeeper's verdict. For the checks, the first pull request by `nami-agent[bot]` after `NAMI_CHECKS_RUNNER` is set is the live test: the logs of `gate (checks)`, `gate (tests)`, `gate (release-checked tests)`, `lints (UI tests)`, `ratchet (head)` and `ratchet` start with `Runner name: nami-home-…`, those of `gate` and `ratchet (pull request head)` do not, and the required checks pass. Its merge group and the push to `main` after it run on GitHub's runners (ADR-20261204-0829), so they test neither the gatekeeper's `merge_group` rule nor its `push` rule.

### Rotate or revoke

- **The app's key:** generate a new key in the app's settings, give it to the pool, then delete the old key there. If it leaks, delete it first, and delete `NAMI_CHECKS_RUNNER`, `NAMI_NIGHTLY_RUNNER` and `NAMI_BAZEL_RUNNER`: its holder can register runners with the same labels and so take the jobs that ask for them. While `NAMI_CHECKS_RUNNER` or `NAMI_BAZEL_RUNNER` is set, such a runner could report the required checks of a pull request from `namicfd/nami` as passed; it cannot read the repository's secrets. Its holder can also change the runner groups, for example add another repository to the Default group. Then check the organisation's runners, removing any that the pool did not start, and the Default group's settings and repositories, as in "Check it", and look at what merged while the key was out.
- **The runner itself:** delete `NAMI_CHECKS_RUNNER`, `NAMI_NIGHTLY_RUNNER` and `NAMI_BAZEL_RUNNER`. No job asks for the runner any more: without `NAMI_BAZEL_RUNNER`, pull requests take the cargo path on GitHub's runners again. Nothing else changes.

## 13. The test-integrity check

`test integrity`, a job of `.github/workflows/ci.yml`, runs `cargo xtask test-integrity` on every pull request and merge group: it fails a pull request that removes a test or an assertion, adds or re-gates a skip (a new test may carry a bare `ignore` or `should_panic`, ADR-20261205-1811), weakens a `should_panic`, or changes a test's float literal or a tolerance, unless a code owner added the label `changes-tests` (ADR-0033, point 7; ADR-20261202-1021; ADR-20261202-2046). In the repository's own tools, `xtask/`, `task-model/` and `lints/`, such a change is only a note in the job's log and needs no label (ADR-20261222-1326). Some findings, such as a new mention of Miri outside the one allowed skip, fail even with the label. It runs the base's `xtask`, so a pull request cannot weaken the check and a test at once.

### Set it up, once the pull request that adds the job has merged

1. **The label.** The check reads `changes-tests`, and only the latest addition counts: it lifts the check only if a code owner made it.

   ```sh
   gh label create changes-tests --repo "$REPO" --force --color c5def5 --description "Changes tests: only a code owner adds it (ADR-0033, point 7)"
   ```

2. **The required check.** Settings → Rules → Rulesets → `main` → Require status checks to pass → Add checks → type `test integrity` → choose the GitHub Actions source → Save changes. The name is offered because the job's own pull request reported it. A pull request whose branch predates the job never reports it, and waits until it is rebased onto `main`.

### Using the label

A pull request that changes tests outside the repository's own tools on purpose fails `test integrity`, and its log lists each finding. If you agree with the change, add `changes-tests` to the pull request yourself, then re-run the job: it reads the labels when it runs. A label that an agent or anyone outside `.github/CODEOWNERS` added, or that you removed, lifts nothing.

### Check it

`gh label list --repo "$REPO"` lists `changes-tests`, and the ruleset printed as in step 3 lists `test integrity` among the required checks.

## 14. The bare-metal build

`bare metal`, a job of `.github/workflows/ci.yml`, builds `base` and `kernels` for `x86_64-unknown-none`, a target with no `std`, on every pull request, merge group and push to `main` that takes the gate's cargo path: a dependency or a `cfg` that pulls in `std` fails it, whatever the crates' `no_std` attribute says (ADR-0003). `just bare-metal` runs the same build locally. While `NAMI_BAZEL_RUNNER` is set, the job is skipped where `gate (checks)` is, and `gate (bazel)` builds the two crates for the target instead (`//bazel:bare_metal`, in `bazel/check-full.sh`'s `check` part); a skipped required check counts as passed. On a push to `main` neither runs then, so no blocking job builds for the target there: only the host's cache builder, which runs `bazel/check-full.sh` on `main`'s commits, and `post-merge.yml`'s `gate (macOS arm64)`, which runs it late, blocks nothing and checks only the newest `main` (ADR-20261205-1214, point 1; ADR-20261205-0356, point 6; ADR-20261204-1032; ADR-20261217-0827).

### Set it up, once the pull request that adds the job has merged

Settings → Rules → Rulesets → `main` → Require status checks to pass → Add checks → type `bare metal` → choose the GitHub Actions source → Save changes.

### Check it

The ruleset printed as in step 3 lists `bare metal` among the required checks.

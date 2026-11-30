# ADR-20261129-2019: The CI review runs on the maintainer's Claude subscription

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2, "the run went over its budget": the run is bounded
  by turns and time, and a usage limit is its own no verdict; Decision 2's "the CI review on
  API money": it runs on the subscription, as the local review does; Decision 5's rule "No
  stored key reaches a PR's code or an authoring machine": the subscription's token is the
  accepted exception, a stored key in the one process that reads the PR's text, guarded as
  this ADR's Decision 2 says; Decision 5, the model job's sign-in through workload identity
  federation;
  Decision 6's "a review budget of about 200 USD a month": the review has no dollar budget,
  and spends the subscription's limits instead; the Enforcement line on the federation rule;
  the Consequence "capped at about 2 USD"; the rejected alternative "A stored Anthropic API
  key in CI"), ADR-0023 (the `nami-reviewer` row's "The model job holds no Anthropic key";
  the Consequence that the review job "holds no stored key at all"; rule 1, "an environment
  named after the app", for a secret that is no app's key; rule 3, that the step that names
  the secret only writes it to a file, for the model job's step, Decision 2)
- Summary: The CI review's model job signs in with the maintainer's Claude subscription,
  through a year-long OAuth token from `claude setup-token`, stored as a secret of the
  main-only environment `nami-review-model`. This reverses the choice of no stored Anthropic
  key. A run is bounded by turns and time, and a run that the plan's usage limit refuses is
  "No verdict: subscription usage limit reached, re-run later", never an approval.

## Context

Since PR #98, `review.yml`'s model job has signed in to the Anthropic API through workload
identity federation: GitHub's OIDC token for `review.yml` on `main` was exchanged for a token
that lived ten minutes, and no Anthropic key was stored anywhere (ADR-20261129-0635, Decision
5). ADR-20261129-0635 rejected a stored API key for that reason: "there is no secret to leak
or rotate".

The API is paid per run. About 40 USD of the budget was used by 2026-11-29, and the budget is
running out. The maintainer decided on 2026-11-29 that the reviewer must keep working, on the
maintainer's own Claude subscription instead.

What is known about that sign-in (research of 2026-11-29, Evidence):

- `claude setup-token` makes an OAuth token that lives a year, and is documented for CI.
  `claude -p` reads it from `CLAUDE_CODE_OAUTH_TOKEN`; `--bare` ignores it.
- Anthropic's Claude Code documentation allows this for one person's own subscription.
- The token shares the subscription's 5-hour and weekly limits with the maintainer's own
  sessions and their agents.
- A subscription bills no spend per run, so there is none for `--max-budget-usd` to cap; it
  would only count Claude Code's estimate at API prices. Runs past the plan's limit are
  billed only if the account has extra usage (usage credits) turned on.
- The token is account-wide: no spend cap, no scope narrower than the account, and a revoked
  token may keep working for a while.

## Decision

1. **The model job signs in with the maintainer's subscription.** Its one step "Review with
   Claude Code" takes `CLAUDE_CODE_OAUTH_TOKEN` from the secret of the same name in the
   environment `nami-review-model`, which only `main` may use (ADR-0023, rule 1). Never a
   repository secret, which a `pull_request` run of any branch can read. The federation
   fetch and refresh are removed; reverting the PR that made this change is the rollback, and
   runbook step 11, "Restore federation", says what the Console rule must match.
2. **The token is guarded as a stored key.**
   - Only that one step names it. **This amends ADR-0023, rule 3,** for that step: the rule
     has the step only write a key to a file, which the next step deletes before any other
     program runs. Here the program that needs the token is Claude Code itself, so the token
     stays in its process's environment for the whole run, while the model reads the PR. The
     environment is named for its job, not for an app (rule 1), because the token is no
     app's key. The job has no `id-token: write`.
   - The step masks it in the log (`::add-mask::`), on top of GitHub's own masking.
   - The job uploads nothing, and fails, when the model's answer contains it.
   - **No thread can run a command, by three independent layers.** The model's tools stay
     Read, Grep, Glob and Agent. `--restricted` removes the tools that run commands or code;
     `--tools Read,Grep,Glob,Agent` names the only tools; `--disallowedTools` denies Bash,
     PowerShell, Monitor, Workflow, WebFetch, WebSearch, Write, Edit, NotebookEdit, Skill and
     ToolSearch. Each alone keeps every command tool from the main thread and from every
     subagent: the built-in `general-purpose` and a stand-in agent that names Bash,
     PowerShell and Monitor among its own tools, which with no layer both run Bash, carry
     that proof (Evidence). The two reviewers are kept out by their own tool list, Read, Grep
     and Glob, too. The probe shows each layer alone on every run (below).
   - **The model cannot read the token, by two independent layers.** Read and Grep refuse
     process files such as `/proc/self/environ`, `/proc/self/mem` and `/proc/self/maps` even
     with every permission granted, and `--restricted` keeps Read, Grep and Glob inside the
     two directories (Evidence). The probe shows each alone on every run (below), in the
     main thread and in each subagent. The runner's own tokens are unset for the Claude process.
   - **The channels the probe watches do not load from the PR's tree, by two independent
     layers.** A PR's
     `.claude/settings.json` or `settings.local.json` could otherwise set `env` (such as
     `ANTHROPIC_BASE_URL`, which sends every request, with the token, to another host), hooks
     or an `apiKeyHelper` that run commands with the token in their environment, or MCP
     servers; its `.mcp.json`, CLAUDE.md and agents (whose frontmatter may hold hooks) could
     load too. The run has both `--restricted` and `--setting-sources user`, and each alone
     keeps all of them out (Evidence). `disableAllHooks`, `--strict-mcp-config`,
     `--disable-slash-commands`, `CLAUDE_CODE_DISABLE_CLAUDE_MDS`, an empty
     `CLAUDE_CONFIG_DIR` and a working directory outside the tree come on top. The working
     directory is no layer of its own: without either flag, Claude Code loads the agents of
     an `--add-dir` tree. Skills are kept out by the tool list, which has no Skill tool, and
     `--disable-slash-commands`; the probe cannot watch them, since without the Skill tool
     no skill shows in a request.
   - **The job proves it on every run.** Before the token is in the job, `cargo xtask review
     probe` plants a hostile tree with all of the above, and runs the installed Claude Code
     with a fake token against local listeners. With no flags, every channel it watches must
     take effect (both settings files' hooks, the `apiKeyHelper`, the MCP server, the `env`
     redirect, the CLAUDE.md and the agent), so that none passes unseen. With the review's
     flags less `--restricted`, or less `--setting-sources user`, and with the review's
     isolation flags and layout, nothing may, and a `POST /v1/messages` must reach the control
     URL. Any connection to the planted URL counts. Two more runs have the control URL play a
     model. In `file-tools`, with the review's flags, it asks Read, Grep and Glob for
     `/proc/self/environ`, `/proc/thread-self/environ`, the parent's `/proc/<pid>/environ`,
     `/proc/self/task`, `/etc` and a token file outside both directories, and every call
     must be refused. In `file-tools-without-restricted`, with the review's flags less
     `--restricted` and every permission granted, it asks only for process files, and every
     call must still be refused, while a read of the outside token file must succeed: so the
     process-file refusal is shown alone. Both end with each tool finding the token, or its
     file, inside the tree, so that a leak is shown to be seen and a refusal is not a broken
     call. In both, the main thread then starts `general-purpose` and each reviewer, and each
     subagent's own Read, Grep and Glob make the same kind of calls in its thread, with a
     control per tool, and must report back. Five command runs have the scripted model call
     Bash, then an Agent call to each
     subagent (`general-purpose`, each reviewer from `--agents`, and the stand-in) whose
     thread calls Bash, PowerShell and Monitor. In `commands` (the review's flags) and in
     each run that keeps only one of the three command layers, with every permission
     granted when `--restricted` is gone, every command call must be refused as a tool that
     is not there, and every subagent must report back, which shows its thread ran. In
     `commands-control`, with none of the three, Bash must run, in the main thread and in
     `general-purpose`, so that a command is shown to be seen. The flags are one variable,
     `REVIEW_ISOLATION`, that the probe and the review run share; the probe fails unless it
     holds each layer exactly once and no other form of its flag (`--setting-sources=…`,
     `--disallowed-tools`), and likewise `--settings {"disableAllHooks":true}`,
     `--strict-mcp-config` and `--disable-slash-commands`, which stand behind the layers but
     are not shown alone. The runs that mirror the review (`review`, `file-tools`, `commands`)
     also get the model job's Claude Code settings (`CLAUDE_CODE_DISABLE_CLAUDE_MDS` and the
     rest), which `review.yml` sets for the whole job so that the probe reads the same values;
     only the cap of two subagents is left out, so that the probe can start every subagent.
     The runs that show a layer alone get none of them, so that nothing else stands in for
     the layer. A failed probe is no verdict. Channels the probe does not plant
     (`.claude/rules/`, plugins, output styles) rest on the two flags as documented, not on
     the probe.
   - The job refuses a head that tracks a symlink, which could point the file tools at
     `/proc/self/environ`. The repository tracks none.
   - Only PRs by `nami-agent[bot]` or a code owner are reviewed (`review select`).
   - The maintainer makes a new token within a year, and revokes the old one (runbook,
     step 11).
   - The maintainer keeps extra usage off, so that a review past the plan's limit stops
     rather than bills; with it on, those runs bill usage credits.
3. **A run is bounded by turns and time, not dollars.** `--max-turns 80` for the lead, about
   twice the most turns seen (39), and `timeout-minutes: 30` on the step, about twice the
   longest job. A run over either is no verdict.
4. **At the usage limit, the review fails closed and says so.** When Claude Code reports
   `api_error` `usage_limit_reached` on the result, `cargo xtask review post` posts
   **No verdict** whose reason starts "subscription usage limit reached, re-run later", and
   approves nothing. No other reason starts with those words, so it reads as "wait", not as
   a fault. The PR falls back to a re-run after the limit resets, or to the code owner. Agents
   do not re-run it before the limit resets (AGENTS.md, "Done means").
5. **The model stays Claude Haiku 5.5 at xhigh** (ADR-20261129-0635, Decision 6). The switch
   does not force a change, and Haiku uses the least of the shared limits.

## Enforcement

- `review.yml`: the environment on the model job, the secret in one step's `env:`, the mask,
  the leak check, the refusal of symlinks, `--max-turns` and the step's timeout.
- `cargo xtask review probe` (`xtask/src/review/probe.rs`), a step of the model job before
  the token step: the tree's settings, hooks, MCP servers, CLAUDE.md and agents do not load,
  on the release installed for that run, with either layer taken out of the review's flags;
  and Read and Grep refuse process files with or without `--restricted`, and Read, Grep and
  Glob every path outside the two directories with it (`xtask/src/review/probe/file_tools.rs`);
  and no thread, main or subagent, has a command tool, with the review's flags and with each
  of `--restricted`, `--tools` and `--disallowedTools` alone, while with none of them Bash
  runs in the main thread, `general-purpose` and the stand-in. The command runs pass the
  reviewers' definitions from main's `.claude/agents/`, as the review does. Its tests pin
  the verdicts, that each control must show what it watches, that `REVIEW_ISOLATION` must
  hold each layer exactly once, that each `commands-only-*` case leaves exactly its one
  layer, and that a scripted run fails on any call not refused and on any control that finds
  nothing (`a_file_tools_run_is_judged_call_by_call`, `a_command_run_is_judged_in_every_thread`,
  `each_command_case_leaves_the_layers_it_names`).
- **No mechanism** checks flags that `review.yml` passes after `REVIEW_ISOLATION` other than
  `--agents`, which the probe passes too (`--permission-prompts`, `--add-dir`, `--model`,
  `--effort`, `--max-turns`,
  `--output-format`, `--json-schema`): none of them chooses what settings load, and a new
  one is reviewed as a change to `review.yml`. Nor does any check plant `.claude/rules/`,
  plugins or output styles (#153).
- `cargo xtask review post`: `xtask/src/review/findings.rs` tells the usage limit from
  Claude Code's `api_error`. Its tests `a_usage_limit_is_its_own_no_verdict` and
  `post_resolves_then_reviews_the_head` pin the wording and that nothing is approved.
- **No mechanism** checks that the environment is limited to `main`, that no repository
  secret of the same name exists, or that the token is renewed within a year. They live on
  GitHub and in the maintainer's Claude account; runbook step 11's "Check it" verifies the
  first two by hand.

## Consequences

- The reviews cost no API money. They spend the maintainer's 5-hour and weekly limits
  instead, which the maintainer's own sessions and agents share: a busy day of agents can
  leave PRs with "usage limit reached", and a burst of reviews can slow the maintainer's
  sessions.
- `--max-turns` counts the lead's turns only. The two reviewer subagents, at most, are
  bounded by the step's 30-minute timeout alone.
- The review body's cost line is Claude Code's estimate at API prices, marked as not billed
  on the subscription. The model job's log prints Claude Code's refusal text at the limit,
  which says when the limit resets.
- **The risks this accepts:**
  - **A year-long, account-wide secret.** A leaked token gives the maintainer's whole Claude
    account to whoever holds it, with no spend cap, until it is revoked, and a revoked token
    may keep working for a while. Federation had no such secret.
  - **The model that holds the token reads PR text from a public repository.** Only trusted
    authors' PRs are reviewed, but a PR's diff can quote anything. No thread can run a
    command (three layers), the model's file tools cannot read its environment (two layers),
    it has no network tool, a head with a symlink is refused, and an answer that contains the
    token is never uploaded. An answer that encodes the token would pass the leak check. What
    stops that is that the model cannot read the token at all. The probe checks each of
    those layers alone, and that the tree's own settings, hooks and agents cannot load, on
    every run (Decision 2). A release that changed any of them would fail the probe, and the
    review would give no verdict.
  - **Shared limits.** At the limit a PR gets no verdict and waits.
- Claude Code's behaviour at the limit is not documented. The detection rests on the pinned
  release's result shape (Evidence). If a later release changes it, a limit reads as
  "could not reach the model" or "stopped early": still no verdict, never an approval.

## Alternatives considered

- **Keep the API and federation.** The budget is running out; the reviewer would stop.
- **A stored Anthropic API key.** It is still paid per run, so it does not solve the budget,
  and it is a stored key too.
- **A repository secret.** Rejected by ADR-0023: every branch's `pull_request` runs can read
  it.
- **Only the local `/review-pr`, no CI review.** The reviewer app's approval would stop, and
  every PR would wait for the maintainer (ADR-20261129-0635, Context).

## Evidence

- The maintainer's decision of 2026-11-29, relayed by the supervising session: the API budget
  is running out, about 40 USD used, and the reviewer must keep working.
- Claude Code's documentation: `claude setup-token` for CI, `CLAUDE_CODE_OAUTH_TOKEN`, and its
  use with one's own subscription.
- The pinned Claude Code 2.1.332: its result message carries `api_error`, whose value
  `usage_limit_reached` it documents as "the request was refused by the account's own usage
  limit, a plan limit (session, weekly or per-model) or a spend cap on usage credits"; the
  subtype `error_max_turns` for `--max-turns`.
- The 13 review runs of 2026-11-29 before the switch, 46296379225 to 46304263747: 13 to 39
  lead turns, and about 13 minutes for the model job.
- **What Claude Code 2.1.332 loads from a PR's tree** (probe of 2026-11-29, by hand and then
  with `cargo xtask review probe`, then checked again by a separate review session). The tree
  held project and local settings with hooks, an `apiKeyHelper` and an `env` with a planted
  `ANTHROPIC_BASE_URL`; an `.mcp.json` server; a CLAUDE.md; an agent; at first also a skill.
  Claude Code ran with a fake OAuth token and a local control base URL.
  - Working directory in the tree, no flags: the project and local `SessionStart`,
    `UserPromptSubmit` and `SessionEnd` hooks ran, and so did the local `apiKeyHelper` and
    the MCP server. Every request went to the planted URL, carrying the CLAUDE.md and the
    agent, and the skill too when no `--tools` list was given.
  - A second `--setting-sources user,project,local` after `--setting-sources user` wins, and
    loads the project's and local hooks again: hence the probe's "exactly once".
  - Working directory outside the tree, the tree only an `--add-dir`, no flags: no hook,
    helper or server ran, and every request went to the control URL, but the tree's agent
    reached them.
  - `--restricted` alone, or `--setting-sources user` alone, with the working directory in
    the tree or outside it: nothing ran, and no request went to the planted URL or carried a
    planted text. The same with the review's whole set.
  - Agents given with `--agents`, as the review gives its two reviewers, still load under
    both flags.
  - `claude --help` of 2.1.332: `--restricted` "ignores user, project and local settings
    files (managed settings and --settings still apply; add --strict-mcp-config to skip MCP
    servers too)"; `--setting-sources` takes "user, project, local".
- **What Claude Code 2.1.332's file tools read** (2026-11-30, a scripted fake Messages API on
  127.0.0.1, by hand and then as the probe's `file-tools` case).
  - With `--dangerously-skip-permissions` and no `--restricted`: Read and Grep refused every
    `environ` path under `/proc` ("this path names a device or process file that this tool
    does not read"), but read `/etc/hostname`, and Glob listed `/proc/self/task/*/environ`.
  - With the review's flags: the same refusals, and Read, Grep and Glob refused every path
    outside the context and tree directories ("… is outside <context>, <tree>").
  - In both, a read of a file inside the tree that held the fake token returned it, and the
    token reached the next request.
- **Which threads Claude Code 2.1.332 lets run a command** (2026-11-30, the same fake API,
  scripting Agent calls to `general-purpose`, a reviewer limited to Read, Grep and Glob, and
  a stand-in whose own tools name Bash, PowerShell and Monitor, each of which called them).
  - With no command layer and every permission granted: Bash ran in the main thread, in
    `general-purpose` and in the stand-in. The token was in none of the requests: Claude
    Code keeps it out of the shell's environment, so the probe watches for a command that
    ran, not for the token.
  - With `--restricted` alone, `--tools Read,Grep,Glob,Agent` alone, or `--disallowedTools`
    alone (the last two with every permission granted), and with all three: every command
    call, in every thread, came back "No such tool available: Bash. Bash is disabled for
    this session, in subagents as well as here", and every subagent reported back.
- The ADR is dated 2026-11-29, the day of the decision; the probe evidence above is of
  2026-11-30, while the PR was under review.

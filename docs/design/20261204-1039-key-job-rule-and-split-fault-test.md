# ADR-20261204-1039: Four ADRs name the key-job rule and the split fault-injection tests

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0023 (Enforcement: the tidy rule `workflow-key-job`, the CODEOWNERS item, and
  the first item under "No mechanism"), ADR-0017 (Enforcement, the last item: the workflow
  rule of #63), ADR-0022 (point 3, "The fault-injection test", and the Enforcement item for
  point 3's invariant: the test's name), ADR-20261202-0814 (Context: the test's name)
- Summary: Tidy's `workflow-key-job` checks the shape of every workflow job that names a
  secret other than `GITHUB_TOKEN`, so ADR-0023 and ADR-0017 list it as a mechanism and keep
  under "No mechanism" only what it does not see. The fault-injection test of ADR-0022 is
  four tests whose names start with `no_failed_step_drops_another_step_s_finding`.

## Context

Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR. Two merged pull
requests changed the code and left the text of four ADRs behind, as ADR-20261201-1512 and
ADR-20261202-1217 found for others:

- **#356** (fixes #63) added the tidy rule `workflow-key-job`, which reads the shape of a job
  that holds an app's key. ADR-0023 still says under "No mechanism" that nothing checks it
  and that "#63 proposes it", and its CODEOWNERS item calls the code owner's review "the only
  check" of rules 2 to 5. ADR-0017 still says "Review does, until the workflow rule proposed in
  #63 exists" (#355).
- **#394** split `no_failed_step_drops_another_step_s_finding` (`xtask/tests/ratchet.rs`) into
  four tests, so that none comes near nextest's time limit on a slow runner. ADR-0022 and
  ADR-20261202-0814 still name the one function (#395).

Issue #355 asks for the first correction and #395 for the second. Both are factual corrections
of policy ADRs in `docs/design/`, and each would wait for the code owner on its own, so under
ADR-20261204-1631 they share one pull request and this one ADR makes both.

## Decision

This ADR decides nothing new. Each point says which text is now wrong and what holds instead.

1. **ADR-0023, Enforcement: a new item before CODEOWNERS.** Read the list as also holding:
   "**Tidy, `workflow-key-job`** (source rule, so the edit hook, `just check` and CI) reads
   every `.yml` and `.yaml` file directly in `.github/workflows/`. A job that names a secret
   other than `GITHUB_TOKEN` is reported when it names no `environment:` (rule 1); when no line
   of it sets `NAMI_AGENT_PERMISSIONS` (rule 2); when it names a secret other than in a step's
   `env:` or in a second step (rule 3); when it names a second secret beside the first, or the
   agents' key (`NAMI_AGENT*`) ("One GitHub App per role"); when the workflow has a trigger
   other than `workflow_run`, `schedule` and a `push` to `main` only and the job's `if:` does
   not limit it to a `workflow_run` or `schedule` event, when it reads a PR's head
   (`github.head_ref`, `github.event.pull_request.head`, a `pull/<number>` ref,
   `gh pr checkout`, the whole `github` or `github.event` context, or a field of
   `github.event.workflow_run` outside a short list), or when an `actions/checkout` step has a
   `ref:` or `repository:` (rule 4); and when a step uses the setup action or an action whose
   name contains `cache`, or has a `cache:` key other than `cache: false` (rule 5). A job that
   names the CI app's key must mint its token with `xtask/agent-token.sh`, in a step that
   sets `NAMI_AGENT_APP: ci`, runs exactly one `cargo xtask` command that the rule allows with
   the step's `NAMI_AGENT_PERMISSIONS` (today `queue failed` with issues and contents write),
   and runs no other program than the mint, `rm`, `export`, `trap` and `echo`, with no `gh`,
   `curl` or `wget`, no redirect, a `trap` only to delete a file, and an `export` only of the
   minted token. A shape the rule cannot read, such as `secrets: inherit` or
   `toJSON(secrets)`, is reported too. The rule's detail (`cargo xtask rules`) states exactly
   what it reads."
2. **ADR-0023, Enforcement, the CODEOWNERS item.** Read "This is the only check that a job
   narrows its tokens to what it needs (rule 2), keeps the secret in one step (rule 3), runs no
   PR code (rule 4) and restores no cache (rule 5): a human reads the job" as "With
   `workflow-key-job` (point 1 of ADR-20261204-1039), this is the check that a job narrows its
   tokens to what it needs (rule 2), keeps the secret in one step (rule 3), runs no PR code
   (rule 4) and restores no cache (rule 5): a human reads the job. It is also the only check
   of what the rule does not see (point 3)".
3. **ADR-0023, Enforcement, "No mechanism", the first item.** Read it as: "what
   `workflow-key-job` does not see: that the environment is the one named after the job's app
   (rule 1); that `NAMI_AGENT_PERMISSIONS` is exactly what the app's identity is needed for,
   except in the CI app's token step, that the workflow token's `permissions:` block is as
   narrow, that a tool keeps the two tokens apart, and that the job masks the app's token
   before it uses it (rule 2); that the key's step writes the key to a file only the runner's
   user can read and does nothing else, that the step that mints the token deletes the file
   before any other program runs, and that a last step deletes it again (rule 3); that the
   job's `if:` also checks the triggering workflow's path (rule 4); a setup action
   that caches by default when no `cache:` input is written (rule 5); a local action or script
   that restores a cache or checks out a PR (rules 4 and 5); what the reviewer app's job does
   with its token, since no allow-list narrows its commands, for example passing the token on
   through `$GITHUB_ENV` (the rule reports every redirect only in the CI app's token step); and
   the forms of YAML, shell and expressions that the rule's text reading misses, which its
   detail lists and issue #397 collects, with the proposal to evaluate a workflow linter or a
   real parser instead of adding forms one at a time."
4. **ADR-0017, Enforcement, the last item.** ADR-20261129-1827 superseded ADR-0017, and no
   workflow on `main` opens a `bot/passes` PR. Read "until the workflow rule proposed in #63
   exists" as met: `workflow-key-job` would report a key job that names its secret in a second
   step or restores a cache, with the gaps of point 3.
5. **ADR-0022, point 3, "The fault-injection test", and the Enforcement item for point 3's
   invariant; ADR-20261202-0814, Context.** Read the test
   `no_failed_step_drops_another_step_s_finding` as "the four tests in
   `xtask/tests/ratchet.rs` whose names start with
   `no_failed_step_drops_another_step_s_finding`". The test of that exact name checks the
   accounting and the matrix for the first half of `STEPS`; `..._second_half` checks the
   matrix for the second half; `..._observing_first_half` and `..._observing_second_half` check
   the failing phases of `observe`, the last of them also without a fixed seed. Together they
   check what ADR-0022 and ADR-20261202-0814 say the one test checks, and a nextest filter on
   the name runs all four.

## Enforcement

No new mechanism. Each point is enforced where the code already does it:

- Points 1 to 4: `check_key_jobs` and the functions it calls in `xtask/src/tidy/text.rs`, the
  rule's row in `xtask/src/tidy/registry.rs`, its unit tests and the fixtures
  `workflow-key-job.passes.fixture` and `workflow-key-job.fires.fixture`. The gaps of point 3
  stay with review and with issue #397.
- Point 5: the four tests in `xtask/tests/ratchet.rs`, which share the helpers
  `assert_failures_keep_findings` and `assert_observe_failures_keep_findings`.

## Consequences

- The four ADRs, read with this one, say what the code does. A reviewer of a workflow change
  knows which of ADR-0023's rules a check holds and which only review holds.
- Point 3's list goes stale when #397 or a later change closes a gap. The rule's detail is the
  exact statement; the ADR that closes a gap amends point 3.

## Alternatives considered

- **Edit the four ADRs in place.** ADR-20261129-1613, point 3, forbids it: these are not a
  status line, links or a mechanical change applied to every ADR.
- **One ADR for #355 and another for #395.** Two code-owner approvals for a few sentences.
- **Copy the rule's whole detail into point 1.** It would go stale with every form the rule
  learns; point 1 names the checks per rule and points to the detail for the exact forms.

## Evidence

- Issues #355 (filed from #356) and #395 (filed from #394), by `nami-agent[bot]`.
- PR #356 (043079a): the rule `workflow-key-job`, its detail and known limits in
  `xtask/src/tidy/registry.rs`, and `token_step_problem`'s allow-list in
  `xtask/src/tidy/text.rs`.
- Issue #397: the text forms the rule misses, filed from #356's CI review.
- PR #394 (6e92148): the four tests and their `Goal` comments in `xtask/tests/ratchet.rs`.
- ADR-20261204-1631: small issues of one subsystem may share a pull request.

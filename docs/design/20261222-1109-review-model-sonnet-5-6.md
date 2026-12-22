# ADR-20261222-1109: The CI review runs Sonnet 5.6 at medium effort

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261215-2115 (point 1: the model and the effort of the CI review);
  ADR-20261129-0635 (Decision 6: the same)
- Summary: The CI review runs Claude Sonnet 5.6 at medium effort, for the lead and both
  reviewers, on Claude Code 2.1.355. The budget cap of 10 USD a run and the sign-in stay.

## Context

ADR-20261215-2115 put the CI review on Sonnet 5.5 at xhigh effort. Sonnet 5.6 came out on
2026-12-21 at the same token prices. In CodeRabbit's code review tests, published that day, it
finds more of the known issues at every effort level than Sonnet 5.5 finds at xhigh, and more
effort adds little:

| Known issues found | Low | Medium | High | xHigh |
|---|---|---|---|---|
| Sonnet 5.6 | 70.3% | 70.3% | 70.3% | 71.6% |
| Sonnet 5.5 | 34.7% | 37.8% | 55.1% | 60.8% |

On 2026-12-22 the maintainer decided the change below. The Chief of Staff session relayed the
decision to the author; the pull request is the proposal, and a code owner's approval confirms
it.

## Decision

1. **The CI review runs Claude Sonnet 5.6 (`claude-sonnet-5-6`) at medium effort, for the lead
   and both reviewers.** This replaces Sonnet 5.5 at xhigh in point 1 of ADR-20261215-2115, and
   the xhigh effort of ADR-20261129-0635, Decision 6.
2. **Claude Code is pinned to 2.1.355,** the release tested (Evidence). Sonnet 5.6 needs 2.1.354
   or later.
3. **Nothing else changes:** `REVIEW_BUDGET_USD` stays 10.00 (ADR-20261217-0951), and the
   sign-in (ADR-20261205-0519), the tools and the isolation flags stay as they are.
4. **It is a switch, with no side-by-side run and no toggle.** Going back is reverting the
   three values in `review.yml`.

## Enforcement

- Points 1 to 3: `.github/workflows/review.yml` sets `REVIEW_MODEL`, `REVIEW_EFFORT`,
  `CLAUDE_CODE_VERSION` and `REVIEW_BUDGET_USD`; it is protected, so the code owner approves
  any change to them.
- Point 4: none.

## Consequences

- **This lowers the effort setting, and can loosen the gate.** The case that it does not rests
  on CodeRabbit's tests, not on nami's pull requests: no past review was replayed on the new
  model, and no planted-bug study was run. ADR-0008's note that LLM reviewers miss PDE bugs
  stands.
- The review may block or suggest more that is wrong. At high effort, CodeRabbit measured a
  precision of 38.4% for Sonnet 5.6 against 54.9% for Sonnet 5.5, and 18.8 comments a pull
  request against 10.4. For Sonnet 5.6 it gives 41.3% at low and 37.6% at xhigh. It gives no
  precision for the two settings compared here (5.6 at medium, 5.5 at xhigh). A correct comment
  that its answer key does not list counts against precision, so the page calls precision a
  floor; it also says that some of the unmatched comments are noise.
- **The strongest evidence against the switch in CodeRabbit's tests is F1,** which combines
  precision with the share of known issues found. At equal effort, Sonnet 5.6 leads at low (52.0
  against 43.2), but the page says that Sonnet 5.5 pulls ahead from high. It gives no F1 figure
  for either model above low, so none for the two settings compared here.
- The price of a token does not change. The cost of a review on the new settings is not
  measured.
- The CI review runs `main`'s `review.yml`, so the old model reviews the pull request that
  makes this change. The new one first runs after the merge.

## Alternatives considered

- **Stay on Sonnet 5.5 at xhigh.** It finds fewer known issues in CodeRabbit's tests, at the
  same token prices.
- **Sonnet 5.6 at a higher effort.** High adds nothing to the known issues found, and xhigh
  1.3 points.
- **Opus 5.6 at low effort.** It finds 73.0% in the same tests. The maintainer preferred Sonnet
  5.6, on cost and to keep the CI reviewer a different model from the local one.

## Evidence

- **Prices,** from Anthropic's pricing page
  (<https://platform.claude.com/docs/en/about-claude/pricing>, read on 2026-12-22): Sonnet 5.6
  and Sonnet 5.5 both cost 2 USD per million input tokens, 10 USD per million output tokens,
  2.50 USD (5 minutes) and 4 USD (1 hour) per million tokens written to the cache, and
  0.10 USD per million read from it. The page prices these reads at 0.05 times the input price
  for both models, not at its standard 0.1 times.
- **CodeRabbit's tests:** "Claude Opus 5.6 and Sonnet 5.6 for code review", 2026-12-21
  (<https://www.coderabbit.ai/blog/claude-opus-sonnet-5-6-code-review>, read on 2026-12-22). The
  medium figures are in its chart's data, not in its text. It does not say how many pull
  requests or issues the tests hold.
- **The least version:** Claude Code's changelog adds `claude-sonnet-5-6` in 2.1.354.
- **Claude Code 2.1.355, run on Sonnet 5.6 at medium** on 2026-12-22, signed in to the
  maintainer's account, with the model step's flags and subagent settings, the real
  `agents.json` and `schema.json`, and a trivial prompt in place of the review's:
  - the answer came in the schema's shape, at 0.09 USD, with the fields that `review.yml` and
    `xtask/src/review/findings.rs` read from a successful result. `api_error`, which both also
    read, is only in a refused one (next item);
  - both reviewers ran in the foreground;
  - the tools were Read, Grep, Glob, Agent and Claude Code's own `StructuredOutput`, with no
    MCP server and no skill, as on 2.1.332. The help text of `--strict-mcp-config` now says
    that built-in MCP servers stay; none was there;
  - a read of a file outside the two directories was refused;
  - with a budget of 0.0001 USD, the result was `error_max_budget_usd`.
- **Claude Code 2.1.355 against a stand-in for Anthropic's API on the local machine,** with
  made-up credentials, the same day:
  - a refusal at the subscription's limit gave `api_error` `usage_limit_reached`, as on
    2.1.332, and a refused token `terminal_reason` `api_error`;
  - `CLAUDE_CODE_OAUTH_TOKEN` was sent as the token, and the federation variables made the
    token exchange with the identity token's file;
  - the requests of the lead and of a reviewer both named `claude-sonnet-5-6` at medium effort;
  - a `CLAUDE.md`, a hook and an MCP server planted in the working directory were ignored.
- **Not tested:**
  - the real federation sign-in, the real `CLAUDE_CODE_OAUTH_TOKEN`, and a run on GitHub's
    runner. The first review after the merge shows that the runner and the sign-in in use work.
    A run never tries the other sign-in (ADR-20261205-0519), so that one is first shown when a
    person switches to it;
  - which model answers a review. Neither the job's log line, which has only the cost, the
    turns, `api_error` and the subagent counts, nor the posted review names it, so the first
    review does not show it there (#1046);
  - whether Claude Code loads a built-in MCP server on GitHub's runner. None was present in the
    local runs, and nothing here shows that `--tools` or `--restricted` would cover such a
    server's tools.

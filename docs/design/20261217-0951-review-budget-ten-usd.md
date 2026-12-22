# ADR-20261217-0951: The CI review's budget is 10 USD a run

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Consequences: a run "capped at about 2 USD (#59)"); ADR-20261205-0519
  (its reading that the "capped at about 2 USD" of ADR-20261129-0635 holds on federation)
- Summary: `REVIEW_BUDGET_USD` in `.github/workflows/review.yml` is 10.00, so that large PRs
  get a verdict instead of "No verdict" over the budget. A run over it is still no verdict.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the Context, point 1 and Evidence hold the
  budget's history

## Context

The decision on #59 capped a CI review run at about 2 USD, and `review.yml` set the budget to 1.60
to leave one turn's margin, since Claude Code checks it only after each turn. On 2026-12-15 the
review moved to Sonnet 5.5 at xhigh (#885) and kept the 1.60 cap, with a margin of 0.17 USD on the
one replay, so a larger PR could go over it. Large PRs, such as
#960, now end in "No verdict" over the budget, and each falls back to a code owner. That is the
maintainer's work that the reviewer app was built to save.

On 2026-12-17 the maintainer ruled, as relayed by the Chief of Staff session, that the budget
is raised to 10 USD. On the subscription the cap bounds a run's size, not spend
(ADR-20261205-0519, point 6).

## Decision

1. **`REVIEW_BUDGET_USD` is 10.00.** It replaces the earlier 1.60 and the "about 2 USD" of
   ADR-20261129-0635's Consequences, which ADR-20261205-0519 says holds on federation: there the
   cap is now 10 USD. A run over it is no verdict, as before, and the PR falls back to a code
   owner.
2. **Nothing else changes:** the flag, the model, the effort and the sign-in stay as they are.

## Enforcement

- Point 1: `.github/workflows/review.yml` sets `REVIEW_BUDGET_USD` and passes it to
  `--max-budget-usd`. The file is protected, so the code owner approves any change to it.
- Point 2: none beyond that file's protection.

## Consequences

- Large PRs get a verdict instead of falling back to a code owner over the budget.
- The model job's 45-minute timeout stays. The #874 replay spent 1.43 USD in 3 min 38 s;
  scaled linearly, 10 USD takes about 25 minutes. A longer run fills more context, so each
  turn costs more and the budget runs out sooner than that. A run that hits the timeout
  approves nothing, like one over the budget.
- On the subscription, no run is billed. A larger run uses more of the 5-hour and weekly
  limits, which the maintainer's own sessions share. A run refused at a limit is still no
  verdict (ADR-20261205-0519, point 5).
- On federation, `--max-budget-usd` caps real API spend (ADR-20261205-0519, point 6), so a run
  there may now cost up to about 10 USD. Federation is the default sign-in when the
  repository variable `ANTHROPIC_FEDERATION_RULE_ID` is set. ADR-20261129-0635's monthly
  review budget of about 200 USD then covers fewer of the largest runs.

## Alternatives considered

- **Keep 1.60.** Large PRs keep falling back to a code owner.
- **A smaller raise.** Not chosen: the maintainer set 10 USD.

## Evidence

- The maintainer's ruling of 2026-12-17, as relayed by the Chief of Staff session.
- The replay of #874's review on Sonnet 5.5 at xhigh, on 2026-12-15 (#885): one run, 1.43 USD in 3
  min 38 s, 0.17 USD under the 1.60 cap.

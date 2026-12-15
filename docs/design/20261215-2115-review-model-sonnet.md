# ADR-20261215-2115: The CI review runs Sonnet 5.5

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 6: the model of the CI review); ADR-20261215-1734 (point 4:
  what #817, #818 and #819 are)
- Summary: The CI review runs Claude Sonnet 5.5 at xhigh effort, for the lead and both
  reviewers, at the same budget cap of 1.60 USD. ADR-20261215-1734, in its Summary and point 4,
  is read with #817, #818 and #819 as issues, so its budget raise covers the pull requests that
  fix them (#883 for #818); that is wider than its literal text, and a code owner confirms it
  on #885.

## Context

ADR-20261129-0635, Decision 6, put the CI review on Haiku 5.5 at xhigh, on replays of two
non-numerical pull requests, and left the numerical case to issue #113. The maintainer has now
chosen a middle tier instead of that replay study. By the maintainer's report, a replay of the
review of #874 (a numerical change: it runs `numerics-verifier`) showed no difference between
Haiku and Opus, and Opus ran over the 1.60 USD cap. The report does not give the effort of the
Opus run, so it is not comparable with the Opus-at-high figures of ADR-20261129-0635.

ADR-20261215-1734, in its Summary and in point 4, names "PRs #812, #817, #818 and #819". Only
#812 is a pull request. #817, #818 and #819 are issues, each holding mutants that survive: #817
and #819 equivalent ones, #818 four unreachable ones; #818 is fixed by #883. Since
ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **The CI review runs Claude Sonnet 5.5 (`claude-sonnet-5-5`) at xhigh effort, for the lead
   and both reviewers.** This replaces Haiku 5.5 in Decision 6 of ADR-20261129-0635. Effort
   stays xhigh, and `REVIEW_BUDGET_USD` stays 1.60: a run over it is no verdict, as before. The
   cap is not raised.
2. **ADR-20261215-1734, its Summary and point 4, read** "pull request #812 and the pull
   requests that fix the issues #817, #818 and #819" where they say "PRs #812, #817, #818 and
   #819". Point 4 reads: "Pull request #812, and the pull requests that fix
   the issues #817, #818 and #819, may each raise `xtask/expect-budget.txt`, its total and its
   rows, by exactly the reasoned skips that they add under points 2 and 3, in the same PR, each
   skip listed under Rule changes with its reason. #812's raise is 4, from 98 to 102. Any
   other raise goes to the maintainer."

   **This reading is wider than the literal text.** Read literally, point 4 names pull
   requests #812, #817, #818 and #819, and #817 to #819 are issues, so the literal grant
   reaches #812 alone. The maintainer's standing OK, as relayed to the author and not
   written in the tree, is that the raises cover the pull requests that fix #812, #817, #818
   and #819; this decision writes that reading down. It covers #812, #883 (which fixes #818,
   merged), and the pull requests that will fix #817 and #819, none of which is open yet. The
   reading holds only once a code owner confirms it in a comment on pull request #885.
   Any other raise goes to the maintainer.
3. **Issue #113 is closed by this decision.** The replay it asked for is replaced by the
   maintainer's choice of tier and the measurement below.

## Enforcement

- Point 1: `.github/workflows/review.yml` sets `REVIEW_MODEL`; it is protected, so the code
  owner approves any change to it.
- Point 2: the wider reading waits for a code owner's comment on #885; the raise is
  checked as in ADR-20261215-1734: tidy's `expect-budget` and `expect-listed` rules, and the
  code owner's review of `xtask/`.
- Point 3: none.

## Consequences

- ADR-20261215-1734's Consequences ("the four pull requests of point 4") and its Alternatives
  ("these four pull requests") are read as the pull requests of point 2 above: #812 and the
  pull requests that fix #817, #818 and #819.
- A review costs more than on Haiku: 1.43 USD for the replay below, against 0.06 to 0.30 USD
  for Haiku on the earlier non-numerical replays, within the same cap. The earlier decision
  rested on a review budget of about 200 USD a month; at 1.43 USD a run that is about 140 runs
  a month, if every run cost that much. Its margin under the cap is
  0.17 USD, so a larger PR can exceed it and get no verdict, which falls back to a code owner.
- Whether Sonnet catches more numerical bugs than Haiku is not shown: no planted-bug study
  was run. ADR-0008's note that LLM reviewers miss PDE bugs stands.

## Alternatives considered

- **Stay on Haiku.** The maintainer chose a middle tier; the #874 replay gave no sign that
  Haiku was worse.
- **Opus 5.5.** It ran over the 1.60 USD cap on the #874 replay.
- **Raise the cap.** Not chosen; the run fits under it.
- **A planted-bug study first** (what #113 proposed). Skipped by the maintainer.

## Evidence

- Replay of the review of #874 at e58f7f2, a full review with the CI's flags and inputs, on
  `claude-sonnet-5-5` at xhigh, Claude Code 2.1.335 (the workflow pins 2.1.332), signed in to
  the maintainer's account: 1.43 USD, 10 turns, two subagents (`tigerstyle-reviewer`,
  `numerics-verifier`) in the foreground, no blocking finding, 4 suggestions, run time 3 min
  38 s. One run only.
- The Haiku and Opus results on the same replay are the maintainer's, as reported to the
  author; this ADR holds no run of them.

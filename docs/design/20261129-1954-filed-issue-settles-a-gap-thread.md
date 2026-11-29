# ADR-20261129-1954: A filed issue settles a thread about an allowed gap

- Status: Proposed
- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decisions 2 and 4: when a thread counts as fixed)
- Summary: A review thread whose finding is a gap that AGENTS.md ("Be pragmatic") allows counts
  as fixed when the PR lists the gap's fix as an open issue by `nami-agent[bot]` or a code
  owner, and the review sees that issue's facts from GitHub. Anything else is still fixed in the
  PR.

## Context

AGENTS.md ("Be pragmatic") allows "a short, known gap in a safeguard ... during a migration when
its fix is already filed as an issue or task and comes soon. Name that issue or task in the PR,
and do not build a workaround to close the gap meanwhile." ADR-20261129-0635 has the reviewer
app approve a head only when none of its threads stays open (Decision 2), and only the reviewer
resolves them (Decision 4). The CI review could not read issues, so it never confirmed a
filed fix: on #130 a thread about such a gap stayed open until the maintainer vouched that #132
existed (#137). Each case cost a human round trip and another paid review.

## Decision

1. **A thread about an allowed gap counts as fixed when its fix is filed.** The lead of the CI
   review (`.claude/skills/review-pr/ci.md`) and the local `/review-pr` resolve such a thread
   when all of these hold. The reviewer checks them in the tree, the diff and the context:
   - the finding is a gap in a safeguard, in the order in which safeguards are built or
     switched on. It is not a bug that the PR adds, nor a check that the PR silences, nor a gap
     that the PR's own task needs closed (ADR-0021, point 1);
   - the diff builds no workaround to close the gap meanwhile;
   - the description lists the issue under `## Follow-up issues`;
   - GitHub shows the issue open, opened by `nami-agent[bot]` or a code owner, with a title that
     names the gap.
2. **The CI review sees only an issue's facts.** `cargo xtask review context` writes
   `issues.md`: for each number under `## Follow-up issues`, at most 20, the number, state,
   author and title, cut to one line of 120 characters, of an issue by `nami-agent[bot]` or a
   code owner. For any other number it writes only that it is not described. It never writes
   an issue's body or comments. It reads through the workflow's own token, with `issues: read`
   (ADR-0023, rule 2). This is the CI's own read, under the same trust rule as `cargo xtask
   issue show` (ADR-0021, point 2); agents still read issues only through that command.
3. **"Short" and "comes soon" are not checked by the review.** Nothing in the tree says when an
   issue will be fixed. These two conditions rest on the agent that files the issue, as they
   did before. The open issue stays in `cargo xtask task ready`, where the maintainer sees it.

## Enforcement

- `cargo xtask review context` (`xtask/src/review.rs`, `describe_follow_ups`) and its test
  `only_trusted_follow_up_issues_reach_the_model`: only a trusted issue's facts, never a body.
- `.github/workflows/review.yml`: `issues: read` on the model job's read-only token only.
- Point 1 is the reviewer's judgement, from `ci.md` and the `review-pr` skill. No check sees it.
- Point 3 has no mechanism.

## Consequences

- A thread about an allowed gap closes in the same review round as the filing, with no human.
- An agent could file an issue for a gap that is not short, and the review would let it close
  the thread. The PR still names the issue, and the issue stays open where the maintainer sees
  it.

## Alternatives considered

- **The maintainer vouches for each filed issue.** The status quo; it costs a human round trip
  per case.
- **The model reads the issue's body.** Rejected: the repository is public, and an issue's text
  could steer the run that approves. The title, from a trusted author only, is enough to match
  the gap.

## Evidence

- #130: the thread that stayed open until #132 was confirmed by hand (#137).
- #138: this change, and its reviews.

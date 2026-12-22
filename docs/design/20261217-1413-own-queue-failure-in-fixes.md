# ADR-20261217-1413: The CI review describes a PR's own merge-queue failure

- Status: Superseded by ADR-20261222-2013
- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261203-1940 (Enforcement for point 7: `fixes.md` calls "a merge-queue failure"
  "not described")
- Summary: `fixes.md` describes an issue that `nami-ci[bot]` filed about the merge-queue failure
  of the PR under review, in `cargo xtask queue failed`'s checked form, so the review accepts
  the `Fixes #<m>` that ADR-0021 point 6 requires. Every other queue failure stays undescribed.

## Context

ADR-0021 point 6 has a PR that failed in the merge queue add `Fixes #<m>` to its own
description, for the issue `PR #<n> failed in the merge queue (run <id>)` that CI files.
ADR-0023 has agents trust that issue from `nami-ci[bot]` in exactly the form that
`cargo xtask queue failed` writes. ADR-20261203-1940's Enforcement for point 7 says that
`fixes.md` leaves every merge-queue failure "not described", and the reviewer blocks a closed
issue that `fixes.md` does not describe. So the CI review blocked each PR that followed point
6, as a decision for a code owner. It did so first on 2026-12-17, on the PR of task m0b-select
for its own queue failure (issue #996).

## Decision

1. **A PR's own queue failure is described.** `fixes.md` describes an issue when all of these
   hold: `nami-ci[bot]` opened it; its title names the PR under review; and `trust::unworkable`
   accepts it, so `trust::refused` finds its title and body in `cargo xtask queue failed`'s form,
   as `cargo xtask issue show` and `task ready` do. The reviewer then takes that PR's
   `Fixes #<m>` as in scope, with no Summary entry and no code owner. This amends only the
   "merge-queue failure" of ADR-20261203-1940's Enforcement for point 7.
2. **Nothing else changes.** Another PR's queue failure, a queue-failure issue in another form
   or by another author, and any queue failure listed under `## Follow-up issues`
   (`issues.md`), this PR's own included, stay "not described". Issues by `nami-agent[bot]` or
   a code owner are described as before. A queue failure is still never bundled
   (ADR-20261203-1940, point 7), and is still fixed only on the failing PR's own branch
   (ADR-0021, point 6).

## Enforcement

- `own_failure` and `issue_line` in `xtask/src/review.rs`, with `with_queue_scope`, which gives
  the shape check `main`'s vocabulary and the PR's base repository. The test
  `the_pull_requests_own_queue_failure_is_described` in `xtask/src/review/tests.rs` covers the
  PR's own failure, another PR's, a hostile body, the same text by another author, a check
  without a vocabulary, and a follow-up listing.
  `the_queue_scope_comes_from_main_s_checkout_and_the_base_repository` runs `with_queue_scope`
  on the workspace's own files: the PR's own failure is described there, not with another base
  repository, and a root without the queue workflows checks nothing and says why.
- The reviewer's prompts: `.claude/skills/review-pr/ci.md` for the CI review and
  `.claude/skills/review-pr/SKILL.md` for the local one.

## Consequences

- A PR that fixes its own queue failure as point 6 prescribes gets no blocking thread for it,
  and needs no code owner for that line.
- The review trusts `nami-ci[bot]` no further than `issue show` and `task ready` already do
  (ADR-0023). Agents may merge nothing they could not merge before.
- A known limit: when the vocabulary cannot be read from `main`'s checkout, the PR's own
  queue failure is not described, and the PR falls back to a code owner, as before. The line
  in `fixes.md` says why.

## Alternatives considered

- **Leave it to the code owner.** Rejected: every queue failure would cost the maintainer an
  approval that the rules already decide.
- **Describe every queue failure by `nami-ci[bot]`.** Rejected: only the failing PR may close
  its queue failure (ADR-0021, point 6), so another PR's must still block.

## Evidence

- Issue #996: the CI review of the m0b-select PR's head `b494c7b`, on 2026-12-17, blocked its
  `Fixes #993` as "not opened by `nami-agent[bot]` or a code owner".

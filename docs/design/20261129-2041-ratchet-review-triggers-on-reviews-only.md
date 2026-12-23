# ADR-20261129-2041: The ratchet's review run triggers on reviews only

- Status: Superseded by ADR-20261222-1448
- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0022 ("After a review": the events that run the judge again, and those that
  count)
- Summary: `ratchet-review.yml` runs the judge again on `pull_request_review` only, because no
  workflow can trigger on `pull_request_review_thread`. The reviewer app resolves its threads
  before it submits its review, so that review judges the resolution; any other thread change
  is judged at the next counted review, such as a code owner's review, a push or a
  `guardrails` re-run, and in the merge queue.
- Changed: 2026-12-22, #1103, ruled by the maintainer: point 3, the threads that a code owner
  resolved stay resolved

## Context

ADR-0022's "After a review" has `.github/workflows/ratchet-review.yml` run the judge "on
`pull_request_review` and on `pull_request_review_thread`", and counts "thread resolutions" by
the reviewer app and "threads unresolved" among the events that can change the gate.

`pull_request_review_thread` is a webhook event, but not one that can trigger a workflow. GitHub
therefore rejected the whole file: from #57 on, every run was a failed run without jobs, labelled
"workflow file issue", and no review ever ran the judge again (#140). A PR whose `ratchet` failed
on an open thread stayed red until someone re-ran its `guardrails` run or pushed.

## Decision

1. `ratchet-review.yml` triggers on `pull_request_review` (`submitted`, `dismissed`) only.
2. The events that count, and run under the name `ratchet`, are the reviewer app's reviews,
   reviews whose `author_association` is `OWNER`, `MEMBER` or `COLLABORATOR` (the code owners
   among them), and dismissals. Everything else in ADR-0022's "After a review" stands.
3. A thread's resolution is judged through a review: the reviewer app resolves the threads that a
   head fixes, and opens again those that someone else resolved, before it submits its review
   (`cargo xtask review post`). It leaves standing those that a code owner resolved, as
   ADR-20261129-2029 point 5 says (not on a pull request that the owner opened, ADR-20261129-2029
   point 2). A code owner who resolves a thread submits a review after it, of type Comment if
   nothing else, which counts under point 2 (#142); a comment in the conversation is no review and
   runs nothing. A thread that anyone else resolves or unresolves is judged at the next counted
   review or push, or when someone re-runs the head's `guardrails` run.

## Enforcement

- Point 1: the trigger block of `.github/workflows/ratchet-review.yml`. Tidy's `workflow-event`
  rejects any `on:` event that cannot trigger a workflow, so an unsupported trigger fails
  `just check` instead of turning the workflow off.
- Point 2: the `classify` job of the same workflow.
- Point 3: the order of `unresolve`, `resolve` and `review` in `xtask/src/review.rs`. The merge
  queue's `ratchet` judges the review gate of every head again (ADR-0022), and the `main`
  ruleset blocks the merge of a PR with an open conversation.

## Consequences

- The re-judge after a review works for the first time.
- A thread that someone other than the reviewer app unresolves after a green `ratchet` leaves
  it green until the next review, push or re-run. The conversation rule still blocks the merge,
  and the merge queue judges the gate again, so the gap costs at worst a failure in the queue
  instead of an early red check.

## Alternatives considered

- **Keep `pull_request_review_thread`.** GitHub rejects the file; this is the bug.
- **Count a code owner's resolution itself (#142).** No event reports it; the owner's review
  after it does the same job.
- **Poll for thread changes with `schedule`.** It costs a run every few minutes for every open
  PR, to close a gap that the conversation rule and the merge queue already cover.

## Evidence

- Issue #140, and the run history of `ratchet-review.yml` on 2026-11-29: every run was
  triggered by `push`, failed in 0 s without jobs, and was shown under its file path instead of
  its name, because GitHub could not read the file.
- GitHub's "Events that trigger workflows" (docs.github.com, read on 2026-11-29) lists
  `pull_request_review`, `pull_request_review_comment` and `pull_request_target`, but not
  `pull_request_review_thread`.

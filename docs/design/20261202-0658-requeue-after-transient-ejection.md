# ADR-20261202-0658: Re-queue once after a transient ejection from the merge queue

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0023 (the `nami-ci` app's role, and the queue-failure job's token, which gains
  `contents: write`), ADR-0021 (point 6: a transient failure is re-queued before it is filed)
- Summary: When the merge queue drops a PR because every failed job's log shows a transient
  infrastructure failure (GitHub's artifact egress limit), the queue-failure job comments on
  the PR and puts it back in the queue once, as `nami-ci[bot]`, pinned to the head that the
  merge group tested. A second failure at that head, a real check failure and anything it
  cannot prove are filed as an issue, as before.

## Context

ADR-0009 already says: "Only infrastructure failures (lost runner, network failure during
fetch) are retried, automatically and once." Nothing carried that out for the merge queue. On
2026-12-01 the queue dropped #178 because the required `ratchet` check gave no verdict: its
step "The pull request's mutation evidence (merge group)" could not download the PR's evidence,
and its log said `error downloading ratchet-observations: HTTP 503: 503 Egress is over the
account limit.` (run 46689645077). Nothing was wrong with the PR. An agent re-queued it by hand
at the same head, and it merged. Until then it sat out of the queue, and `queue failed` filed a
`bug` issue that sent a session to look for a fault that was not there.

The maintainer decided on 2026-12-02 that such an ejection is re-queued automatically: once,
pinned to the same head, only for clearly transient errors recognised from the failed jobs'
logs, never for a real check failure or a conflict, with a PR comment that says so.

## Decision

1. **Transient means every failed job's log says so.** A failed merge-queue run of `ci` or
   `guardrails` is transient only when it has a failed job, and each failed job's log has a
   line with all the parts of one of the markers in `xtask/src/queue/requeue.rs`. Today there
   is one: `HTTP 503` with `Egress is over the account limit`. A log that cannot be read is not
   transient. Adding a marker is a change to this rule and is reviewed as one.
2. **Pinned to the head that the merge group tested.** The queue squashes, so the tested commit
   does not name the PR's head. The job takes the PR's current head and requires git's merge of
   the group's base with it to give exactly the tested commit's tree. A head pushed since the
   group was built fails that, and is not re-queued. The enqueue names that head
   (`expectedHeadOid`), so a push between the check and the enqueue makes GitHub refuse it.
3. **Once per head.** Before it enqueues, the job comments on the PR as `nami-ci[bot]` with a
   marker that names the head and the tested commit. If such a comment of the CI app's names
   this head and another merge group, the head was re-queued once and failed again: the failure
   is filed. If it names this merge group, the other workflow's run of the same group did the
   re-queue: nothing is filed. A marker in anyone else's comment counts for nothing. Agents act
   on nothing in the comment.
4. **Everything else is filed as before** (ADR-0021, point 6): a real failure, a log that
   cannot be read, a head that moved, a second ejection of the head, a conflict, a missing
   approval, or any error in the re-queue path, which the job logs before it files.
5. **The CI app does it,** in the existing queue-failure job of `queue.yml`, which runs `main`'s
   code only (ADR-0023, rule 4). Its token is narrowed to `issues: write`, for the issue or the
   comment, and `contents: write`, which GitHub asks for to enqueue a PR (a probe on
   2026-12-02 with the agents' app: pull requests write alone gets "Resource not accessible by
   integration", contents write alone passes). The app was already granted contents write
   (ADR-0023); now a job uses it. The job fetches the PR's head and the tested commit as git
   objects to compare trees, and runs nothing of theirs.
6. **This is not an Actions re-run.** ADR-0023 limits Actions write to re-runs by agents; this
   uses no Actions permission. It cancels, deletes and disables nothing.

## Enforcement

- `cargo xtask queue failed` (`xtask/src/queue.rs`, `requeue_once`) and
  `xtask/src/queue/requeue.rs`. Tests: a transient failure re-queued at the tested head with one
  comment and no issue, wired with the two tokens as in production; a real failure, a pushed
  head, a PR without a head, a second ejection of the head and a half marker filed as before;
  a stranger's marker ignored; the other workflow of a re-queued group filing nothing; the tree
  check on real git histories (the tested head, a head pushed since, a conflict).
- `queue.yml` narrows the token to the two permissions, and checks out `main`'s full history.
- GitHub enforces the head pin and the queue's own requirements (approvals, no conflict) at
  the enqueue.

## Consequences

- A transient ejection costs one more queue run and no session's time, instead of an issue and
  a session.
- **A PR can buy one more queue run.** The log is text that the PR's run printed, so a PR whose
  failing job prints a marker gets re-queued once at the same head. The same failure then
  comes back and is filed. That is the whole gain, and it needs a PR that the queue accepted.
- When `ci` fails for real and `guardrails` transiently in the same merge group, and the
  transient one is handled first, the PR is re-queued and its real failure is filed one queue
  run later. When the real one is handled first, its issue stops the re-queue.
- **Known gaps:** the egress limit is the only marker; other transient failures, such as a lost
  runner, are still filed until someone adds their marker from a real log.

## Alternatives considered

- **Re-run the failed run instead.** A re-run does not put a dropped PR back in the queue
  (ADR-0023), and needs Actions write, which the CI app does not have.
- **Re-queue on any `ratchet: no verdict`.** A no verdict also means a real problem, such as
  mismatched evidence (runs 46685036966 and 46824977409); only the log tells them apart.
- **Pin by the PR's head at the time the job runs, without the tree check.** A head pushed
  after the merge group was built would then be queued by the CI app, although no queue run of
  it failed; it should enter the queue the normal way, by its author.
- **The agents' app re-queues.** Its key is never in CI (ADR-0023).

## Evidence

- #178: run 46689645077, job 142797515650, whose log has the egress line; #178 merged after a
  re-queue at the same head.
- The tree check on #178: git merges the group's base `b9dd2bf` with the PR's head `87d78b3`
  into tree `075088d`, the tree of the tested commit `653f172`. On #201, whose head moved after
  its ejection, the trees differ.
- The permission probe of Decision 5, on draft #141 with a wrong expected head, so that
  nothing could be queued.

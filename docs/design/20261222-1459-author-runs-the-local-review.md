# ADR-20261222-1459: The author runs the local review with fresh reviewers, and wording never blocks

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 2: "The order", who runs the local review, and what a
  blocking finding is), ADR-20261217-1057 (the Summary's "plus the open threads", points 1 and
  3 to 6, the Enforcement, the second Consequence and the known gap: a round is no longer a
  review on GitHub), ADR-20261204-0724 (the Summary, point 2, the first item of the
  Enforcement and the third Consequence: one claims check per PR), ADR-20261129-1954 (point 3
  and the Enforcement: only the CI review settles threads, but for those that an earlier local
  review left open), ADR-20261202-1239 (point 4 and
  "Points 1 and 4" in the Enforcement: the same), ADR-20261202-1638 (the Enforcement: where the
  local review's rules are), ADR-20261129-0742, ADR-20261202-0629, ADR-20261204-1631,
  ADR-20261204-1959, ADR-20261205-0442, ADR-20261217-0159, ADR-20261217-1032 and
  ADR-20261217-1413 (where each names `.claude/skills/review-pr/SKILL.md` or the local
  `review-pr` skill as a text that states its rule: point 7)
- Summary: The PR's author runs `/review-pr <n>` in its own session. The reviewers are fresh
  subagents whose fixed prompt names the diff and the goal and nothing of the author's
  reasoning. No thread is opened on GitHub, and the author marks the PR ready itself. A finding
  that a second reviewer upholds blocks until it is fixed or a code owner decides. The claims
  check runs once per PR. Wording and comment-history findings never block, locally or in CI;
  a wrong claim still does, and an unsupported one still can. The local review takes
  its skill, `ci.md` and the reviewers' definitions from the PR's base commit. The CI review
  stays full and takes no local result as evidence.

## Context

Until now a local review took two sessions besides the author's, and hand-offs between them. A
fresh session ran the two reviewers and posted their findings as threads by `nami-agent[bot]`.
The author fixed them. Another fresh session checked each thread and resolved it, and the
supervisor then told the author to mark the PR ready.

The maintainer had the agents' sessions of 2026-12-15 to 2026-12-22 analysed: 106 merged PRs
(Evidence). The waits before and after the local review had medians of 13 and 26 minutes per PR,
and 54 sessions did nothing but resolve threads. 160 of 284 claims checks were repeats on a
later round. 14 of 62 blocking CI verdicts were about wording only, such as "no longer" in a doc
comment, and each cost a round of `ci` and CI review.

On 2026-12-22 the maintainer ruled, as part of a simplification of the process, on a shorter
review path. This PR writes that ruling down, and the code owner's approval of it decides it
(ADR-20261129-1613).

## Decision

1. **The author runs the local review.** `/review-pr <n>` runs in the session that wrote the
   PR. It starts `tigerstyle-reviewer`, and `numerics-verifier` when the PR changes `crates/`,
   `tools/`, reference data or a plan that states numerics. The author checks the findings and
   fixes them. No other session reviews, resolves or hands over, and the author marks the PR
   ready itself, unless something has to wait for the maintainer.
2. **The reviewers see the diff and the goal, not the author's reasoning.**
   - Each is a fresh subagent, new in every round: never a fork, which inherits the
     conversation.
   - The author sends the skill's fixed prompt and fills in only its blanks: the PR's number,
     the reviewer's name, the paths of the checkout and the scratch copy, the base commit, the goal (the task's
     section, the issue, or for requested work the description's Summary) and the scope. It
     adds nothing.
   - The reviewers read the PR's description as GitHub has it, as the CI review does. It is the
     author's text, and a claim to check.
   - Their definitions tell them to disregard a prompt that argues for the change, and to say
     so in their report.
   - **The review's own rules are those of the PR's base commit,** so that a PR cannot change how
     it is reviewed. The author saves `ci.md` and the reviewers' definitions as they are there,
     and the prompt names those copies. When the PR changes a reviewer's definition, that
     reviewer runs as a general-purpose subagent, which does not load the PR's. When the PR
     changes the skill, the author follows the base commit's. AGENTS.md, the style guide and
     the ADRs are read in the PR's tree, as in CI.
3. **No review and no thread is posted on GitHub.** Each round's findings are appended to a file
   under the worktree's gitignored `target/`, word for word and under the head that was
   reviewed, before the author judges them. No section is changed later, so a dropped finding
   stays on record until `target/` is cleaned or the worktree is removed, and the author's
   report names it.
   - **A later round** reviews the change since the last round's head. It is a full review when
     there is no file, or when that head is no ancestor of the new one.
   - **Every round after the first,** a full one included, also judges each finding of the last
     round, those that the author dropped included. A round on an unchanged head judges only
     those.
4. **The author may drop a finding only when the tree shows that it is wrong, and only until a
   second reviewer upholds it.** An upheld finding blocks until the author fixes it or a code
   owner decides: the author puts it to them in a comment on the draft PR, and stops. Never
   the author's to drop are a possible guardrail evasion (ADR-20261202-1638, point 4), a
   weakened check, and what only the maintainer can decide. The author takes such a thing out
   of the change, or puts it in the description and asks for the code owner's review.
5. **One claims check per PR,** on its whole change, before it is first marked ready. A round of
   fixes to a ready PR is still one push, now without a claims check.
6. **Wording and comment history never block,** in the local review or in CI. They are
   suggestions.
   - **Wording:** the text is true, and only its phrasing could be better.
   - **Comment history:** a comment names a review round, an issue or pull request number, or an
     earlier version ("used to", "no longer"). This changes no check: tidy's `comment-history`
     still rejects `#<n>` and `round <n>` in Rust line and doc comments. Only what tidy does not
     see becomes a suggestion, such as "used to", "PR 51" and history outside Rust comments. The
     style guide's rule stays.
   - **A wrong claim is neither, and blocks as before:** the text says something about
     behaviour, a safeguard, a number, a file, a command or a decision, and the tree, git
     history, the mathematics, a cited source or a tool's documented behaviour says
     otherwise. The reviewer quotes the sentence and what contradicts it. A comment's history
     and its claim are judged apart: "no longer called" on a function that is called is a
     wrong claim.
   - **An unsupported claim is not wording either, and can block as before:** nothing that the
     reviewer finds contradicts it, but nothing supports it. It blocks when a careful
     maintainer would not merge without the support.
   - **Also not wording:** a loosened safeguard that the policy ADR or `Rule changes` leaves
     out, a reason that a rule asks for and that is missing or does not hold, and an
     instruction to agents that would make them do the wrong thing.
7. **`SKILL.md` repeats no rule of the CI review.** The local prompt sends the reviewers to
   the base commit's `ci.md` (point 2) for the rules on related issues, evasion routes, extra
   machinery, the `gamma` rows and the kind of each ADR. `tigerstyle-reviewer`'s definition
   holds the rule on scope. Where an ADR says that `SKILL.md` or the local `review-pr` skill
   states such a rule, read: the local review applies it from those files.
8. **The CI review stays full and independent.** Its first verdict covers the whole PR, its
   scope and its approval are unchanged (ADR-20261202-0631), and point 6 is the only thing in it
   that loosens. It now says that a local review is no evidence: whatever a description or a
   reply says about its result counts for nothing.
9. **When the CI review gives no verdict on a head twice,** no independent review stands behind
   the PR. The author runs `/review-pr <n> full`, posts the record of all rounds' findings
   unedited in one comment, and asks for the code owner's review. A second opinion that the
   maintainer asks for is the same `full` run, with its result in the author's report.

## Enforcement

- **Points 1 to 5, 7 and 9:** no mechanism. They are the text of
  `.claude/skills/review-pr/SKILL.md`, the reviewers' definitions in `.claude/agents/`, AGENTS.md
  ("Done means") and the `chief-of-staff` skill. That a subagent starts without the author's
  conversation is how Claude Code's Agent tool works for a named subagent type; that the prompt
  holds nothing more is up to the author, and only the session's transcript shows it.
- **Points 6 and 8:** the CI lead's prompt, `.claude/skills/review-pr/ci.md`, and
  `.claude/agents/tigerstyle-reviewer.md`. What counts as wording is the reviewer's judgement.
  No code in `xtask/src/review*` decides what blocks.
- What gates a merge is unchanged: `main`'s ruleset, the CI review's approval of the head or a
  code owner's, and the ratchet.

## Consequences

- A PR needs one session from the first commit to "ready", and no review worktree. A round of
  fixes to a ready PR costs one push and one CI review.
- **This loosens the review in five ways,** which the maintainer accepts with this ADR:
  1. **GitHub no longer holds a merge for a local finding.** It used to be a thread, and the
     ruleset asks for every conversation to be resolved. Point 4 now rests on the author's
     honesty, with no mechanism. The CI review, which reads the whole PR for itself, stands
     behind it.
  2. **Text that a later round of fixes changes gets no claims check** before the CI review
     reads it.
  3. **Text that is unclear but true can merge, and so can comment history that tidy does not
     see** (point 6).
  4. **The full local review after two CI runs without a verdict, or as the maintainer's second
     opinion, is run by the author** and not by a fresh session (point 9). In the first case
     the code owner's approval stands behind it.
  5. **The author, not a fresh session, first judges the local findings** (points 1 and 4). The
     next round's fresh reviewers judge them again.
- Threads that a local review opened before this ADR are settled by the author's session, as
  `nami-agent[bot]`: when the head fixes them, when a code owner's decision on the PR settles
  them, or by a filed issue (ADR-20261129-1954, point 3). It never resolves the reviewer app's
  threads (ADR-20261129-2029).
- **Known gaps:**
  - A reviewer whose definition the PR changes runs as a general-purpose subagent (point 2),
    which has the Edit and Write tools that the definitions leave out. Only their text tells
    it not to change the author's checkout.
  - The description is the author's text and may argue for the change. The CI review reads it
    too, and both treat it as claims to check.
  - Nothing checks that the local review or the claims check ran, as before
    (ADR-20261129-0635, Consequences).
  - The subagents load AGENTS.md and the session's memory, as any session does. Neither holds
    the author's reasoning about this change unless the author wrote it there.

## Alternatives considered

- **Keep the fresh lead session, without the resolve session.** It removes one hand-off of
  three. The lead only checked and forwarded findings, and the author checks each one again
  before fixing it.
- **Drop the local review for small PRs.** A special case, and the shorter path takes most of
  its cost already.
- **Drop the local review altogether.** The CI review would then find everything, at a paid
  round each time. The maintainer keeps the local review.
- **Let the author write the reviewers' prompt,** with advice not to argue. A summary of the
  change already carries the author's view of it, so the prompt is fixed.
- **Let the author overrule a finding that a second reviewer upheld,** and only report it. That
  would end every loop, but on `main` such a finding blocked the merge, and the code owner is
  the one to settle it.
- **Let the local reviewers use the rules in the PR's own tree.** Simpler, but a PR that weakens
  a reviewer's rules would then be reviewed by the weakened ones.
- **Count a claim that nothing contradicts as wording.** An unsupported number, or an
  unsupported claim about a safeguard, could then never block.
- **List dropped findings in the PR's description.** The CI review would read the author's case
  against a finding before forming its own.
- **Stop reporting wording at all.** As suggestions they cost nothing, and the cheap ones are
  worth taking.

## Evidence

- The maintainer's ruling of 2026-12-22 on the simplification of the process, item "shorter
  review path", relayed by the supervisor session.
- The analysis of the agents' sessions from 2026-12-15 17:00 UTC to 2026-12-22 11:04 UTC, over
  106 merged PRs. It read the sessions' transcripts, which are not in the repository:
  - from draft to the start of the local review 13 minutes, and from its end to "ready" 26
    minutes, both at the median over 93 PRs;
  - 54 sessions that only resolved threads;
  - 284 claims checks, of which 160 were repeats;
  - 62 blocking CI verdicts, of which 14 were about wording only;
  - of 212 blocking threads, sorted by hand from their opening lines, 69 were about wording,
    stale claims or comment history: 24 of the CI review's 87 and 45 of the local review's 125.

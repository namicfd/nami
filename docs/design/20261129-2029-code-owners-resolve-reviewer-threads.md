# ADR-20261129-2029: A code owner may resolve the reviewer app's threads

- Date: 2026-11-29
- Deciders: maintainer (point 2, the accepted gap of the last pusher and resolutions that
  hold across pushes were proposed by the supervisor and decided by the maintainer on this
  ADR's pull request)
- Amends: ADR-0022 (the review gate: "every review thread that the app opened is resolved, and
  resolved by that app"), ADR-20261129-0635 (point 4: "Only the reviewer resolves its threads")
- Summary: A thread of the reviewer app counts as resolved when the app resolved it, or a code
  owner who did not open the pull request. The code owners come from the base branch's
  `.github/CODEOWNERS`, never the PR's head; a team entry names no one. Anyone else's
  resolution, the agents' app and the PR's author included, still fails the `ratchet` check,
  and the app opens that thread again.
- Changed: 2026-12-25, #1310, ruled by the maintainer: Consequences, the code owner's
  approver is an agent that acts under their login (ADR-0033, point 7)

## Context

ADR-0022 lets only the reviewer app resolve its own threads, so that an agent cannot clear a
finding by resolving it. On #130 the maintainer resolved a `nami-reviewer[bot]` thread that they
had already settled. The required `ratchet` check then failed with "a review thread on
docs/design/20261129-1613-merged-adrs-are-in-force.md was resolved by cxkoda, not by
nami-reviewer[bot]", and the PR, which `nami-agent[bot]` had opened, needed an admin bypass.
Humans approve guardrails, references and ADRs (ADR-0008), and `.github/CODEOWNERS` names the
code owner who does. A finding that the owner cannot settle without a bypass only teaches
bypasses.

The maintainer decided on 2026-11-29 that a code owner's resolution should count. The CI review
of this ADR's pull request then found that an owner could resolve the reviewer's findings on a
pull request they opened, which GitHub would never let them approve. On 2026-11-29 the
supervisor, the maintainer's chief-of-staff session, proposed to refuse that case (point 2) and
to accept the gap of the last pusher (Consequences). The maintainer decided both on this ADR's
pull request.

## Decision

1. **The reviewer app or a code owner resolves the app's threads.** The ratchet's review gate
   accepts a thread that either resolved. Every other account fails it: `nami-agent[bot]`,
   every other app, and every human who is not a code owner.
2. **Not on the owner's own pull request.** A code owner's resolution does not count on a pull
   request that they opened, as GitHub never lets an author approve their own. The author is
   the account that GitHub reports as the pull request's author, matched without regard to case.
   When the pull request's author cannot be read, no code owner's resolution counts.
3. **The code owners come from the base branch.** They are the users that `.github/CODEOWNERS`
   on the base (`main`) names. A CODEOWNERS that only the PR's head changes grants nothing.
   A team entry (`@org/team`) names no one, because the gate does not ask GitHub who is in a
   team. That fails closed. The ratchet reads the CODEOWNERS of the base it judges, the first
   parent of the merge that `guardrails` observed, which is `main` as it was then. The reviewer
   app reads `main`'s CODEOWNERS when it runs. An owner added to `main` in between counts for the
   app before the ratchet, which fails closed; an owner removed counts for the ratchet until
   the next `guardrails` run, and no longer for the app, which opens the thread again.
4. **The resolver is the account that GitHub reports** in the thread's `resolvedBy`, never a
   name in any text. An app is never a code owner, even if CODEOWNERS names it.
5. **The reviewer app leaves a code owner's resolution standing,** except as point 2 says. Its
   next run does not open that thread again and does not count it as open. It still opens again
   a thread that anyone else resolved.

## Enforcement

- `xtask/src/ratchet/review.rs` (`may_resolve`, `thread_problems`, with the PR's author from
  the pull request the gate reads) and `xtask/src/ratchet.rs`
  (`review_gate`, which reads the base tree's CODEOWNERS), with tests in that module and in
  `xtask/tests/ratchet.rs`. The last of these also covers a CODEOWNERS that only the head
  changes, and a base without one.
- `xtask/src/review.rs` (`unsettled`) and `xtask/src/review/forge.rs` (`OpenThread::resolver`)
  for point 5. `review.yml` runs them from `main`'s checkout, so the trust comes from `main`'s
  CODEOWNERS.

## Consequences

- This loosens a safeguard slightly. The safety argument: besides the reviewer app, only an
  account that the base's CODEOWNERS names, and whose approval already merges protected paths, can
  settle a finding, and only one that the reviewer app raised. Point 2 keeps the author out, as GitHub keeps them from approving
  their own pull request; the accepted gap below is the one case where an owner whose approval
  GitHub refuses can still settle a finding. Agents that work on this repository act as
  the bot (`docs/operations/github-setup.md`, step 6), and a resolution by `nami-agent[bot]`
  still fails. A PR cannot add an owner,
  because the owners are read from the base, by the base's binary: `ratchet` builds the base's
  binary and runs no head code (ADR-0022).
- **One agent acts under the code owner's login:** their approver, for two things only, the
  approval of a head and the label `changes-tests` (ADR-0033, point 7). Resolving a thread is
  not one of them. The gate would count its resolution as the owner's, since GitHub cannot tell
  the two apart: no mechanism prevents it.
- Owners are matched by login, as `owner_approved` already matches them. If an owner's account
  is renamed or deleted, a new account can take the old login and would count as that owner.
  Take a renamed or deleted owner out of CODEOWNERS at once.
- **A resolution holds across later pushes,** an owner's as the reviewer app's own already
  does; an approval does not, as a push dismisses it. This is acceptable because no head merges
  without an approval of that head ("approve the last push"), and the reviewer app approves a
  head only after reviewing its whole diff with every earlier thread fixed or settled; each
  blocking finding of that review is a new thread. So a resolution settles only the thread it
  was given on. A code owner who resolves a thread takes on that finding: the app does not open
  that thread again or show it to its model, but a later review that finds the same problem
  raises it as a new thread.
- **Accepted gap: the owner as the last pusher.** "Approve the last push" (ADR-20261129-0635)
  also refuses the approval of a code owner who pushed the head of someone else's pull request.
  Point 2 covers only the author, so that owner's resolution still counts, and the reviewer app
  stops showing that thread to its model. Accepted, because agents push their own branches: the
  case needs an owner to push to an agent's pull request and then resolve its findings, which
  the owner then answers for. The gap reaches any head such an owner pushed, rule code and
  protected paths included: a finding they settle stops blocking the reviewer app's approval
  of that head, and only a later review that raises it again blocks. Proposed by the
  supervisor and decided by the maintainer on this ADR's pull request.
- **Any code owner settles any thread.** An owner's resolution is not matched to the paths
  that CODEOWNERS gives that owner. Today it names one owner for every owned path; before a
  second owner is added, match the thread's path to the owner's lines, or keep this rule.
- **A resolution alone starts no `ratchet` run.** No workflow can trigger on a resolved
  thread (ADR-20261129-2041). A code owner who resolves a thread submits a review after it,
  a Comment is enough, and `ratchet-review.yml` then judges the head again (#142).

## Alternatives considered

- **Keep the rule and use the admin bypass.** That is what #130 did. It skips every other
  check as well, and it gets used more and more.
- **Let the code owner's approval stand in for open threads.** An approval says the PR is good
  as a whole. A resolution names the thread, so it records which finding the owner settled.

## Evidence

- #130: `ratchet` failed on a thread resolved by `cxkoda`, and merged with an admin bypass.

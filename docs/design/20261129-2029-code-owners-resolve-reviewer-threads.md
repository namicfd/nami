# ADR-20261129-2029: A code owner may resolve the reviewer app's threads

- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0022 (the review gate: "every review thread that the app opened is resolved, and
  resolved by that app"), ADR-20261129-0635 (point 4: "Only the reviewer resolves its threads")
- Summary: A thread of the reviewer app counts as resolved when the app or a code owner
  resolved it. The code owners come from the base branch's `.github/CODEOWNERS`, never the PR's
  head; a team entry names no one. Anyone else's resolution, the agents' app included, still
  fails the `ratchet` check, and the app opens that thread again.

## Context

ADR-0022 lets only the reviewer app resolve its own threads, so that an agent cannot clear a
finding by resolving it. On #130 the maintainer resolved a `nami-reviewer[bot]` thread that they
had already settled. The required `ratchet` check then failed with "a review thread on
docs/design/20261129-1613-merged-adrs-are-in-force.md was resolved by cxkoda, not by
nami-reviewer[bot]", and the PR needed an admin bypass. The code owner is the final authority on
every PR (ADR-0008). A rule that the owner cannot settle without a bypass only teaches bypasses.

The maintainer decided on 2026-11-29 that a code owner's resolution should count.

## Decision

1. **The reviewer app or a code owner resolves the app's threads.** The ratchet's review gate
   accepts a thread that either resolved. Every other account fails it: `nami-agent[bot]`,
   every other app, and every human who is not a code owner.
2. **The code owners come from the base branch.** They are the users that `.github/CODEOWNERS`
   on the base (`main`) names. A CODEOWNERS that only the PR's head changes grants nothing.
   A team entry (`@org/team`) names no one, because the gate does not ask GitHub who is in a
   team. That fails closed.
3. **The resolver is the account that GitHub reports** in the thread's `resolvedBy`, never a
   name in any text. An app is never a code owner, even if CODEOWNERS names it.
4. **The reviewer app leaves a code owner's resolution standing.** Its next run does not open
   that thread again and does not count it as open. It still opens again a thread that anyone
   else resolved.

## Enforcement

- `xtask/src/ratchet/review.rs` (`may_resolve`, `thread_problems`) and `xtask/src/ratchet.rs`
  (`review_gate`, which reads the base tree's CODEOWNERS), with tests in that module and in
  `xtask/tests/ratchet.rs`. The last of these also covers a CODEOWNERS that only the head changes.
- `xtask/src/review.rs` (`unsettled`) and `xtask/src/review/forge.rs` (`OpenThread::resolver`)
  for point 4. `review.yml` runs them from `main`'s checkout, so the trust comes from `main`'s
  CODEOWNERS.

## Consequences

- This loosens a safeguard slightly. The safety argument: a code owner's resolution grants no
  more than the owner's approval, which already merges protected paths and settles what the
  ratchet cannot prove. Agents never act with a human's credentials
  (`docs/operations/github-setup.md`, step 6), so an agent cannot resolve a thread as a code
  owner. Its own resolution, as `nami-agent[bot]`,
  still fails. A PR cannot add an owner, because the owners are read from the base, by the
  base's binary: `ratchet` builds the base's binary and runs no head code (ADR-0022).
- A code owner who resolves a thread takes on the finding. The reviewer app does not check it
  again.
- **Known gap:** `ratchet-review.yml` does not count a code owner's thread resolution as an
  event that can change the gate, so that resolution starts no `ratchet` run. Until it does,
  re-run the latest `guardrails` run for the head (ADR-0023); #142 tracks the fix.

## Alternatives considered

- **Keep the rule and use the admin bypass.** That is what #130 did. It skips every other
  check as well, and it gets used more and more.
- **Let the code owner's approval stand in for open threads.** An approval says the PR is good
  as a whole. A resolution names the thread, so it records which finding the owner settled.

## Evidence

- #130: `ratchet` failed on a thread resolved by `cxkoda`, and merged with an admin bypass.

# ADR-20261203-1937: The reviewer app never approves a pull request labelled `changes-results`

- Date: 2026-12-03
- Deciders: maintainer
- Amends: ADR-20261129-0635 (Decision 1: "for every PR that it reviews" and the output-bits
  sentences; the Enforcement bullet "No mechanism yet"; the first Consequence, that a PR that
  touches no owned path merges with no human once the app approves; and the known gap "Output
  bits")
- Summary: The CI review still reviews a pull request labelled `changes-results` and posts its
  findings, but always as a `COMMENT` that says the label waits for a human: the reviewer app
  never approves it, so a code owner does. Labelling such a pull request is still the
  `determinism-hash` task's job.

## Context

ADR-0008 says that a pull request that changes output bits waits for a human, whatever paths it
touches. ADR-20261129-0635 made the reviewer app's approval stand in for a human's on every
pull request it reviews, and recorded that this rule had no mechanism: the `determinism-hash`
task (guardrails plan), which labels such a pull request `changes-results`, had not landed, and
`cargo xtask review` read no labels. The maintainer accepted that gap on 2026-11-29, because no
solver output exists before M0's `m0-time-loop` and `m0-cli`, and asked that #102 close the
reviewer's half before M0's tasks that change solver output.

## Decision

1. **A pull request labelled `changes-results` gets no approval from the reviewer app.**
   `cargo xtask review select` and `post` read the pull request's labels with the workflow's
   token, and match the name in any case, as GitHub does. Such a pull request by a trusted
   author is still reviewed by the model, and `post` handles it as any other: it opens again
   and resolves threads as usual, and posts each blocking finding as a thread. It always posts
   a `COMMENT`, never an `APPROVE`. When nothing blocks, the review's verdict reads
   "**Not approved** `<head>`: the CI review found nothing blocking", and every held verdict
   adds that the label waits for a human's approval (ADR-0008). A code owner approves it.
2. **A held review is a verdict.** It judged the head, so the next head's review may be a delta
   on it (ADR-20261202-0631).
3. **`post` reads the labels again,** in its own read of the pull request after `select`'s
   and the model's run, not when `ci` finished, so a label added while the model ran still
   holds the approval back.
4. **ADR-20261129-0635, Decision 1.** Read "for every PR that it reviews" as "for every PR
   that it reviews, except one labelled `changes-results`". Read the sentences from "**ADR-0008's rule that a PR that
   changes output bits waits for a human has no mechanism yet:**" to the end of the point as:
   "The reviewer app never approves a pull request labelled `changes-results`
   (ADR-20261203-1937). What labels such a pull request is the `determinism-hash` task, which
   has not landed; until it does, the author applies the label." AGENTS.md (Workflow) says
   only that such a change "is labelled `changes-results` and waits for a human"; that the
   author applies the label until `determinism-hash` lands is this ADR's decision.
5. **ADR-20261129-0635, Consequences.** Read the first one as "A PR that touches no owned
   path, and the `bot/passes` PR, merge with no human once the app approves, unless the PR is
   labelled `changes-results`: that one waits for a code owner (ADR-20261203-1937)."
6. **ADR-20261129-0635, Enforcement and known gaps.** The bullet "**No mechanism yet** for the
   output-bits rule of Decision 1" and the known gap "**Output bits**" no longer hold. The gaps
   that remain are this ADR's, below.

## Enforcement

- `cargo xtask review` (`xtask/src/review.rs`, `HOLD_LABEL`): `select` reports a labelled pull
  request as held, `post` reads the labels again, and `decide` posts a held review as a
  `COMMENT`. Both also hold a pull request whose diff against its base changes the
  determinism hashes, `crates/solver/determinism.txt`, whatever its labels (#636), so the
  approval of such a pull request does not depend on the label staying on. An assertion in `post`, on the event it is about to post, refuses to approve
  a held one on any path.
- The tests in `xtask/src/review/tests.rs`: a labelled pull request is selected as held and
  never approved, by `decide` and end to end through `post`, while the same pull request
  without the label is approved; `post` follows a label added or removed after `select`'s
  read; a pull request that changes the hashes is held without the label, by `select` and
  through `post`, also when the label is removed after `select`'s read, while one that
  changes another file is approved; and in `xtask/src/review/forge.rs`, a pull request whose
  labels cannot be read is an error, never "no labels".
- The label itself: `ci`'s job `results label` (`.github/workflows/ci.yml`, #634) labels a
  pull request that changes `crates/solver/determinism.txt` before `ci` completes, and the
  gate's determinism hash fails a pull request whose hashed bits moved until it changes that
  file.

## Consequences

- Every pull request labelled `changes-results` waits for a code owner's approval, as ADR-0008
  says, whatever paths it touches. Its CI review still runs and costs the same, so the human
  reads the review's findings before approving.
- **Known gaps:**
  - **Only the hashed bits are seen.** The hashes cover the canonical problem set. A change of
    output bits that moves none of them leaves `crates/solver/determinism.txt` as it is, so
    nothing holds it but a label that its author applies; the sampled audits of ADR-0008 are
    the check there.
  - **A label added by hand after the approval withdraws nothing.** GitHub keeps an approval
    when a label is added, and adding one starts no review. `results label` runs inside `ci`,
    so its label is on the pull request before the review starts.
  - **Removing a label applied by hand.** An account that may edit a pull request's labels can
    remove it, and the next review then approves. That is a deliberate act against the check,
    so a note (ADR-20261202-1638). It no longer releases a pull request that changes the
    hashes: `select` and `post` hold that one on its diff (#636).

## Alternatives considered

- **No model review for a labelled pull request** (`select` gives `none`). The human would
  lose the review's findings, and the CI review would not run on the pull requests whose
  numbers matter most.
- **`REQUEST_CHANGES` instead of `COMMENT`.** It would block the merge even after a code owner
  approved, until the app dismissed it. `COMMENT` leaves the decision to the human.
- **A new verdict start, such as "Held".** `scope::reviewed_heads` would have to learn it, for
  no gain: "Not approved" is true, and the body says why.

## Evidence

- #102, filed from #101's CI review, which found that the output-bits rule had no mechanism.
- ADR-20261129-0635, Decision 1 and its known gap "Output bits".

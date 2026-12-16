# ADR-20261216-1622: The reviewer app holds a pull request that changes the hashes, label or not

- Date: 2026-12-16
- Deciders: maintainer
- Amends: ADR-20261203-1937 (Decision 1, point 3, the first Enforcement bullet and the known gap
  "Removing the label"), ADR-20261209-2357 (point 4 and the known gap of its Consequences)
- Summary: `cargo xtask review select` and `post` hold the reviewer app's approval of a pull
  request whose diff against its base changes or renames away `crates/solver/determinism.txt`,
  whatever its labels, as they hold one labelled `changes-results`; removing the label by hand
  no longer releases such a pull request (#636).

## Context

ADR-20261203-1937 made the reviewer app hold its approval of a pull request labelled
`changes-results`. ADR-20261209-2357 recorded that `ci`'s job `results label` applies that label
to every pull request that changes `crates/solver/determinism.txt`, the hashes of the canonical
problem set, and that a label removed by hand stays removed until the next push: the next CI
review then approves the pull request as any other. The gate compares the run's hashes with the
pull request's own committed file, so it cannot see that the label was removed. #636 tracked
the gap, and proposed that the review read the diff itself.

## Decision

1. **The diff holds the approval too.** `cargo xtask review select` and `post` treat a pull
   request whose files, as GitHub lists them against its base, change
   `crates/solver/determinism.txt`, or rename it away, as held, whatever its labels. A held pull
   request is handled as ADR-20261203-1937 says for a labelled one: the model reviews it, `post`
   posts every finding, and always as a `COMMENT`, whose body says that it changes output bits
   and waits for a human's approval.
2. **ADR-20261203-1937, Decision 1.** Read its first sentence, "A pull request labelled
   `changes-results` gets no approval from the reviewer app", as "A pull request labelled
   `changes-results`, or whose diff changes the determinism hashes (ADR-20261216-1622), gets no
   approval from the reviewer app."
3. **ADR-20261203-1937, point 3.** `post` reads the files again, beside the labels, in its own
   read after `select`'s, so a label removed while the model ran releases nothing.
4. **ADR-20261203-1937, Enforcement.** Read its first bullet's "`select` reports a labelled
   pull request as held, `post` reads the labels again" as "`select` reports a labelled pull
   request, or one whose diff changes or renames away `crates/solver/determinism.txt`, as held
   (`is_held`, ADR-20261216-1622), `post` reads the labels and the files again".
5. **ADR-20261203-1937, known gap "Removing the label", and ADR-20261209-2357, point 4 and its
   Consequences.** The gap no longer holds for a pull request that changes the hashes: `select`
   and `post` hold it on its diff. A label applied by hand to a pull request that does not
   change the file can still be removed, and the next review then approves; that is a
   deliberate act against the check, so a note (ADR-20261202-1638).

## Enforcement

- `cargo xtask review` (`xtask/src/review.rs`, `is_held`, with `determinism::HASHES_FILE`):
  `select` and `post` hold a pull request whose changed files name the hashes file as their
  path or as the path they were renamed from (`xtask/src/review/forge.rs`, `previous_filename`).
  The assertion in `post` that a held review is never an `APPROVE` covers it.
- The tests in `xtask/src/review/tests.rs`: a pull request that changes the hashes is held
  without the label, by `select` and through `post`, also when the label is removed after
  `select`'s read, and when the file is renamed away; files whose paths only look like it are
  not held. In `xtask/src/review/forge.rs`, a renamed file keeps its old name, and an old name
  that is not a string is an error.

## Consequences

- A pull request that changes the hashes waits for a code owner whatever happens to its label.
  Its CI review still runs, and its body says why nothing is approved.
- **Known gaps:**
  - **Only the hashed bits are seen.** A change of output bits that moves none of the canonical
    problem set's hashes leaves the file as it is, and is held only by a label that its author
    applies (ADR-20261209-2357, Context).
  - **A label applied by hand** can be removed, as point 5 says.

## Alternatives considered

- **Re-apply the label in `select`.** It would need a token that may write labels in the review
  workflow's read job, for nothing that holding the approval does not already give.
- **Leave the gap until the next push.** That is ADR-20261209-2357's reading, which #636 asked
  to close; the diff is already read by `post`, so closing it costs one read in `select`.

## Evidence

- #636, the gap of a label removed by hand, filed from #634.
- ADR-20261209-2357, point 4, which recorded it.

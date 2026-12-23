# ADR-20261217-1026: `changes-results` follows the existing hash lines and `RESULTS_VERSION`

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261216-1622 (its Summary, Decision 1, 2, 4 and 5, and its Enforcement),
  ADR-20261203-1937 (Decision 1, as ADR-20261216-1622 reads it, and its Enforcement),
  ADR-20261217-0324 (its Summary, point 3, its Enforcement and its first Consequence),
  ADR-20261209-2357 (its Summary, points 1 and 3, and its Context's account of `results label`)
- Summary: `ci`'s job `results label` labels a pull request `changes-results`, and
  `cargo xtask review` holds the reviewer app's approval of it whatever its labels, only when it
  changes, removes or renames a hash line that `main`'s `crates/solver/determinism.txt` has,
  removes that file, or changes the line that declares `RESULTS_VERSION` in
  `crates/solver/src/output.rs`. A new problem's line, an edited comment or a moved line alone
  needs no label and no human.

## Context

ADR-20261209-2357 recorded that `results label` labels every pull request that changes
`crates/solver/determinism.txt`, and ADR-20261216-1622 made `cargo xtask review select` and
`post` hold such a pull request on its diff, label or not. ADR-20261217-0324, point 3, kept the
label on every change of the file, a new problem's line or an edited comment included, while it
ruled that only a change of an existing hash line bumps `results_version`.

So a pull request that adds a canonical problem, and moves no bit of an existing one, carries
the label and waits for the code owner on that account, as #926 did and #960 does. Its existing
hashes and `RESULTS_VERSION` show that no result anyone already relied on moved. The maintainer
asked, on 2026-12-17 (relayed by the Chief of Staff, red-tape review, item A), that the label
fire only when a line that exists on `main` changes or is removed, a rename counting as a
change, or when `RESULTS_VERSION` changes, and that a new line alone need no label. This ADR
records that request (ADR-20261129-1613, point 1). It is a deliberate loosening; everything else
stays as strict as it was.

**It reverses a recorded ruling.** On #930 the code owner ruled that the label job stays as it
is, and ADR-20261217-0324 recorded that ruling, in its point 3 and in its alternative "Label
only the pull requests that change an existing line". This ADR reverses it. The request reached
this ADR through the Chief of Staff, not on #930 or on this pull request, so its record is the
code owner's confirmation, to be posted on this pull request, and their approval of it.

## Decision

1. **What changes results.** A pull request changes results, for `results label` and for the
   reviewer app's hold, when any of these holds:
   - a hash line of `main`'s `crates/solver/determinism.txt` (a line that is neither blank nor
     a comment) is no longer in the pull request's file word for word: its hash changed, the
     line was removed, or its problem was renamed;
   - the file was removed or renamed away;
   - a line that declares `RESULTS_VERSION` (holds `const RESULTS_VERSION`) in
     `crates/solver/src/output.rs` changed, was removed or was added, or that file was removed
     or renamed.

   A new hash line, an edited comment or blank line, or a line moved within the file, alone,
   does not change results.
2. **`results label`.** `ci`'s job labels a pull request `changes-results` when its test merge
   changes results against its first parent, `main`'s tip, by point 1. It still builds and runs
   none of the pull request's code, and only adds the label. A file that `main` lacks fails the
   job. This replaces ADR-20261217-0324, point 3 ("labels every pull request that changes
   `crates/solver/determinism.txt`"), and ADR-20261209-2357, points 1 and 3 ("labels any
   change to `crates/solver/determinism.txt`" and "including one that moves no bits").
3. **The reviewer app's hold.** `cargo xtask review select` and `post` hold a pull request, label
   or not, when its diff against its base, as GitHub lists its files, changes results by point
   1, read from the patch that GitHub sends: a removed hash line that the patch does not add
   back holds it, and so does a removed or added line that declares `RESULTS_VERSION` that the
   patch does not match. A file of the two that GitHub sends no patch for holds it, as does a
   rename from or into either. In ADR-20261216-1622, read "change
   `crates/solver/determinism.txt`, or rename it away" (Decision 1), "changes the determinism
   hashes" (Decision 2) and "changes or renames away `crates/solver/determinism.txt`"
   (Decision 4) as "changes results (ADR-20261217-1026, point 1)". In ADR-20261203-1937,
   Decision 1, as ADR-20261216-1622 reads it, read "whose diff changes the determinism hashes"
   the same way.
4. **The label still holds.** A pull request labelled `changes-results`, by the job or by hand,
   is held as before (ADR-20261203-1937). ADR-20261216-1622, point 5, now reads: a label on a
   pull request that does not change results by point 1 can be removed by hand, and the next
   review then approves; that is a deliberate act against the check, so a note
   (ADR-20261202-1638).
5. **The Enforcement, Context and Summary passages.** ADR-20261216-1622, Enforcement: read
   "hold a pull request whose changed files name the hashes file as their path or as the path
   they were renamed from" as "hold a pull request whose changed files change results by point 1".
   ADR-20261217-0324, Enforcement: read "Point 3: the `results label` job in
   `.github/workflows/ci.yml`, unchanged" as "Point 3: the `results label` job, as
   ADR-20261217-1026 changes it". ADR-20261209-2357, Context: its account that the job labels
   "when that file changed" describes the job before this ADR; it now labels by point 2.
   The Summaries still state the old rule: read ADR-20261217-0324's "though the `results label`
   job still labels the pull request `changes-results`" as "and the `results label` job no
   longer labels it (ADR-20261217-1026)", and its first Consequence's "and still waits for a
   human through `changes-results`" as "and needs no label (ADR-20261217-1026)".
   In ADR-20261209-2357's Summary, read "changes `crates/solver/determinism.txt`" as "changes
   results (ADR-20261217-1026, point 1)", and in ADR-20261216-1622's, read "changes or renames
   away `crates/solver/determinism.txt`" the same way.

## Enforcement

- Point 2: `.github/workflows/ci.yml`, job `results label`. The test
  `the_results_label_follows_the_existing_hash_lines_and_results_version` in
  `xtask/tests/workflows.rs` runs its script on a test merge in a scratch repository with a
  fake `gh`: it labels a changed hash, a removed line, a renamed problem, a removed file, a
  bumped, removed or added declaration of `RESULTS_VERSION` and a removed source file, and does
  not label no change, a new line, an edited comment, a moved line, or another line of
  `crates/solver/src/output.rs`. `ci_gate_reruns_the_determinism_hash` still pins the job's
  shape.
- Point 3: `cargo xtask review` (`xtask/src/review.rs`, `is_held`). The tests
  `only_a_change_of_an_existing_hash_line_holds` and `a_change_of_results_version_holds` in
  `xtask/src/review/tests.rs` cover the same cases through `select` and `post`, a missing patch
  and a rename included. The tests of ADR-20261216-1622 still hold: a changed line held
  without the label, also when it is removed after `select`'s read, and a rename away.
- Point 4: the label tests of ADR-20261203-1937, unchanged.

## Consequences

- A pull request that only adds a canonical problem merges on the reviewer app's approval
  when it touches no protected path. It keeps `RESULTS_VERSION`, as
  ADR-20261217-0324 already said.
- **Known gaps:**
  - **A new problem's first hash is seen by no human through the label.** A pull request that
    changes solver code on a path no existing problem runs, and adds the problem that runs it,
    changes bits that no existing line covers; it is not labelled. Before this ADR the label
    caught it through the new line. The reviewer still reviews the change, and the existing
    hashes still hold everything they covered (ADR-20261209-2357; the registry's
    `determinism-hash` row).
  - **The two readings compare different bases.** `results label` compares the test merge with
    `main`'s tip; the review reads GitHub's diff against the merge base. A line that `main`
    added after the branch was cut is in neither the branch's diff nor lost from the merge, so
    both agree on it.
  - **Only the hashed bits are seen,** as ADR-20261216-1622 recorded.

## Alternatives considered

- **Keep the label on every change of the file,** ADR-20261217-0324, point 3, as the code
  owner ruled on #930. The maintainer has since asked to narrow it: a new problem's line moves
  no result that anyone relied on, and the existing lines and `RESULTS_VERSION` show that.
- **Run `cargo xtask` in `results label`.** One parser for both readings, but the job holds a
  token that may write to pull requests and must run none of the pull request's code; git and
  grep on two trees need no build.
- **Read the files' contents at base and head in the review,** instead of the patch. Two more
  reads per file for what the patch already says; a missing patch holds, so the review fails
  closed.

## Evidence

- The maintainer's request of 2026-12-17, relayed by the Chief of Staff (red-tape review,
  item A). It has no record a code owner can check yet: the code owner's confirmation is to be
  posted on this ADR's pull request.
- #930 and ADR-20261217-0324, whose ruling, that the label job stays as it is, this ADR
  reverses.
- #926 and #960, which add canonical problems, keep `RESULTS_VERSION` and were labelled.

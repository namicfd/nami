# ADR-20261210-0018: task-model's tests run its claims listing against a stand-in for git

- Date: 2026-12-10
- Deciders: maintainer
- Amends: ADR-20261207-0532 (Consequences, the item "`task-model`'s own tests run no program")
- Summary: The claims listing takes the git program it runs; task-model's own tests pass a
  shell script that stands in for git, by its path, so they test the code that runs git.

## Context

ADR-20261207-0532's Consequences say: "`task-model`'s own tests run no program: under Bazel
they get an empty `PATH` (ADR-20261206-1406). The claims listing runs git, so it is tested
through xtask's tests (`xtask/tests/task_claims.rs`), which get the pinned git." cargo-gamma
judges a mutant only by the tests of its own package, so the nightly never ran a test that
reaches task-model's code that runs git, and 39 of its mutants survived (issue #708). The
code owner chose real coverage through fake programs or an injectable seam, with no new
skips. Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261207-0532, Consequences, the item on task-model's tests.** Read it as:
   "`task-model`'s own tests get an empty `PATH` under Bazel (ADR-20261206-1406). The claims
   listing runs the git program that its caller names (`Checkout`): xtask names the `git` on
   `PATH` and is tested with it (`xtask/tests/task_claims.rs`), which gets the pinned git;
   task-model's own tests name a shell script that stands in for git, by its path
   (`task-model/tests/claims_git.rs`), which runs on `/bin/sh`, a base program."

## Enforcement

No new mechanism. The tests in `task-model/tests/claims_git.rs` run the listing, `fetch` and
`read_claim` against the stand-in, and xtask's tests keep running them with the pinned git.

## Consequences

- The nightly's cargo-gamma runs judge task-model's code that runs git by task-model's own
  tests.
- The rest of ADR-20261207-0532 stands. Its item on re-exports holds: the claims listing is a
  re-export of `task-model`'s (`xtask::task::claims`), and xtask's code and tests use it
  through that re-export, passing `claims::checkout(root)`, which names the `git` on `PATH`.
  An app still gets no general git plumbing.

## Alternatives considered

- **Let xtask's tests judge task-model's mutants in the nightly, or move the code that runs
  git into xtask,** the two fixes that issue #708 proposed. The code owner chose real coverage
  through fake programs or an injectable seam instead.

## Evidence

- Issue #708, and the code owner's decision on it.
- `cargo gamma run --nextest -p task-model --file task-model/src/claims.rs`: 162 mutants, 162
  killed, against 39 survivors before.

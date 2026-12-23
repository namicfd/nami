# ADR-20261222-1353: Fewer code-owned paths, and one required approval

- Date: 2026-12-22
- Deciders: maintainer
- Summary: The code owner approves policy, CI, agent configuration, manifests and pins, references,
  stored expectations, the expect budget, the trust rule, the token crate and the ratchet's own
  code. The rest of `xtask/`, `task-model/`, `lints/`, `bazel/`, the `justfile` and the root Bazel
  files have no owner: they merge on the checks and the reviewer app's approval. The ruleset
  requires one approval. A task names the approvals its PR will need.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the lists of older ADRs leave out the deleted
  ones
- Changed: 2026-12-23, #1178, ruled by the maintainer: Amends is gone and point 4 lists no items,
  since the ADRs that they named now say it themselves

## Context

ADR-0008 and ADR-0015 put every guardrail behind the code owner's approval, and later ADRs added the
Bazel build and `task-model/`. Most pull requests here touch the tooling, so most waited for the
maintainer, whatever they changed. ADR-0022 freed only the rule paths.

The maintainer ruled on 2026-12-22 (ruling 5 of that day's simplification order) that fewer paths wait
for them, with 1 required approval in the ruleset. Their list is points 1 and 2. The same ruling
narrows the label `changes-tests`, which another pull request does.

## Decision

1. **These paths have a code owner, and no others:**
   - `AGENTS.md`, `CLAUDE.md`, `docs/design/`, `docs/TIGER_STYLE.md` and `docs/operations/`;
   - `.github/` and `.claude/`;
   - every `Cargo.toml`, `Cargo.lock` and `build.rs`, and `MODULE.bazel` with its lock;
   - every `rust-toolchain.toml`, `clippy.toml`, `rustfmt.toml`, `deny.toml` and `.cargo/`, and
     the root's `.config/`;
   - `crates/reference/`, `tools/`, `ndf`'s fixtures, and the apps' golden files with their
     comparison, `apps/<name>/tests/golden.rs` (ADR-20261222-0830);
   - `xtask/expect-budget.txt`, `xtask/src/issue/trust.rs`, and `xtask/agent-token/` except its
     tests;
   - the ratchet's own code: `xtask/src/ratchet.rs`, `xtask/src/ratchet/`,
     `xtask/tests/ratchet.rs` and `xtask/fixtures/ratchet/`.

   A manifest under a rule path stays as it is: no owner by its path, and only a code owner's
   approval settles it in the ratchet (ADR-0022, point 1).
2. **The rest of the tooling has no owner:** the rest of `xtask/`, `task-model/`, `lints/`,
   `bazel/`, the `justfile` and the other root Bazel files. A pull request that changes them merges
   on the required checks and the reviewer app's approval of its head. A change that loosens a check
   still needs a policy ADR, which is in `docs/design/` and so waits for the code owner.
3. **These paths are not rule paths.** `RULE_PATHS` in `xtask/src/ratchet/scope.rs`, the lines
   without an owner in `.github/CODEOWNERS`, and the proof for them are unchanged. The trusted core
   of ADR-0022 is still what the ratchet does not vouch for. It is no longer all code-owned.
4. **Where an ADR rests on the review of a path that point 2 frees,** that review is the reviewer
   app's, not the code owner's.
5. **The ruleset of `main` requires one approval,** up from none. "Approve the last push" already
   asked for one from someone other than the last pusher, so no pull request waits for more than
   before. The count states it directly, now that this approval is all that holds most of the
   tooling.
6. **A task's section in `plan.md` names the approvals its pull request will need,** in prose. It is
   no field of `tasks.json`.

## Enforcement

- Points 1 to 3: `.github/CODEOWNERS`, which GitHub applies from the base branch. In
  `xtask/src/pull_request.rs`, `real_codeowners_protects_the_documented_paths` checks a path of each
  kind in point 1, and `real_codeowners_leaves_the_rest_without_an_owner` one of each in point 2.
  `real_codeowners_unowns_exactly_the_rule_paths` and `the_real_codeowners_is_the_ratchets_flip`
  still hold the owner-less lines to the ratchet's rule paths.
  `real_codeowners_protects_the_custom_build_files` is deleted: it held what point 2 ends.
- Point 2, that a loosening comes with its ADR: review only, by the tigerstyle reviewer's list
  (`.claude/agents/tigerstyle-reviewer.md`) and the CI review.
- Point 5: the maintainer's setting. `docs/operations/github-setup.md`, step 3, has the value and
  the command that prints it. Nothing in the repository checks it.
- Point 6: review only.

## Consequences

- Fewer pull requests wait for the maintainer (Evidence).
- **A narrowed check can now merge without the maintainer, if the reviewer app misses it** and the
  pull request does not declare it. That holds for all of point 2, and so for the following, some
  of which CI runs in the pull request's own copy (ADR-0015):
  - the walk and the allow-lists in `xtask/src/tidy.rs`, and the tidy rules outside the rule paths;
  - `test-integrity` and `check-pr`;
  - the review's own code, with the hold on changed output bits (`is_held` in
    `xtask/src/review.rs`), and `xtask/src/determinism.rs`, which computes the hashes;
  - the code that CI runs with an app's token: `cargo xtask review post` (`NAMI_REVIEW_TOKEN`)
    and `queue failed` (`NAMI_FILING_TOKEN`);
  - `xtask/src/issue.rs`, which applies the trust rule of `xtask/src/issue/trust.rs`; that file
    keeps its owner;
  - the `CODEOWNERS` parser in `xtask/src/pull_request.rs`, which the ratchet uses too;
  - the list of packages that the dylint lints skip, `SKIPPED` in `xtask/src/dylint.rs`;
  - the gate's scripts in `bazel/`, and the Bazel build files that may switch a test off.
- **Code that runs on the maintainer's machine can merge without them.** The committed hooks, `just`
  and `bazel/*.sh` run `xtask/`, the `justfile` and `bazel/`. The sandbox and the tripwire of
  ADR-0032 stay; the code owner's look at the committed change goes.
- **The ratchet asks for more on a mixed pull request.** One that edits rule code and also changes,
  say, `xtask/src/tidy.rs` used to pass on the ground that the owner reviews it anyway. Now `ratchet`
  gives no verdict on it until the reviewer app or a code owner approves the head, as for an edit
  alone.
- To give a path its owner back, add its line to `.github/CODEOWNERS`, before the rule paths.

## Alternatives considered

- **Keep an owner on all the code that judges pull requests,** `test-integrity`, `check-pr` and the
  review included. The review of 2026-12-22 replayed that wider list: it caught no loosening that the
  list without judge code missed. The ruling keeps the ratchet's.
- **Make the freed paths rule paths.** Rejected: the ratchet proves a rule path's change against
  cases, and this code has none.
- **Lines without an owner for the freed paths.** Not needed: a path that no line names has no owner.
  `parse_codeowners` keeps refusing an owner-less line that is not a rule path.

## Evidence

- **Replay of the lists** on the 184 commits on `main` from 2026-12-10 to 4ca84509, each one merged
  pull request: 117 touch a path that had an owner, and 85 touch one that still has. 63 of the 85
  change a policy ADR, `.github/`, `.claude/`, a manifest or pin, or a reference.
- **The review of 2026-12-22** read 172 pull requests merged in that time and found 21 that loosened a
  check or made a policy choice. With an owner on policy text, CI, `.claude/`, manifests, references
  and goldens, all 21 still reached the maintainer, with or without the judge code. Twelve days is a
  short sample.

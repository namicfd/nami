# ADR-20261222-1353: Fewer code-owned paths, and one required approval

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0008 ("Always requires human approval": the guardrails), ADR-0015 (Consequences: the
  code owner's review of the `justfile` and `xtask/`), ADR-0022 (point 1: the trusted core stays
  code-owned; Consequences: the workspace rules stay with the owner), ADR-20261204-0428 (point 5:
  a new workspace rule waits for the owner), ADR-20261204-1031 (points 3 and 4: the shared Bazel
  files are protected), ADR-20261207-0532 (point 3: `task-model/` is a protected path). And the
  items that point 4 lists, of ADR-0001, ADR-0006, ADR-0018, ADR-0020, ADR-0021, ADR-0023,
  ADR-0032, ADR-20261129-1827, ADR-20261203-0900, ADR-20261203-0937, ADR-20261204-1031,
  ADR-20261204-1907, ADR-20261204-1926, ADR-20261205-1627, ADR-20261205-1700, ADR-20261205-1758,
  ADR-20261206-1451, ADR-20261206-1902, ADR-20261207-0532, ADR-20261215-1734, ADR-20261217-0001,
  ADR-20261217-0002, ADR-20261217-0159 and ADR-20261217-1032
- Summary: The code owner approves policy, CI, agent configuration, manifests and pins, references,
  stored expectations, the expect budget, the trust rule, the token crate and the ratchet's own
  code. The rest of `xtask/`, `task-model/`, `lints/`, `bazel/`, the `justfile` and the root Bazel
  files have no owner: they merge on the checks and the reviewer app's approval. The ruleset
  requires one approval. A task names the approvals its PR will need.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the lists of older ADRs leave out the deleted
  ones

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
4. **Where an ADR rests on the code owner's review of a path that point 2 frees, read the reviewer
   app's review.** The items are in Enforcement, unless noted:
   - ADR-0001, ADR-0006, ADR-0018 and ADR-20261129-1827: CODEOWNERS on `xtask/`, and on `lints/`;
   - ADR-0020 (point 5) and ADR-0021 (Consequences): that every guardrail pull request waits for the
     code owner;
   - ADR-0023: CODEOWNERS on `xtask/`, of which the token crate and the trust rule keep their owner;
   - ADR-0032 (the edits that could later run outside the sandbox): that a committed change to `xtask/` or the `justfile` waits for a code owner;
   - ADR-20261203-0900 (point 1), ADR-20261203-0937 (the test `xtask/tests/workflow_runners.rs`),
     ADR-20261204-1926 (CODEOWNERS), ADR-20261205-1700 (point 3) and ADR-20261217-0001 (points 3
     and 5: `xtask/src/determinism.rs`): `xtask/`;
   - ADR-20261217-0002 (point 4): that a name added to the lints' skip list, `SKIPPED` in
     `xtask/src/dylint.rs`, needs the code owner;
   - ADR-20261204-1031 (points 3 and 4), ADR-20261204-1907, ADR-20261205-1627 (point 1),
     ADR-20261205-1758 (points 1 to 5) and ADR-20261206-1902 (points 1 and 2): `bazel/`,
     `.bazelrc` and the build files that `build-file-form` exempts;
   - ADR-20261207-0532 (point 3): `task-model/`;
   - ADR-20261217-0159 (points 2 and 4): the `justfile`, `bazel/` and `xtask/`.

   ADR-20261206-1451, ADR-20261215-1734 and ADR-20261217-1032 name `/xtask/` as the line that
   covers the token crate or the expect budget. Each now has lines of its own.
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
    and `cargo xtask queue failed` (`NAMI_FILING_TOKEN`);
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

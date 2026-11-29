# ADR-20261129-1054: Added tests need no owner

- Status: Proposed
- Date: 2026-11-29
- Deciders: maintainer
- Amends: ADR-0008 (the protected `xtask/` fixtures), ADR-0015 (the protected paths),
  ADR-0022 (point 1: the unowned paths that the ratchet judges), ADR-0033 (the wording of its
  summary and of point 7's heading: point 7 checks removing and loosening tests, so a new test
  file needs no label)
- Summary: A new file in `xtask/tests/` or `xtask/fixtures/` needs no code owner. A change to a
  file that exists there, or a deletion, a rename included, and any manifest, tool
  configuration or agent instruction there, new or not, waits for a code owner's approval of the head: the required
  `ratchet` check holds it, and the reviewer app's approval does not count. Rule paths below
  them stay ADR-0022's.

## Context

The maintainer wants to approve only the PRs that could loosen a safeguard. `.github/CODEOWNERS`
owns all of `xtask/` apart from ADR-0022's rule paths, so a PR that only adds a test or a
fixture of the tooling waits for them. #114 (`clippy-fixtures`) is the example: 32 new
fixtures in `xtask/fixtures/clippy/` and a new `xtask/tests/clippy_fixtures.rs`.

A new test can only add a check. The way to weaken one is to change or delete the file that
holds it (ADR-0033, Context: test edits are how agents cheat). The `nami-reviewer` app now
approves a PR's head after CI's AI review (ADR-20261129-0635), so an unowned PR merges on that
approval and the required checks.

CODEOWNERS matches paths, so it cannot tell a new file from a changed one. The `ratchet` check
already does what the rest needs (ADR-0022):

- it is required;
- the base's code runs it, so a PR cannot weaken it;
- it compares the base tree with the head tree file by file;
- it reads whether a code owner approved the head commit;
- `ratchet-review.yml` judges again when a code owner reviews.

## Decision

1. **The added-only paths are `xtask/tests/` and `xtask/fixtures/`.** CODEOWNERS leaves them
   without an owner. A rule path below them, today `xtask/fixtures/tidy/`, is judged as
   ADR-0022 says.
2. **A new file there needs no code owner.** It merges like any unowned change: the required
   checks plus the reviewer app's approval of the head.
3. **A change to a file that the base has there, or its deletion, waits for a code owner's
   approval of the head commit.** The reviewer app's approval does not settle it. A rename or a
   move is a deletion plus a new file, so it waits too.
4. **A manifest, build file, tool configuration or agent instruction there waits for a code
   owner's approval of the head even when it is new:** a `Cargo.toml`, `Cargo.lock`,
   `build.rs`, `rust-toolchain` file, `config.toml`, `rustfmt.toml`, `clippy.toml`,
   `deny.toml` or `justfile` (with or without a leading dot), or anything below a `.cargo` or
   `.config` directory. Such a file can switch a
   check off for the files beside it: a new `xtask/tests/rustfmt.toml` with
   `disable_all_formatting = true` would silence `fmt-check` there (review of #120). The same
   holds for agent instructions, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` or anything
   below `.claude`, which Claude Code reads in the directory an agent works in and which are
   protected at the root.
5. **No submodule there without a code owner's approval of the head.** A submodule pointer
   names a commit of another repository, whose files no check here reads.
6. **Everything else in `xtask/`, `.github/` and `.claude/` stays owned**, including the inline
   `#[cfg(test)]` tests in `xtask/src/`.

## Enforcement

- `.github/CODEOWNERS`: no owner for `/xtask/fixtures/` and `/xtask/tests/`. The list is
  `ADDED_ONLY_PATHS` in `xtask/src/ratchet/scope.rs`. `parse_codeowners` (`xtask/src/pr.rs`)
  rejects any other unowned line, and `pr.rs`'s tests check that the file is what
  `scope::flipped_codeowners` gives.
- The `ratchet` check (`changed_tests` in `xtask/src/ratchet.rs`): each changed path below an
  added-only path that exists in the base tree is unproven, with the reason `ChangedTest`. A
  code owner's approval of the head turns it into a note. Without that approval the verdict is
  `no verdict` (exit 2) and the PR cannot merge. The diff is between trees, not git's
  rename-detecting diff, so a rename shows up as a deletion. A path whose name
  `scope::configures_tools` matches is held whether new or not, with the reason `BuildFile`,
  which also only a code owner settles. Names are compared in lower case. An empty directory
  below an added-only path, in the head or in the base, is held the same way
  (`submodule_pointers`): git tracks no directories, so in a checkout an empty one is a
  submodule pointer. Both the observer and the judge look for one before they decide that a PR
  changes no tooling, since a pointer changes no file. The ratchet already refuses symbolic links and two names
  with one key (ADR-0022).
- The note "the code owner's review stands in", for a PR that also changes a path the base's
  CODEOWNERS owns, relies on `main`'s ruleset requiring a code owner's review of such a PR
  (`docs/operations/github-setup.md`, the ruleset's "code-owner review: on").
- Tests: `changed_tests_wait_for_a_code_owner` (`xtask/src/ratchet.rs`) covers a new file, a
  rename, a file that became a directory, a new `rustfmt.toml`, the app's approval and a code
  owner's. `a_changed_tooling_test_needs_the_code_owner` (`xtask/tests/ratchet.rs`) runs the
  whole judge on a changed test, a deleted fixture and a new `rustfmt.toml`, so that it fails
  if the judge stops calling the check.

## Consequences

- **#114 would not need the maintainer.** Its fixtures and its test are new files. Its other
  change deletes a `PLANNED` row in `xtask/src/tidy/registry.rs`. That is a rule-path edit
  (ADR-0022), which the reviewer app's approval of the head settles.
- **It frees no strict-rust task.** Each of the 27 tasks that the plan marks `owner` also
  changes something that stays owned:
  - 11 change `Cargo.toml` or `clippy.toml`: the ten lint tasks and `rustdoc-gate`;
  - 8 others change core code in `xtask/src/` or `crates/reference/`, such as `tidy-naming`
    or `cross-ref`;
  - the last 8 change `rustfmt.toml`, `.github/`, `justfile`, `AGENTS.md` or
    `docs/TIGER_STYLE.md`, such as `miri` or `retag-style-guide`.

  The 6 tasks marked `ratchet` already needed no maintainer. What this ADR changes is that a
  task's added tests and fixtures no longer add to the owner's review on their own.
- **Changing an existing test of the tooling needs one more click than before.** It used to be
  part of the owner's review of an owned PR. It still is. In a PR that touches nothing else
  owned, the agent must now request the owner's review, as for a rule-path edit.
- **Known gaps, left to the AI review:**
  - **Runtime side effects.** Each file in `xtask/tests/` is its own crate, so a new test
    cannot change another test's code. But at run time it could write into the tree or into a
    path that another test reads.
  - **A harness that reads a whole directory.** A new fixture is one more case only if the
    harness treats it that way. A file that a harness reads as configuration, or one whose
    name collides with what the harness generates, could change existing cases. The tidy
    fixtures are a rule path, so the ratchet proves their cases, but the tidy harness
    (`xtask/src/tidy/fixtures.rs`) is owned core, and a code owner reviews any change to it.
    #114's clippy harness rejects a fixture for a lint that nobody configures.
  - **An acceptance test that does not do the work.** A new test can take the name that a
    task's acceptance list gives, such as `xtask::workflows::...`, and pass without testing
    anything. The same gap already exists in `crates/`.
  - **Code that tidy does not walk.** Tidy skips `xtask/fixtures/`. A new fixture reaches a
    build only through `include!` or `#[path]` in a test, which the review reads.
  - **A rule path below an added-only path keeps ADR-0022's rules only.** This ADR holds
    nothing there: a new `rustfmt.toml` or `CLAUDE.md` in `xtask/fixtures/tidy/` is judged by
    the ratchet's rule-path checks, which hold manifests and build files but not those names.
  - **A directory with a `.git` entry.** The ratchet's tree walk skips it, as another checkout.
    Git refuses a `.git` path component on add and on checkout, so such a PR cannot be
    checked out in CI.
  - **The PR description's protected-file list.** `cargo xtask protected` lists only owned
    paths, so a changed test below an added-only path is not in it. The ratchet's summary
    names it instead.
  - **A changed file mode.** The tree comparison reads a file's bytes, not its executable bit,
    so making an existing test or fixture executable, or not, goes unseen.
  - **A tool that reads a configuration file this ADR does not name.** The list in
    `scope::configures_tools` covers cargo, rustup, rustfmt, clippy, cargo-deny, nextest, just
    and Claude Code.

  A Rust module cannot be shadowed by a new file. Both `x.rs` and `x/mod.rs`, or both
  `tests/x.rs` and `tests/x/main.rs`, fail the build.
- **ADR-0033's planned `test-integrity` check is separate, and both apply.** That check is not
  built yet. It will read the test items inside files, everywhere, the inline tests that this
  ADR leaves owned included, and its `changes-tests` label, added by a code owner, lifts only
  that check. This ADR holds whole files below the added-only paths, and only a code owner's
  approval of the head settles that hold. A PR that weakens a test there needs both. A new
  test file needs neither: ADR-0033's point 7 limits only removing and weakening tests. This
  ADR amends only the wording of ADR-0033's summary and point 7 heading to say so.

## Alternatives considered

- **A separate required check, run from the base, with its own approval lookup and its own
  re-run on review.** Rejected: the ratchet already has each part, so a second check would
  copy them.
- **Owning only existing files, by listing them in CODEOWNERS.** Rejected. The list goes stale
  with every new file. Each listed file is also one more line to keep in step, and a deletion
  would need the list edited too.
- **Letting the reviewer app's approval settle a changed test, as for a rule-path edit.**
  Rejected by the maintainer's decision of 2026-11-29: a changed test can weaken the check it
  pins, and ADR-0033 leaves that decision to a human.

## Evidence

- #114's files, as GitHub lists them: 33 added below `xtask/fixtures/clippy/` and
  `xtask/tests/`, `docs/RULES.md` modified (a rule path), and `xtask/src/tidy/registry.rs`
  modified (seven lines deleted, one `PLANNED` row).
- The strict-rust plan's Approval column and each task's `owner_paths`
  (`docs/exec-plans/active/strict-rust/`), read on 2026-11-29.

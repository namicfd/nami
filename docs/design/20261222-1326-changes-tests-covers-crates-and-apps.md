# ADR-20261222-1326: Changes to the tools' tests need no label

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-0033 (point 7), ADR-20261202-1021 (points 1, 3 and 4), ADR-20261202-2046 (points 1,
  4 and 5), ADR-20261205-1811 (points 2 and 3), ADR-20261206-1321 (points 1 and 2)
  and ADR-20261217-1031 (points 1, 2 and 5)
- Summary: In the repository's own tools (`xtask/`, `task-model/` and `lints/`), what
  `cargo xtask test-integrity` reports and the `changes-tests` label could lift is a note, which
  fails nothing and needs no label. In every other path, `crates/`, `apps/` and new directories
  alike, it needs the label as before. What no label lifts fails everywhere.

## Context

ADR-0033, point 7, lets tests change only with a code owner's `changes-tests` label, in every
crate alike. A pull request that removes or rewrites a test of a tool, such as a workflow test in
`xtask/tests/`, waits for the maintainer as one that loosens a tolerance in `crates/reference`
does.

The maintainer ruled on 2026-12-22, through their supervisor session, in a work order that
simplifies the project's process. Its ruling 5 says: "`changes-tests` is needed only for tests in
`crates/` and `apps/`." Its line for this change adds: "Test integrity still reports a changed or
removed test in the tools, as a note. Only `crates/` and `apps/` need the label. The check stays
mechanical." The work order names the tools: `xtask`, `agent-token`, `task-model` and `lints`.

## Decision

1. **A finding in a tool is a note.** The tools are the directories `xtask/` (which holds
   `agent-token`), `task-model/` and `lints/` at the root. A finding there that the label would
   lift, of any kind, is printed as a note: it does not fail the check and needs no label. This
   loosens each point listed under Amends, for the tools only.
2. **Every other path needs the label.** That is `crates/` and `apps/`, and also every path in
   neither group, such as `tools/`, a `tests/` at the root or a directory added later. So the
   check fails closed: a new directory is guarded until a policy ADR adds it to the tools.
3. **The path of the finding decides, and nothing else.** A test's identity holds its file, so a
   test that moves from `crates/` or `apps/` into a tool is removed at its old path, and that
   finding needs the label. A test that moves out of a tool leaves a note.
4. **What no label lifts still fails, in the tools too:** a mention of Miri outside the one allowed
   skip, `include!`, a `path` attribute, a Cargo path that leaves the walked tree and a symbolic
   link (ADR-20261202-1021, points 2 and 6), and a name or a file that the check cannot read as
   UTF-8 text or as Rust tokens. The ruling is about the label, and these never had one. A Rust
   file whose tokens the check can read but which it cannot parse is another case: the label lifts
   that finding, so in a tool it is a note under point 1.

Point 1, and the label for `crates/` and `apps/` in point 2, are the maintainer's ruling. The
paths in neither group in point 2, and points 3 and 4, are this ADR's own, on the stricter side.

## Enforcement

`cargo xtask test-integrity`, the required check `test integrity`. In
`xtask/src/test_integrity.rs`, the constant `TOOLS` lists the directories, `findings` turns what
the label would lift there into notes (`Lift::Note`), and `passes` lets notes through. These tests
in `xtask::test_integrity::tests` pin it:

- `only_the_tools_changes_are_notes` (points 1 and 2): five kinds of change are notes in each tool,
  and need the label in `crates/`, in `apps/`, in paths of neither group and in directories whose
  names only resemble a tool's.
- `a_test_moved_into_a_tool_needs_the_label` (point 3).
- `the_forms_no_label_lifts_fail_in_the_tools_too` (point 4).
- `reports_show_the_notes_apart`: the notes are printed when the check passes and when it fails.

## Consequences

- **This loosens a safeguard.** A pull request can remove or weaken a test of a tool without the
  label. That includes the tests of `test-integrity`, the ratchet, the hooks and the workflows, and
  those of the determinism check (`xtask/src/determinism.rs`), which backs ADR-0005.
- **On the rule paths no human is asked any more, from the merge of this ADR on.** These paths have
  no code owner (ADR-0022). The ratchet's proof there covers the fixtures, the UI cases and the
  rule tables, not the unit tests beside the rules' code: on 2026-12-22, 263 in the
  `xtask/src/tidy/` files that are rule paths, and 6 in `lints/src/`. To the ratchet a changed or
  removed one is an edit, which the reviewer app's approval of the head settles (ADR-0022,
  point 2). Until now the label brought a code owner to each removal or weakening that
  `test-integrity` reports. What is left is the AI review and the note in the log of
  `test integrity`.
- **In the rest of the tools, the code owner still approves every change** when this ADR merges
  (`.github/CODEOWNERS`), so a human sees a removed test there, with the note. The same work order
  plans to take the code owner off most of these paths too; from then on, the AI review and the
  note are all that is left there as well.
- The check that judges a pull request is still the base's (ADR-0020), so a pull request cannot
  widen `TOOLS` for itself.
- An open plan task that rewrites a test of a tool no longer asks for the label:
  `lints-nightly-port` is updated. `viewer-scaffold` is done, and its rewrites had the label
  (#1054), so its plan and ADR-20261217-0002 keep their words.
- **Known limit:** a package in `crates/` or `apps/` whose manifest points a test target's `path`
  into a tool would have that test's later changes noted only. The code owner's review of every
  manifest covers it, as it covers a test target that is switched off (ADR-20261202-1021,
  point 8).

## Alternatives considered

- **Do not read the tools at all.** Fewer lines, but the ruling keeps the report, and point 4's
  forms must hold in the whole tree.
- **Need the label in `crates/` and `apps/` only, and note every other path.** The ruling's words
  allow it, but then a test in a new directory would be unguarded until someone noticed.
- **A label or a switch that turns the tools' findings back into failures.** One more toggle; going
  back is a one-line change of `TOOLS`.

## Evidence

- The maintainer's ruling of 2026-12-22, through their supervisor session.
- The audit that came with it counted 45 failed runs of the check on 27 pull requests. It found no
  clear cheating that the check had stopped, and two pull requests, #643 and #744, that kept their
  assertions because of it. It says that the check guards the product's tests, which point 2 keeps.

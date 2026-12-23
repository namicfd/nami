# ADR-20261201-1517: Generated documents are not committed

- Date: 2026-12-01
- Deciders: maintainer
- Summary: The ADR index and the rules document are printed on demand by `cargo xtask adr index`
  and `cargo xtask rules`, never committed. Tidy's `rules-doc` fails when anything exists at
  `docs/RULES.md`, and `adr-index-doc` when the `README.md` of an ADR directory holds a table.
- Changed: 2026-12-23, #1122, ruled by the maintainer: Amends and the last paragraph of the
  Decision are gone, since the ADRs that it amended now say themselves what holds; point 3, what a
  foreign gate skips of `doc-tag`
- Changed: 2026-12-23, #1123, ruled by the maintainer: the Context, Consequences and Evidence, no
  evidence is carried into the merge queue (ADR-20261205-1116)

## Context

Three generated files were committed, and tidy failed whenever one was stale:
`docs/design/README.md` and `docs/decisions/README.md`, the ADR indexes (ADR-20261128-1856,
ADR-20261129-0742), and `docs/RULES.md` (ADR-0018). Every pull request that adds an ADR or a rule
had to regenerate one of them, so every two such pull requests changed the same file.

- **ADR indexes.** A new ADR appends a row after the last one, and an `- Amends:` line rewrites
  the Amended by cell of the ADR it amends. Two open ADR pull requests always append at the
  same place, so whenever one merged, every other became `CONFLICTING` in the index alone.
  ADR-20261128-1856 expected the generated index never to conflict; it did, because the rows
  are still lines of one file. #135 was rebased for it three times: after #130, after #138 and
  #127, and after #144 and #154.
- **`docs/RULES.md`.** It is a rule path (ADR-0022), and the merge queue's `ratchet` then accepted
  the pull request's mutation evidence only for the same rule-path diff, text for text. Once any
  rule pull request merged, every other open one that had regenerated the file failed in the queue.
  #146 was ejected so after #144 added one row, although the merge itself was clean.

Each collision cost a push, which dismisses the reviewer app's and the code owner's approvals,
starts another paid CI review and waits for the code owner again. It is the main obstacle to
running more agents in parallel (#162).

## Decision

1. **The ADR index is not committed.** `cargo xtask adr index` prints the index of each kind,
   generated from the ADR files as before: ID, title, successors, the ADRs that amend it, and
   summary. `--write` is gone, and `cargo xtask adr new` writes only the new ADR. The
   `README.md` of each ADR directory is written by hand: what the directory holds, the process,
   and the command that prints the index.
2. **The rules document is not committed.** `docs/RULES.md` is deleted, and `cargo xtask rules`
   prints the same document. `--write` is gone. The documents that pointed at the file point at
   the command.
3. **Tidy keeps them out of the tree.** `rules-doc` fails when anything exists at
   `docs/RULES.md`. `adr-index-doc` fails when the `README.md` of an ADR directory holds a
   table: a line that starts with a pipe, or a delimiter row. Neither compares the tree with
   this binary's registry any more, so a foreign gate runs both. It skips the rule
   `planned-task`, and the `[tidy:<name>]` and `[planned:<name>]` tags of `doc-tag`.
4. **`adr-index` is retired**, with its two fixtures: the printed index lists every ADR file by
   construction, so there is no index for an ADR to be missing from.

## Enforcement

- Points 1 and 2: `xtask/src/adr.rs` and `xtask/src/tidy/cli.rs` print and write nothing;
  `cargo xtask adr index --write` and `cargo xtask rules --write` fail with a message that names
  this ADR. Tests: `new_adrs_take_a_free_minute`, `the_index_is_printed_not_written`,
  `rules_prints_the_document` and `the_repository_document_renders`.
- Point 3: the tidy rules `rules-doc` and `adr-index-doc`, run by `just check` and in `gate`.
  Tests: `committed_documents_are_reported`, `a_committed_index_is_reported`,
  `foreign_gate_runs_the_other_rules_with_the_policy_budget` and the broken workspace of
  `xtask/src/tidy.rs`, in which every workspace rule fires.
- Point 4: the row of `adr-index` is gone from `xtask/src/tidy/registry.rs`.

## Consequences

- **Two pull requests that each add an ADR** touch no common file, and merge one after the
  other without a conflict or a push. Two that edit the same ADR, such as two that supersede
  it, still conflict in that ADR's file.
- **Two rule pull requests that touch disjoint rule files**, such as a new lint and a new tidy rule,
  touch no common file. Two that edit the same rule file conflict in git when both append at one
  place: two new lints both edit `lints/src/lib.rs`, and two new tidy rules both append to `RULES`
  in `xtask/src/tidy/registry.rs`. That is #177.
- **Reading the tables needs the command.** GitHub no longer renders the index or the rules
  document. The ADR directories list their files in ID order, and each ADR's header holds its
  summary and what it amends; the Amended by column, which no single file holds, needs
  `cargo xtask adr index`. Agents already run commands, and tidy's messages name them.
- **`docs/RULES.md` stays a rule path** in `xtask/src/ratchet/scope.rs` and stays unowned in
  `.github/CODEOWNERS`, so that this change does not touch the ratchet. A pull request that adds
  the file again is additive to the ratchet, and fails `rules-doc` in `gate`.
- **Open pull requests** that changed one of the files now meet a modify/delete or content
  conflict once more. The fix is to take `main`'s side; a resolution that keeps the old file or
  table fails tidy.
- **Plans** whose tasks list `docs/RULES.md` in `owner_paths` (ADR-0011) may drop it; it no
  longer serialises the tasks that change rules.
- **Merging this change.** The `ratchet` reports the retired `adr-index` as a removed rule, and
  its firing fixture as a case that no longer fires. ADR-0022 lets no approval settle that: a
  removal approved with an ADR merges through the ruleset's admin bypass. The `base gate` job,
  `main`'s tidy on this tree, is red too: `main`'s `adr-index` finds no ADR listed in the
  hand-written `README.md`. That is the retirement seen from the old rule, not a rule that this
  change loosened in order to pass.

## Alternatives considered

- **One index file per ADR** (`docs/design/index/<id>.md`). A new ADR then adds a file of its
  own, but an amendment still rewrites the amended ADR's row, so two pull requests that amend
  the same ADR, such as ADR-0000 or ADR-0022, still conflict. A directory of one-row files is
  no easier to read than the ADR directory itself.
- **A merge driver in `.gitattributes`.** GitHub's mergeability check and the merge queue run no
  custom driver, so the pull request still shows `CONFLICTING`.
- **Keep `docs/RULES.md`, and leave generated files out of the carried-evidence comparison.**
  Two pull requests that add rows at the same place, such as two new lints at the end of the
  lint table, still conflict in git, and a clean merge of two generated diffs can still be
  stale on `main`, where it would fail every later pull request's tidy.
- **Publish the tables from CI**, in a job summary or on GitHub Pages. Possible later, if the
  commands prove not enough; it adds a workflow, and the links would need rewriting.
- **Keep `adr-index` with another meaning that its firing fixture still triggers.** That would
  satisfy the ratchet without being a rule anyone needs. Rejected: a rule that is wrong is
  changed openly (AGENTS.md).

## Evidence

- Issue #162 and its comment: #135 rebased three times for the policy index; #146 ejected from
  the merge queue after #144 changed one row of `docs/RULES.md`.
- `xtask/src/ratchet/carry.rs`, which ADR-20261205-1116 has since removed: the carried evidence held
  only for an identical rule-path diff, whole file texts compared.
- `xtask/src/ratchet/class.rs` already treats a change to `docs/RULES.md` as additive whatever
  it is, and the "tables only tighten" proof reads `xtask/src/tidy/registry.rs`, not the
  document, so nothing in the ratchet needs the committed file.

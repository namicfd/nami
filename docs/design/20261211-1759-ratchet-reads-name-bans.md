# ADR-20261211-1759: The ratchet reads the `NAME_BANS` rows

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0022 (point 3: the rule-set row of the table, "Registry rows" and "The dialect")
- Summary: The ratchet's rule-set check reads `NAME_BANS` row by row, as it reads `PATH_BANS`
  and `MACRO_BANS`: a new name ban row is additive, a change to an existing row's snapshot is an
  edit, and a removed, narrowed or moved row is a loosening.

## Context

ADR-0022, point 3, names the registry tables that the ratchet's rule-set check reads as data:
`RULES`, `PATH_BANS`, `MACRO_BANS` and `PLANNED`. Task `bans-and-file-rules` later added a third
ban table to tidy's registry, `NAME_BANS` (`shared-state-cell`, `shared-state-type`), which bans
an identifier anywhere in a path or a type. The check did not read it (#611). So a new name ban
was an edit that needed the reviewer app or the code owner, although AGENTS.md calls "new rule
and ban rows" additive. And a removed name ban, a dropped name, a wider `allowed` list or a
narrowed scope was not reported as a loosening.

Tidy applies a `NAME_BANS` row on its own, as it applies a `MACRO_BANS` row: `check_name` and
`check_macro_name` in `xtask/src/tidy/rust_source.rs` report a banned name when the row's
`BanScope::includes` takes the file and `registry::is_allowed` does not exempt it. So the
reasoning that makes a ban row data carries over: a row bans more, in a wider scope, with fewer
exceptions, or it is a loosening, and the fields that say which are `names`, `allowed` and
`scope`.

## Decision

1. **The rule-set row of point 3's table.** Read "moves to the other ban table (a path ban and
   a macro ban ban different things)" as "moves to another ban table (a path ban, a macro ban
   and a name ban ban different things)". The rest of the row stands.
2. **"Registry rows", compared fields.** Add "`id`, `names`, `allowed` and `scope` in
   `NAME_BANS`" to the list. A row's `id` field may be spelled `identifier`, as in the other
   tables. The documentation-only fields stay as they are; `message` is one of them.
3. **"The dialect", the registry.** Read "The tables `RULES`, `PATH_BANS`, `MACRO_BANS` and
   `PLANNED`, each once" as "The tables `RULES`, `PATH_BANS`, `MACRO_BANS`, `NAME_BANS` and
   `PLANNED`, each once". A registry without `NAME_BANS` is outside the dialect, so it gives no
   verdict.
4. **What merges on the ratchet's proof.** A new `NAME_BANS` row, with the new snapshot file
   `xtask/fixtures/tidy/<id>.snapshot` that records it, is additive, as a new path or macro ban
   row is, unless it fires on another rule's case and so changes that rule's snapshot
   (ADR-20261204-1253, point 7). So is a reworded `message`, which no snapshot records. Before this ADR a new row
   needed the reviewer app's or a code owner's approval.
5. **What still needs an approval.** A change to an existing row's `names`, `allowed` or
   `scope`, tighter or looser, changes the `ban` line of that row's committed snapshot. A changed
   snapshot is an existing rule-path file that changed, an edit (ADR-20261204-1253, point 7).
   So it needs the reviewer app's or a code owner's approval, as the same change to a path or
   macro ban does. The rule-set check still reports a loosening there.
6. **"Registry rows", the sentence after the lists.** That point says "So a change to the tables
   alone in those fields (rows added, scopes widened, allowed lists shrunk, messages reworded) is
   additive and passes with no mutant at all." Since ADR-20261204-1253, read it as "So a change
   to the tables alone in those fields is additive and passes with no mutant at all when it
   changes no committed snapshot: rows added, with their new snapshots, and messages reworded.
   A widened scope or a shrunk allowed list changes the row's snapshot, so it is an edit
   (ADR-20261204-1253, point 7)". This holds for all three ban tables.

## Enforcement

The ratchet: `ROW_TYPES` and `COMPARED` in `xtask/src/ratchet/dialect/registry.rs` list
`NAME_BANS`; `parse_registry` and `loosened_rows` in `xtask/src/ratchet/source.rs` read and
judge its rows; the snapshots of `xtask/src/ratchet/snapshot.rs` record them. The tests
`loosened_name_bans_are_found` and `name_ban_rows_are_judged_by_the_rule_set_check` pin each
loosening and how the registry file alone is classed. The class (`xtask/src/ratchet/class.rs`)
makes a changed snapshot an edit, and the unit test `the_committed_snapshots_are_current` fails
`just check` on a stale one.

## Consequences

- A new name ban row, with its new snapshot, needs no approval beyond the ratchet's proof and the
  AI review, like a new path or macro ban row.
- A new name in an existing row, a widened scope or a shrunk `allowed` list still waits for the
  reviewer app or a code owner, because it changes that row's snapshot (point 5).
- Removing a name ban, dropping one of its names, widening its `allowed` list, narrowing its
  scope, or moving it to another table is a finding, which needs an ADR and the code owner
  (ADR-0022, point 8).
- A fourth ban table would need the same change and an ADR like this one; until then the
  ratchet reads it as rule code, an edit.

## Alternatives considered

- **Leave `NAME_BANS` as rule code.** Every new name ban would wait for an approval, and its
  loosenings would rest on the reviewer reading the diff. It lost: the table is applied exactly
  as the other ban tables are, so the data checks prove it as well as they prove them.

## Evidence

- #611, which found the gap.
- `check_name` and `check_macro_name` in `xtask/src/tidy/rust_source.rs`, which apply a row
  the same way.

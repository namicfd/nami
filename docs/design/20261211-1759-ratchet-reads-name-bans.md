# ADR-20261211-1759: The ratchet reads the `NAME_BANS` rows

- Date: 2026-12-11
- Deciders: maintainer
- Amends: ADR-0022 (point 3: the rule-set row of the table, "Registry rows" and "The dialect")
- Summary: The ratchet's rule-set check reads `NAME_BANS` row by row, as it reads `PATH_BANS`
  and `MACRO_BANS`: a new name ban row is additive, and a removed, narrowed or moved one is a
  loosening.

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
4. So a change to `NAME_BANS` alone in the compared and documentation-only fields (rows
   added, names added, scopes widened, allowed lists shrunk, messages reworded) is additive.
   It merges on the ratchet's proof, where before this ADR it needed the reviewer app's or a
   code owner's approval.

## Enforcement

The ratchet: `ROW_TYPES` and `COMPARED` in `xtask/src/ratchet/dialect/registry.rs` list
`NAME_BANS`; `parse_registry` and `loosened_rows` in `xtask/src/ratchet/source.rs` read and
judge its rows; the snapshots of `xtask/src/ratchet/snapshot.rs` record them. The tests
`loosened_name_bans_are_found` and `name_ban_rows_are_judged_by_the_rule_set_check` pin each
loosening and the additive class.

## Consequences

- A new name ban needs no approval beyond the ratchet's proof and the AI review, like a new path
  or macro ban.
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

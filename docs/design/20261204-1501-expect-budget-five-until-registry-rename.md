# ADR-20261204-1501: The expect budget is 5 until the registry rows' `id` field is renamed

- Date: 2026-12-04
- Deciders: maintainer
- Summary: `xtask/expect-budget.txt` is 5, not 2, while three
  `#[expect(clippy::min_ident_chars)]` sit on the `id` fields of the tidy registry's `Rule`,
  `PathBan` and `MacroBan` rows; issue #342 renames those fields in two steps and sets the
  budget back to 2.

## Context

Strict-rust task `naming-rules` (ADR-0033, point 3) switches on `min_ident_chars` with a
threshold of 2, so no name shorter than three characters is allowed but the equation symbols of
`TIGER_STYLE.md`, Naming. The field `id` of the registry's `Rule`, `PathBan` and `MacroBan` rows
is one such name. Renaming it in the same pull request would break every pull request's
`ratchet` check: the base's binary reads the head's rows by the field name `id` (ADR-0022), so a
head whose rows say `identifier` gives no verdict until the base has learned the new name.

ADR-0006 makes the expect budget a count that only a human raises. The three expects take it
from 2 to 5, which loosens that check for as long as they stay.

## Decision

1. `xtask/expect-budget.txt` is 5. The three extra expects are the
   `#[expect(clippy::min_ident_chars)]` on the `id` fields of `Rule`, `PathBan` and `MacroBan`
   in `xtask/src/tidy/registry.rs`, each with that reason. No other expect may use the raise:
   removing one of the three does not free a place for another.
2. The raise is temporary. Issue #342 takes it back in two pull requests, in order: the ratchet
   learns to read the rows' identifier under either name, then the fields are renamed, the
   three expects go and the budget returns to 2.

The maintainer decided both points in a code-owner comment on pull request #336 on 2026-12-04.

## Enforcement

- Point 1: tidy's `expect-budget` rule holds the count of `expect(...)` suppressions equal to
  `xtask/expect-budget.txt`, so a sixth expect fails it. It compares a count and does not name
  the three, so an expect that replaces one of them is left to review.
- Point 2: issue #342. No check makes the rename happen; the issue tracks it.

## Consequences

- `min_ident_chars` is silent on three fields until #342 is done.
- The ratchet's row reader keeps the name `id` meanwhile, so rules added in the meantime keep
  writing `id:` in their rows.

## Alternatives considered

- **Rename the fields in pull request #336.** Every pull request's `ratchet` would give no
  verdict until the base reads the new name, which only a merged change can teach it.
- **Allow `id` in `allowed-idents-below-min-chars`.** It allows `id` everywhere, against
  ADR-0033, point 3, for a problem in three fields.
- **Do #342's two steps before `naming-rules`.** It delays the task by two pull requests for
  three names; the maintainer chose the temporary raise.

## Evidence

- Pull request #336: `min_ident_chars` reported these three fields among about 345 short
  names; the others were renamed.
- `xtask/src/ratchet/dialect/registry.rs` (`COMPARED`) and `xtask/src/ratchet/source.rs` read
  the rows' `id` field by name.

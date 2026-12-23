# ADR-20261204-1501: The expect budget was raised by 3 until the registry rows' `id` field was renamed

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0033 (point 3: the forbidden abbreviations are checked by tidy's `abbreviation`
  rule, not by clippy's `disallowed-names`)
- Summary: `xtask/expect-budget.txt` was raised by 3 for the three
  `#[expect(clippy::min_ident_chars)]` on the `id` fields of the tidy registry's `Rule`, `PathBan`
  and `MacroBan` rows, until issue #342 renamed those fields; that raise has ended. A trait
  implementation's parameter may keep the name the trait chose, such as `buf` in
  `io::Write::write`, so the forbidden abbreviations are tidy's to check, not clippy's
  `disallowed-names`.
- Changed: 2026-12-22, #1103, ruled by the maintainer: points 1 and 2, the raise has ended; the
  known limits and review rulings of the later ADRs on these rules

## Context

Strict-rust task `naming-rules` (ADR-0033, point 3) switches on `min_ident_chars` with a
threshold of 2, so no name shorter than three characters is allowed but the equation symbols of
`TIGER_STYLE.md`, Naming. The field `id` of the registry's `Rule`, `PathBan` and `MacroBan` rows
is one such name. Renaming it in the same pull request would break every pull request's
`ratchet` check: the base's binary reads the head's rows by the field name `id` (ADR-0022), so a
head whose rows say `identifier` gives no verdict until the base has learned the new name.

ADR-0006 makes the expect budget a count that only a human raises. The three expects take it
from 2 to 5, which loosens that check for as long as they stay.

The same task first listed the forbidden abbreviations in `clippy.toml`'s `disallowed-names`,
as ADR-0033, point 3, says. That lint reports every binding with such a name, also a trait
implementation's parameter that keeps the trait's name, such as `buf` in `io::Write::write`.
Renaming it trips `renamed_function_params`, so such an implementation could pass only with
one more expect. ADR-20261202-2241, point 1, lets a trait's short and abbreviated names win,
and `min_ident_chars` and tidy's `abbreviation` already spare them; `disallowed_names` cannot.

## Decision

1. The budget in `xtask/expect-budget.txt` went from 2 to 5 for the three
   `#[expect(clippy::min_ident_chars)]` on the `id` fields of `Rule`, `PathBan` and `MacroBan` in
   `xtask/src/tidy/registry.rs`, each with that reason. No other expect could use the raise:
   removing one of the three did not free a place for another.
2. The raise has ended. Two pull requests took it back, in order: in #738 the ratchet learned to
   read the rows' identifier under either name (#342), then #739 renamed the fields to
   `identifier`, removed the three expects and lowered the budget by 3.
3. A trait implementation's parameter may keep the name the trait chose, such as `buf` in
   `io::Write::write`. The exemption covers trait implementations only: the names that nami's
   own traits declare, its own names, stay under ADR-20261202-2241, point 1, and Naming.
   So the abbreviations that Naming forbids are checked by tidy's `abbreviation` rule alone,
   which spares a name that a trait dictates, and `clippy.toml` configures no
   `disallowed-names`.
4. Known limits of the naming rules that strict-rust task `naming-rules` adds, accepted as such
   by the code owner on pull request #336:
   - `callbacks-last` and `callbacks-last-imported` do not see a callback behind a type alias
     that neither of them reads (their rows in `xtask/src/tidy/registry.rs` list the aliases
     each reads), such as one in a file with a glob `use`, one behind a re-export, or an alias
     of an alias declared in another file (#1004; accepted as #442 in comment 4804768775,
     2026-12-04);
   - `abbreviation` and `qualifier-last` read a name that a call passes, for the body to declare,
     to a `macro_rules!` macro, as far as the module docs of `xtask/src/tidy/naming.rs` and
     `xtask/src/tidy/macro_match.rs` say, which list what they do not read. What stays unread and
     unreported is, among others, a name that the body declares inside a larger pattern, before the
     last alternative of an or-pattern or as a lifetime generic parameter, and a call of a macro
     from outside the workspace. #775 (#446) closed the limit that the code owner accepted in
     comment 4805407289, 2026-12-04
     (<https://github.com/namicfd/nami/pull/336#discussion_r4805407289>), and #978 (#770) and #1019
     (#773, #774) closed most of what it left.

   The code owner decided on 2026-12-05, in comments by `cxkoda` on pull request #336
   (<https://github.com/namicfd/nami/pull/336#issuecomment-7429191606> and
   <https://github.com/namicfd/nami/pull/336#issuecomment-7431348246>), that further corner cases
   of these rules that no nami code hits are follow-up issues and known limits listed here, and do
   not block it, while gaps that nami code hits still block.

The maintainer decided points 1 and 2 in a code-owner comment on pull request #336 on
2026-12-04 (comment 4798515281, on its `xtask/expect-budget.txt` thread), and point 3 in another
code-owner comment on the same pull request on 2026-12-04 (comment 4802989265, on its
`clippy.toml` thread).

## Enforcement

- Points 1 and 2: spent. Tidy's `expect-budget` rule holds the count of `expect(...)` suppressions
  equal to `xtask/expect-budget.txt`.
- Point 3: tidy's `abbreviation` rule spares the names an `impl Trait for Type` block's trait
  dictates (`abbreviation_rule_fires`); `min_ident_chars` spares a parameter that keeps its
  trait's name (`trait_parameter_names_stay_silent` in `xtask/tests/clippy_fixtures.rs`); and
  `abbreviations_are_tidy_s_alone` holds `clippy.toml` free of `disallowed-names`.
- Point 4: the type-alias limit is recorded in the `callbacks-last` and `callbacks-last-imported`
  rows of `xtask/src/tidy/registry.rs`, and #1004 tracks its fix. The macro-argument limits are
  recorded in the two module docs that point 4 names; no open issue tracks them.

## Consequences

- `min_ident_chars` was silent on three fields until #342 was done.
- Clippy's `disallowed_names` no longer reports the forbidden abbreviations. Tidy's
  `abbreviation` reports them, as whole names and as segments of longer ones, in every crate.

## Alternatives considered

- **Rename the fields in pull request #336.** Every pull request's `ratchet` would give no
  verdict until the base reads the new name, which only a merged change can teach it.
- **Allow `id` in `allowed-idents-below-min-chars`.** It allows `id` everywhere, against
  ADR-0033, point 3, for a problem in three fields.
- **Do #342's two steps before `naming-rules`.** It delays the task by two pull requests for
  three names; the maintainer chose the temporary raise.
- **Keep the abbreviations in `disallowed-names` and put an expect on each trait
  implementation that keeps such a name.** Each one would raise the budget again, for a name
  the code did not choose.

## Evidence

- Pull request #336: `min_ident_chars` reported these three fields among about 345 short
  names; the others were renamed.
- Then, `xtask/src/ratchet/dialect/registry.rs` (`COMPARED`) and `xtask/src/ratchet/source.rs`
  read the rows' `id` field by name.

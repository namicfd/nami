# ADR-20261204-1501: The expect budget is 5 until the registry rows' `id` field is renamed

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0033 (point 3: the forbidden abbreviations are checked by tidy's `abbreviation`
  rule, not by clippy's `disallowed-names`); ADR-20261202-1638, for pull request #336 only
  (point 5: the honest-mistake gap of #461 does not block it while no nami code hits it, point 4
  below)
- Summary: `xtask/expect-budget.txt` is 5, not 2, while three
  `#[expect(clippy::min_ident_chars)]` sit on the `id` fields of the tidy registry's `Rule`,
  `PathBan` and `MacroBan` rows; issue #342 renames those fields in two steps and sets the
  budget back to 2. A trait implementation's parameter may keep the name the trait chose, such
  as `buf` in `io::Write::write`, so the forbidden abbreviations are tidy's to check, not
  clippy's `disallowed-names`.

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

1. `xtask/expect-budget.txt` is 5. The three extra expects are the
   `#[expect(clippy::min_ident_chars)]` on the `id` fields of `Rule`, `PathBan` and `MacroBan`
   in `xtask/src/tidy/registry.rs`, each with that reason. No other expect may use the raise:
   removing one of the three does not free a place for another.
2. The raise is temporary. Issue #342 takes it back in two pull requests, in order: the ratchet
   learns to read the rows' identifier under either name, then the fields are renamed, the
   three expects go and the budget returns to 2.
3. A trait implementation's parameter may keep the name the trait chose, such as `buf` in
   `io::Write::write`. The exemption covers trait implementations only: the names that nami's
   own traits declare, its own names, stay under ADR-20261202-2241, point 1, and Naming.
   So the abbreviations that Naming forbids are checked by tidy's `abbreviation` rule alone,
   which spares a name that a trait dictates, and `clippy.toml` configures no
   `disallowed-names`.
4. Known limits of the naming rules that strict-rust task `naming-rules` adds, accepted as such
   by the code owner on pull request #336, each with its issue:
   - `callbacks-last` does not see a callback behind a type alias, declared in the same file
     or in another (#442; comment 4804768775, 2026-12-04);
   - `abbreviation` and `qualifier-last` do not read a name that a macro call passes to a
     `macro_rules!` body to declare, such as `tmp` in `make_fn!(tmp)` with `fn $name() {}`
     (#446; comment 4805407289, 2026-12-04,
     <https://github.com/namicfd/nami/pull/336#discussion_r4805407289>);
   - in `lints/`, which the workspace's lint table does not cover, clippy's
     `renamed_function_params` does not run, and `abbreviation` spares the parameters of a
     trait implementation other than those of `From`, `FromStr`, `TryFrom` and `Visit`, so a
     parameter renamed from the trait's name to a forbidden abbreviation, such as `val` for the
     `ex` of rustc's `Visitor::visit_expr`, is not reported (#460; comment 4807970978, 2026-12-05,
     <https://github.com/namicfd/nami/pull/336#discussion_r4807970978>); nor does
     `min_ident_chars` run there, so a short name in `lints/` is not reported either (#462;
     the code owner's decision of 2026-12-05 below);
   - a parameter that a trait declares as `_` or with a leading `_` is named by the
     implementation, which clippy's `renamed_function_params` allows, and `abbreviation`
     spares it as a trait-implementation parameter, so a forbidden abbreviation there is not
     reported; no trait that nami declares has such a parameter, and the implementations of
     rustc's `LateLintPass` in `lints/src/lib.rs` name them `cx`, `expression` and `local`
     (#461; the code owner's decision of 2026-12-05 below). This is not a route that only a
     deliberate act takes: `ctx` or `val` there is an ordinary spelling, an honest-mistake gap
     under ADR-20261202-1638, and it is waived only because no nami code hits it.

   The code owner decided on 2026-12-05, in comments by `cxkoda` on pull request #336
   (<https://github.com/namicfd/nami/pull/336#issuecomment-7429191606> and
   <https://github.com/namicfd/nami/pull/336#issuecomment-7431348246>), that further corner
   cases of these rules that no nami code hits are follow-up issues and known limits listed
   here, and do not block it, while gaps that nami code hits still block; and that the short
   names in `lints/` (#462), which nami code does use, are a known limit too.

The maintainer decided points 1 and 2 in a code-owner comment on pull request #336 on
2026-12-04 (comment 4798515281, on its `xtask/expect-budget.txt` thread), and point 3 in another
code-owner comment on the same pull request on 2026-12-04 (comment 4802989265, on its
`clippy.toml` thread).

## Enforcement

- Point 1: tidy's `expect-budget` rule holds the count of `expect(...)` suppressions equal to
  `xtask/expect-budget.txt`, so a sixth expect fails it. It compares a count and does not name
  the three, so an expect that replaces one of them is left to review.
- Point 2: issue #342. No check makes the rename happen; the issue tracks it.
- Point 3: tidy's `abbreviation` rule spares the names an `impl Trait for Type` block's trait
  dictates (`abbreviation_rule_fires`); `min_ident_chars` spares a parameter that keeps its
  trait's name (`trait_parameter_names_stay_silent` in `xtask/tests/clippy_fixtures.rs`); and
  `abbreviations_are_tidy_s_alone` holds `clippy.toml` free of `disallowed-names`.
- Point 4: the type-alias limit is recorded in the `callbacks-last` row of
  `xtask/src/tidy/registry.rs`, and the macro-argument limit in the `abbreviation` and
  `qualifier-last` rows and in `rust_source.rs`'s module doc; issues #442, #446, #460, #461
  and #462 track their fixes.

## Consequences

- `min_ident_chars` is silent on three fields until #342 is done.
- Clippy's `disallowed_names` no longer reports the forbidden abbreviations. Tidy's
  `abbreviation` reports them, as whole names and as segments of longer ones, in every crate.
- The ratchet's row reader keeps the name `id` meanwhile, so rules added in the meantime keep
  writing `id:` in their rows.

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
- `xtask/src/ratchet/dialect/registry.rs` (`COMPARED`) and `xtask/src/ratchet/source.rs` read
  the rows' `id` field by name.

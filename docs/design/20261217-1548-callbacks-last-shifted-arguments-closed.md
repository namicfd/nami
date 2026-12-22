# ADR-20261217-1548: The `callbacks-last` limit on shifted type arguments is closed

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261217-0640 (points 1, 2 and 3; Summary, Context, Consequences and
  Evidence), ADR-20261217-0441 (Summary, Context, Enforcement, Consequences and Evidence, as
  ADR-20261217-0640 reads them)
- Summary: ADR-20261204-1501, point 4, no longer lists a callback passed to an alias through a
  path whose type arguments a default or a const parameter shifts among the limits of
  `callbacks-last` and `callbacks-last-imported`, since both now bind a path's arguments to an
  alias's parameters as Rust does (#983); #1004 still tracks the aliases that neither reads.

## Context

ADR-20261217-0640, point 1, reads the item on a type alias in ADR-20261204-1501, point 4, as
listing among the limits of `callbacks-last` and `callbacks-last-imported` "a callback passed
as a type argument of a path that gives more or fewer types than its alias has type
parameters, such as one that leaves a parameter to its default, or given as a default, nor one
passed to an alias with a const parameter, whose type arguments the rules may bind to the
wrong parameters (#983)". Its points 2 and 3 name #983 as the issue that tracks that limit,
and ADR-20261217-0441 records the case where a const parameter shifts the arguments with the
counts equal, which the `callbacks-last` row did not.

The fix of #983 makes `alias_arguments` in `xtask/src/tidy/naming.rs` read an alias's type and
const parameters in order, with their defaults (`AliasSlot` in `naming.rs`). A
path's type and const arguments take those slots in order, so a const argument written as a
path takes its const parameter's slot, and a type parameter that the path leaves out stands for
its default, read where the alias is written. A path with more arguments than the alias has
parameters, or fewer than it has without a default, which Rust refuses, binds none. Both rules
bind through that function, so the limit is gone from both, and the `callbacks-last` row no
longer lists it.

So the item overstates the gap and names an issue that this fix closes. This only tightens a
check. Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261217-0640, point 1.** Read the item on a type alias in ADR-20261204-1501, point 4,
   as: "`callbacks-last` and `callbacks-last-imported` do not see a callback behind a type
   alias that neither of them reads (their rows in `xtask/src/tidy/registry.rs` list the
   aliases each reads), such as one in a file with a glob `use`, one behind a re-export, or an
   alias of an alias declared in another file (#1004); the narrower rest of the limit of #442,
   accepted in comment 4804768775, 2026-12-04;".
2. **ADR-20261217-0640, point 2.** Read the sentence that it gives ADR-20261204-1501's
   Enforcement, point 4, as "issues #770, #773, #774 and #1004 track their fixes. The rest of
   the type-alias limit, which pull request #769 left recorded in the `callbacks-last` row when
   it closed #442, less the alias's type arguments, which pull request #963 closed with #794,
   less the aliases of other files that `callbacks-last-imported` reads, which pull request #984
   closed with #961, and less the type arguments that a default or a const parameter shifts,
   which the fix of #983 closed, is tracked by #1004: the aliases that neither rule reads".
3. **ADR-20261217-0640, point 3.** Read the text that ADR-20261217-0441, point 3, gives
   ADR-20261210-1343's Enforcement, the type-alias item, as "the rows of `callbacks-last` and
   `callbacks-last-imported` in `xtask/src/tidy/registry.rs` record the rest, and issue #1004
   tracks the aliases that neither reads".
4. **The other passages of both ADRs.** Read each sentence of ADR-20261217-0441's Summary,
   Context, Enforcement, Consequences and Evidence, as ADR-20261217-0640, point 4, reads them,
   and of ADR-20261217-0640's Summary, Context, Consequences and Evidence, that says #983
   tracks, or stays open for, a path whose type arguments a default or a const parameter
   shifts, or that a row or ADR-20261217-0441 records that case as a limit, as saying that the
   fix of #983 closed it. Such as: ADR-20261217-0441's "#983 the third" and "#983 tracks both
   cases", ADR-20261217-0640's "the shifted type arguments that #983 tracks", "the limit that
   #983 tracks holds for it too" and "#983 stays open for the shifted type arguments", and both
   Evidence sections' "issues #983 and #1004", read as "issue #983, closed by the fix that
   ADR-20261217-1548 records, and issue #1004".

The rest of ADR-20261217-0640, of ADR-20261217-0441 and of ADR-20261204-1501, point 4, stands.

## Enforcement

- `alias_arguments` in `xtask/src/tidy/naming.rs` binds the arguments, from the slots that
  `AliasSlot::of_generics` there reads. The
  `callbacks_last_rule_reads_an_alias_s_const_parameters_and_defaults` test in `naming.rs`
  and the `callbacks_last_rule_reads_an_alias_s_type_arguments` test in
  `xtask/src/tidy/tokens.rs` pin it, the issue's two cases included. The rows of
  `callbacks-last` and `callbacks-last-imported` record the limits that remain.

## Consequences

- Tidy reports a callback given as an alias's default, or passed through a path whose
  arguments a const parameter shifts. No alias in nami has a const or a defaulted type
  parameter, so nothing needs fixing.
- `kernel-shape` binds an alias's type arguments in its own way and is unchanged.

## Alternatives considered

- **Leave the records as they are.** They would list as a gap what the code has closed, and
  name #983, which is closed.

## Evidence

- Issue #983, closed by the pull request that adds this ADR; issue #1004, which tracks the rest.

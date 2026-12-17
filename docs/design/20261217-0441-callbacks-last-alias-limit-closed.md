# ADR-20261217-0441: The `callbacks-last` limit on an alias's type arguments is closed

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261210-1343 (point 1, the item on a type alias; point 5, the issue that tracks
  it; Enforcement, the type-alias item), ADR-20261217-0339 (point 3, its reading of that
  point 5)
- Summary: ADR-20261204-1501, point 4, no longer lists a callback passed as an alias's type
  argument among the limits of `callbacks-last`, since the rule binds an alias's type
  arguments (#794); the limits that remain, an alias in another file or one the rule does not
  read, are tracked by #961.

## Context

ADR-20261210-1343, point 1, reads the item on a type alias in ADR-20261204-1501, point 4, as
"`callbacks-last` does not see a callback behind a type alias declared in another file or
imported from one, or behind an alias that it does not read (its row in
`xtask/src/tidy/registry.rs` lists the aliases it reads), nor a callback passed as an alias's
type argument, such as `Hold<fn()>` with `type Hold<T> = Box<T>;` (#794); the narrower rest of
the limit of #442, accepted in comment 4804768775, 2026-12-04;". Its point 5 and Enforcement
name #794 as the issue that tracks the rest of that limit. ADR-20261217-0339, point 3, reread
the sentence of ADR-20261204-1501's Enforcement that point 5 reads, dropping #795, which is
fixed, and kept #794.

The fix of #794 (pull request #963) makes `callbacks-last` read an alias's type parameter as
the type argument that the path to the alias binds to it, so `Hold<fn()>` is a callback. Its
row in `xtask/src/tidy/registry.rs` keeps as known limits the alias in another file or
imported from one, the alias that the rule does not read, and a path that gives more or fewer
types than its alias has type parameters, as a const argument written as a path does or one
that leaves a parameter to its default (`Hold<u32>` with `type Hold<T, U = fn()> = Box<U>;`),
which binds none of them, so a callback passed as one of its type arguments, or given as a
default, is not seen. #794 closes with that pull request, and #961 tracks the first two limits.

So the item overstates the gap: it lists a callback that the rule now reports. It loosens
nothing. Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261210-1343, point 1.** Read the item on a type alias in ADR-20261204-1501, point 4,
   as: "`callbacks-last` does not see a callback behind a type alias declared in another file
   or imported from one, or behind an alias that it does not read (its row in
   `xtask/src/tidy/registry.rs` lists the aliases it reads) (#961), nor a callback passed as
   a type argument of a path that gives more or fewer types than its alias has type
   parameters, such as one that leaves a parameter to its default, or given as a default;
   the narrower rest of the limit of #442, accepted in comment 4804768775,
   2026-12-04;".
2. **ADR-20261210-1343, point 5, as ADR-20261217-0339, point 3, reads it.** Read the
   Enforcement sentence of ADR-20261204-1501, point 4, "issues #770, #773, #774 and #794
   track their fixes: #794 the rest of the type-alias limit, which pull request #769 left
   recorded in the `callbacks-last` row when it closed #442" as "issues #770, #773, #774 and
   #961 track their fixes: #961 the rest of the type-alias limit, which pull request #769 left
   recorded in the `callbacks-last` row when it closed #442, less the alias's type arguments,
   which pull request #963 closed with #794".
3. **ADR-20261210-1343, Enforcement, the type-alias item.** Read "the `callbacks-last` row of
   `xtask/src/tidy/registry.rs` records the rest, and issue #794 tracks it" as "the
   `callbacks-last` row of `xtask/src/tidy/registry.rs` records the rest, and issue #961
   tracks the alias in another file and the alias that the rule does not read".

The rest of ADR-20261210-1343, of ADR-20261217-0339 and of ADR-20261204-1501, point 4, stands.

## Enforcement

- `alias_arguments` in `xtask/src/tidy/naming.rs` binds an alias's type arguments, and the
  `callbacks_last_rule_reads_an_alias_s_type_arguments` test in `xtask/src/tidy/tokens.rs`
  pins it; the `callbacks-last` row of `xtask/src/tidy/registry.rs` records the limits that
  remain. Issue #961 tracks the alias in another file and the alias that the rule does not read.

## Consequences

- No rule changes: this records what pull request #963 did, which only tightened the check.
- The limit on a path with the wrong number of types has no issue. Such a path compiles in two
  cases: a const argument written as a path, which the rule cannot tell from a type, and a type
  parameter left to its default. Binding none of the arguments there keeps a const argument
  from shifting the rest; the `callbacks-last` row records the limit.

## Alternatives considered

- **Leave the item as it is.** It would list as accepted a gap that the code has closed, and
  name #794, which is closed.

## Evidence

- Issue #794, closed by pull request #963, and issue #961, which tracks the rest.
- Issue #962, which reports the stale item.

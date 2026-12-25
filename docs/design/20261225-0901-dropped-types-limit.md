# ADR-20261225-0901: The recursion lint walks up to 5,000 types of a dropped value

- Date: 2026-12-25
- Deciders: maintainer
- Summary: `nami_recursion` reports a function that drops a value whose type holds more than 5,000
  types (`DROPPED_TYPES_MAX`), and a type whose fields hold more, up from 2,000: one limit for all
  crates and apps. The same constant bounds the places reached through an argument passed to a
  function of another crate, so that bound rises from 2,000 to 5,000 too.

## Context

`nami_recursion` walks the types that a dropped value holds, to find the `Drop` impls that the drop
runs. The walk is bounded, because the types can grow with every call of a function that calls itself
with a growing generic argument. A value past the bound is reported: the lint has not shown that
its drop is free of recursion. No ADR recorded the bound, which was 2,000.

The same constant bounds a second walk, `passed_drops`. A function of another crate may drop what
an argument passed to it reaches, so the lint walks the places that the argument reaches, also
through references, raw pointers and `UnsafeCell`s. A place is a type together with how it is
reached: owned, mutable or shared. So one type can count more than once, and a type that is only
referenced counts too. A call whose argument reaches as many places as the limit, or more, is
reported.

The task `lints-nightly-port` makes the dylint lints run on `apps/taskui` and `apps/viewer`, which
use gpui. gpui's own types, such as `Window`, hold more than 2,000 types, so the lint made 112
reports there, on functions that mostly just borrow such a value. The apps cannot make gpui's types
smaller.

The maintainer ruled on 2026-12-25, in
<https://github.com/namicfd/nami/pull/1306#issuecomment-8061522695>: "`DROPPED_TYPES_MAX` goes from
2,000 to 5,000, one limit for all crates and apps, recorded in a policy ADR in this PR. Accepted
loss: a finite type that holds 2,000 to 5,000 types is no longer reported for its size."

The ruling does not mention the second walk. That its bound rises too is part of the loosening that
this ADR proposes, and the maintainer decides on it by approving the pull request
(ADR-20261129-1613).

## Decision

1. **`DROPPED_TYPES_MAX` in `lints/src/recursion.rs` is 5,000,** for the types that a value or a
   type holds and for the places that a passed argument reaches.
2. **There is one limit for all crates and apps.** No crate or app has a limit of its own, and none
   is exempt.
3. **Both walks still fail closed.** A value, a type or an argument past the limit is reported, as
   before.

## Enforcement

`nami_recursion`. Its message names the limit, so the expected output of the UI cases
`lints/ui/recursion_drop_glue.rs` and `lints/ui/recursion_drop_growth.rs` fails if the limit
changes.

## Consequences

- **This loosens the lint.** The accepted loss: a finite type that holds 2,000 to 5,000 types is no
  longer reported for its size. The walk of such a type now finishes, so what the lint finds in it
  is reported: a type that holds itself, or a `Drop` impl that leads back to the function.
- **It loosens the bound on passed arguments too.** The accepted loss there: a call that passes an
  argument to a function of another crate is no longer reported for the number of places that the
  argument reaches, if that is at least 2,000 and less than 5,000. That holds even if no type among
  them holds 2,000 types. The walk of such an argument now finishes, so a `Drop` impl in it that
  leads back to the function is reported.
- A type that grows without end passes any limit, so it is still reported.
- `main` in `lints/ui/recursion_drop_growth.rs` is still reported, but for another callee. The
  search goes by depth, and `widen` now reaches the limit deeper than `climb` reaches a type that
  does not normalize, so the message names `climb`.
- A gpui update whose types pass 5,000 makes the lint report the apps again, and needs a new
  decision.

## Alternatives considered

- **Keep 2,000 and go on skipping the two apps.** No lint would then check them, `nami_recursion`
  included, which is the gap that the port closes.
- **A limit of its own for the apps.** One limit is simpler, and the ruling asks for one.
- **10,000.** It clears the same reports as 5,000, and would let larger types through for nothing.

## Evidence

On 2026-12-25, on `nightly-2026-10-15`, over all targets of `apps/taskui` and `apps/viewer`,
with `main` at 247121ca merged:

- At 2,000, the lint names the limit at 112 places: 51 in `taskui` and 61 in `viewer`.
- At 5,000 and at 10,000, none does.
- At 5,000, every UI case of the lints is still reported.

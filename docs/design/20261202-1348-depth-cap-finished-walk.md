# ADR-20261202-1348: The depth-cap exemption holds only where the lint's walk finishes

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-20261202-0649 (its Summary, which leaves out the condition of point 2 that the
  lint's walk of the type finishes)
- Summary: A struct or enum that holds itself is reported by `nami_recursion`, unless a line of
  its doc reads ``Nesting depth capped by `NAME` `` and `NAME` is an integer `const` item of the
  type's module, and the lint's walk of what the type holds finishes; the code that builds the
  values must check that constant.

## Context

ADR-20261202-0649 point 2 lets a type that holds itself go unreported when its doc names the
constant that caps how deep its values nest. That point also says the exemption applies only
where the lint's walk of the type finishes. Such a type whose fields hold more than
`DROPPED_TYPES_MAX` types (`TooLarge`), or hold a type that does not normalize
(`Unnormalized`), is reported whatever its doc says. The lint's `check_types` does this.

The ADR's `Summary:` line, which the ADR index shows, leaves that condition out, and so does the
line in `docs/TIGER_STYLE.md` (Control flow) that agents read as the rule (#254). Read alone,
either suggests that the marker always exempts a type. An ADR on `main` is not edited, so only a
later ADR can correct the Summary.

## Decision

1. **Read ADR-20261202-0649's Summary with point 2's condition:** the depth-cap line exempts a
   type that holds itself only where the lint's walk of what the type holds finishes. A type
   that holds itself, and whose fields hold more than `DROPPED_TYPES_MAX` types or hold a type
   that does not normalize, is reported whatever its doc says. This decides nothing new: point 2
   already says so.
2. **The style guide says it too.** The exception in `docs/TIGER_STYLE.md`, Control flow, names
   the condition.

## Enforcement

- Point 1: the dylint lint `nami_recursion` (`lints/src/recursion.rs`, `check_types`), with the
  UI case `lints/ui/recursion_drop_glue.rs`: `Grow` holds itself, its walk holds too many
  types, and it is reported despite its depth-cap line. `Deep` in
  `lints/ui/recursion_drop_glue_unnormalized.rs` reaches the arm of `check_types` for a walk
  that meets a type that does not normalize, but `Deep` does not hold itself, so it shows what
  the lint does, not point 1. Whether such a type should be reported is open (#280).
- Point 2: review only.

## Consequences

- The ADR index, the style guide and the lint's doc state the same rule as point 2.

## Alternatives considered

- **Edit ADR-20261202-0649's Summary in place.** Lost: an ADR on `main` is in force and is not
  edited.
- **Correct only the style guide.** Lost: the ADR index would still show the Summary without the
  condition.

## Evidence

- `lints/src/recursion.rs`, `check_types`: the arms for `DropUnknown::TooLarge` and
  `DropUnknown::Unnormalized` report the type whatever its depth-cap line says.
- `lints/ui/recursion_drop_glue_unnormalized.rs`: a field type nested 130 deep compiles, but
  normalizing the projection it holds passes the default recursion limit of 128, and the type is
  reported despite its depth-cap line. Replacing the `Unnormalized` arm's body with `continue`
  fails that case.

# ADR-20261202-0649: Drop glue of a type with a named depth cap may recurse

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0006 (the no-recursion lint: an exception for the drop glue of a type whose
  nesting depth a named constant caps)
- Summary: A struct or enum that holds itself is reported by `nami_recursion`, unless a line of
  its doc reads ``Nesting depth capped by `NAME` `` and `NAME` is an integer `const` item of the
  type's module, and the lint's walk of what the type holds finishes; the code that builds the
  values must check that constant.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the lint's walk of what the type holds must
  finish
- Changed: 2026-12-23, #1197, ruled by the maintainer: Alternatives, the expect budget is not 2

## Context

The drop glue that the compiler generates for a type that holds itself, such as
`struct Node(Option<Box<Node>>)`, recurses as deep as the values are linked. That makes stack
depth depend on the input, which the no-recursion rule (`docs/TIGER_STYLE.md`, ADR-0006)
forbids, and `nami_recursion` did not report it.

Reporting every such type also reports `xtask`'s `json::Value`, which holds itself through
`Array(Vec<Value>)` and `Object(Vec<(String, Value)>)`. Its depth is already bounded: the parser,
which is the only code that builds nested values outside its tests, refuses to nest deeper than
`DEPTH_MAX`. Rewriting it as an index-linked arena would cost code and buy nothing, since the
stack depth of its drop is bounded by a constant either way.

The maintainer decided on 2026-12-02 to allow an exception for types whose nesting depth is
capped, on the condition that the exception is explicit and checked, never implicit.

## Decision

1. **The drop glue of a type that holds itself is recursion,** and `nami_recursion` reports the
   type where it is defined.
2. **Exception: a named depth cap.** The type is not reported if a line of its doc starts with
   `Nesting depth capped by` and goes on with the name, in backticks, of an integer `const` item
   declared directly in the type's module, not inside a function. The code that links the values
   must refuse to nest deeper than that constant. The lint checks the line and the constant, not
   the code that builds the values: that part is reviewed. The exception applies only where the
   lint's walk of the type finishes: a type whose fields hold more than `DROPPED_TYPES_MAX` types
   (`TooLarge`), or hold a type that does not normalize (`Unnormalized`), is reported whatever its
   doc says.
3. **The marker is checked both ways.** A line with that start that names no such constant is
   reported, and so is one on a type that does not hold itself.
4. **The exception covers only the drop glue.** A `Drop::drop` that reaches itself, and every
   other cycle of calls, is reported as before.

## Enforcement

- Points 1 to 4: the dylint lint `nami_recursion` (`lints/src/recursion.rs`, `check_types`), with
  the UI case `lints/ui/recursion_drop_glue.rs`.
- The second half of point 2, that the code which builds the values checks the cap: review only.

## Consequences

- `json::Value` carries ``/// Nesting depth capped by `DEPTH_MAX`...``.
- A new self-holding type needs either an index-linked layout or a cap that its builder checks.
- No `#[expect]` is spent: the marker is a doc line, so the human-raised budget stays as it is.
- The lint's known gaps, listed in its module doc, include types that hold themselves through an
  associated type of a generic parameter or through `dyn Trait`.

## Alternatives considered

- **`#[expect(nami_recursion, reason = "...")]` naming the cap.** Lost: only a
  human raises the `#[expect]` budget, and the UI cases, which tidy walks, would spend two more. An
  `expect` of a dylint lint also needs `cfg_attr(dylint_lib = "nami_lints", ..)` and a
  `check-cfg` entry, and whatever the lint emits under the `expect` is suppressed, so it could
  not report a reason that names no cap.
- **Exempt tooling (`xtask`).** Lost: the no-recursion rule covers `xtask` too, and an implicit
  exemption by crate is what the maintainer ruled out.
- **Turn `json::Value` into an index-linked arena.** Lost: more code for a depth that is already
  bounded.

## Evidence

- `xtask/src/json.rs`: `value_start` returns an error before it opens an array or an object when
  the stack already holds `DEPTH_MAX` frames.
- A first version of the lint without the exception reported `json::Value` and nothing else in
  the workspace (`just dylint`).

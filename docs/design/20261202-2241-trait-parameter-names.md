# ADR-20261202-2241: Trait parameter names, and syn's visitor

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (points 2 and 3: `renamed_function_params` exempts syn's visitor, and a
  trait's parameter names win over the rules against short and abbreviated names)
- Summary: A trait method's implementation keeps the trait's parameter names, even short or
  abbreviated ones (`f`, `ptr`), except in `syn::visit::Visit`, whose methods name their
  parameter as the code chooses.

## Context

ADR-0033, point 2, switches on `renamed_function_params`: an implementation of a trait method
must keep the trait's parameter names, so that a name means the same at every implementation.
Point 3 switches on `min_ident_chars` (task `naming-rules`), with the equation symbols of
`TIGER_STYLE.md`, Naming, as the only short names, and Naming forbids abbreviations.

The two points disagree where a trait names its parameters with a short or abbreviated name:

- `syn::visit::Visit`, which `xtask` implements in its tidy rules and the ratchet, names the
  parameter of every one of its methods `i`. `i` is not an equation symbol, so no name for these
  84 methods satisfies both lints.
- `Display::fmt` and `Debug::fmt` name their formatter `f`, and `GlobalAlloc` names its
  parameters `ptr` and `new_size`. `f` is an equation symbol that `min_ident_chars` will allow;
  `ptr` is an abbreviation that Naming forbids, though no check reports it today.

## Decision

1. **A trait method's implementation keeps the trait's parameter names,** short or abbreviated
   ones included: `f` in `fmt`, `ptr` in `GlobalAlloc::dealloc`. Where the trait chose the name,
   the trait's name wins over Naming's rules against short and abbreviated names.
2. **Exception: `syn::visit::Visit`.** Its methods name their parameter as the implementation
   chooses (`node` throughout `xtask`), because syn's `i` names nothing and no other check would
   allow it.
3. **Clippy's own exemptions stay:** `From`, `TryFrom` and `FromStr`, whose single parameter
   names what is converted.

## Enforcement

- Point 1: `renamed_function_params` in the workspace lint table, with its planted fixture
  `xtask/fixtures/clippy/renamed_function_params.rs` and the test `signature_lints_fire`.
- Point 2: `clippy.toml`, `allow-renamed-params-for = ["..", "syn::visit::Visit"]`. The task
  `naming-rules` keeps `f` among the allowed short names; a short name that the visitor's
  implementations choose is reported by `min_ident_chars` as anywhere else.
- Point 3: the `..` in the same list keeps clippy's defaults.

## Consequences

- The 84 visitor methods in `xtask` keep descriptive parameter names, and the 8 `fmt`
  implementations and the counting allocator use the trait's names.
- A new trait implementation elsewhere gets no exemption: each one is a new rule change.
- Known gap: no check reports an abbreviation such as `ptr` today; when one does (task
  `naming-rules`, rule `abbreviation`), it must spare names that a trait dictates, as point 1
  says.

## Alternatives considered

- **Rename the visitor parameters to `i`.** It satisfies `renamed_function_params` now, and
  moves the conflict to `naming-rules`, which would then need `i` allowed everywhere or an
  exception of its own.
- **Leave `renamed_function_params` off.** It drops the check for every other trait, the case it
  exists for.
- **An `#[expect]` on each visitor `impl`.** 84 suppressions with one reason, against the budget
  of `#[expect]`s; one line of configuration says the same.

## Evidence

- Strict-rust task `lints-signatures-division`, PR #304: `renamed_function_params` fired 94
  times, 84 of them on `syn::visit::Visit` implementations, 8 on `fmt` and 2 on `GlobalAlloc`.
- syn's generated `Visit` trait names the parameter of every method `i`.

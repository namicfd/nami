# ADR-20261217-0631: A dylint lint bans `dyn` and function pointers that macros write

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261204-1111 (Enforcement, points 1 to 4; Consequences, the first known limit
  of the rule itself)
- Summary: `nami_generated_indirection` reports a `dyn` or function pointer type that a macro's
  expansion writes into a nami crate, outside `xtask` and `agent_token`, `#[cfg(test)]` items and
  what core's and std's built-in derives and `format_args!` write; ADR-20261204-1111's known
  limit for generated code is closed, but for those exemptions.

## Context

ADR-20261204-1111 bans `dyn` trait objects and function pointer types outside `xtask/`, so that
`nami_recursion` has no call through them to miss. Tidy's `kernel-indirection` enforces it on
source text, macro tokens included. Its first known limit: a `dyn` or function pointer that a
derive, an attribute macro or another crate's macro writes into a nami crate is in no file the
rule reads, so the gap stays open for such generated code. Issue #973 tracked the fix.

Measured on 2026-12-17 with `-Zunpretty=expanded` (issue #973): the libraries of `crates/*` and
`task-model` hold 6 generated `dyn` types, all `&[&dyn ::core::fmt::Debug]` from core's
`#[derive(Debug)]` on a struct of more than five fields, and no generated function pointer
type. Those calls end in core's formatting code and close no cycle in nami.

## Decision

1. **The ban of ADR-20261204-1111, point 1, holds for generated code too:** a `dyn` type or a
   function pointer type that a macro's expansion writes into a crate is banned like one written
   in a file. That covers derives, attribute macros, `macro_rules!` and other crates' macros.
2. **Exempt:**
   - the crates below `xtask/`, `xtask` and `agent_token`, as point 2 of ADR-20261204-1111;
   - items under `#[cfg(test)]`, as point 3;
   - what core's and std's built-in derives write, such as the `&[&dyn Debug]` of
     `#[derive(Debug)]`, and what `format_args!`, `format_args_nl!` and `const_format_args!`
     write: their calls end in core's formatting code.
3. **The exemptions differ from the tidy rule's in two places**, both in code that no check read
   before, so neither loosens anything:
   - an out-of-line `#[cfg(test)] mod tests;` is exempt here, as an inline one is: the lint
     sees the `cfg` attribute, not where the module's file is. Point 3 of ADR-20261204-1111
     still covers that file's source text through tidy;
   - the exemption of `xtask/` goes by crate name, so the integration tests below
     `xtask/tests/`, crates of their own, are checked. That is stricter than point 2.
4. A type written in a crate's own source, also as a macro's argument, stays tidy's, and the
   lint does not report it. The one row of `INDIRECTION_EXCEPTIONS` is source text, so it needs
   nothing here.

## Enforcement

- Points 1 to 4: the dylint lint `nami_generated_indirection` (`lints/src/generated_indirection.rs`)
  at `Deny`, with its UI cases `lints/ui/generated_indirection.rs` and
  `lints/ui/generated_indirection_test.rs`. It reads the HIR after expansion and reports each
  `dyn` type and function pointer type whose span comes from a macro's expansion, at the macro's
  call. `just dylint` and `bazel/check.sh` run it on the workspace, all targets, `taskui` left
  out as for every lint (ADR-20261203-0900).
- Tidy's `kernel-indirection` keeps enforcing ADR-20261204-1111 on source text, unchanged.

## Consequences

- ADR-20261204-1111's first known limit of the rule itself, generated code, is closed but for
  the exemptions of point 2 and the gaps below. The other two known limits stand.
- **Known gaps:**
  - A type that a compiler desugaring writes, such as the lowering of `async`, is not a
    macro's expansion and is not reported.
  - The lint judges the innermost macro, the one that wrote the type's tokens, so a built-in
    derive that a nami macro writes is exempt like any other.
  - A function pointer that inference alone introduces, with no type written in the HIR, is not
    seen, here or by tidy.
  - `apps/taskui` is not linted until the lints move to a newer nightly (ADR-20261203-0900).

## Alternatives considered

- **Extend tidy to expand macros.** Lost: tidy reads text and syntax; expansion needs the
  compiler, which is the dylint rung (docs/playbooks/add-a-guardrail.md).
- **Report built-in derives too.** Lost: every `#[derive(Debug)]` on a struct of more than five
  fields would fire, with no cycle in nami to hide, and the fix would be a hand-written `Debug`.
- **Exempt `xtask/` by file path.** Lost: the lint would need the session's source map, which
  an additive rule change may not reach (docs/playbooks/add-a-guardrail.md, step 7); the
  crate name is enough, and its difference only checks more.

## Evidence

- On `main` at 7c96645 with the lint added, `bazel/check.sh` passes: nothing in the workspace is
  reported.
- The UI case `lints/ui/generated_indirection.rs` reports a `dyn` field and a function pointer
  `static` that a `macro_rules!` writes, and a function pointer cast in a macro's body, and
  stays silent on a `dyn` passed as a macro's argument, a written function pointer field,
  `#[derive(Debug)]` on six fields and `println!`.

# ADR-20261204-1111: No `dyn` and no function pointers outside xtask

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0003 (the scope of the ban on `dyn` and function pointers), ADR-0006 (the tidy row
  "no `dyn`/`fn` pointers in `kernels`")
- Summary: No `dyn` trait object and no function pointer type in any Rust file outside `xtask/`,
  except in `#[cfg(test)]` modules, the lints' UI test programs in `lints/ui/`, and the functions
  in tidy's exception table, each of which an ADR names.

## Context

The recursion lint `nami_recursion` (ADR-0006) builds each crate's call graph from the calls it
can resolve. Issue #25 found three shapes that close a cycle it does not see: a `Drop` impl that
reaches itself, a call through `dyn Trait` to a required method, and a function pointer that is
stored in a struct, a static or a table and called by a function that did not name it.

ADR-0003 banned `dyn` and function pointers in `crates/kernels` only, so the last two shapes were
open in every other crate. Following them in the lint would cost much more than a collector arm,
and following stored pointers over-approximates widely.

The maintainer decided on 2026-11-26 to ban the indirection rather than extend the lint: widen
tidy's `kernel-indirection` rule to every nami crate, with a narrow exception table recorded in an
ADR. On 2026-12-04 the code owner added that `xtask` stays out of the rule's scope: it is build
tooling, not numerics code. Both decisions are on issue #25.

The 2026-11-26 decision asked to coordinate the exception list with the architecture work in
PR #45. That PR is on `main` as ADR-0034 to ADR-0043. They resolve every extension point at
compile time (ADR-0037), reject runtime plug-ins through `dyn` (ADR-0035) and keep the ban in
`kernels` unchanged (ADR-0043). None of them needs an exception.

## Decision

1. **No `dyn` trait object and no function pointer type** (`fn(..) -> ..`) appears in a Rust file
   of the repository, whatever crate or workspace it belongs to, except as points 2 to 4 say. A
   call through a generic parameter (`impl Fn`, `F: Fn`) or an enum resolves statically and stays
   allowed.
2. **`xtask/` is out of scope.** It is build tooling, not numerics code.
3. **Test code:** `#[cfg(test)]` modules, as in `kernels` before, and the dylint UI cases in
   `lints/ui/`. Each UI case is a test program whose job is to hold the calls that a lint judges,
   such as a cycle through a function pointer (`lints/ui/recursion_hidden.rs`), so the ban cannot
   apply to them. Integration tests below a `tests/` directory are covered.
4. **Exceptions are per function, in one table:** `INDIRECTION_EXCEPTIONS` in
   `xtask/src/tidy/rust_source.rs`, a row per file and function name with its reason. A function
   is listed only when an API of another crate hands over or asks for the indirection, so no
   generic or enum can replace it. Each row is listed below; a new row needs a policy ADR that
   amends this one.

   | File | Function | Reason |
   |---|---|---|
   | `apps/taskui/src/headless.rs` | `text_system` (both `#[cfg]` variants) | gpui's headless platform takes its text system as `Arc<dyn PlatformTextSystem>`, and `gpui_platform::current_platform(..).text_system()` returns one |

5. **A row that excuses nothing is reported,** so a fix that removes the indirection also removes
   the row.

## Enforcement

- Points 1 to 5: tidy's rule `kernel-indirection` (`xtask/src/tidy/rust_source.rs`), with its
  fixtures and unit tests. It runs on every `.rs` file that tidy walks, so a new crate is covered
  as soon as it exists, wherever it lives: below `crates/`, `apps/`, `lints/` or a new directory.
  Only a path below `xtask/` or `lints/ui/` leaves the rule. The rule keeps its id, which
  predates the widening, so that no check that names it changes.
- Point 4, that a new row comes with an ADR: review. The table is in `xtask/`, so a change to it
  waits for a code owner or the reviewer app (ADR-0022).
- A unit test checks that every row's file exists, so a row cannot outlive its file unseen.

## Consequences

- In every crate except `xtask`, a call resolves statically or is a named exception, so
  `nami_recursion` has no `dyn` call and no stored function pointer to miss there. The one
  exception, in `apps/taskui`, hands a `dyn` value to gpui, which calls it; a cycle through it
  would cross crates, which the lint does not follow in any case. Dylint skips `taskui` until
  the lints move to a newer nightly (ADR-20261203-0900).
- **Known gap: `xtask`.** Cycles through `dyn Trait` and stored function pointers in `xtask` are
  still missed by `nami_recursion`, whose module doc lists them as known gaps. `xtask` holds 57
  such types outside `#[cfg(test)]` modules (2026-12-04). The code owner chose this scope.
- **Known gap: `Drop`.** The ban does not cover issue #25's first shape. PR #147 made
  `nami_recursion` follow `Drop` impls through the `Drop` terminators in each function's MIR; the
  cases it still misses are filed as #157 (drops inside functions of other crates), #211 (values
  that a foreign `Drop` impl owns through a bare pointer) and #223 (types that hold themselves
  through an associated type or `dyn Trait`), and listed in the lint's module doc.
- A UI case may use any indirection. That is the point of a UI case; a lint's own code in
  `lints/src/` is covered.

## Alternatives considered

- **Extend `nami_recursion` to follow `dyn` and stored pointers** (issue #25's proposal). Lost:
  each costs more than a collector arm, and resolving a pointer call to every function of a
  matching signature over-approximates widely. The ban is cheaper and exact.
- **Cover `xtask` too.** Lost: the code owner kept build tooling out of scope on 2026-12-04, and
  its 57 uses would each need a rewrite or a row.
- **Exceptions per file or per crate.** Lost: a row per function keeps an excused file from
  growing new indirection unseen.
- **Rename the rule to `indirection`.** Lost: retiring a rule id fails the required `ratchet`
  check, which only the admin bypass settles (ADR-0022).

## Evidence

Measured on 2026-12-04 by running the widened rule, without exceptions, on `main` at 6e92148:

- `crates/alloc-guard`, `crates/base`, `crates/kernels`, `crates/reference`, `crates/solver` and
  `lints/src`: no hits.
- `apps/taskui`: 2 hits, both in `text_system` in `src/headless.rs`, the row above.
- `lints/ui`: 12 hits in 3 UI cases (`float_reduction.rs` 1, `recursion_hidden.rs` 1,
  `unbounded_for.rs` 10), all deliberate test input.
- `xtask` (out of scope): 57 hits in 15 files.

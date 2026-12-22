# ADR-20261204-1111: No `dyn` and no function pointers outside xtask

- Date: 2026-12-04
- Deciders: maintainer
- Amends: ADR-0003 (the scope of the ban on `dyn` and function pointers), ADR-0006 (the tidy row
  "no `dyn`/`fn` pointers in `kernels`")
- Summary: No `dyn` trait object and no function pointer type in any Rust file outside `xtask/`,
  except in `#[cfg(test)]` modules, the lints' UI test programs in `lints/ui/`, and the functions
  in tidy's exception table, each of which an ADR names.
- Changed: 2026-12-22, #1113, ruled by the maintainer: Consequences lists the limit for a `dyn`
  or function pointer that a coercion or inference introduces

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
   of the repository, whatever crate or workspace it belongs to, except as points 2 to 4 say.
   That includes the tokens of a macro invocation, a `macro_rules!` body and the arguments of
   an attribute, such as `#[attr(f: fn(u8))]`. A call through a generic parameter (`impl Fn`, `F: Fn`) or an enum resolves statically and stays allowed.
2. **`xtask/` is out of scope.** It is build tooling, not numerics code.
3. **Test code:** `#[cfg(test)]` modules, as in `kernels` before, and the dylint UI cases in
   `lints/ui/`. Each UI case is a test program whose job is to hold the calls that a lint judges,
   such as a cycle through a function pointer (`lints/ui/recursion_hidden.rs`), so the ban cannot
   apply to them. Integration tests below a `tests/` directory are covered, and so is the file
   of an out-of-line `#[cfg(test)] mod tests;`: a test module is exempt only when it is inline.
4. **Exceptions are per function, in one table:** `INDIRECTION_EXCEPTIONS` in
   `xtask/src/tidy/rust_source.rs`. A row names a file, a function name, how many functions of
   that name in the file hold an excused indirection (more than one only for the `#[cfg]`
   variants of one function), and its reason. A row excuses the whole signature and body of its functions,
   not only the part that the other crate's API requires. Not excused: an item declared inside
   an excused function, such as a `static` table, and the raw tokens inside it (a macro
   invocation's, which may declare items as `thread_local!` does, and an attribute's
   arguments). A function is listed only when an API of
   another crate hands over or asks for the indirection, so no generic or enum can replace it.
   Each row is listed below; a new row needs a policy ADR that amends this one.

   | File | Function | Count | Reason |
   |---|---|---|---|
   | `apps/taskui/src/headless.rs` | `text_system` | 2 (one per `#[cfg]` variant) | gpui's headless platform takes its text system as `Arc<dyn PlatformTextSystem>`, and `gpui_platform::current_platform(..).text_system()` returns one |

5. **A row whose count does not match the file is reported:** a new function of the same name
   with an indirection is not excused unseen, and a fix that removes an indirection also
   corrects or removes the row.

## Enforcement

- Points 1 to 5: tidy's rule `kernel-indirection` (`xtask/src/tidy/rust_source.rs`), with its
  fixtures and unit tests. It reads the syntax tree and, where `syn` leaves raw tokens, the
  tokens of each macro and the arguments of each list attribute (`#[name(..)]`): there a
  `dyn`, and an `fn` directly followed by `(`. It runs on every
  `.rs` file that tidy walks, so a new crate is covered as soon as it exists below `crates/`,
  `apps/`, `lints/` or a new directory. Besides the known limits under Consequences, only what
  points 2 to 4 name leaves the rule: a path below `xtask/` or `lints/ui/`, an inline
  `#[cfg(test)]` module, and the functions of a row of `INDIRECTION_EXCEPTIONS`. The rule keeps
  the id `kernel-indirection`, because the required `ratchet` check names rules by id
  (ADR-0022).
- Point 4, that a new row comes with an ADR: review. The table is in `xtask/`, so a change to it
  waits for a code owner or the reviewer app (ADR-0022).
- A unit test checks that every row's file exists, so a row cannot outlive its file unseen.

## Consequences

- In the source of every crate except `xtask`, outside `#[cfg(test)]` modules, a call resolves
  statically or is a named exception, so `nami_recursion` has no `dyn` call and no stored
  function pointer to miss there, but for the limits listed below. In `#[cfg(test)]` modules,
  which `cargo xtask dylint` checks too (`--all-targets`), the gap stays open. The one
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
- **Known limits of the walk,** shared by every tidy rule: tidy skips the root's `target/`,
  `docs/`, `.git/` and `.claude/`, `lints/target/`, `xtask/fixtures/`, and nested checkouts, so
  a crate below one of those is not checked. The walk follows symbolic links, so a link below
  `xtask/` or `lints/ui/` to a file that no other path reaches would leave that file unchecked;
  no such link exists.
- **Known limits of the rule itself,** filed together as #422:
  - It reads source text, while `nami_recursion` sees the code after macro expansion (the
    type-checked HIR, and MIR for drops). A `dyn` or a function pointer that
    a derive, an attribute macro or another crate's macro emits into a nami crate is in no file
    the rule reads, so the gap stays open for such generated code.
  - In macro tokens it sees an `fn` only when `(` follows directly. An `fn` whose parameter
    list is a metavariable, such as `fn $args -> $ret` in a `macro_rules!` body, is not seen.
  - The count check counts functions, so one change that removes the indirection from one
    excused function and adds it to a new function of the same name keeps the count, and the
    new function is excused. That takes two edits in one change; review catches it.
- **Known limit: a `dyn` or function pointer that no source text writes.** Where another crate's
  signature asks for a trait object, an unsized coercion or inference introduces the `dyn` type
  at the call site, and the rule, which reads source text, does not see it. The same holds for a
  function pointer that inference alone introduces (ADR-20261217-0631, Known gaps). The solver's
  hand-written `Debug` impls meet the limit where they call core's `DebugStruct::field`, which
  takes a `&dyn Debug`. Both GUI apps meet it twice in `app()`, in `apps/taskui/src/headless.rs`
  and `apps/viewer/src/headless.rs`, where they call gpui's `HeadlessAppContext::with_platform`:
  `Arc::new(())` coerces to `Arc<dyn AssetSource>`, and the return type of the renderer factory,
  `gpui_platform::current_headless_renderer`, holds a `Box<dyn PlatformHeadlessRenderer>` that
  only `gpui_platform` writes. gpui calls both values, so a cycle through one would cross crates,
  as for the two `text_system` exceptions (ADR-20261222-0904, point 2). To rewrite a `dyn` so
  that it is only inferred, in place of asking for a row, is still a route round the check
  (ADR-20261222-0904, Context).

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

These counts are from the syntax tree alone. With the macro tokens read too, the whole tree
outside `xtask/` and `lints/ui/` still has no hit but the excused `text_system`.

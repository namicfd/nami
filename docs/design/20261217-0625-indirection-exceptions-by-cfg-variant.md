# ADR-20261217-0625: Indirection exceptions by cfg variant

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261204-1111 (points 4 and 5, its row table, Enforcement, and the known limits
  of the rule itself under Consequences)
- Summary: A row of `INDIRECTION_EXCEPTIONS` lists the `#[cfg]` predicate of each excused
  variant, not a count, and excuses only top-level functions of its name with a listed
  predicate; in macro tokens, an `fn` followed by a `$` metavariable counts as a function
  pointer unless it starts a function item or a matcher's fragment. Of the rule's three known
  limits, only generated code stays, measured and tracked by #973.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended

## Context

ADR-20261204-1111 bans `dyn` trait objects and function pointer types outside `xtask/`, through
tidy's rule `kernel-indirection`. Its Consequences listed three known limits of the rule itself,
filed together as issue #422:

- generated code: the rule reads source text, so a `dyn` or a function pointer that a macro
  emits is in no file it reads;
- in macro tokens, an `fn` counted only when `(` followed directly, so `fn $args -> $ret` in a
  `macro_rules!` body passed;
- a row of `INDIRECTION_EXCEPTIONS` counted the functions of its name that held an indirection,
  so one change that removed the indirection from one excused variant of `text_system` and
  added a new `text_system` with a `dyn`, in a module, an `impl` or a trait, kept the count, and
  the new function was excused.

The last two are tidy-sized and closed here.

## Decision

1. **ADR-20261204-1111, point 4, what a row names.** Read "A row names a file, a function name,
   how many functions of that name in the file hold an excused indirection (more than one only
   for the `#[cfg]` variants of one function), and its reason." as "A row names a file, a
   function name, the `#[cfg]` predicate of each excused variant of that function (`""` for a
   function without one), and its reason. It excuses only function items at the top of the
   file, of its name, whose predicate it lists, whitespace aside; two such functions of one name
   and one predicate do not compile, so a new function of the row's name is never excused."
2. **ADR-20261204-1111, point 4, the row table.** Its column "Count" is "Variants", and the
   `text_system` row lists `target_os = "linux"` and `not(target_os = "linux")` instead of
   "2 (one per `#[cfg]` variant)".
3. **ADR-20261204-1111, point 5.** Read it as: "**A row that does not match the file is
   reported:** a new function of the row's name with an indirection is not excused and is
   reported where it is, and a listed variant that is missing or holds no indirection reports
   the row, so a fix that removes an indirection also corrects or removes the row."
4. **ADR-20261204-1111, Enforcement, the macro tokens.** Read "there a `dyn`, and an `fn`
   directly followed by `(`" as "there a `dyn`, an `fn` directly followed by `(`, and an `fn`
   followed by a `$` metavariable, unless an identifier and then `(`, `<` or `:` follow, as in a
   function item `fn $name(..)` or a matcher's `(fn $name:ident)`".
5. **ADR-20261204-1111, Consequences, the known limits of the rule itself.** Read the item that
   begins "**Known limits of the rule itself,** filed together as #422" as these two:
   - "**Known limit of the rule itself: generated code.** It reads source text, while
     `nami_recursion` sees the code after macro expansion (the type-checked HIR, and MIR for
     drops). A `dyn` or a function pointer that a derive, an attribute macro or another crate's
     macro emits into a nami crate is in no file the rule reads, so the gap stays open for such
     generated code. Issue #973 tracks a lint on the expanded code."
   - "**Known limits in macro tokens.** An `fn` that a macro takes in as a metavariable of its
     own, as in `$kw $args` called with `fn`, is not seen. A function item whose parameter list
     is a metavariable, `fn $name $params`, is reported as a function pointer."

The rest of ADR-20261204-1111 stands.

## Enforcement

- Points 1 to 3: tidy's rule `kernel-indirection` (`xtask/src/tidy/rust_source.rs`): the field
  `variants` of `IndirectionException`, `excusable_functions`, and
  `miscounted_indirection_exceptions`, with the unit tests `indirection_exceptions_are_narrow`
  and `indirection_exception_rows_match_the_file`.
- Point 4: the same rule's `token_indirections` and `names_function_item`, with the unit test
  `kernel_indirection_reads_metavariable_parameters`.
- Point 5 records limits; it has no mechanism.

## Consequences

- A change that moves the `dyn` of `text_system` into another function of that name fails tidy,
  wherever the new function is.
- A new row, or a new variant of an excused function, has to list the variant's `#[cfg]`
  predicate as written, whitespace aside. A predicate written another way, such as
  `all(target_os = "linux")`, is a different variant and is reported until the row lists it.
- A `macro_rules!` body that writes a function pointer type with a metavariable parameter list
  is reported. A function item with a metavariable parameter list is reported too (point 5);
  no macro in the workspace has either.

## Alternatives considered

- **Key each row on the function's signature text** (#422's other proposal). Lost: two
  variants with one signature, as `text_system`'s are, cannot be told apart, and a copy of the
  signature in a module or an `impl` would still be excused.
- **Report every `fn $` in macro tokens.** Lost: it would also report the common function item
  `fn $name(..)` and a matcher's `fn $name:ident`.
- **Close the generated-code limit here, with a dylint lint.** Lost for this change: the lint
  must exempt code from core's derives (Evidence), which is more than a tidy fix; #973 tracks it.

## Evidence

- No `macro_rules!` body in the workspace outside `xtask/` and `lints/ui/` holds `fn $`
  (`grep -rn 'fn \$'`, 2026-12-17).
- Generated code, measured on 2026-12-17 at f2aa2f8 with `-Zunpretty=expanded` on the
  libraries of `crates/*` and `task-model`: 6 generated `dyn` types, all
  `&[&dyn ::core::fmt::Debug]` from core's `#[derive(Debug)]` on a struct of more than five
  fields (solver 4, reference 1, task-model 1), and no generated function pointer type.
  `apps/taskui` and `lints/src` were not measured.

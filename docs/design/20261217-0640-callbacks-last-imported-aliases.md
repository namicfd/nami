# ADR-20261217-0640: `callbacks-last-imported` reads a crate's aliases across its files

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261217-0441 (point 1, the item on a type alias; point 2, the issue that tracks
  it)
- Summary: The workspace rule `callbacks-last-imported` reads a parameter's type through the type
  aliases that other files of its crate declare, reached through a `use`, a `crate::`, `self::`
  or `super::` path or a module path (#961); the item on a type alias in ADR-20261204-1501,
  point 4, keeps as limits only the aliases that neither it nor `callbacks-last` reads.

## Context

ADR-20261217-0441, point 1, reads the item on a type alias in ADR-20261204-1501, point 4, as
"`callbacks-last` does not see a callback behind a type alias declared in another file or
imported from one, or behind an alias that it does not read (its row in
`xtask/src/tidy/registry.rs` lists the aliases it reads) (#961), nor a callback passed as a type
argument of a path that gives more or fewer types than its alias has type parameters; the
narrower rest of the limit of #442, accepted in comment 4804768775, 2026-12-04;".

`callbacks-last` reads one file, so it cannot see an alias of another. Issue #961 proposed a
workspace pass that collects every crate's type aliases by module path and resolves a `use` or
a `crate::` path to the declaring file. The fix adds that pass as the workspace rule
`callbacks-last-imported`, beside `callbacks-last`, which is unchanged. It reads only where the
path leads to exactly one alias that no `cfg` gates, and leaves a file with a glob `use` or a
`mod` item with an attribute unread. Its row in `xtask/src/tidy/registry.rs` gives its exact
reach.

So the item overstates the gap: it lists callbacks that tidy now reports. This only tightens a
check. Since ADR-20261129-1613, an ADR on `main` changes only through a new ADR.

## Decision

1. **ADR-20261217-0441, point 1.** Read the item on a type alias in ADR-20261204-1501, point 4,
   as: "`callbacks-last` and `callbacks-last-imported` do not see a callback behind a type
   alias that neither of them reads (their rows in `xtask/src/tidy/registry.rs` list the
   aliases each reads), such as one in a file with a glob `use`, one behind a re-export, or an
   alias of an alias declared in another file, nor a callback passed as a type argument of a
   path that gives more or fewer types than its alias has type parameters; the narrower rest
   of the limit of #442, accepted in comment 4804768775, 2026-12-04;".
2. **ADR-20261217-0441, point 2, and its Enforcement.** This pull request closes #961, and no
   issue tracks the rest of the type-alias limit (Consequences). So read the text that point 2
   gives ADR-20261210-1343, point 5, as "the rest of the type-alias limit, less the alias's
   type arguments, which pull request #963 closed with #794, and less the aliases of other
   files that `callbacks-last-imported` reads, which pull request #984 closed with #961, is
   accepted with no issue", and the list as "#770, #773, #774 and #795". Read the
   Enforcement's sentence "Issue #961 tracks the alias in another file and the alias that the
   rule does not read" as "The rows of `callbacks-last` and `callbacks-last-imported` record
   the aliases that neither reads".

The rest of ADR-20261217-0441 and of ADR-20261204-1501, point 4, stands.

## Enforcement

- `imported_callbacks` in `xtask/src/tidy/naming.rs` is the rule, and `crate_modules` in
  `xtask/src/tidy/workspace.rs` gives each file's crate and module path. The
  `callbacks_last_imported_*` tests in `naming.rs`, the case in `broken_workspace()` in
  `xtask/src/tidy.rs` and the workspace cases in `xtask/fixtures/workspace/callbacks-last-imported/`
  pin it. The rows of `callbacks-last` and `callbacks-last-imported` record the limits that
  remain.

## Consequences

- Tidy reports a callback behind an alias of another file of the crate, in the cases that the
  new row lists. No nami code hits it today, so nothing needs fixing.
- The limits that remain have no issue: each reads a parameter as without that alias, so it
  misses only a callback hidden that way, and reading them would need a resolver that follows
  re-exports, globs and `cfg`s, which is far more machinery than the gap is worth.
- The Sources part of tidy reads the crates' `mod` chains once more, and parses again the files
  that declare an alias or name one.

## Alternatives considered

- **Report a parameter whose type is a path that the rule cannot resolve.** It would fire on
  almost every function that takes an imported type before another parameter, as #961 says.
- **Resolve every `use`, glob and `cfg` as rustc does.** That is a name resolver; the cases
  that are read cover what nami writes.

## Evidence

- Issue #961, which proposed the design, and pull request #963, which closed #794.
- `cargo xtask tidy` on this tree reports no `callbacks-last-imported` violation.

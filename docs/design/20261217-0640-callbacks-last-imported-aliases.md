# ADR-20261217-0640: `callbacks-last-imported` reads a crate's aliases across its files

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-20261217-0441 (points 1, 2 and 3, Enforcement, Summary, Context and Evidence:
  the item on a type alias and the issue that tracks it)
- Summary: The workspace rule `callbacks-last-imported` reads a parameter's type through the type
  aliases that other files of its crate declare, reached through a `use`, a `crate::`, `self::`
  or `super::` path or a module path (#961); the item on a type alias in ADR-20261204-1501,
  point 4, keeps as limits the aliases that neither it nor `callbacks-last` reads, which #1004
  tracks, and the shifted type arguments that #983 tracks.

## Context

ADR-20261217-0441, point 1, reads the item on a type alias in ADR-20261204-1501, point 4, as
"`callbacks-last` does not see a callback behind a type alias declared in another file or
imported from one, or behind an alias that it does not read (its row in
`xtask/src/tidy/registry.rs` lists the aliases it reads) (#961), nor a callback passed as a type
argument of a path that gives more or fewer types than its alias has type parameters, such as
one that leaves a parameter to its default, or given as a default, nor one passed to an alias
with a const parameter, whose type arguments the rule may bind to the wrong parameters (#983);
the narrower rest of the limit of #442, accepted in comment 4804768775, 2026-12-04;". Its
point 2 makes ADR-20261204-1501's Enforcement say that issues #770, #773, #774, #961 and #983
track their fixes, #961 the alias in another file and the alias that the rule does not read.
Its point 3 and its own Enforcement say the same of #961.

`callbacks-last` reads one file, so it cannot see an alias of another. Issue #961 proposed a
workspace pass that collects every crate's type aliases by module path and resolves a `use` or
a `crate::` path to the declaring file. The fix adds that pass as the workspace rule
`callbacks-last-imported`, beside `callbacks-last`, which is unchanged. It reads only where the
path leads to exactly one alias that no `cfg` gates, and leaves a file with a glob `use` or a
`mod` item with an attribute unread. Its row in `xtask/src/tidy/registry.rs` gives its exact
reach. It binds an alias's type arguments as `callbacks-last` does, so the limit that #983
tracks holds for it too.

So the item overstates the gap, and the record would name #961, which this fix closes, as the
issue that tracks the rest. This only tightens a check. Since ADR-20261129-1613, an ADR on
`main` changes only through a new ADR.

## Decision

1. **ADR-20261217-0441, point 1.** Read the item on a type alias in ADR-20261204-1501, point 4,
   as: "`callbacks-last` and `callbacks-last-imported` do not see a callback behind a type
   alias that neither of them reads (their rows in `xtask/src/tidy/registry.rs` list the
   aliases each reads), such as one in a file with a glob `use`, one behind a re-export, or an
   alias of an alias declared in another file, nor a callback passed as a type argument of a
   path that gives more or fewer types than its alias has type parameters, such as one that
   leaves a parameter to its default, or given as a default, nor one passed to an alias with a
   const parameter, whose type arguments the rules may bind to the wrong parameters (#983);
   the narrower rest of the limit of #442, accepted in comment 4804768775, 2026-12-04;".
2. **ADR-20261217-0441, point 2.** Read the sentence that it gives ADR-20261204-1501's
   Enforcement, point 4, as "issues #770, #773, #774, #983 and #1004 track their fixes: #983 a path
   whose type arguments a default or a const parameter shifts, which the row records only
   where the path gives more or fewer types than the alias has type parameters, and
   ADR-20261217-0441 where a const parameter shifts them with the counts equal. The rest of the
   type-alias limit, which pull request #769 left recorded in the `callbacks-last` row when it
   closed #442, less the alias's type arguments, which pull request #963 closed with #794, and
   less the aliases of other files that `callbacks-last-imported` reads, which pull request
   #984 closed with #961, is tracked by #1004: the aliases that neither rule reads".
3. **ADR-20261217-0441, point 3.** Read the text that it gives ADR-20261210-1343's
   Enforcement, the type-alias item, with "issue #961 tracks the alias in another file and the
   alias that the rule does not read, and issue #983 a path whose type arguments a default or a
   const parameter shifts" read as "the aliases that neither `callbacks-last` nor
   `callbacks-last-imported` reads are tracked by issue #1004, and issue #983 tracks a path
   whose type arguments a default or a const parameter shifts".
4. **ADR-20261217-0441, Enforcement, Summary, Context and Evidence.** Read "Issue #961 tracks
   the alias in another file and the alias that the rule does not read;" as "The rows of
   `callbacks-last` and `callbacks-last-imported` record the aliases that neither reads, which
   issue #1004 tracks;"; the Summary's "#961 tracks two" and the Context's "#961 tracks the first
   two limits" as "#961 tracked two, closed by `callbacks-last-imported` as far as its row
   says"; and the Evidence's "issue #961 and issue #983, which track the rest" as "issue #961,
   closed by pull request #984, and issues #983 and #1004, which track the rest".

The rest of ADR-20261217-0441 and of ADR-20261204-1501, point 4, stands.

## Enforcement

- `imported_callbacks` in `xtask/src/tidy/naming.rs` is the rule, and `crate_modules` in
  `xtask/src/tidy/workspace.rs` gives each file's crate and module path. The
  `callbacks_last_imported_*` tests in `naming.rs`, the case in `broken_workspace()` in
  `xtask/src/tidy.rs` and the workspace cases in
  `xtask/fixtures/workspace/callbacks-last-imported/` pin it. The rows of `callbacks-last` and
  `callbacks-last-imported` record the limits that remain, except the one that only
  ADR-20261217-0441 records.

## Consequences

- Tidy reports a callback behind an alias of another file of the crate, in the cases that the
  new row lists. No nami code hits it today, so nothing needs fixing.
- Issue #1004 tracks the aliases that neither rule reads, every form that the two rows
  record, such as a glob `use`, a re-export, an alias of an alias declared in another file, an
  alias from another crate of the workspace, and a file behind a `cfg` or a `#[path]`; an
  alias from a crate outside the workspace is out of its scope. Each is read as
  without that alias, so it misses only a callback hidden that way; no nami code hides one so
  today. #983 stays open for the shifted type arguments.
- The Sources part of tidy reads the crates' `mod` chains once more, and parses again the files
  that declare an alias or name one.

## Alternatives considered

- **Report a parameter whose type is a path that the rule cannot resolve.** It would fire on
  almost every function that takes an imported type before another parameter, as #961 says.
- **Resolve every `use`, glob and `cfg` as rustc does.** That is a name resolver; the cases
  that are read cover what nami writes.

## Evidence

- Issue #961, which proposed the design, pull request #963, which closed #794, and issues #983
  and #1004.
- `cargo xtask tidy` on this tree reports no `callbacks-last-imported` violation.

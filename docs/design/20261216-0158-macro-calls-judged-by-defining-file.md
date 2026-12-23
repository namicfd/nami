# ADR-20261216-0158: A test rule's name is a macro's only where the macro's own file is loaded

- Date: 2026-12-16
- Deciders: maintainer (the code owner, on #653, 2026-12-16)
- Amends: ADR-20261207-0215 (point 3, "A plain call of another test rule's name is judged in
  the macro's body only where its file defines that macro or loads it from the build's own
  `.bzl` files; ...")
- Summary: A plain call of a test rule's name is judged in the build's macro only where its
  file defines that macro, or loads it from the `.bzl` file that defines it; a `.bzl` file
  that only passes a macro on is not followed, and a call loaded from it is judged as the rule.
- Changed: 2026-12-23, #1122, ruled by the maintainer: the Context drops the freeze of ADRs, which
  ADR-20261222-1352 ended

## Context

ADR-20261207-0215 point 3 judges a plain call of a test rule's name, such as `cc_test(`, in
the body of the build's macro of that name only where the call's file defines the macro or
"loads it from the build's own `.bzl` files"; anywhere else it is the rule itself, which runs
no hermetic wrapper. #643 (the fix for #641) made `own_macros` in
`xtask/tests/bazel_hermetic.rs` stricter than that: a loaded name counts as the macro only when
the `.bzl` file that the `load` names has the `def` itself. A `.bzl` file that loads one of the
build's macros and passes it on, a hub, is not followed:

```starlark
# bazel/hub.bzl
load("//bazel:xtask.bzl", _xtask_test = "xtask_test")
xtask_test = _xtask_test

# BUILD.bazel
load("//bazel:hub.bzl", "xtask_test")
xtask_test(name = "t", binary = ":b")
```

The guard reports the `BUILD` call as the test rule `xtask_test`, which runs no hermetic
wrapper, although point 3's text exempts it: the hub is one of the build's own `.bzl` files.
The code fails hard and on the safe side, no such hub exists, and the call can load the macro
from `//bazel:xtask.bzl` instead. #641 also asked that point 3 be reworded to say so; #643
changed only the code (#653). This ADR rewords it.

## Decision

1. **ADR-20261207-0215 point 3's sentence on plain calls now reads:** a plain call of another
   test rule's name is judged in the macro's body only where its file defines that macro with
   `def`, or loads it from the `.bzl` file of this repository that defines it with `def`;
   anywhere else, and as `native.<name>` always, it is judged as the rule itself.
2. **A `.bzl` file that only loads a macro and passes it on defines no macro.** The guard does
   not follow it, so a call of a name loaded from it is judged as the rule and reported. Load
   the macro from the file that defines it instead.

This tightens the text to what the guard already enforces; it loosens nothing, and the guard's
code does not change. The rest of point 3 stands.

## Enforcement

- `own_macros` in `xtask/tests/bazel_hermetic.rs`, which `no_test_reads_the_host_environment`
  runs: it takes a loaded name for the macro only when the `.bzl` file that the `load`'s label
  names, in this repository, has a `def` of that name. It does not look at what a file without
  that `def` passes on, so a hub of the build's macro is reported as a hub of a rule is. It
  resolves a `:name.bzl` label against the loading file's directory, where Bazel uses the
  file's package, the nearest directory above it with a `BUILD` file. The two differ only for a
  `.bzl` file in a directory with no `BUILD` file, of which none exists: a known limit that
  `loaded_path`'s doc names.
- `the_guard_fires_on_every_banned_form` plants a `BUILD.bazel` that loads `cc_test` from a
  `.bzl` file with no `def` of it, which passes `@rules_cc`'s `cc_test` on, and expects the
  finding; it plants the loads from the defining file, by each form of its label, and expects
  none.

## Consequences

- A hub that re-exports the build's macros cannot be used for test macros: every `BUILD` file
  loads a test macro from the file that defines it. No such hub exists today.
- The ADR's text and the guard agree, so an agent who reads point 3 writes a `load` that the
  guard accepts.

## Alternatives considered

- **Follow re-exports** (#653, option (a)): take a name as the macro when a `.bzl` file loads
  it from one that defines it or that passes such a macro on by assignment, followed
  transitively with a bound. It is more code in the guard, for a hub that no file needs, and
  the code owner chose the defining-file rule instead.
- **Leave point 3 as it is.** Its text would exempt a call that the guard reports, so the ADR
  and the check would disagree.

## Evidence

- The code owner's ruling on #653 (2026-12-16): option (b), keep the code and amend point 3 to
  the defining-file rule; a re-exporting hub is not followed and stays reported.
- #641, which found the looser check and asked for point 3's rewording, and #643, which fixed
  the code.
- `own_macros` and `the_guard_fires_on_every_banned_form` in `xtask/tests/bazel_hermetic.rs` on
  `main` at 7b5b978.

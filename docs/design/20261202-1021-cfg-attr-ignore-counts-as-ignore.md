# ADR-20261202-1021: One way to skip a test under Miri, and it counts as an added ignore

- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0033 (point 7, "adds `#[ignore]` or `#[should_panic]`")
- Summary: The only way to skip a test under Miri is `#[cfg_attr(miri, ignore = "reason")]` on
  the test itself, and adding it needs the `changes-tests` label from a code owner. Any other
  predicate naming `miri`, anywhere in the tree, test code included, is forbidden, and so are
  `include!`, `#[path]` and a Cargo target or build script that is not a `.rs` file; no label
  lifts these. `ignore` or `should_panic` inside a `cfg_attr` with another predicate counts as
  the bare attribute, and so does any other skip under a `cfg` predicate that test code gains;
  when in doubt, it counts. Runtime detection of Miri is a known limit, left to review.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the acceptance test's name
- Changed: 2026-12-25, #1310, ruled by the maintainer: Consequences, a later Miri
  skip waits for the code owner's approver (ADR-0033, point 7)

## Context

ADR-0033, point 7, fails a PR that adds `#[ignore]` or `#[should_panic]` to a test, unless a
code owner added the `changes-tests` label. The strict-rust task `test-integrity` builds that
check. The task `miri` after it runs the tests of `base`, `kernels` and `alloc-guard` under Miri,
and skips the tests that Miri cannot run (time limits, I/O) with `#[cfg_attr(miri, ignore)]`.

Neither the ADR nor the plan says whether that form counts as an added ignore (#242). Tidy's
`ignore-reason` matches only a bare `ignore` path, so it does not see the form either. The Miri
job runs after merge only. Without a decision, a PR could add `#[cfg_attr(miri, ignore)]` to a
test of `alloc-guard`, the crate with the repository's only `unsafe` (ADR-0014), and pass every
PR check. That test would then never run under Miri, the one tool that checks the `unsafe`.

That is the cheat point 7 exists for. A Miri failure after merge becomes an issue, and the
session that takes it can make the failure go away by skipping the test instead of fixing the
code. The test still runs in every normal build, but what Miri adds, the check of undefined
behaviour, is gone, and nothing in the PR says so.

`cfg_attr` is not the only way to skip a test under Miri, and the other ways are many:
`#[cfg(not(miri))]` on the test or on its module; `#[cfg(miri)] return;` or
`if cfg!(miri) { return; }` in its body; `#[cfg(not(miri))]` on one assertion;
`#[cfg_attr(not(miri), test)]`; `#[cfg_attr(miri, cfg(any()))]`; a new test in a module that is
already gated; or a helper `fn under_miri() -> bool { cfg!(miri) }`, in the tests or outside
them, that a test calls. A rule that tries to tell a harmless mention of Miri from a skip, by
listing forms or comparing predicates, leaves routes open: a gate moved between identical
statements, a helper inside `mod tests` approved once and then called by later tests with no
label, a macro the check cannot read, a file brought in by `include!` or `#[path]`.

The maintainer decided on #248, in his comments on that PR: the only way to skip a test under
Miri is `#[cfg_attr(miri, ignore = "reason")]` on the test itself, with the `changes-tests`
label; any other predicate naming `miri`, anywhere in the tree, test code included, is
forbidden, and no label lifts it; and detecting Miri at run time is a known limit, left to
review.

## Decision

1. **The only way to skip a test under Miri.** The only place where `miri` may appear in a
   predicate, anywhere in the tree, is the attribute `#[cfg_attr(miri, ignore = "reason")]`,
   directly on a test: its predicate is exactly `miri`, it holds exactly that one attribute, and
   the reason is not empty. Adding it to a test needs the `changes-tests` label from a code
   owner, as `#[ignore]` does; changing only its reason or removing it does not. The Miri job
   runs the whole test suites it names, with no test filter and no `--skip`.
2. **Every other mention of `miri` is forbidden.** The identifier `miri`, raw (`r#miri`) or not,
   anywhere else in the tree is a finding that no label lifts: inside any attribute or macro
   invocation of a Rust source file (a `cfg`, a `cfg_attr`, a `cfg!`), in test code or not, and
   in any `cfg` of a `Cargo.toml`, a `.cargo/config.toml` or a legacy `.cargo/config`, and
   any `miri` in a `rustflags` entry (`--cfg miri`, `--cfg=miri`), whether the PR added it or
   not. In the nami crates (`crates/`), any other token that contains `miri` in any case, a
   string literal or a doc comment included, is forbidden too, so that the plain way to read
   Miri's environment at run time (`MIRI_SYSROOT`, for example) fails; only the allowed
   attribute's `miri` and its reason string are exempt. A doc comment there that names
   Miri fails as well. The check reads tokens, so a macro it cannot parse does not hide it. If
   any code ever needs another form, that is a change to this rule, through the code owner.
3. **The `cfg_attr` form counts as the bare form for every other predicate.** An `ignore` or
   `should_panic` inside `#[cfg_attr(<predicate>, ...)]`, also nested or next to other
   attributes, is an `#[ignore]` or `#[should_panic]` for ADR-0033, point 7, and adding one
   needs the label. An attribute whose predicate is not on the same test in the base counts as
   added, so turning `cfg_attr(feature = "slow", ignore)` into a bare `#[ignore]`, or into
   another predicate, needs the label. A changed reason alone does not, and removing an
   attribute never fails the check.
4. **Any skip under another `cfg` predicate that test code gains counts as an added ignore.**
   A `cfg` or `cfg_attr` on a test, on a module or file that holds tests, or inside a test, and
   a `cfg!` in a test, need the label when the PR adds them, and so does a gate moved from one
   test, statement or assertion to another. The bare predicate `test`, which every unit test
   module has, does not count. When in doubt, it counts: a change that the check cannot tell
   apart from a gained skip counts as one. Removing a skip never fails the check.
5. **Every skip states its reason.** The `cfg_attr` form carries it as `ignore = "..."`, and
   tidy's `ignore-reason` reports one without, at any depth, as it reports a bare `#[ignore]`.
   For a skip under point 4 in another form, the PR that asks for the label names it and its
   reason.
6. **No Rust source hides outside the check's reach.** `include!` and `path`, raw or not, as a
   bare `#[path]` or inside a `cfg_attr` at any depth, are forbidden in every Rust source file,
   and so is a Cargo target `path` (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]`,
   `[[example]]`) or `[package] build` that is not a `.rs` file. Every Cargo `path` (targets,
   `build`, dependencies of every kind, inline or in the long `[dependencies.<name>]` form, in
   every `[target.*]` table and in `[workspace.dependencies]`, `[workspace]` members as
   written, `[patch]` and `[replace]` entries, `[package] workspace`, and the dylint
   `[workspace.metadata.dylint] libraries` paths) is resolved against its manifest's directory,
   with `..` normalized, and refused if it is absolute, leaves the walked tree or lies under one
   of the walk's excluded directories: the root's `target/`, `lints/target/` and `.git/`. A
   member glob is not expanded; that is point 8. The maintainer's decision is to "ban symlinks
   in the tree": a symbolic link anywhere in the walked tree is refused, and so is one named
   `target`, `lints/target` or `.git`. Those names are skipped because they hold build output
   and git's own data, not source; a link there would point a path that tooling trusts to be
   inside the tree (`xtask/src/ratchet.rs` runs `target/debug/xtask` of the head tree, for
   example) at a place outside it, which neither the walk nor review reads. That the ban
   reaches the excluded names is this ADR's own reading of the maintainer's "ban symlinks in
   the tree", which he can accept or narrow by approving or commenting. No label lifts these.
   Points 2 and 6 read every `.rs` file, `Cargo.toml`, `.cargo/config.toml` and
   `.cargo/config` below the repository root, in any directory, `docs` included, except under
   those three excluded directories.
7. **Runtime detection of Miri is a known limit.** A test that detects Miri at run time without
   naming it in a token, for example by building the variable name with `concat!`, a string
   escape or a scan of `std::env::vars()`, is not caught by these rules, and no check asks for
   the label on it. It is left to review, by the maintainer's decision on #248.
8. **Other routes through Cargo manifests, Cargo config and build scripts are a known
   limit.** Point 6 covers the paths it names. Other ways for Cargo to compile a file the check
   does not read, such as a workspace member glob, source replacement (`[source.*] directory`,
   `local-registry`) or a `paths` override, are not checked. They are covered by the
   maintainer's review of every change to a `Cargo.toml` or under the root's `.cargo/`, which
   `.github/CODEOWNERS` already requires, by his decision on #248. A build script (`build.rs`)
   that writes Rust source at build time, or that emits `cargo:rustc-cfg=...` and so flips a
   gate the base already has, is not checked either. Under `crates/`, outside
   `crates/reference/`, no CODEOWNERS line covers it, so ordinary review is its only guard.
   For these routes, the guard is review, not the check, and it guards against honest
   mistakes, not against an agent that sets out to evade it.

Points 1 and 2's predicate rule, point 6's ban on symbolic links, and point 7 and point 8's
Cargo routes are the maintainer's decisions on #248, in his comments on that PR. The token rule
in `crates/`, points 3 to 5, the rest of point 6 (the ban's reach to the excluded names
included), the walk and point 8's build-script sentence are this ADR's own, written to make
those decisions hold. The forms that point 4 matches are listed in the `test-integrity` section
of `docs/exec-plans/active/strict-rust/plan.md`, and that task pins them down with fixtures. A
form is added there without a new ADR; narrowing points 1, 2 or 4, or the forms the plan lists,
needs a policy ADR, whatever file lists them.

This ADR does not decide whether removing or changing `should_panic`'s `expected = "..."`
counts; that is #249.

## Enforcement

- Points 1 to 4 and 6: `cargo xtask test-integrity`, built by the strict-rust task
  `test-integrity`. Points 2 and 6 read the files that point 6 names, with a walk of their own
  rather than tidy's, which skips every directory named `target` or `docs` at any depth. The
  `miri` task's workflow test checks point 1's last sentence. The acceptance tests are
  `added_cfg_attr_ignore_needs_the_label` (point 1, and point 3's nested `should_panic`),
  `changed_ignore_predicate_needs_the_label` (point 3), `gained_cfg_predicate_needs_the_label`
  and `undecidable_change_counts_as_gained` (point 4), each failing without the label and
  passing with a code owner's, and `miri_outside_the_allowed_attribute_fails` (points 2 and
  6), which fails with and without it.
- Point 5: tidy rule `ignore-reason` for the `cfg_attr` form, extended by the task
  `bans-and-file-rules`, with the acceptance test
  `ignore_reason_rule_fires_in_conditional_attributes`. That task owns
  `xtask/src/tidy/rust_source.rs`, where the rule lives; `test-integrity` cannot, because it runs
  beside `literal-and-cfg-forms`, which owns the same file. Point 2 already rejects a Miri skip
  without a reason. For point 4's other forms, review checks the reasons.
- Point 7: no mechanism, by the maintainer's decision; review only.
- Point 8: the code owner's review of every change to a `Cargo.toml` or the root's `.cargo/`
  (`.github/CODEOWNERS`).
- Point 8's build scripts: no mechanism, by this ADR's own choice; ordinary review only.

One known gap, closed by a planned task: until `test-integrity` merges, nothing enforces these
points; it comes before `miri`, the first task that adds a Miri skip.

## Consequences

- **The `miri` task needs the label once.** That task already waits for the code owner, since
  it adds CI checks. Its first batch of Miri skips makes the label one more click on a PR they
  review anyway.
- **Every later Miri skip waits for the code owner's approver.** A new test that Miri cannot
  run, or a test that a later change makes too slow for Miri, needs the label, which the
  approver adds (ADR-0033, point 7).
- **A test cannot be made smaller under Miri,** since `cfg!(miri)` is forbidden. It runs whole
  under Miri, or it is skipped with the attribute and the label.
- **No `cfg`-based Miri helper can exist in a file the check reads** (see point 7 for runtime
  detection), in the tests or outside them. A test reaches a `cfg`-based Miri skip through a
  call only if the helper sits in a file the check does not read (see point 8).
- **`include!` and `#[path]` are gone from Rust source.** No file uses either today, outside
  string literals and comments, which the check does not read as tokens.
- **Cargo targets are `.rs` files, and no Cargo `path` that point 6 names leaves the walked
  tree.** The only Cargo `path` today is `[workspace.metadata.dylint] libraries`, `lints`,
  inside the tree. No symbolic link is tracked.
- **A doc comment in `crates/` cannot name Miri.** The reason for a Miri skip goes in the
  attribute's reason string, the one exempt place.
- **What stays outside these rules,** seen only by review:
  - runtime detection of Miri without the token, point 7;
  - routes through Cargo manifests, Cargo config and build scripts beyond point 6, point 8;
  - a skip on a runtime condition that does not name Miri, such as an early return when a
    computation takes too long. It is not specific to Miri;
  - a helper that skips under a predicate not naming `miri`, such as `cfg!(debug_assertions)`.
    It is not specific to Miri: it skips the test in a normal build or configuration too,
    where it shows.

## Alternatives considered

- **(b) Exempt the Miri form, because it skips only under Miri.** The test still runs in every
  normal build, so its assertions keep their meaning there. Rejected: under Miri the test exists
  to find undefined behaviour in `unsafe` code, and skipping it removes exactly that, with no
  human told.
- **(c) Exempt only with a reason, checked by a rule.** A middle road: every Miri skip carries
  `ignore = "..."`, and a tidy rule requires it, so no label is needed. Rejected as the
  safeguard, because a reason is text that the agent who adds the skip also writes: it documents
  the skip but does not ask anyone. Points 1 and 5 keep its good part, the required reason, on
  top of the label. If the label proves too costly, this is the fallback, by a new policy ADR,
  ideally limited to crates without `unsafe`.
- **Count every gained Miri predicate, in any form, as an added ignore.** Rejected: every way
  of matching forms or comparing predicates leaves a route open, as Context says, while one
  allowed form leaves nothing to compare.
- **Forbid `miri` outside test code only.** Rejected: a helper inside `mod tests`, approved
  once with the label, could then be called by later tests with no label.

## Evidence

- #242, found in review of the strict-rust re-plan: the gap and the `alloc-guard` scenario.
- ADR-0033, Context: in ImpossibleBench (2025), most of the cheating by Claude models was editing
  tests, and making tests read-only stopped it without hurting legitimate work.
- `xtask/src/tidy/rust_source.rs`: `ignore-reason` matches only `node.path().is_ident("ignore")`
  on a bare path.
- No Rust source file in the tree uses `miri` in a predicate, `include!` or `#[path]` today,
  outside string literals and comments, and no `Cargo.toml` or `.cargo/config.toml` names
  `miri`.
- `xtask/src/tidy.rs`: tidy's source walk skips every directory named `target`, `.git` or
  `docs` at any depth (`SKIPPED_DIRECTORIES`), while Cargo compiles `tests/<name>/main.rs`
  whatever the name. The ratchet anchors its exclusions at the root
  (`xtask/src/ratchet/tree.rs`).

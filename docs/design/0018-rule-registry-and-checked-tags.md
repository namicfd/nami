# ADR-0018: One rule registry, enforcement tags that name what exists, and the gaps they exposed

- Date: 2026-11-25
- Deciders: maintainer
- Amends: ADR-0001, ADR-0002, ADR-0004, ADR-0005, ADR-0006
- Summary: Every tidy rule is registered and has a firing and a non-firing fixture. A tag in the style guide names a mechanism that exists. Planned mechanisms are listed and each is a task.
- Changed: 2026-12-22, #1103, ruled by the maintainer: the known gaps of the recursion lint, the
  float-sum lint and clippy's fixtures
- Changed: 2026-12-23, #1122, ruled by the maintainer: point 6, the rules document is printed and
  not committed, and point 8, so another tree is checked with `rules-doc` too (ADR-20261201-1517),
  and with `doc-tag` but for two kinds of tag
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, `xtask/` and `lints/` have no
  owner but for a few files (ADR-20261222-1353)
- Changed: 2026-12-25, #1300, ruled by the maintainer: Known gaps, what the
  recursion lint sees of a call back from another crate
- Changed: 2026-12-25, #1297, ruled by the maintainer: point 4, the tag `[reference:<check>]`,
  since the reference suite now exists
- Changed: 2027-01-02, #1402, ruled by the maintainer: the title, points 4, 5, 7 and 8, Enforcement
  and Consequences, tidy no longer checks the tags or the tasks of planned mechanisms
  (ADR-20261223-0701); point 8, what the policy mode accepts and that it is run by hand
  (ADR-20261217-1032, ADR-20261222-1448)

## Context

ADR-0006 says that rules in `AGENTS.md` are requests and lints are guarantees. A review on 2026-11-25 tested the guarantees: it planted code that the documents call mechanically rejected and ran the full gate. Ten cases passed `just check-full` (see Evidence).

The causes fall into three groups.

- **Rules that were promised but never written.** ADR-0004 says tidy rejects `debug_assert!` outside `kernels`. ADR-0005 and ADR-0006 say a dylint rule flags naive float sums. `TIGER_STYLE.md` tags "no `let _ =` on a `Result`" as `[clippy]`. None of these existed.
- **Rules that were narrower than their one-line form.** The bounded-loop rule matched `loop` and `while`, but not `for` over an open range. The `Vec` rule looked at the outermost type of a field. The `#[expect]` budget matched the text `#[expect(` and missed `cfg_attr`. The recursion lint could not follow a trait call on a type parameter, which is the normal shape of a generic kernel.
- **Documents that described intent.** `TIGER_STYLE.md` said its tags name "the intended mechanism". About 60 tags could therefore not be told apart: enforced or planned. ADR-0006 also promised a fixture crate and a snapshot of the lint table, and neither was built.

Adding a rule was expensive as well. Every syntax rule lived in one 570-line visitor, and nothing listed the rules that exist.

## Decision

### 1. One registry

`xtask/src/tidy/registry.rs` lists every tidy rule: its id, its kind (decided from one file, or from the whole workspace), a one-line summary and the ADR or style-guide section that gives the reason. A violation can only be created with a registered id.

### 2. Every rule has a firing and a non-firing fixture

- `xtask/fixtures/tidy/<rule-id>.fires.fixture` breaks the rule, and `<rule-id>.passes.fixture` is the nearest correct code. The first line of a fixture names the virtual path that decides which rules apply to it.
- A test walks the registry and fails when a rule has no fixtures, when the firing fixture produces anything but its own rule, when the passing one produces anything at all, or when a fixture belongs to no rule.
- Workspace-wide rules are covered by one test that builds a broken temporary workspace and compares the rules that fired with the registry.

This replaces the fixture crate of ADR-0006 for tidy. Dylint lints keep their UI tests in `lints/ui/`.

### 3. Ban tables

Two tables in the registry turn the commonest kind of guardrail into data:

- **path bans:** a leading path segment that may appear only in named files (first row: `libm` outside `kernels::math`);
- **macro bans:** macros that may appear only in named directories (first row: `debug_assert!` outside `kernels`).

Adding a ban is one row and two fixtures. Bans are matched on tokens, so they also see the arguments of macros, which the syntax-tree rules do not.

### 4. Tags in `TIGER_STYLE.md` name a mechanism that exists

| Tag | It claims that |
|---|---|
| `[tidy:<rule-id>]` | the rule is in the registry |
| `[clippy:<lint>]` | the lint is `warn` or `deny` in the workspace lint table (`clippy:pedantic` for lints of that group) |
| `[rustc:<lint>]` | likewise, in the rustc table |
| `[dylint:<lint>]` | the lint is declared in `lints/src/` at `Deny`, because `just dylint` does not deny warnings |
| `[reference:<check>]` | the reference suite, `crates/reference`, has a check of this name |
| `[planned:<id>]` | the id is in the registry's table of planned mechanisms |
| `[compiler]`, `[fmt]`, `[deny]`, `[review]` | the compiler, the formatter, `cargo deny` or review holds the rule |

A tag may claim only what the tooling does today. There is no tag `[hook]`, since hooks give feedback and enforce nothing. `[reference:<check>]` names one check of the reference suite, by the name that its `ERROR` line prints, so that a rule claims that check and not the suite as a whole.

Tidy does not check the tags: review holds most of them (ADR-20261223-0701). Two tests hold the rest:

- `xtask/tests/clippy_fixtures.rs` holds each `[clippy:<lint>]` and `[rustc:<lint>]` tag to the workspace lint table. This also stands in for the lint-table snapshot of ADR-0006: a lint that the style guide names cannot be switched off without that test failing.
- `strict_rust_rules_are_tagged`, in `xtask/src/tidy/registry.rs`, lists six tidy rules and one dylint lint, and requires that each exists and that the style guide tags a rule with it.

### 5. Planned mechanisms are listed, and each is a task

The registry has a second table for mechanisms that a document promises and nobody has built. Each entry has a task with the same id in `docs/exec-plans/active/guardrails/tasks.json` (ADR-0011). When a mechanism is built, its entry moves to the rule table and its tags change from `planned:` to the real mechanism. Review holds the task and the tags (ADR-20261223-0701). The test `planned_rows_are_complete`, in the registry, fails when a tidy rule is both planned and built.

### 6. The rules document is generated

`cargo xtask rules` prints the list of tidy rules, ban tables, dylint lints and planned mechanisms, and counts the rules that are enforced by review alone. It is not committed: tidy's `rules-doc` fails when anything exists at `docs/RULES.md` (ADR-20261201-1517).

### 7. Gaps closed

| Rule | Change | Amends |
|---|---|---|
| `direct-libm` (tidy, path ban) | New. `libm` may be named only in `crates/kernels/src/math.rs`. | ADR-0005 |
| `debug-assert-placement` (tidy, macro ban) | New. `debug_assert!` and its variants only inside `crates/kernels/`. | ADR-0004 |
| `unbounded-loop` (tidy) | Also a `for` over a range without an end, unless `take` or `zip` bounds it. | ADR-0006 |
| `vec-field` (tidy) | `Vec` anywhere inside a field type, in structs, enum variants and unions. | ADR-0003 |
| `expect-budget` (tidy) | Counts every `expect(..)` inside any attribute, on the token level, so `cfg_attr(.., expect(..))` and attributes inside macros count. | ADR-0006 |
| `usize` (tidy) | Also private function signatures and trait method declarations. Trait impls are exempt, because the trait dictates the signature. | ADR-0002 |
| `magic-tolerance` (tidy) | New. Outside tests, a float literal of magnitude `1.0e-6` or less must be the value of a `const` that has a doc comment. | `TIGER_STYLE.md` |
| `runtime-dependency` (tidy) | Also `[dependencies.NAME]` table headers, and `package = ".."` renames, including those in `[workspace.dependencies]`. | ADR-0001 |
| `let_underscore_must_use` (clippy) | Enabled at `deny`. | `TIGER_STYLE.md` |
| `nami_recursion` (dylint) | The call graph is over function instances: a trait call on a type parameter is resolved with the caller's type arguments. Details below. | ADR-0006 |
| `nami_float_reduction` (dylint) | New. `Iterator::sum` with a float result, and `fold` whose closure adds to a float accumulator. Test code is exempt. | ADR-0005 |
| `just dylint` | Runs `cargo xtask dylint`, which makes cargo lint every crate again after the lint library changed (point 9). | ADR-0006 |

**The recursion lint.** For each function, the lint searches breadth-first from that function with its own generic parameters. At each call it substitutes the current type arguments and resolves the callee. A call that stays too generic to name an impl continues in the trait's declaration, so a default method is followed and a required method ends the path. The function is reported when the search reaches it again, with any type arguments. A generic decorator, `impl<T: Flux> Flux for Limited<T>` calling `self.inner.flux()`, is therefore not reported, however deeply it is nested. The search is bounded at 100,000 instances and 500 nested calls per function; a function whose search hits a bound is reported as one that cannot be shown to be free of recursion.

A new rule checks the documents themselves: `rules-doc` (point 6).

`adr-number` rejects two ADR files with the same number, and a title whose number differs from the file name. Two branches that each add the next ADR merge without a conflict, because the file names differ. This ADR was renumbered twice on 2026-11-25 for that reason, and the second clash was found by reading the directory listing, not by a check.

### 8. Tidy can check another tree

`cargo xtask tidy --root <dir> [--policy <dir>]` runs this binary's rules on another checkout. With `--policy`, the `#[expect]` budget is read from that directory, and a `gamma` row of it may rise only by exactly the reasoned directives that its file gains against that directory's tree (ADR-20261217-1032). Every other rule runs as usual. No workflow runs this mode since ADR-20261222-1448: it is run by hand.

### 9. `just dylint` lints every crate again after a lint changed

cargo decides whether to check a crate again from that crate's own inputs, and the lint library is not one of them. After a change in `lints/`, `cargo dylint` therefore skipped every crate whose own sources were unchanged, and a new lint never ran on existing code: locally, and in CI whenever `target/` came from a cache. `cargo xtask dylint` hashes the lint library and puts the hash into `DYLINT_RUSTFLAGS`, which the dylint driver asks cargo to track. `just dylint` calls it.

## Enforcement

- The registry test and the fixture files in `xtask/`, which run in `just check`.
- The tidy rule `rules-doc`, and for the tags the two tests of point 4. Review holds the other tags and the tasks of the planned mechanisms.
- `Violation::new` asserts that its rule id is registered.
- CODEOWNERS on `Cargo.toml`, `clippy.toml` and `docs/TIGER_STYLE.md` (ADR-0008). The registry, the fixtures and the lints' sources, in `xtask/` and `lints/`, have no owner: a change to them needs the reviewer app's review (ADR-20261222-1353).

## Consequences

- A tag in the style guide that claims a mechanism that does not exist is wrong, and review has to see it, but for the tags that the tests of point 4 hold. A tidy rule cannot exist without a test that it fires.
- `cargo xtask rules` prints the planned mechanisms and counts the rules left to review. They are the backlog of guardrail work.
- Most new guardrails are a row in a table.

### Known gaps

- **Silent floors are still a review rule.** `magic-tolerance` catches the usual form, `rho.max(1.0e-12)`. A floor against a named constant passes. Banning `max` and `min` against constants was rejected, because slope limiters and HLL wave speeds use them legitimately. The planned mechanism is `floor-activation-count`.
- **`usize` in local variables and private constants stays allowed.** Slice lengths and array sizes are `usize`.
- **The recursion lint follows a call back from another crate only through the bounds of the function called,** apart from the drops in that function, which it reads from the types of the call's arguments. The bodies of upstream functions are not available under `cargo check`. So `nami_recursion` takes a function of another crate to call every method that an impl of the crate being checked gives to a trait that the function's bounds lead to, with the types of the call. It misses, for example, an impl that the function reaches through `dyn Trait`. Known gaps in its module doc (`lints/src/recursion.rs`) has the details.
- **The recursion lint does not see every call.** `nami_recursion` follows a call to a function by its path, whether it is called or used as a value, a method call, an operator that resolves to a trait method, a deref that the compiler inserts, and the `Drop` impls that a drop runs. It does not follow a call through `dyn Trait` into the impls behind it, nor a call through a function pointer or an `Fn` bound to a function that the calling function did not name. What else it misses is listed under Known gaps in its module doc (`lints/src/recursion.rs`).
- **A float sum written as a `for` loop with `+=`** is not flagged. It cannot be told apart from other accumulations. What else `nami_float_reduction` does not see is listed under Known gaps in its module doc (`lints/src/float_reduction.rs`).
- **The syntax-tree rules do not look inside macro arguments.** A `loop` or a `usize` parameter written inside a macro invocation is not seen. The bans and `magic-tolerance` do look there.
- **`unbounded-loop` knows open ranges only.** `repeat`, `cycle`, `from_fn` and `successors` pass.
- **`[patch]` and `[replace]` in the root manifest are not checked.** They could swap `libm` for other code. `Cargo.toml` is code-owned.
- **The lint library carries one `#[unsafe(no_mangle)]` attribute,** on `register_lints`. dylint finds the function by that name, and a library with more than one lint has to write the attribute out. `lints/` is its own workspace and is not a nami crate, so ADR-0014 does not cover it.
- **Clippy's fixtures do not cover everything.** `xtask/tests/clippy_fixtures.rs` plants a violation, and fails when it does not fire, for each lint that the workspace lint tables switch on by name and for each path that `clippy.toml`'s `disallowed-methods` and `disallowed-types` ban. A group such as `pedantic` is proven by one planted member, not lint by lint. `disallowed_macros` is switched on, but `clippy.toml` gives it no list, so it has no fixture. The test's row in `cargo xtask rules` lists what else it misses.

## Alternatives considered

- **Keep prose tags and audit them by hand.** Rejected. This review was that audit, and it found the drift only after the tooling was called complete.
- **A rule file in TOML, read at run time.** Rejected. It needs a parser, and xtask has no dependency for one (ADR-0001). Rust constants are typed and checked by the compiler.
- **The fixture crate of ADR-0006, compiled under every tool.** Rejected for tidy. Tidy judges text, so a text fixture per rule is simpler and cannot break the build.
- **Link an unresolved trait call to every impl of the trait** (recursion lint). Rejected. It reports the generic decorator, `impl<T: Flux> Flux for Limited<T>` calling `self.inner.flux()`, which is not recursion, and nami has no way to wave a false positive through.
- **Report every `max`, `min` or `clamp` against a literal.** Rejected, as explained under Known gaps.
- **Ban open ranges outright.** Rejected. `(0_u32..).zip(values)` is the natural way to count with a `u32` instead of `enumerate()` and a cast (ADR-0002).

## Evidence

Planted in `crates/kernels` and `crates/solver` on 2026-11-25. `just check-full` passed with all of them in place.

| Planted code | Documented rule | Why it passed |
|---|---|---|
| `libm::sqrt(x)` outside `kernels::math` | AGENTS.md 7 | no check existed |
| `values.iter().sum::<f64>()` | AGENTS.md 7, ADR-0005 | the dylint rule was never written |
| `for step in 0_u32.. { .. }` | AGENTS.md 1 | tidy matched only `loop` and `while` |
| `Cycle::value` → `through_generic::<Cycle>` → `Cycle::value` | AGENTS.md 1 | the lint did not resolve a trait call on a type parameter |
| `debug_assert!` in `solver` | AGENTS.md 5, ADR-0004 | the tidy rule was never written |
| a field of type `Option<Vec<f64>>` | AGENTS.md 2 | only the outermost type was checked |
| `#[cfg_attr(all(), expect(..))]` | the `#[expect]` budget | the budget matched text |
| a private `fn f(n: usize)` | AGENTS.md 3 | only public signatures were checked |
| `let _ = text.parse::<u32>();` | `TIGER_STYLE.md`, Errors | no lint was enabled |
| `density.max(1.0e-12)` | AGENTS.md 8 | review only |

A directly recursive function in the same file was reported, which shows that the lint ran.

After the changes above, the same ten cases were planted again in a copy of the tree. Each fails: eight in `just check` (tidy or clippy), and the recursion and the float sum in `just dylint`.

- `#[cfg_attr(all(), allow(..))]` is caught by clippy's `allow_attributes`. Only `expect` slipped through.
- `allow_attributes_without_reason` also fires on an `#[expect]` without a reason. ADR-0006 lists this as unconfirmed.
- Retagging the style guide moved 18 rules from an enforcing tag to `[review]` or `[planned:..]`. Each was tested by planting a violation and running the tool. Examples: `assert!(a == b, "..")` passes clippy, and so does `#![deny(warnings)]` in source.
- `cargo dylint --all -- --workspace --all-targets --locked -v` printed `Fresh` for every unchanged crate after `lints/src/` changed. With the wrapper: six crates checked, none on a second run, six again after a comment was added to a lint source.
- A `[dependencies.serde]` table header was not treated as a runtime dependency by tidy (found by reading `is_runtime_dependency_section`). `cargo deny` still rejects crates that are not on its allow-list.

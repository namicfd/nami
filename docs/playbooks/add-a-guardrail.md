# Playbook: add a guardrail

Use this when a check should have caught something and did not: a bug, a review comment that no
check enforces, an error message that did not say how to fix the problem (ADR-0020).

If the guardrail is not needed for your task, do not build it now. File an issue instead
(`cargo xtask issue file --kind guardrail-gap`, see `docs/exec-plans/README.md`, Issues) and
carry on. Another session claims the issue and builds the check (ADR-0021).

A guardrail is for the product, `crates/` and `apps/`. The tools (`xtask`, `agent-token`,
`task-model` and `lints`) have a baseline only (ADR-20261223-0701): give a new tidy rule about code
style `is_product(path)` as its first condition, and add no lint to their tables without a
reason that the product's checks do not cover.

## 1. Pick the rung

Use the first rung that can catch the problem.

| Ask | Rung | Where |
|---|---|---|
| Can a type make the mistake impossible to write? | A type, or the compiler | the code itself |
| Is it "never call this function, never use this type or macro", for a path that clippy can resolve? | clippy ban | `clippy.toml` |
| Does clippy already have a lint for it? | clippy lint | `[workspace.lints.clippy]` in `Cargo.toml`, which `crates/` and `apps/` inherit |
| Is it "this path, this macro or this name only in that file or directory"? | tidy ban | `PATH_BANS`, `MACRO_BANS` or `NAME_BANS` in `xtask/src/tidy/registry.rs` |
| Is it about the shape of the source: length, attributes, literals, signatures, file names? | tidy rule | `xtask/src/tidy/` |
| Does it need types, trait resolution or the call graph? | dylint lint | `lints/src/` |
| Is it about the numbers the code produces? | reference or invariant test | `crates/reference`, by another session (ADR-0007) |
| None of these? | prose, tagged `[review]` | `docs/TIGER_STYLE.md` |

Tidy sees text and syntax, never types. If the rule needs to know that an expression is an
`f64`, it is a dylint lint.

## 2. Write the failing case first

Write the smallest code that breaks the rule, and the nearest code that is correct. They become
the rule's fixtures. If you cannot write the correct version, the rule is wrong.

## 3. Add the check

### A clippy ban

Add an entry to `disallowed-methods`, `disallowed-types` or `disallowed-macros` in `clippy.toml`.
The `reason` is the error message, so it names the replacement:

```toml
{ path = "f64::sqrt", reason = "use kernels::math::sqrt (libm, deterministic; ADR-0005)" },
```

### A tidy ban

Add one row, sorted by id, to the table in `xtask/src/tidy/registry.rs` that bans what you ban:

- `PATH_BANS`: every path that starts with one segment, such as `libm` in `libm::sqrt(x)`;
- `MACRO_BANS`: invoking a macro by name, such as `debug_assert!`;
- `NAME_BANS`: an identifier anywhere in a path, a type or an import, such as `Rc` in
  `std::rc::Rc<T>` and `use std::rc::Rc;`. Use it for a name that can stand at any segment of a
  path, where a ban on the leading segment would miss it.

Each ban also applies inside macro invocations. A row gives the rule id, what it bans (`segment`
in `PATH_BANS`, `names` in the other two, a macro's name without the `!`), the files or
directories where it is allowed (`allowed`, relative to the root, matched as path prefixes),
which files it applies to (`scope`: `BanScope::Everywhere` or `BanScope::NamiCrates`) and its
`message` (step 4). The doc comments of `PathBan`, `MacroBan` and `NameBan` define each field.
There is no other code to write. Then add the two fixtures (below).

The ratchet reads the rows of all three ban tables as data, so a new row in any of them is
additive, unless it also fires on another rule's fixtures and so changes that rule's snapshot
(step 7; `ROW_TYPES` in `xtask/src/ratchet/dialect/registry.rs`, ADR-20261211-1759).

### A tidy rule

1. Add a row to `RULES` in `xtask/src/tidy/registry.rs`: `source(..)` for a rule that one file
   decides, `workspace(..)` for a rule that needs the whole tree. Give the id, a one-line summary
   and the ADR or style-guide section that holds the reason.
2. Write the check where its input is parsed: `rust_source.rs` (syntax tree), `tokens.rs`
   (tokens, including macro arguments), `text.rs` (lines), `manifest.rs` (`Cargo.toml`) or
   `docs.rs` (Markdown).
3. Report through `Violation::new(path, line, "<id>", message)`. It panics on an id that is not
   registered.

### Fixtures for a tidy ban or rule

Add `xtask/fixtures/tidy/<id>.fires.fixture` and `<id>.passes.fixture`. The first line names the
virtual path that decides which rules apply:

```rust
// path: crates/kernels/src/example.rs
```

Use `# path: ..` in a manifest and `<!-- path: .. -->` in Markdown. The firing fixture must
produce your rule and nothing else. The passing fixture must produce nothing. A workspace rule
has no fixture files: make it fire in `broken_workspace()` in `xtask/src/tidy.rs`. If its code
is in a rule path (`workspace.rs` or `rules_doc.rs`), also give it a workspace case: a small
tree in which it fires, as `xtask/fixtures/workspace/<id>/<case>.fires.fixture`, and if it
counts something, a passing tree at its line as `<case>.passes.fixture` (format and checks:
`xtask/src/ratchet/workspace_cases.rs`, ADR-20261204-0428).

Then run `cargo xtask ratchet snapshot --update`. It writes `xtask/fixtures/tidy/<id>.snapshot`
(ADR-20261204-1253): the rule's rows in `RULES`, `PATH_BANS`, `MACRO_BANS` or `NAME_BANS`
and what tidy reports on its fixtures. A change to an existing rule updates that rule's
snapshot, and those of other rules whose fixtures it touches; commit them. If the update
refuses because it loosens a snapshot, fix the rule: a pair that a firing fixture no longer
reports, or a passing fixture that reports anything other than before, is a loosening. The
ratchet fails it in CI too. Only a PR whose purpose is that loosening writes it with `--loosen`
and lists it (section 7, A deliberate loosening).

### A dylint lint

1. Add a module in `lints/src/`, declare the lint in `lints/src/lib.rs` at `Deny`, and register
   it and its pass in `register_lints`, with a `register_lints(&[NAME]);` statement of its own.
   `just dylint` does not deny warnings, so a `Warn` lint gates nothing. Put each new line at its
   place by name: the lint's item in the module doc's list, the `mod` line, the lint's block
   (declaration, pass and `impl`) and its two registration lines. rustfmt sorts the `mod`
   lines; the rest is yours. Two pull requests that add lints whose names
   sort into different places then edit different lines. Two names that sort between the same
   neighbours still conflict: the second pull request resolves that by hand.
2. Add `lints/ui/<name>.rs` with the cases that must fire and the ones that must not, and its
   `.stderr`. Read every line of the expected output before you accept it.
3. Run `cargo test --locked` inside `lints/`, then `just dylint` from the root.

The library is tied to the nightly in `lints/rust-toolchain.toml`, and compiler internals move
between nightlies. The existing lints show which APIs exist.

## 4. Write the message for the next agent

`path:line: error[<id>]: <what is wrong>; <how to fix it> (<where the reason is>)`

The reader is an agent in the middle of a task. The message is all the help it gets, so name the
replacement, not only the offence.

## 5. Make the documents agree

No check asks for a tag, so a rule may merge untagged, and `cargo xtask rules` lists it. A rule
whose tag you add makes the PR wait for the owner, since the style guide is core.

- Tag the rule in `docs/TIGER_STYLE.md`: `[tidy:<id>]`, `[clippy:<lint>]`, `[rustc:<lint>]` or
  `[dylint:<lint>]`. If the rule is new, add its paragraph there: the rule, its reason and an
  example, never what the check sees.
- Write what the check sees and misses, its exemptions and its known gaps, in the `detail` of the
  rule's row in the registry, or in the `### What it does` section of the lint's doc comment.
  Tightening a rule later then changes only these, not the style guide.
- Read the result in `cargo xtask rules`. Nothing is committed for it (ADR-20261201-1517).
- If the mechanism was planned: delete its row from `PLANNED` in the registry, and replace its
  `[planned:<id>]` tags. Leave `passes` in `tasks.json` alone. A test or CI job says what it
  sees and misses in its own module doc.
- If it came from an issue: write `Fixes #<n>` in the PR description, so that the merge closes it.

## 6. Check that it does not fire on correct code

Run `just check-full`. If the new rule fires on existing code, fix that code in the same PR.
Never narrow the rule to make it pass. If the code is right and the rule is wrong, the rule is
not ready: file an issue and leave it out.

## 7. The pull request

- Put the guardrail in a commit of its own (ADR-0015).
- Under `Rule changes`, say that it tightens, and name the rule.
- Under `Protected files`, list what `cargo xtask protected` prints.
- No ADR is needed for a check of a rule that is already written down. A new constraint needs
  its paragraph in the style guide. To reverse or narrow a decision, edit the policy ADR that
  holds it in place, with a `- Changed:` line in its header (ADR-20261222-1352). If no ADR
  holds it, start one with `cargo xtask adr new --policy <slug>`, which names it after the
  current UTC minute (ADR-20261128-1856). The PR is the proposal, and the maintainer's
  approval decides it (ADR-20261129-1613).

If the PR changes only rule paths (ADR-0022: the rule tables and source-rule modules of tidy,
the workspace rules of `workspace.rs` and `rules_doc.rs`, `lints/src/`, the fixtures, the
workspace cases, the UI cases and `docs/RULES.md`, which is no longer committed), the
required `ratchet` check runs `main`'s `cargo xtask ratchet` on your tree. It fails when a case
that `main` writes down no longer holds through your tools. It runs no mutation testing
(ADR-20261204-2002), and neither does the nightly on these paths (ADR-20261222-1311), so
check yourself that a test fails without each part of your rule.
A finding names the fixture or UI case and the line. Fix the rule, never the case: `main`'s cases
count, whatever your branch did to its own copies. Only the reviewer app's review counts, not the
agents' bot. What else the PR needs depends on its class, which the summary names
(`pass (additive)`, `review pending (edit)`). On a pull request, `ratchet` is green when only a
review or an approval is missing (`review pending`), and the merge queue enforces it
(ADR-20261222-1448):

- **Additive** (ADR-0022, point 2): new functions and types, one dispatch call per new item, new
  rows of `RULES`, `PATH_BANS`, `MACRO_BANS` and `NAME_BANS` (not of `PLANNED`), new
  fixtures and UI cases, reworded docs. It merges on the ratchet's proof alone, with no approval
  needed (the AI review of AGENTS.md's "Done means" still runs); an open request for changes or
  thread by the reviewer app still blocks it in the merge queue. Write a new rule this way when
  you can: add its code beside the old, leave existing functions, constants and tests as they
  are, and give a new type only plain `impl`s in its own file, of any trait, with lifetime
  parameters used only in the trait path and the method signatures
  (`impl<'tcx> LateLintPass<'tcx> for NewPass` is fine). Hand the new rule's reports to the
  existing ones as `violations.extend(new_rule(&..))`, where `new_rule` returns
  `Vec<Violation>` and `violations` is the list the function returns or reports into. Pass
  literals, `&place`, or a `&T` parameter of the function as it is
  (`new_rule(path, &lines)` in `text::check`). Declare a new lint at `Deny`. Give a new tidy
  rule its firing fixture in the same PR. Don't add a constant or static, not even beside the
  rule: put the value in the function. Add no `use` to an existing file: write full paths. Add
  no top-level `macro_rules!` or inline module. Don't nest an `impl`, trait, module,
  `macro_rules!` or constant in a function, don't write `unsafe` or an attribute beyond `doc`,
  `derive`, `must_use`, `inline`, `expect` and `test`, and don't read files, the environment,
  the clock, threads or the network, nor use `include_str!`, `file!` or `env!`, not even in a
  test. In a test module, write functions, helper types and their plain `impl`s and imports
  only. In a lint, don't reach `dcx` or `sess`, not even as `float_reduction` reads `tcx.sess`:
  copying that makes the PR an edit. No test may depend on the source text or line numbers of
  the file it tests: the class refuses a new test that names `include_str!`, `file!`, `env!` or
  `fs`, and one that pins its file through an existing helper is left to review.
  **Tags:** a new rule whose tag goes in `docs/TIGER_STYLE.md` (step 5), which is core, waits
  for the owner. A rule may also merge untagged: `cargo xtask rules` lists it.
- **Edit:** any change to an existing function, constant, `impl`, test, fixture or UI case; a new
  constant or static; a new `PLANNED` row; a `use` added to an existing file; a new top-level
  `macro_rules!` or inline module; a new lint below `Deny`; a manifest or build file in a rule
  path; a new member of an existing `impl`; an `impl` in another file than its type, with type
  or const parameters, or with a `where` clause. It waits for the reviewer app's approval of its
  head commit (#59) or a code owner's approval of it. Until that app exists, only a code owner's
  approval counts, and for a manifest or build file it always is the only one. Findings fail the
  PR even with an approval: fix them, or list them (below). The rule paths have no owner, so
  GitHub does not ask for that review: once the summary says `(edit)`, request it with
  `GH_TOKEN=$(cargo run -q --locked -p agent-token) gh pr edit <n> --add-reviewer cxkoda`
  (the login in `.github/CODEOWNERS`). Say in the PR description why the edit does not
  loosen the rule.

**A deliberate loosening** (ADR-20261222-1448, point 2): a PR whose purpose is to remove or narrow
a rule needs a policy ADR that lists every cut and says why it is right. The list is a fenced
block in the ADR. Its first line is three backticks and `ratchet-cuts`, at the first column, and
it holds one cut a line, as the ratchet's summary prints them; blank lines and lines that start
with `#` do not count. A removed rule or lint is one line, `tidy rule <id>: removed` or `lint
<name>: removed`; if the rule has a `check_*` call of its own, that call is another line,
`<module>: <function> no longer calls <call>`. The list and the findings must match exactly: an
unlisted cut fails, and so does a listed one that the ratchet does not find. A code owner
approves the head commit; the reviewer app's approval is not enough, so push for the last time
before you ask.

Run the check yourself first, inside a checkout of `main`:
`cargo xtask ratchet --base . --head <your tree> --no-review`. Without a review, it reports the
skipped review check as unproven, missing evidence that nothing settles, so its verdict line says
`no verdict` for a change to rule paths, whatever else changed. Read the findings, the class and
the other unproven items.

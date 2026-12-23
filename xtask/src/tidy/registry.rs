//! The rule registry: every tidy rule, in one place.
//!
//! A rule exists once it has a row here. `super::Violation::new` refuses an id that is not
//! registered, and the fixture tests refuse a registered rule that has no firing and no passing
//! example (`xtask/fixtures/tidy/`). So a rule cannot be added without a description, and it
//! cannot go silent without a test failing.
//!
//! There are four tables of rules:
//!
//! - [`RULES`]: rules written as code somewhere in `tidy`;
//! - [`PATH_BANS`], [`MACRO_BANS`] and [`NAME_BANS`]: declarative bans. A new ban is one row plus
//!   two fixtures, with no other code.
//!
//! [`PLANNED`] lists the mechanisms that the documents promise and nobody has built. The style
//! guide tags a rule `[planned:<id>]` instead of claiming a check that does not exist, and each
//! entry has a task, so the backlog is visible and cannot be forgotten. [`BUILT`] lists the
//! built mechanisms that are neither tidy rules nor dylint lints, tests and CI jobs, with what
//! each sees and misses, so that a planned row that is built has a place to go.
//!
//! The tables are plain Rust constants, so that adding a rule needs no parser and the compiler
//! checks the rows. `cargo xtask rules` prints the rules document from them.

use std::path::Path;

use super::Scope;

/// How much of the tree a rule needs to see before it can decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleKind {
    /// Decided from one file, plus fixed context read from the root (such as the ADR index).
    /// The edit hook runs these rules on the file that was just edited.
    Source,
    /// Needs the whole tree: counts and comparisons across files.
    Workspace,
}

/// A row of [`RULES`]: a rule's ID, what it requires, its reach and where its reason is
/// written, from which `cargo xtask rules` prints its entry in the rules document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Identifier printed as `error[<id>]`, and the stem of the rule's fixture files.
    pub identifier: &'static str,
    /// How much of the tree the rule needs.
    pub kind: RuleKind,
    /// One line that says what the rule requires.
    pub summary: &'static str,
    /// What the rule sees and what it misses: its exact reach, its exemptions and its known
    /// gaps, or empty if the summary says it all. This text lives here and in the rules document,
    /// not in `docs/TIGER_STYLE.md`, which states only the rule, its reason and its tag, so that
    /// tightening a rule changes only the rule paths (ADR-0022).
    pub detail: &'static str,
    /// Where the reason is written down: an ADR, a `TIGER_STYLE.md` section or a document.
    pub reference: &'static str,
}

/// Every tidy rule that is written as code. Keep the rows sorted by id. The rows are plain
/// literals, so that the ratchet can read them from a pull request's source without running
/// it (ADR-0022).
pub const RULES: &[Rule] = &[
    Rule {
        identifier: "abbreviation",
        kind: RuleKind::Source,
        summary: "No segment of a name that the code declares is an abbreviation that \
                  `TIGER_STYLE.md`, Naming, forbids: `tmp`, `temp`, `val`, `idx`, `buf`, \
                  `ctx`, `cfg`, `src`, `dst`, `cnt`, `res`, `ret`, `data`, `info`, `ptr`.",
        detail: "Splits a name at `_`, at a lower-case letter followed by an upper-case one and \
                 between letters and digits, so `buf_len`, `BufReader` and `idx2` are reported; \
                 a segment that is one of the words with an `s` added (`vals`) is too. \
                 Reads bindings, parameters, fields, functions, constants, statics, types, \
                 traits, variants, modules, generic parameters and `use` renames, in every \
                 crate and in tests, `lints/ui/` included. Names the code only uses, such as \
                 `cfg_attr` or an \
                 imported `BufReader`, are not its to choose and are not read, nor are the \
                 names of an `impl Trait for Type` block's methods, constants and types, which \
                 the trait dictates (ADR-20261202-2241). Its methods' parameters are read, \
                 except a name that a trait outside the tree dictates and that this rule would \
                 report: `ptr` in `std::alloc::GlobalAlloc` (or `core::`), `dst` in \
                 `rand_core::TryRng` (or `rsa::rand_core::`) and `buf` in `std::io::Write`. Such a \
                 name is spared only where the `impl` writes the trait's full path, or names it \
                 by a name that a `use` of exactly that path in the `impl`'s own module (not a \
                 parent or sibling, nor a block) brings in, renamed or not, where that module \
                 holds no glob `use` and the file declares no item of that name; a trait \
                 reached through `crate::`, `super::`, `self::`, a module or a glob dictates \
                 nothing. A trait in the tree has its own \
                 parameters read, and a parameter that a trait declares as `_` or `_name` is the \
                 code's to name. A \
                 pattern name that \
                 starts with an upper-case letter is taken for a constant or variant, not a \
                 binding. Reads the bindings of a `matches!` pattern and its guard. Reads \
                 another macro call's tokens as items, comma-separated expressions or \
                 statements, else each group after a `=>`, as in a `macro_rules!` rule's body, \
                 where `$name` reads as `name`, a `$name` that the same arm's matcher declares \
                 `:vis` goes, and `$( .. )*` reads as what it repeats, once; such a body that \
                 parses as none of these is read as named fields, match arms or parameters, \
                 and tokens that parse as none of these either are not read. An arm, of a \
                 `macro_rules!` or of another call read by its arms, whose matcher takes \
                 100,000 steps or more to read, or whose body takes more than 100,000, about \
                 one per token, is reported as too large to read, and so is a call, by its bare \
                 name, of a `macro_rules!` macro defined before it in the file whose tokens, or \
                 the body of the arm they match, take 100,000 steps or more to read flat. A \
                 name that a call passes to \
                 a `macro_rules!` macro defined before it in the file, for its body to declare \
                 (`make_fn!(tmp)` with `fn $name() {}`), is read as a declaration: the call is \
                 matched against the arms, and an identifier that a fragment holds alone and \
                 binds to a `$name` counts where the body declares a name with it, after `fn`, \
                 `let`, `struct`, `enum`, `union`, `trait`, `type` or `mod`, after `const` or \
                 `static` with a `:` after the name (not in `*const $t` or `&'static $t`), \
                 between `for` and `in`, or as a field (a struct's, a union's or a variant's), \
                 a parameter, a variant, a closure's parameter, the whole pattern of an \
                 arm in a `match`'s braces (`$name =>`, but not a name that starts with an \
                 upper-case letter, which the arm matches as a constant), a type generic \
                 parameter (`fn f<$t>`, `impl<$t>`) or a `use` rename (`use a as $n`). A \
                 `pat` fragment that holds more tokens (`mut tmp`) binds the names of its \
                 pattern, at a site where a pattern binds names. It is read at no other \
                 site: not inside a larger pattern (`let ($name, b)`), not before the last \
                 alternative of an or-pattern, and not as a lifetime generic \
                 parameter, since a `lifetime` fragment binds no name; nor when another \
                 fragment holds more tokens. A call of a macro defined \
                 elsewhere, or called through a path, \
                 passes no names, and neither does a call that tidy's reading of the arms \
                 does not match: an arm with a nested \
                 repetition, a fragment such as `ty` that a group or another fragment \
                 follows in the matcher, or an `expr` that holds the next literal of the \
                 matcher in a turbofish or a closure's parameters (a `ty`, `path` or `pat` \
                 reads past it inside `<` .. `>`), or a repetition of literal tokens before \
                 the same literal (`$(a)* a`), since a repetition gives no repeat back. For a \
                 macro whose body declares a name with a `$name`, such a call is reported, \
                 unless it is inside a `macro_rules!` body, which is read rewritten, \
                 and so are `#[macro_export]` on the macro, a `use` of it, and a module in \
                 another file after it, which let it be called from another file or through \
                 a path; so is `#[macro_use]` on a module in another file. An \
                 acronym in \
                 capitals before an \
                 abbreviation stays one segment (`IOCtx`), which `upper_case_acronyms` reports \
                 in type names, and so does a name in capitals without `_` (`TMPDIR`).",
        reference: "TIGER_STYLE.md, Naming",
    },
    Rule {
        identifier: "adr-changed",
        kind: RuleKind::Source,
        summary: "A line that records an edit in place of an ADR is `- Changed: YYYY-MM-DD, \
                  #<pull request>, ruled by <who>: <what changed>`, in its header.",
        detail: "Reads every list item whose key is `Changed`, in any case, at any indentation, \
                 with any bullet, and with or without emphasis, and one with a date after \
                 `Changed` where the colon is missing. Before a colon and a date, it also reads \
                 the key without a bullet, and the keys `Change` and `Changes`. The date must \
                 exist. Not checked: that an edited ADR has its line, which needs the text on \
                 `main` and is left to review, and that the number and the name in the line are \
                 true.",
        reference: "ADR-20261222-1352",
    },
    Rule {
        identifier: "adr-id",
        kind: RuleKind::Workspace,
        summary: "Every file in `docs/design/` and `docs/decisions/` but their indexes is named \
                  `YYYYMMDD-HHMM-<slug>.md`, after a UTC minute, or carries the number of an \
                  ADR written before IDs were minutes.",
        detail: "The minute must exist in the calendar, from 2026 on. The legacy numbers are \
                 0000 to 0043 without the gaps 0016 and 0024 to 0031. The slug is lower-case \
                 words joined by single dashes.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "adr-in-force",
        kind: RuleKind::Workspace,
        summary: "An ADR on `main` is in force: its only status line, if any, is `- Status: \
                  Superseded by ADR-<id>`, once, in its header.",
        detail: "Reads every status line, in the header or below it, in any case and any form \
                 of list item: indented, nested up to four bullets deep (`- - Status:`), with \
                 the bullet `-`, `*` or `+`, and with emphasis or spacing around the key \
                 (`- **Status:**`, `- Status :`). It reports any other status, a second \
                 status line, one below the header, a successor in another form, and a \
                 successor without an ID. Lines in fenced code count too. \
                 Not read: a status named in prose, a line without a bullet (`Status:`, \
                 `**Status:**`), an ordered item (`1. Status:`), a `## Status` heading, a key \
                 in backticks, a table row, a blockquoted item (`> - Status:`), a task-list item \
                 (`- [ ] Status:`), doubled emphasis (`- ** **Status:**`), and an item nested \
                 deeper than four bullets.",
        reference: "ADR-20261129-1613",
    },
    Rule {
        identifier: "adr-index-doc",
        kind: RuleKind::Workspace,
        summary: "`docs/design/README.md` and `docs/decisions/README.md` hold no table: the ADR \
                  index is not committed, and `cargo xtask adr index` prints it.",
        detail: "Reports the first line of each that starts with a pipe, indented or not, or \
                 that is a delimiter row, as a table without outer pipes has. A list of ADRs \
                 written as anything but a table is not seen.",
        reference: "ADR-20261201-1517",
    },
    Rule {
        identifier: "adr-kind",
        kind: RuleKind::Workspace,
        summary: "No technical ADR, in `docs/decisions/`, amends or supersedes a policy ADR, in \
                  `docs/design/`.",
        detail: "A technical ADR amends a policy ADR when its `- Amends` line names it outside \
                 parentheses, and supersedes one when the policy ADR's status is `Superseded by` \
                 it. Whether an ADR's content is policy is not checked here: the AI review \
                 checks the classification.",
        reference: "ADR-20261129-0742",
    },
    Rule {
        identifier: "adr-number",
        kind: RuleKind::Source,
        summary: "No two ADR files share an ID, and an ADR's title repeats the ID of its file \
                  name.",
        detail: "Same-minute clashes between branches show here once both are merged; the \
                 `adr clashes` check on each pull request fails them earlier.",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-reference",
        kind: RuleKind::Workspace,
        summary: "Every `ADR-` followed by a digit names an ADR in `docs/design/` or \
                  `docs/decisions/`.",
        detail: "Reads every UTF-8 file that tidy walks, below `docs/` and in the root \
                 `.claude/` without its worktrees. Tidy's fixtures are not read, nor scratch \
                 files that quote old text: `*.diff`, `*.patch`, `*.orig`, `*.rej` (such as \
                 CI's `pr.diff`) and cargo-mutants' `mutants.out/`. `ADR-NNNN` and other \
                 placeholders without a digit are no reference.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "adr-section",
        kind: RuleKind::Source,
        summary: "Every ADR has the six required sections.",
        detail: "",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-status",
        kind: RuleKind::Source,
        summary: "An ADR's status line, if it has one, is well formed.",
        detail: "An ADR needs none. A well-formed line starts, at the start of the line, with \
                 `- Status: Superseded by ADR-`; any other status (`Proposed`, `Accepted`, \
                 `Deprecated`), and a status line in any other form (indented, nested, the \
                 bullet `*` or `+`, emphasis, another case or spacing), is malformed. The \
                 workspace rule `adr-in-force` also checks that the line is single, in the \
                 header, and names an ADR.",
        reference: "ADR-0000",
    },
    Rule {
        identifier: "adr-summary",
        kind: RuleKind::Workspace,
        summary: "Every ADR has a `- Summary:` line in its header: the one line its index row \
                  shows.",
        detail: "The placeholder summary that `cargo xtask adr new` writes is rejected too, so \
                 an unedited template cannot merge.",
        reference: "ADR-20261128-1856",
    },
    Rule {
        identifier: "assertion-density",
        kind: RuleKind::Workspace,
        summary: "Each nami crate averages at least two assertions per non-trivial function.",
        detail: "",
        reference: "ADR-0004",
    },
    Rule {
        identifier: "assertion-shape",
        kind: RuleKind::Source,
        summary: "No `assert!` or `debug_assert!` has a condition `a == b`, `a != b` or \
                  `a && b`: write `assert_eq!`, `assert_ne!` or one assertion per condition, \
                  or their `debug_` forms.",
        detail: "Parses the condition of every `assert!` and `debug_assert!`, whatever its \
                 path, and reads the operator at its top, so `assert!(!(a && b))` and a \
                 disjunction of comparisons are not reported. A comparison with a float literal \
                 on either side, such as `assert!(x == 0.0)` or `assert!(x != -1.0)`, is not \
                 reported: it is left to `clippy::float_cmp`, which allows 0.0 and infinities \
                 as sentinels. The rule sees no types, so it does report `==` or `!=` between \
                 two float values that are not literals, and its message \
                 says to compare floats within a named tolerance, because `float_cmp` does not \
                 look inside `assert_eq!`. Exempt: const contexts (constants, statics, \
                 `const fn` bodies and `const` blocks), where `assert_eq!` cannot run, and \
                 `lints/ui/`, whose files are compiler test input. It also reads an assertion \
                 inside another macro's tokens, such as a `macro_rules!` body or a closure in \
                 another `assert!`'s condition, where a metavariable `$a` reads as `a` and a \
                 repetition with a separator, at any depth, reads as written out twice: \
                 `assert!($($c)&&+)` is a conjunction, but not when a logical or joins it to \
                 the rest of the condition, and `assert!($x == [$($e),*])` an equality. Not \
                 read: a condition that does not parse as an expression, such as a repetition \
                 whose operator an `=` joins, `$($c)*==1`, a condition bound to a name first, \
                 as in `let both = a && b; assert!(both)`, and an assertion inside a macro's \
                 tokens spelt as a raw identifier, `r#assert!`.",
        reference: "TIGER_STYLE.md, Assertions",
    },
    Rule {
        identifier: "async",
        kind: RuleKind::Source,
        summary: "No `async` functions or blocks: functions run to completion.",
        detail: "",
        reference: "TIGER_STYLE.md, Control flow",
    },
    Rule {
        identifier: "async-closure",
        kind: RuleKind::Source,
        summary: "No `async` closures: functions run to completion.",
        detail: "The `async` rule's closure half: it reports every closure marked `async`, \
                 `move` or not, in test code too. Separate from `async` so that adding it \
                 changed no existing rule code (ADR-0022). Like `async`, it does not see code \
                 inside a macro call, whose arguments `syn` does not parse.",
        reference: "TIGER_STYLE.md, Control flow",
    },
    Rule {
        identifier: "bazel-lockfile-fresh",
        kind: RuleKind::Workspace,
        summary: "Every workspace file that `MODULE.bazel.lock` records by SHA-256, each \
                  `Cargo.toml` and `Cargo.lock` that crate_universe reads, still has that \
                  SHA-256.",
        detail: "Reads each line of the root's `MODULE.bazel.lock` that holds an entry \
                 `\"FILE:@@//<path> <sha256>\"`, and reports one whose path is not plain and \
                 relative, whose file cannot be read, or whose file's SHA-256 differs. A stale \
                 lockfile fails every Bazel run with `--config=ci` (`--lockfile_mode=error`), \
                 and the cargo path never runs Bazel, so this rule is what catches it there. A \
                 tree without `MODULE.bazel` and its lockfile passes; `MODULE.bazel` without a \
                 lockfile is reported. The entries are found by their text, every one on every \
                 line, not by parsing the JSON, so a lockfile that holds no entry in this \
                 form is reported as a whole, at line 0: a new form fails rather than leaving \
                 nothing checked. The lockfile's other inputs, such as `MODULE.bazel` itself, \
                 are Bazel's to check.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "build-file-form",
        kind: RuleKind::Source,
        summary: "A package's Bazel build file is a `load` of `cargo_package` and one call of \
                  it, with no argument that can switch a test off.",
        detail: "Reads every file named `BUILD.bazel` or `BUILD` that the source walk reads, \
                 except the custom ones: the root `BUILD.bazel`, everything below \
                 `bazel/`, `lints/BUILD.bazel` and `xtask/BUILD.bazel` (`CUSTOM_BUILD_FILES`), \
                 which review reads (ADR-20261222-1353). The file is tokenized, \
                 comments and a docstring dropped, and must be exactly \
                 `load(\"//bazel:cargo_package.bzl\", \"cargo_package\")` and \
                 `cargo_package(...)` with `name` as a string and `workspace_deps`, \
                 `workspace_dev_deps`, `data` and `test_data` as lists of strings: no \
                 `run_tests`, `test_env` or `test_tags`, no other rule or macro, no \
                 expression. A string with a backslash is reported, since tidy does not \
                 decode escapes. Not seen: `.bazelignore`, `.bazelrc` and the `bazel/` macros, \
                 which are left to review.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "callbacks-last",
        kind: RuleKind::Source,
        summary: "A parameter that is a callback comes after every parameter that is not.",
        detail: "A callback is a parameter whose type is a function pointer, an `impl` or `dyn` \
                 `Fn`, `FnMut` or `FnOnce`, or a generic parameter of the function, of its `impl` \
                 block or of its trait that one of those bounds inline or in a `where` clause, \
                 behind references, parentheses, `Box`, `Arc`, `Rc` and `Option`, and through the \
                 type aliases that the file declares outside function bodies, seven wrappers, \
                 aliases and type arguments deep at most. A path to an alias is read as Rust \
                 reads it, from the function's module or the alias's, through `self` and `super`, \
                 so an alias of another module applies only through a path; a `use` is not \
                 followed, since another under another `cfg` may lead elsewhere. A type parameter \
                 shadows an alias or a module of its name, so a path that starts at one names no \
                 alias: the function's, in a parameter's type, and the alias's own, in an alias's \
                 type, which names no parameter of the function. An alias's type parameter stands \
                 for the type argument that the path to the alias binds to it, read where that \
                 path is written, so `Hold<fn()>` with `type Hold<T> = Box<T>;` is a callback, \
                 or for its default if the path leaves it out, read where the alias is written \
                 (`Hold<u32>` with `type Hold<T, U = fn()> = Box<U>;`). The path's type and \
                 const arguments take the alias's type and const parameters in order, as in \
                 Rust, so a const argument written as a path takes its const parameter's place; \
                 a path with more arguments than the alias has parameters, or fewer than it has \
                 without a default, binds none. An alias is read only where nothing else can \
                 take its name, as far as the file shows. Outside function bodies and its test \
                 modules, those whose attributes are exactly `#[cfg(test)]` and doc comments, the \
                 file holds no glob `use`, no `mod` item with an attribute other than a doc \
                 comment, and no `use` of the alias's name or of a module's on its path, with a \
                 leading `::` or without. There, the alias is the file's only alias of its name, \
                 declared once, with no `cfg` or `cfg_attr`; no other item is at its path; and no \
                 macro is invoked as an item, and no attribute other than the compiler's or derive \
                 other than the standard library's is, in its module or in one around it. No alias \
                 is read in a test module or through a path into one, either. No alias is read \
                 either for a `crate::` path, which the file may not be the root of, or in a \
                 function inside a block, such as a function body or a constant's, or in a macro's \
                 tokens. Anywhere else, the parameter is read as without aliases. Reads free \
                 functions, inherent methods and a trait's own methods, in every crate and in \
                 tests, `lints/ui/` included, but not the methods of an `impl Trait for Type` \
                 block, whose trait chose the order. Reports the first callback that a later \
                 parameter that is not a callback follows; several callbacks at the end are fine. \
                 Does not see a callback inside another type (`Vec<fn()>`), or behind a trait \
                 other than the three. Known limits, each of which reads the parameter as without \
                 aliases, so it misses only a callback that an alias hides: a type alias declared \
                 in another file, or imported from one, is not resolved, because the rule reads \
                 one file; nor is an alias that is not read above. The workspace rule \
                 `callbacks-last-imported` reads the first through the crate's aliases, and a \
                 `crate::` path and a `use` that the first leads to, as far as its row says.",
        reference: "TIGER_STYLE.md, Naming",
    },
    Rule {
        identifier: "callbacks-last-imported",
        kind: RuleKind::Workspace,
        summary: "`callbacks-last`, with a parameter's type also read through the type aliases \
                  that other files of its crate declare.",
        detail: "Reports a parameter list that `callbacks-last` passes and that breaks it once a \
                 parameter's type is read, after the file's own aliases, through an alias of \
                 the crate, as `callbacks-last` reads one in every other respect. The crates \
                 are those of `orphan-module`'s roots, among the files of the source walk; a \
                 file is read only where the `mod` chains from the roots reach it exactly once, \
                 through `mod` items whose attributes are all doc comments, inline or not, so a \
                 file behind a `cfg`, a `#[cfg(test)] mod tests;` or a `#[path]` is not read, \
                 and nor is one that two roots reach. An alias of the crate is a file's alias \
                 that `callbacks-last` would read where it is declared, at the path of its \
                 file's module and its own path inside the file, unless two are at that path. \
                 A path in a parameter's type, outside a block and a macro's tokens, names it \
                 when it starts with `crate`, `self` or `super`, read from the crate's root or \
                 the function's module; when it starts at a name that a `use` of the \
                 function's module brings in, read from where that `use` leads, if it is the \
                 module's only `use` of the name, has no `cfg` or `cfg_attr` and no leading \
                 `::`, and the module holds no glob `use`; or when it has two segments or more \
                 and starts at a module that the function's module declares. Only in a file \
                 with no glob `use` and no `mod` item with an attribute other than a doc \
                 comment, outside its test modules, those whose attributes are exactly \
                 `#[cfg(test)]` and doc comments, and in a function outside those, in no \
                 module where a macro may declare an item. Known limits, each of which misses \
                 only a callback that an alias hides: the alias's own type is read through no \
                 further alias, so an alias of an alias in another file is not seen; a `use` \
                 that leads to another `use`, such as a re-export, is not followed; and a file \
                 that the rule does not read above is read as `callbacks-last` reads it.",
        reference: "TIGER_STYLE.md, Naming",
    },
    Rule {
        identifier: "cargo-config-override",
        kind: RuleKind::Source,
        summary: "No cargo configuration file has a `[patch]` or `[source]` table or a \
                  top-level `paths` or `include` key: no dependency is swapped for other source \
                  code under its own name.",
        detail: "Reads every file named `config.toml` or `config` in a directory named `.cargo` \
                 that the source walk reads, at any depth, since cargo reads them from the \
                 directory it runs in and every parent; the walk skips `target/`, `docs/`, \
                 `xtask/fixtures/`, the root `.claude/` and nested checkouts. Reports `patch`, \
                 `source`, `paths` and `include` as the first segment of a header or of a \
                 root-table key, dotted or inline, and any top-level key with an escape, which \
                 tidy does not decode. The files are read line by line, like the manifests, \
                 and a line that starts with a byte order mark is reported. Not read: \
                 `--config` arguments, `CARGO_*` environment \
                 variables and the cargo configuration outside the checkout. `cargo deny` \
                 rejects a git override but not a path override.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "cargo-feature",
        kind: RuleKind::Source,
        summary: "No package manifest but the lints' and those below `bazel/` declares a \
                  feature: no `[features]` table and no `optional` dependency, since no gate \
                  builds every feature.",
        detail: "Reads the manifests that `cargo-target-table` reads. Reports a header or a \
                 root-table key whose first segment is `features`, and a key named `optional` \
                 at any depth, in a header, a dotted key or an inline table, a multi-line one \
                 included, since an optional dependency is a feature too. No gate builds \
                 every feature: `cargo_package` passes rustc none, and the cargo path \
                 (`cargo xtask dylint`, clippy, the tests) builds only a crate's default \
                 ones, so the dylint lints, clippy and the tests would see the code behind a \
                 feature on one gate only, or on none. The rule has no exception: a crate \
                 that needs a feature, such as `fabric` with `infiniband`, which CI and the \
                 tests build without (ADR-0040, point 4), needs this rule changed first, and the \
                 code owner decides: an exception narrows the rule, a loosening that needs a \
                 policy ADR (ADR-0022, point 8). Also reported: a dependency named `optional`, \
                 and a comment that reads like `a, optional = 1` on a line inside a multi-line \
                 array or inline table, where a comment is read as keys. Not seen: a key spelled \
                 with an escape, and a key on a line that starts inside a multi-line string, \
                 after the string's end (`\"\"\", optional = true }`): such a line is read as \
                 text.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "cargo-locked",
        kind: RuleKind::Source,
        summary: "Every cargo command in a workflow in `.github/workflows/`, in a composite action \
                  in `.github/actions/` and in the `justfile` passes `--locked`, and every \
                  `cargo mutants` or `cargo gamma` run passes `--cargo-arg=--locked`, so that \
                  no build in CI or `just` rewrites `Cargo.lock`.",
        detail: "Reads every `.yml` or `.yaml` file directly in `.github/workflows/`, every \
                 `action.yml` or `action.yaml` below `.github/actions/` (the walk enters an \
                 action's directories whatever their names), and the root file named \
                 `justfile` (not `Justfile` or `.justfile`), as words, without a shell or YAML \
                 parser. A command is the words after a word `cargo`, \
                 alone or after `(` or `@`, outside quotes, up to a pipe, an or-list, `&&`, \
                 `--` (the program's arguments follow it), or a word that ends in `)` or `;`, \
                 on one line or on lines that a trailing `\\` joins. Comments, from the first \
                 ` #` on, and every line that starts with a YAML key other than `run`, are \
                 skipped. Exempt: \
                 `cargo xtask`, whose alias in `.cargo/config.toml` passes `--locked` (the rule \
                 does not read the alias, and the alias locks only xtask's own build, not the \
                 cargo commands xtask runs: #270), `cargo mutants --list`, which builds \
                 nothing, and `cargo gamma list` (`list` the first word after `gamma` that is \
                 no option), which refuses `--locked` and has no `--cargo-arg`, so no form of \
                 it could pass (ADR-20261204-1926, point 12). It misses a command inside \
                 quotes, as in \
                 `\"$(cargo ..)\"` or `bash -c 'cargo ..'`, after a backtick or a `;` with no \
                 space, after a ` #` inside quotes, a YAML-quoted value such as \
                 `run: \"cargo ..\"`, an operator \
                 glued to a word, as in `cargo build&&x --locked`, a shell line in a literal \
                 `run` block that starts like a YAML key, such as `foo:cargo test`, a local \
                 action outside `.github/actions/`, such as a root `action.yml`, and an action \
                 inside a nested checkout below `.github/actions/`, which the walk skips. It \
                 reports a command that builds nothing and takes no `--locked`, such as \
                 `cargo fmt`, the first line of a command that a YAML folded block (`>-`) \
                 continues on the next, even when `--locked` is there, and a word `cargo` on a \
                 continuation line of a block scalar under another key, such as a multi-line \
                 `description`, which it reads as shell. `cargo mutants` hands `--cargo-arg` to \
                 its build and test runs (cargo-mutants 27.1.0, `cargo_argv` in \
                 `src/cargo.rs`). `cargo gamma run` turns it into `--offline` for its builds \
                 and test runs, since it changes its scratch copy's lockfile itself \
                 (cargo-gamma-lib 0.8.0, `adjust_lock_flags` in `src/exec/cargo_options.rs`), \
                 and its discovery's `cargo metadata` in the checkout runs without it, so \
                 `post-merge.yml` runs `cargo fetch --locked` before each shard.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "cargo-target-table",
        kind: RuleKind::Source,
        summary: "No package manifest but the lints' and those below `bazel/` has a Cargo \
                  target table (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]` or `[[example]]`) \
                  or a `[package]` key `build` or `auto*`, which `cargo_package` does not read.",
        detail: "Reads every `Cargo.toml` that the source walk reads below the root, except \
                 `lints/Cargo.toml`, whose `[lib]` sets dylint's `cdylib` crate type and which \
                 `.github/CODEOWNERS` protects instead, and those below `bazel/`; the path \
                 decides, so this covers every manifest that `cargo_package` builds. Reports a \
                 header whose first key is one of the five tables, a key of the root table \
                 that starts with one (`lib.path = ...`, `test = [...]`), a `[package]` key \
                 `build`, `autolib`, `autobins`, `autotests`, `autobenches` or \
                 `autoexamples`, in that table, as `package.build` or in `package = { ... }`, \
                 and a line that starts with a byte order mark, which cargo skips at the start \
                 of a file. The macro builds the targets and the `build.rs` that Cargo finds \
                 by its default layout, so a table or key would make Bazel build other code \
                 than cargo. Not seen: a key spelled with an escape, which tidy does not decode.",
        reference: "ADR-20261204-1031",
    },
    Rule {
        identifier: "combination-listed",
        kind: RuleKind::Source,
        summary: "Every `impl Combination for T` in the `src` of a crate under `crates/`, \
                  outside test code, is in `crates/solver/src/problem.rs`, whose \
                  `COMBINATIONS` names `T`, so that the reference test of its system \
                  (`crates/solver/tests/<system>_reference.rs`) checks every combination of \
                  the solver against `reference::combinations::TABLE`.",
        detail: "Reads the `impl` blocks of the files under `crates/<crate>/src` at any depth, \
                 but those of a `#[cfg(test)]` module written in the same file or with a \
                 `#[cfg(test)]` of their own; a test module in a file of its own \
                 (`#[cfg(test)] mod tests;`) holds no such attribute, so its file is read and an \
                 `impl` there is reported. It takes as one of `Combination` an `impl` whose \
                 trait path ends in `Combination`, however it is written \
                 (`problem::Combination`). It reads \
                 `COMBINATIONS` as the string literals of the array, or of the reference to an \
                 array, of a top-level constant of that name in `problem.rs` without a \
                 `#[cfg(test)]`, and compares each with the last segment of the `impl`'s type; \
                 a type that is no path is never named, and a generic type is read by its name \
                 alone (`Foo` for `Foo<T>`), which the reference test then refuses. A trait \
                 renamed by `use .. as`, an `impl` that a macro generates and one outside \
                 `crates/`, such as in `apps/`, are not seen. The other direction, an entry of \
                 `COMBINATIONS` with no type or no row, is left to the reference tests, \
                 `crates/solver/tests/<system>_reference.rs`, which fail it.",
        reference: "ADR-0042, point 1",
    },
    Rule {
        identifier: "comment-history",
        kind: RuleKind::Source,
        summary: "No Rust comment names an issue or pull request number (`#<n>`) or a review \
                  round (`round <n>`): comments describe the code as it is.",
        detail: "It reads every `//`, `///` and `//!` comment, not block comments, and matches \
                 each block of one kind on consecutive lines as one text, so a reference that \
                 is wrapped over two lines is found. Code is not read: in a doc comment, the \
                 lines of each ``` or ~~~ fenced block that a fence closes, found as rustdoc \
                 finds them (`tokens::fenced_code_lines`): in block quotes, list items and \
                 footnote definitions too, but not inside an HTML block, and not a fence \
                 indented as code (a fence that nothing closes, or that the end of its list \
                 item or quote leaves open, is plain text, and `//` comments have no fences); \
                 and each code span, \
                 which opens at a run of backticks and closes at the next run of the same \
                 length in its paragraph, as in Markdown; a backtick that \
                 nothing closes is plain text, so a number after it is reported. \
                 `lints/ui/` is exempt, because its files are compiler test input, and so is a \
                 fixture's virtual-path line. Not reported, and left to review: history \
                 without a number, such as \"used to\" or \"review of the head\", whose words \
                 also describe the review code itself; a number written without `#`, such as \
                 \"PR 51\", which tests use for their own data; a number inside a span that a \
                 stray backtick opens and a later one closes, or that a backslash-escaped \
                 backtick opens. Reported though it may be meant as prose or code: a number in \
                 an indented code block, and \"round 2 places\"; write \"round to 2 places\".",
        reference: "TIGER_STYLE.md, Comments, docs and commits",
    },
    Rule {
        identifier: "comment-sentence",
        kind: RuleKind::Source,
        summary: "A Rust comment on a line of its own is a sentence: its block starts with a \
                  capital letter or a code span and ends with `.`, `:`, `?` or a code block.",
        detail: "Reads every `//`, `///` and `//!` comment that no code precedes on its line, \
                 and takes each run of one kind on consecutive lines as one block, as \
                 `comment-history` does. Lines with no prose at either end are skipped: blank \
                 ones, rulers such as `// -----`, one character three times or more, and \
                 cargo-gamma's markers, `// #[gamma::skip(reason = ..)]`, which it reads from \
                 a comment (ADR-20261204-1926): a line that starts with `#[gamma::` and ends \
                 with `]`. Any other `// #[..]` line is read. It \
                 checks only the block's first and last characters, so a sentence inside it \
                 may start in lower case or end without a stop. A block may also start with a \
                 numeral, an intra-doc link to code such as ``[`check`]``, or, in a doc \
                 comment, a Markdown heading, and a sentence in parentheses may end the block \
                 as `.)`. A block ends with a code block when its last line closes a fenced \
                 block of a doc comment, found as `comment-history` finds them. A lower-case \
                 name such as `gh` or `cargo-mutants` cannot start a block: write \
                 `The gh program ..` or put it in a code span. \
                 Exempt: \
                 end-of-line comments, which can be phrases, `lints/ui/`, whose files are \
                 compiler test input, and two headers on a file's first line: a fixture's \
                 `// path: ..` line, and the random name, `// r` and eight lower-case hexadecimal \
                 digits, that the ratchet puts in its place. Any other first line is read. Both \
                 forms are matched by their text, so a source file whose first line is one of \
                 them is exempt there too. Not \
                 read: block comments (`/* .. */`).",
        reference: "TIGER_STYLE.md, Comments, docs and commits",
    },
    Rule {
        identifier: "compile-time-path",
        kind: RuleKind::Source,
        summary: "No Rust file compiles in a path of the tree that built it: no `env!` or \
                  `option_env!` of `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH`, \
                  `CARGO_TARGET_TMPDIR` or `CARGO_BIN_EXE_*`, nor of `OUT_DIR` but as data that \
                  `include_str!` or `include_bytes!` reads, and no `include_str!` or \
                  `include_bytes!` of an absolute path. No `include!` at all, whose file the \
                  rules may not read (ADR-20261202-1021, point 6).",
        detail: "Reads the tokens of every Rust file tidy walks, test code included, at any \
                 depth of macro arguments, so `concat!(env!(\"CARGO_MANIFEST_DIR\"), ..)` is \
                 found. It reads a raw macro name (`r#env!`) as the plain one, reports every \
                 `include!` whatever its argument, and otherwise looks at the first argument \
                 when that is a string literal, raw strings included. The walk skips the \
                 root's `.git/`, `target/`, `docs/`, `.claude/` and `.bazel/`, \
                 `lints/target/`, tidy's fixtures (`xtask/fixtures/`), and every nested \
                 checkout, a directory that \
                 holds a `.git` file or directory; any other directory is read, such as a \
                 `docs/` or `target/` module directory. Allowed: variables that hold no path, \
                 such as `CARGO_PKG_NAME`, and `env!(\"OUT_DIR\")` or `option_env!` of it as \
                 an argument of `include_str!` or `include_bytes!`, directly or inside a \
                 `concat!` there, since a build script writes those files for the build that \
                 reads them; anywhere else, `OUT_DIR` is reported, even in an `include!`. Not \
                 seen: a variable name or an absolute path that another macro builds \
                 (`env!(concat!(..))`, `include_str!(concat!(\"/\", ..))`), a Windows path, \
                 `#[path = \"..\"]` on a module, which ADR-20261202-1021 also forbids, \
                 relative or absolute, doc-test code, and any macro whose name is not one of \
                 these five, such as one that wraps `env!`. A user macro named `env` or \
                 `include_str` is read as the built-in.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "crate-header",
        kind: RuleKind::Workspace,
        summary: "The root of every crate under `crates/` starts, after its doc comment, with the \
                  inner attributes fixed for its kind: `no_std` outside tests for `base` and \
                  `kernels`, then the lints that only nami crates have, then \
                  `#![doc(test(attr(deny(warnings))))]`.",
        detail: "Reads `crates/<crate>/src/lib.rs` and `main.rs`, and compares the first inner \
                 attributes that are no doc text with the fixed ones, spaces and line breaks \
                 aside, in their order; other attributes may follow. The nami-only lints are \
                 `print_stdout`, `print_stderr`, `std_instead_of_core` and \
                 `std_instead_of_alloc`, which Cargo.toml's lint table cannot set for some crates \
                 alone. The last attribute, which the strict-rust plan adds to those of \
                 ADR-0033, makes a doctest that compiles with a warning fail. \
                 `extern crate alloc` in `base` or `kernels` is the ban `alloc-free-crate`'s to \
                 report. A root that does not parse is reported by `parse` instead.",
        reference: "ADR-0033, point 1",
    },
    Rule {
        identifier: "cross-ref",
        kind: RuleKind::Workspace,
        summary: "Every repository path, section of `docs/TIGER_STYLE.md`, tidy rule and `cargo \
                  xtask` command that a Rust comment, a message or a Markdown file cites exists.",
        detail: "Reads the line comments and doc comments of Rust sources, their string literals \
                 outside attributes, test modules and `tests` directories, and every Markdown \
                 file, but nothing below `docs/research/`, `lints/ui/` or `xtask/fixtures/`. A \
                 citation may wrap within a paragraph or a comment block. A path is a code span \
                 without spaces, with a `/`, whose first part is a file or directory at the root, \
                 read up to a placeholder such as `*` or `<id>`, without a line number or an \
                 anchor; in Markdown also the target of a link. It is in the tree, or below an \
                 `owner_paths` entry of a task that does not pass yet, for a file below `docs/`, \
                 or below a row of `ABSENT_PATHS` in `xtask/src/tidy/docs.rs`, each with its \
                 reason: for any file, paths that a tool makes or an example uses, files of other \
                 repositories, and three files that rules of tidy name although the tree has \
                 none of them, the planned `docs/glossary.md` and the retired `docs/RULES.md` and \
                 `xtask/agent-token.sh`; \
                 for files below `docs/` also other paths that are planned or gone, or that a \
                 record names. A section is what follows the \
                 guide's name and a comma or a possessive, in quotes or not, if it starts with a \
                 capital letter: a heading or the bold lead of a paragraph. A rule is the code \
                 span after the words tidy rule, in any case, each code span of the list after the \
                 plural, or the id in the brackets of an error outside string literals, where a \
                 check of the ratchet, an xtask command and a rustc error count too. A file below \
                 `docs/` may also cite a rule that is planned, after the words tidy rule: an \
                 acceptance test of a task that does not pass yet is called `<rule>_rule_fires`, \
                 with `_` for `-`. A command is the word \
                 after `cargo xtask`, wherever it stands. ADR ids are `adr-reference`'s. Not \
                 seen: a rule or a section named in other words, block comments, a path in a \
                 longer code span or outside one, a path \
                 relative to another directory, a file name alone, an item after `::`, a link's \
                 anchor and a link by reference. A file that is not UTF-8 is a finding.",
        reference: "ADR-0033, point 10",
    },
    Rule {
        identifier: "debt-marker",
        kind: RuleKind::Source,
        summary: "No unfinished-work markers in Rust sources; unfinished work is a task.",
        detail: "",
        reference: "TIGER_STYLE.md, Zero technical debt",
    },
    Rule {
        identifier: "default",
        kind: RuleKind::Source,
        summary: "No `Default` derives or impls in nami crates: every field is spelled out.",
        detail: "",
        reference: "TIGER_STYLE.md, External events and control flow",
    },
    Rule {
        identifier: "dependency-override",
        kind: RuleKind::Source,
        summary: "The workspace manifest has no `[patch]` or `[replace]`: no dependency is swapped \
                  for other source code under its own name.",
        detail: "`cargo deny` rejects a git override but not a path override.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "doc-attribute-value",
        kind: RuleKind::Source,
        summary: "A doc attribute's value is a string literal: `#[doc = \"..\"]` or a doc \
                  comment, not `#[doc = include_str!(..)]` or `#[doc = concat!(..)]`.",
        detail: "Every Rust file that tidy walks. rustdoc compiles the doctests of the text a \
                 doc attribute's value expands to, but `tokens::doctests`, which \
                 `float-literal-form` and `target-cfg` read, takes that text only from a string \
                 literal (#847), so the rule reports every other value: a macro call, a \
                 metavariable such as `$text` in a macro body, or any other token. It reads \
                 each attribute group after `#` or `#!` that starts `doc =`, outer or inner, \
                 and each attribute inside a `cfg_attr`, nested ones included, whatever the \
                 condition, in every token sequence of the file, macro bodies included. It \
                 reads each comma-separated element of a macro call's arguments too, \
                 `name!(..)`, `name![..]` or `name! {..}`, so a doc attribute that a macro \
                 builds from a `$m:meta` fragment, `#[$m]`, is reported where its caller \
                 writes `doc = ..`; not in the arguments of the standard format macros, such \
                 as `format!`, `println!`, `panic!` and `assert_eq!`, where `doc = ..` is a \
                 named format argument (`text::FORMAT_MACROS`). A raw string is a string \
                 literal. `#[doc(..)]`, such as `#[doc(hidden)]`, holds no text and is not \
                 read. Not seen: a `doc = ..` that \
                 a macro assembles from smaller fragments, such as `#[$name = $value]`, and \
                 one that a function-like macro's caller writes other than as one element of \
                 its arguments.",
        reference: "ADR-0033",
    },
    Rule {
        identifier: "doc-tag",
        kind: RuleKind::Source,
        summary: "Every mechanism tag in `docs/TIGER_STYLE.md` has a known form and names a tidy \
                  rule, a lint that is switched on, or a planned mechanism that exists.",
        detail: "Reads the tags in backticks from the first `## ` heading on, outside fenced code \
                 blocks, and reports every fence line that readers may take differently, and every \
                 line that starts an HTML block, as `doc-tool-name` does, because such a line \
                 decides which tags are read. A foreign \
                 gate (`--policy`) skips the `[tidy:<name>]` and `[planned:<name>]` tags, whose \
                 names this binary's registry decides, and checks the others against the tree's \
                 own lint tables and `lints/` declarations.",
        reference: "TIGER_STYLE.md, How rules are enforced",
    },
    Rule {
        identifier: "doc-tool-name",
        kind: RuleKind::Source,
        summary: "The rules of `docs/TIGER_STYLE.md` do not name a checking tool in their prose: \
                  the tag names the mechanism, and what it sees and misses is in the registry and \
                  in this document.",
        detail: "Read from the first `## ` heading on, outside fenced code blocks, line by line \
                 and ignoring case. A code block closes as in CommonMark, at a bare fence of its \
                 opening fence's character (backtick or tilde) that is at least as long. From the \
                 top of the guide, the legend included, every fence-like line (three or more \
                 backticks or tildes) is reported unless it is a plain three-backtick fence, alone \
                 on its line after fewer than four columns of spaces or tabs, that opens a block, \
                 with an info string or none, or a bare one that closes it: a tilde or longer \
                 fence, a fence-like line inside a block, a line that starts like a fence but is \
                 inline code, a fence indented four or more columns, a fence after a list or \
                 block-quote marker on its line, such as `- ` or `> ` before three backticks, a \
                 fence after a whitespace character other than a space or a tab, a line inside a \
                 block that holds more than spaces and tabs and is indented less than its opening \
                 fence, which in a list item ends the block, and a fence whose block never closes. \
                 So is every line outside a code block that starts an HTML block (`<` and then a \
                 letter, `/`, `!` or `?`, after any list or block-quote markers), other than an \
                 HTML comment that closes on its line (the line holds `-->`), because CommonMark \
                 reads the lines after it as raw HTML, fences included. On a guide with none of \
                 these, CommonMark, at the top level or in a list item, and a reader that toggles \
                 at every line that starts with three backticks agree on which lines are fenced \
                 code, so no rule line is read as code without a report. Indented code, which has \
                 no fence, is read as rule lines and checked as prose. It reports the words \
                 `tidy`, `clippy`, `dylint`, `rustfmt`, `rustc`, `lints`, `nextest`, `miri`, \
                 `cargo-deny` and `cargo-mutants`, and the phrases `cargo deny`, `cargo mutants` \
                 and `the lint`, as whole words in the prose outside code spans. A dash ends a \
                 word, so `clippy-clean` is reported. A code span counts when one of its commands \
                 runs that tool. Commands end at `;`, `&`, pipes and parentheses outside quotes, \
                 and quotes around a word are dropped. A command runs the tool when the tool's \
                 name comes first, alone or followed by arguments, after any `VAR=value` words, \
                 the wrappers `command`, `env`, `exec`, `nice`, `sudo`, `time`, `timeout \
                 <duration>` and `rustup run <toolchain>` with their options, and a runner \
                 (`just`, `cargo` or `cargo xtask`) with the options that precede the tool \
                 (`+nightly`, `--locked`, `--color always`), such as `cargo xtask tidy` or `cd x \
                 && env -u A just dylint`; so a tag, `clippy.toml` and `clippy::float_cmp` are not \
                 reported. A word after an option is read both as its value and as the command. \
                 `rustup`'s options may come before `run`, as in `rustup -v run stable`. When a \
                 quote never closes, words end at whitespace and at those characters wherever they \
                 are, and quotes around a word are still dropped, so `'tidy` is reported. `just` \
                 alone is left out because it is an everyday English word. A rule line with an odd \
                 number of backticks is reported too, because a code span that runs across lines \
                 would swap code and prose. Known false positives, which have to be reworded: tidy \
                 as an English adjective, lints as a verb, and a span such as `cargo --locked \
                 build tidy`, where `build` could be the value of `--locked`, and a fence indented \
                 four or more columns inside a list item, which CommonMark reads as a fence, and a \
                 line that starts with `<` and a letter but no HTML block, such as a paragraph \
                 line that starts with `<span>` or an incomplete tag, which CommonMark reads as \
                 text. Not seen: a phrase broken across two lines; other wrappers, such as \
                 `xargs`; a quote inside a word, as in `cargo cl\"ip\"py`; a command substitution \
                 inside double quotes; a command passed as one quoted argument, as in `env -S \
                 \"cargo clippy\"`; and prose that describes a check without naming its tool, such \
                 as a list of the syntax a rule reports. A foreign gate (`--policy`) runs this \
                 rule too, because it reads only the style guide's text.",
        reference: "TIGER_STYLE.md, How rules are enforced",
    },
    Rule {
        identifier: "document-suppression",
        kind: RuleKind::Workspace,
        summary: "No document holds a suppression, an `expect(...)` lint suppression or a \
                  cargo-gamma directive.",
        detail: "The documents are the entries directly in `docs/design/` and `docs/decisions/` \
                 and the style guide. A `.rs` file among them is counted as `expect-budget` \
                 counts a source. Nothing compiles a document, so a suppression in one \
                 suppresses nothing, and `expect-budget`, whose walk skips `docs/`, does not \
                 count it. One violation per document, for the whole file. Its code is core, \
                 in `xtask/src/tidy.rs`, beside the walk over the documents.",
        reference: "ADR-0006, ADR-20261204-1926",
    },
    Rule {
        identifier: "executable",
        kind: RuleKind::Workspace,
        summary: "Only the scripts that are run directly, which `EXECUTABLES` in \
                  `xtask/src/tidy/executables.rs` lists, have an executable bit.",
        detail: "Reads the mode of every file of the tree walk: every file below the root, \
                 `docs/`, `.claude/` and tidy's fixtures included, but the root's `.git/` \
                 or `.git` file and, unless git tracks the file, nested checkouts and the paths \
                 that the root's `.gitignore` names: `target/`, \
                 `lints/target/`, `.bazel/`, `.claude/worktrees/`, `tools-local/` and \
                 `.bazelrc.local` at the root, and `.DS_Store` anywhere. Any of the three \
                 executable bits counts. Its code is core, in `xtask/src/tidy.rs`, since a \
                 workspace case sets no mode.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "expect-budget",
        kind: RuleKind::Workspace,
        summary: "The number of suppressions, `expect(...)` lint suppressions and cargo-gamma \
                  directives, equals the first line of `xtask/expect-budget.txt`.",
        detail: "Counted on tokens, so that `cfg_attr` and macro bodies are included. A \
                 cargo-gamma directive is a path that starts with `gamma`, or `::gamma`, in an \
                 attribute, at any depth, or an attribute of a `//` comment that cargo-gamma \
                 0.8.0 reads as one (ADR-20261204-1926): after code on its line or not, and \
                 with its text stripped as cargo-gamma strips it, of every leading `/`, then \
                 `*`, then `!`, and every trailing `/`, then `*`, it starts with `#[`, then \
                 `gamma::`, `gamma(` or `gamma]` after any spaces. So a `////` comment, as an \
                 editor comments a directive out, and a `//*` comment count. A directive \
                 comment that holds no such attribute, or does not lex, counts once. This \
                 counts every directive that cargo-gamma reads, and a few paths it ignores, \
                 such as `#[cfg(gamma)]` and `gamma::value(..)`. Not read: doc comments, `///` \
                 and `//!`, and block comments, which cargo-gamma does not read either. A \
                 foreign gate (`--policy`) reads the total from the policy directory, raised \
                 by the `gamma` rises that `expect-listed` accepts there.",
        reference: "ADR-0006, ADR-20261204-1926, ADR-20261217-1032",
    },
    Rule {
        identifier: "expect-cites-record",
        kind: RuleKind::Source,
        summary: "The `reason` of every `#[expect]` cites an ADR or an issue (`#<n>`).",
        detail: "Reads the `expect(...)`s that `expect-budget` counts, `cfg_attr` and macro bodies \
                 included, and asks each for `reason = ` and a string that holds `ADR-` or `#` \
                 before a digit; one without a reason cites nothing. `adr-reference` checks that \
                 the ADR exists. Whether an issue exists, or the record allows the suppression, \
                 is left to review. A cargo-gamma directive needs a reason (`gamma-reason`) but \
                 no record.",
        reference: "ADR-0033, point 9",
    },
    Rule {
        identifier: "expect-listed",
        kind: RuleKind::Workspace,
        summary: "Each file's suppressions of each kind equal a row of \
                  `xtask/expect-budget.txt`, `<path> <kind> <count>`, below its total.",
        detail: "Counts what `expect-budget` counts, by file and kind. An `expect(..)`'s kind \
                 is the lints it names, written without spaces and joined by `,`, such as \
                 `clippy::min_ident_chars` or `dead_code,unused`, or `expect` if it names \
                 none; a cargo-gamma directive's is `gamma`. A suppression that no row lists \
                 is reported at its own file and line. On the budget file, at the row's line: \
                 a count above or below its row, a row whose file and kind hold none, a line \
                 that is no row, and a row that repeats another, of which the first is read. \
                 So a suppression that takes the place \
                 of another, in another file or of another lint, keeps the total but fails \
                 here. Two of one file and kind are one row, so a swap between two places of \
                 the same lint in the same file is not seen. A foreign gate (`--policy`) reads \
                 the rows from the policy directory, the base, and accepts a `gamma` row above \
                 the base's, or a new one, only if its rise equals the reasoned directives that \
                 the file holds beyond those of the same file in the base, and the tree's own \
                 row is at its count; a refusal names that gain.",
        reference: "ADR-0006, ADR-20261204-1926, ADR-20261217-1032",
    },
    Rule {
        identifier: "extern-crate-std",
        kind: RuleKind::Source,
        summary: "No `extern crate std` in `crates/kernels` or `crates/base`, which are \
                  `no_std`.",
        detail: "On the host a `#![no_std]` crate still builds `extern crate std;`, and then \
                 `std::vec::Vec` allocates in the library; only CI's bare-metal build \
                 (`just bare-metal`) rejects it there. Reads every `extern crate` item of a \
                 file under either crate, in nested modules and test code too, and reports \
                 a crate name of `std` or `r#std`, so `extern crate std as other;` and \
                 `extern crate r#std;` are reported. A `std::` path is not: test builds link \
                 `std` without the declaration, and the library cannot name `std` without it. \
                 It misses a declaration that a macro writes out, which only a macro's \
                 expansion shows. `alloc-free-crate` covers `alloc` in the same crates.",
        reference: "ADR-0003",
    },
    Rule {
        identifier: "file-kind",
        kind: RuleKind::Workspace,
        summary: "Every file of the tree has an extension or a name that \
                  `xtask/src/tidy/workspace.rs` lists.",
        detail: "Reads the path of every file of the tree walk (`executable` says which). \
                 Allowed: the extensions `.bazel`, `.bzl`, `.fixture`, `.frozen`, `.json`, \
                 `.lock`, `.md`, `.rs`, `.sh`, `.stderr`, `.toml`, `.txt` and `.yml`; the names \
                 `.bazelignore`, `.bazeliskrc`, `.bazelrc`, `.bazelversion`, `.gitignore`, \
                 `.gitkeep`, `CODEOWNERS`, `LICENSE` and `justfile`; and Bazel's two \
                 `bazel/build_info_*.env` files, the `.snapshot` files in \
                 `xtask/fixtures/tidy/`, and four kinds of binary file, each at any depth below \
                 its directory: the `.png` files in `docs/branding/` and in an app's \
                 `apps/<name>/tests/golden/` that start with the PNG signature, and, in \
                 `crates/ndf/tests/fixtures/`, the files named `blocks` that start with \
                 `NDFBLOCK` and the files named `data-` and exactly three digits, whatever they \
                 hold. `.git-blame-ignore-revs` is not allowed (ADR-20261202-0710).",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "file-size",
        kind: RuleKind::Workspace,
        summary: "No file of the tree is larger than 256 KiB, but those that `LARGE_FILES` in \
                  `xtask/src/tidy.rs` lists.",
        detail: "Reads the size of every file of the tree walk (`executable` says which). \
                 Listed: `MODULE.bazel.lock` and `docs/branding/wordmark-dark.png`. Its code is \
                 core, in `xtask/src/tidy.rs`, since a workspace case over 256 KiB would put a \
                 large file in the repository.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "float-eq-in-eq-fn",
        kind: RuleKind::Source,
        summary: "In nami crates outside tests, no `==` or `!=` with a float operand in a function \
                  whose name contains `eq` or is `ne` or `is_nan`, where clippy's `float_cmp` is \
                  silent.",
        detail: "Without types, a float operand is a float literal, an `f32`/`f64` constant such \
                 as `f64::NAN`, a cast to `f32`/`f64`, or a parameter, `let` or closure parameter \
                 declared `f32`/`f64` or an array or slice of them (or a reference to one), \
                 indexed or not, until a `let`, closure, `match` arm or `for` rebinds the name. \
                 Stricter than clippy on purpose: an exact `== 0.0` is reported too. Not seen: \
                 fields, `Option<f64>`, untyped locals, call results, macro arguments. A float \
                 parameter rebound by `if let` or `while let` is a false positive.",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "float-literal-form",
        kind: RuleKind::Source,
        summary: "A float literal with an exponent has a fractional mantissa: `1.0e-12`, not \
                  `1e-12`.",
        detail: "Every Rust file that tidy walks. The rule reads every token of the file, macro \
                 bodies included, and reports a decimal float literal with an exponent and no \
                 digit after a decimal point before it, such as `1e-12` or `1_000E3`. It reads \
                 the code of each doctest too, hidden lines included (`tokens::doctests`): each \
                 code block of a doc comment, the doc attributes in a `cfg_attr` included, that \
                 rustdoc compiles. The comment is unindented as rustdoc does it, and its blocks \
                 are found as `CommonMark` finds them, in block quotes, list items and footnote \
                 definitions too. An indented block is compiled; a fenced one by its tags, read \
                 as rustdoc's `TagIterator` reads them, without comments `(..)` and attribute \
                 blocks `{..}`, and by the rule of its `LangString::parse` on the stable \
                 toolchain (`tokens::compiles_block`). Not seen there, although rustdoc compiles \
                 it (#847): a doc attribute whose value is not a string literal, such as \
                 `include_str!(..)`, which `doc-attribute-value` reports instead, but for the \
                 cases its detail lists as not seen. Read, \
                 although rustdoc does not compile it: a doc attribute in a `cfg_attr` whose \
                 condition fails in doctests, such as `not(doctest)`, and a code block inside \
                 an HTML block, which is read as a paragraph. \
                 `1.e-12` needs no rule: Rust reads it as `1`, `.` and a field `e`, which the \
                 compiler rejects. The plan's second half, no suffix where an annotation already \
                 fixes the type, was dropped: it needs types in general, for a function \
                 argument, a field or an operand, and ADR-0033, point 10, does not ask for it.",
        reference: "ADR-0033",
    },
    Rule {
        identifier: "function-length",
        kind: RuleKind::Source,
        summary: "Functions are at most 70 physical lines, closures included.",
        detail: "",
        reference: "TIGER_STYLE.md, Scope and size",
    },
    Rule {
        identifier: "gamma-reason",
        kind: RuleKind::Source,
        summary: "Each cargo-gamma directive carries a reason, `reason = \"...\"`.",
        detail: "Reads the directives that `expect-budget` counts, in attributes and in `//` \
                 comments, and asks the arguments of each for `reason = ` and a string at \
                 their top level, plain or raw, that holds more than spaces. A directive \
                 without arguments has none, and so has a directive comment that holds no \
                 attribute or does not lex.",
        reference: "ADR-20261204-1926",
    },
    Rule {
        identifier: "gamma-variable",
        kind: RuleKind::Source,
        summary: "No Rust source names cargo-gamma's environment variables for the live \
                  mutant and the mutants it reaches, `ACTIVE_VAR` and `REACH_VAR` of \
                  cargo-gamma-rt, which `GAMMA_VARIABLES` in `xtask/src/tidy/workspace.rs` \
                  spells.",
        detail: "Reads every string literal and identifier, at any depth and in macro bodies, \
                 and reports one that contains either name. A test that read them could tell \
                 each mutant from the baseline and fail on every one, so that each looks \
                 killed. Not read: comments, doc comments included, whose text is an \
                 attribute `#[doc = \"..\"]`, so a document may name them, and the value of \
                 `GAMMA_VARIABLES` in `xtask/src/tidy/workspace.rs`, which spells the names \
                 for this rule; the rest of that file is read. Not seen, and only written on \
                 purpose: a name built at run time from parts, with `concat!` or `format!`, \
                 a name spelled with an escape, such as `\\x5f` for `_`, and a filter over \
                 `env::vars()` by a prefix. Not read either: a doctest, whose code is the text \
                 of a doc comment.",
        reference: "ADR-20261204-1926",
    },
    Rule {
        identifier: "host-program",
        kind: RuleKind::Source,
        summary: "No string literal names a program by its path, outside the base of \
                  `bazel/hermetic.sh`: a crate test under Bazel has an empty `PATH`, which does \
                  not stop `/usr/bin/git`.",
        detail: "Reads every string and byte string literal of every Rust file that tidy walks, \
                 test code included. Reported: a literal that is, as a whole, an absolute path \
                 into a directory named `bin` or `sbin`, whatever characters its segments hold \
                 but whitespace, if none is empty \
                 (`/usr/bin/git`, `/opt/homebrew/opt/python@3.12/bin/python3`); and in a \
                 script, the command words of each line given by an absolute path. A script is \
                 a literal that starts with `#!`, follows a literal `\"-c\"` \
                 (`.args([\"-c\", ..])`), or is the first argument of `write_all` \
                 (`stdin.write_all(b\"..\")`). Its command words are a `#!` line's \
                 interpreter (`#!/usr/bin/python3`), and each line's command after any \
                 `NAME=value` words and an `exec`, without quotes around it \
                 (`GIT_TRACE=1 /usr/bin/git`, `exec \"/usr/bin/git\"`), with the command that \
                 an `env` runs (`/usr/bin/env /usr/bin/git`). Allowed: the base programs that \
                 `HERMETIC_BASE` lists for both systems, in `/bin`, `/usr/bin` or their `sbin` \
                 (`/bin/sh`, `/usr/bin/env`); `/opt/homebrew/bin/bash` is reported. A literal \
                 that only mentions such a path among other text (`run: /usr/bin/just check`), \
                 or a relative path, names no program, so the Rust text `#![..]`, whose `#!` is \
                 followed by no absolute path, names none; nor does a command word with an \
                 empty segment or a character other than letters, digits and `._+-@` in a \
                 segment, so the Rust text `#!//`, `#!//c` and `#!/**/[..]` names none. Known \
                 limits: a path built at run time, such as `format!(\"{prefix}/git\")` or \
                 `Path::new(\"/usr/bin\").join(\"git\")`, is not seen, nor a whole literal that \
                 is a path to a program outside a `bin` or `sbin` directory (`/usr/libexec/x`; \
                 in a script, the command words are read wherever their directory is), nor in \
                 a script a command after another on its line (`cd a && /usr/bin/git`, \
                 `$(/usr/bin/git)`), a command word joined to other characters \
                 (`/usr/bin/git;`) or a command after an `env` option with an argument \
                 (`env -u HOME /usr/bin/git`), nor a script handed to a shell through a \
                 variable or a function (`shell(script)` that runs `sh -c`). A checked-in \
                 shell file that a test runs is read by `shell-host-program`. The base list is \
                 a copy of the list that `HERMETIC_BASE` in `bazel/hermetic.sh` gives for \
                 both systems, and a test in `xtask/tests/bazel_hermetic.rs` fails when the two \
                 differ.",
        reference: "ADR-20261207-0215",
    },
    Rule {
        identifier: "ignore-reason",
        kind: RuleKind::Source,
        summary: "`#[ignore]` carries a reason.",
        detail: "",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "kernel-float-alias",
        kind: RuleKind::Source,
        summary: "In `crates/kernels` outside tests, a type alias of `f64`, or of a slice or an \
                  array of `f64`, is named only in its own file, where `kernel-shape` reads it: \
                  it or an inline module around it is private, and the file has no out-of-line \
                  `mod` and no `pub use`.",
        detail: "`kernel-shape` reads one file, so it reads an output's type only through the \
                 aliases of that file; an alias that another file names would hide an output \
                 from it, also as the element of `&mut [Value]` there. An alias of `f64` stands \
                 for `f64` or another alias of `f64`, through references and parentheses, so \
                 `&'static mut f64` counts too. An alias of float storage is a slice or \
                 an array, nested, through references, parentheses and the file's other \
                 aliases, of `f64`, of an alias of `f64` or of one of its own type parameters, \
                 which may stand for `f64`. Aliases \
                 are read by the last segment of their path, so another alias of the same name \
                 in the file counts too. An alias is reported when it and every inline module \
                 around it have a visibility written out, `pub(self)` included, or when the \
                 file has an out-of-line `mod` (under `#[cfg(test)]` too, as its file is checked \
                 as code), whose file can name the alias through `super::`, or a `use` with a \
                 visibility written out, which can re-export it. Aliases inside blocks and in \
                 test modules, and files under `tests/`, are not read. Known limits: an alias \
                 that a macro declares, and an associated type, are not seen.",
        reference: "TIGER_STYLE.md, Numerical code",
    },
    Rule {
        identifier: "kernel-indirection",
        kind: RuleKind::Source,
        summary: "No `dyn` trait objects and no function pointers outside `xtask`.",
        detail: "Every Rust file that tidy walks is covered, except below `xtask/` (build \
                 tooling) and `lints/ui/` (the lints' test programs), and `#[cfg(test)]` \
                 modules. Macro tokens count too: a `dyn`, an `fn` followed by `(`, and an `fn` \
                 followed by a `$` metavariable that is neither a function item's name nor a \
                 matcher's fragment. A row of the exception table `INDIRECTION_EXCEPTIONS` \
                 excuses the top-level functions of one name in one file whose `#[cfg]` \
                 predicates it lists, and each listed variant must hold an indirection; any \
                 other count is reported (ADR-20261217-0625). The id still \
                 says `kernel`, because the required `ratchet` check names rules by id \
                 (ADR-0022).",
        reference: "ADR-20261204-1111",
    },
    Rule {
        identifier: "kernel-shape",
        kind: RuleKind::Source,
        summary: "In `crates/kernels` outside tests, functions follow the template of \
                  `crates/kernels/src/update.rs`: a public function with a loop takes no \
                  `self` and asserts on each argument before its first loop, and a function \
                  with a float output (`&mut [f64]`, `&mut [f64; N]` or such arrays nested) \
                  asserts `all_finite` on it after its last loop.",
        detail: "Public means any visibility written out, so a method of a trait or of an `impl \
                 Trait for` block, which has none, gets only the backstop check. A loop is a \
                 `for`, `while` or `loop`, a method or path call of `for_each` or `try_for_each`, \
                 or a method or path call of a slice's mutable iteration (`iter_mut`, \
                 `chunks_mut`, `chunks_exact_mut`, `rchunks_mut`, `rchunks_exact_mut`, and \
                 `into_iter`, which on `&mut [f64]` yields each item mutably), which writes every \
                 item whatever adaptor consumes it, anywhere in a top-level statement of the body, \
                 closures and other macros' tokens included; an iteration that only reads, such as \
                 `fold` or `sum` over `iter`, and a loop-free write such as `fill` or \
                 `copy_from_slice`, is not one, so a public function without a loop may take \
                 `self` and needs no argument assertions. An argument is asserted when an \
                 `assert!`, `assert_eq!` or `assert_ne!` in a statement before the first loop \
                 names it in its condition, the tokens before its first top-level comma (its \
                 second for the two-operand forms), and not after a single `.` or after `::`: a \
                 field, a method, a path's later segment such as `Self::dt` or a format argument \
                 of the same name does not count, a range's bound after `..` does, and a name that \
                 the condition binds itself, as a closure's parameter or in a `let`, `match` arm \
                 or `matches!` pattern, and every name in a `match` arm's guard or after a block \
                 in an arm's body up to the next `=>`, bound there or not, counts nowhere in it; \
                 the `debug_` forms are not credited. A float output is a mutable reference to a \
                 slice or an array of `f64`, nested, read through the type aliases that the file \
                 declares outside function bodies and test modules, eight slices, arrays and \
                 aliases deep at most. An alias is found by its path from the module that names \
                 it, as Rust does, through child modules, `self::`, `super::` and the file's own \
                 `use` items, named, renamed or glob, of the alias or of a module on its path, \
                 with `crate::` read as the file's root, and a generic alias's type parameters \
                 stand for the types that the path gives; a path declared twice, as under two \
                 `cfg`s, is reported, so that no output depends on the order of the declarations. \
                 Its backstop is one of those assertions that calls `all_finite` with the output's \
                 name in its arguments, in a statement after the last loop, or anywhere in a body \
                 without a loop. Known limits: a helper that asserts on the caller's behalf is not \
                 credited; an assertion inside another macro's arguments, and a function that a \
                 `macro_rules!` body defines, are not seen; an iteration that writes the output \
                 another way, such as a closure that writes `field[CellIndex]` over a range of \
                 indices, is no loop; a type alias declared in another file is not resolved, \
                 because the rule reads one file, and it does not know the file's place in the \
                 crate, so outside a crate's root file a `crate::` path is read from the file's \
                 root, which can name another alias of the same name; a type parameter's default \
                 is not read; a parameter bound by a pattern other than a plain name, such as \
                 `(dt, dx): (f64, f64)`, is not checked; a path that `use` items lead to is \
                 followed only while it is no longer than the path written or than a name in the \
                 file's deepest module, so a path through a re-export that comes back to an alias \
                 that way is not resolved. The search expands at most 256 paths, each once, the \
                 path written included; a search that needs more fails tidy with a panic. Only \
                 `crates/kernels` is read, because the template is that of its kernels (ADR-0033 \
                 names `crates/kernels/src/update.rs`).",
        reference: "TIGER_STYLE.md, Numerical code",
    },
    Rule {
        identifier: "kill-program",
        kind: RuleKind::Source,
        summary: "No Rust source names the `kill` program in a string, so none runs it: a \
                  process group is killed with `rustix::process::kill_process_group`, which \
                  the hermetic Bazel build need not pin.",
        detail: "Reads every string and byte string literal of every Rust file that tidy walks, \
                 test code and macro bodies included. Reported: a literal, plain or raw, whose \
                 value is exactly `kill`, wherever it stands, since a literal that names the \
                 program reaches `Command` however it is passed: directly \
                 (`Command::new(\"kill\")`), wrapped (`OsStr::new(\"kill\")`, \
                 `format!(\"kill\")`), through a helper that runs the program it is given, in \
                 this file or another (`run(\"kill\", ..)`), through a constant \
                 (`const KILL: &str = \"kill\";`), under an alias of `Command` \
                 (`Cmd::new(\"kill\")`), or as an argument of another program \
                 (`Command::new(\"env\").arg(\"kill\")`). A path to `kill` \
                 (`Command::new(\"/bin/kill\")`) is not read here: `host-program` reports one \
                 into a `bin` or `sbin` directory. Doc attributes are read too, so a doc \
                 comment whose whole text is `kill`, which the lexer writes as \
                 `#[doc = \"kill\"]` (`///kill`), is reported; `/// kill` is not. Not read: a \
                 literal that holds `kill` among other text. So the shell's built-in \
                 `kill` in a script, which runs no program and is how a test stops a stand-in \
                 for a hung tool (`sh -c \"kill -STOP $$\"`), passes. That does not make the \
                 built-in fine for a process group: ADR-20261206-1448 rejects \
                 `sh -c 'kill -KILL -<pgid>'` too, and that form, like a script that runs the \
                 program (`sh -c \"exec kill 1\"`), is left to review. Known limits, each a \
                 deliberate act: a name built from parts, as the code compiles or as it runs \
                 (`concat!(\"ki\", \"ll\")`, `[\"ki\", \"ll\"].concat()`), which is also how \
                 this rule's own source spells it.",
        reference: "ADR-20261206-1448",
    },
    Rule {
        identifier: "line-length",
        kind: RuleKind::Source,
        summary: "Lines in Rust sources are at most 100 columns.",
        detail: "rustfmt cannot wrap long string literals or comments, so tidy checks the limit.",
        reference: "TIGER_STYLE.md, Style by the numbers",
    },
    Rule {
        identifier: "lint-library-order",
        kind: RuleKind::Source,
        summary: "In the lint library, each list that a new lint adds to is sorted by name, so \
                  that two pull requests that add lints whose names sort into different places \
                  edit different lines.",
        detail: "Applies to the Rust files below `lints/src/`. The lists are the lints that \
                 `lib.rs`'s inner doc comment lists, as items that start with `- ` and the \
                 lint's name in backticks, the lint declarations \
                 (`declare_lint!`, `declare_tool_lint!`, by the name after `pub`), the \
                 `declare_lint_pass!` items, the `impl`s of `LateLintPass` and `EarlyLintPass` \
                 (by type), and, in a top-level function `register_lints`, the lints that its \
                 `register_lints(&[..])` statements name, in order across statements, and the \
                 passes that its `register_late_lint_pass` and `register_early_lint_pass` \
                 statements register (the last path of one segment in the argument). Names \
                 compare in lower case without underscores, so `NAMI_FLOAT_REDUCTION`, \
                 `NamiFloatReduction` and `nami_float_reduction` sort alike; two names equal \
                 that way are reported as a repeat. A `register_lints` call that names more than \
                 one lint is reported too. The `mod` lines are left to rustfmt, which sorts \
                 them. Not seen: items inside a module or behind a macro, registrations \
                 nested in a block or a condition, and a pass registered through a path of \
                 more than one segment, such as `Box::new(Pass::default())`.",
        reference: "ADR-0022",
    },
    Rule {
        identifier: "magic-tolerance",
        kind: RuleKind::Source,
        summary: "In nami crates outside tests, a float literal in (0, 1e-6] appears only in the \
                  initialiser of a `const` item that has a doc comment.",
        detail: "",
        reference: "TIGER_STYLE.md, Floating point",
    },
    Rule {
        identifier: "orphan-module",
        kind: RuleKind::Workspace,
        summary: "Every `.rs` file lies in a Cargo package and is a crate root that Cargo \
                  finds, or is reached from one through `mod` items, or is a compiled case or \
                  one of Bazel's two sources.",
        detail: "A package is a directory of the tree walk whose `Cargo.toml` has a `[package]` \
                 table, read as the manifest rules read a header (spaces, quotes, a trailing \
                 comment); the walk is `executable`'s. The roots are `build.rs`, `src/lib.rs`, \
                 `src/main.rs`, and the `.rs` files and `*/main.rs` of `src/bin/`, `tests/`, \
                 `benches/` and `examples/`. Every `mod name;` is followed, gated by `cfg` or \
                 not, to `name.rs` or `name/mod.rs` in the directory its file owns, through \
                 inline modules too. A crate root and a `mod.rs` own their directory, any other \
                 `a.rs` owns `a/`. Not followed: `#[path]`, which ADR-20261202-1021 forbids, so \
                 the file it names is reported; a `mod` inside a function or written by a \
                 macro; a root that a manifest names with `path`. Spared: the UI cases in \
                 `lints/ui/`, which their test compiles one by one; the clippy fixtures in \
                 `xtask/fixtures/clippy/`, which their test compiles as the modules of a crate \
                 of its own; and Bazel's two sources in `bazel/dylint/`. Any other `.rs` file \
                 outside a package is reported.",
        reference: "ADR-20261202-1021",
    },
    Rule {
        identifier: "parse",
        kind: RuleKind::Source,
        summary: "Every Rust source file parses.",
        detail: "",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "plan-files",
        kind: RuleKind::Workspace,
        summary: "Every plan directory under `docs/exec-plans/` holds both `plan.md` and \
                  `tasks.json`.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "plan-section",
        kind: RuleKind::Workspace,
        summary: "Every task has a `### <id>` section in its plan's `plan.md`.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "plan-stage",
        kind: RuleKind::Workspace,
        summary: "A plan under `completed/` has no unfinished task.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "planned-task",
        kind: RuleKind::Workspace,
        summary: "Every planned mechanism has a task with the same id in a `tasks.json` under \
                  `docs/exec-plans/active/`.",
        detail: "",
        reference: "ADR-0018",
    },
    Rule {
        identifier: "qualifier-last",
        kind: RuleKind::Source,
        summary: "In nami crates, no binding, parameter, field, function or constant name starts \
                  with a qualifier: `max_`, `min_`, `num_`, `n_`, `total_`, `count_`, \
                  `first_`, `last_`, or the full spellings `maximum_`, `minimum_`, \
                  `number_of_`.",
        detail: "Compares in lower case and after leading underscores, so `MAX_STEPS` and \
                 `_max_dt` are reported too. The message gives the \
                 name with the qualifier last (`wave_speed_max`; `num_`, `n_` and \
                 `number_of_` become `_count`, and `maximum_` and `minimum_` become `_max` \
                 and `_min`). Exempt: a `#[test]` function's own name, which is a sentence. A \
                 trait's names are not exempt: ADR-20261202-2241 lets only its short and \
                 abbreviated names win. Does not read types, which a qualifier does not start, \
                 nor `apps/`, which is outside the nami crates. Reads the names declared in a \
                 macro call as `abbreviation` does, a name that a call passes to a \
                 `macro_rules!` macro defined before it in the file for its body to declare \
                 included.",
        reference: "TIGER_STYLE.md, Naming",
    },
    Rule {
        identifier: "rules-doc",
        kind: RuleKind::Workspace,
        summary: "Nothing is committed at `docs/RULES.md`: `cargo xtask rules` prints the rules \
                  document.",
        detail: "Sees a file, a directory or a link at that path. A copy committed under \
                 another name is not seen.",
        reference: "ADR-20261201-1517",
    },
    Rule {
        identifier: "runtime-dependency",
        kind: RuleKind::Source,
        summary: "Runtime and build dependencies of nami crates are `libm` and workspace crates \
                  only, and none is renamed with `package = \"...\"`; no dev-dependency is a \
                  tooling crate or an app.",
        detail: "A tooling crate is one of cargo-deny's allow-list other than `libm`, or one of \
                 xtask's own packages; a test keeps the table in step with `deny.toml`. An app \
                 is the package of a directory under `apps/` that holds a `Cargo.toml`, which \
                 no nami crate depends on (ADR-20261201-2115, point 1): `deny.toml`'s check \
                 excludes the apps, so an app's own dependencies would reach a nami crate under \
                 only `apps/deny.toml`. Other dev-dependencies are left to `deny.toml`'s \
                 allow-list. A dependency table written as a \
                 dotted key, `dependencies.serde = \"1\"`, is read like one under its own \
                 header. A whole dependency table written as an inline table, \
                 `dependencies = { .. }`, alone or inside a larger inline table at any depth, \
                 is reported: tidy does not read it. Known limits: an escaped quote in a basic \
                 string key, `\"a\\\"b\"`, ends the string early, so the line is misread or not \
                 read at all, and a multi-line string written on \
                 one line inside an inline table, `\"\"\"..\"\"\"`, that holds a lone quote is \
                 misread, with the keys after it.",
        reference: "ADR-0001",
    },
    Rule {
        identifier: "shell-host-program",
        kind: RuleKind::Source,
        summary: "No checked-in shell file names a program by its path, outside the base of \
                  `bazel/hermetic.sh`: a crate test that runs it under Bazel has an empty \
                  `PATH`, which does not stop `/usr/bin/git`.",
        detail: "Reads every file that tidy walks, other than a Rust file, that is named `*.sh` \
                 or `*.bash`, or whose text starts with `#!`, those below `bazel/` included, \
                 since xtask's tests run its wrappers (`xtask/tests/bazel_hermetic.rs`). A link \
                 that points nowhere, a FIFO or a socket is not read. Reported: the command \
                 words of each line given by an absolute path, as `host-program` reads a script \
                 literal: the `#!` line's interpreter (`#!/usr/bin/python3`), and each line's \
                 command after any `NAME=value` words and an `exec`, without quotes around it \
                 (`GIT_TRACE=1 /usr/bin/git`, `exec \"/usr/bin/git\"`), with the command that \
                 an `env` runs (`/usr/bin/env /usr/bin/git`), if its segments are not empty \
                 and hold only letters, digits and `._+-@`. Allowed: the base programs that \
                 `HERMETIC_BASE` lists for both systems, in `/bin`, `/usr/bin` or their `sbin` \
                 (`/bin/sh`, `/usr/bin/env`). A comment line names none, since its command word \
                 is `#`. Known limits, the same as `host-program`'s in a script: a command \
                 after another on its line (`cd a && /usr/bin/git`, `$(/usr/bin/git)`), a \
                 command word joined to other characters (`/usr/bin/git;`), a command after an \
                 `env` option with an argument (`env -u HOME /usr/bin/git`), and a path built \
                 at run time (`\"$prefix/git\"`) are not seen. Nor is a shell file in a \
                 directory that the walk skips, such as `xtask/fixtures/`, where a test's own \
                 checked-in script would go unread.",
        reference: "ADR-20261207-0215",
    },
    Rule {
        identifier: "snapshot-draft",
        kind: RuleKind::Source,
        summary: "No unreviewed insta snapshots (`*.snap.new`).",
        detail: "",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "target-cfg",
        kind: RuleKind::Source,
        summary: "Under `crates/`, no platform condition (`target_*`, `unix`, `windows`) in a \
                  `cfg` attribute, a `cfg_attr`, `cfg!` or `cfg_select!`, outside \
                  `crates/kernels/src/math.rs`; `crates/solver/src/build_fields.rs` may write \
                  `target_feature` in a `cfg!` entry of its `FEATURES` table.",
        detail: "Results must not depend on the platform (ADR-0005), so \
                 `crates/kernels/src/math.rs` is the one place where platform differences may be \
                 handled. It covers `crates/` and leaves `apps/`, `xtask/` and `lints/` alone, \
                 since a tool's output is not a nami result. `crates/solver/src/build_fields.rs` \
                 may write `target_feature` in a `cfg!(..)` that is an entry of its `FEATURES` \
                 table, a `(\"name\", cfg!(..))` element of the array `[..]` that initialises the \
                 `const FEATURES` at the top level of the file, because that table records the \
                 build's target features: the only use of the recorded values selects the names \
                 that `cpu_flags` in a checkpoint's index lists, which writes metadata and changes \
                 no result. \
                 Any other platform name there is reported, and so is a `cfg!` anywhere else, such \
                 as in another array or a `vec!`, in `if cfg!(target_feature = \"fma\")` or in a \
                 call's argument. A const generic parameter named `FEATURES`, with attributes or \
                 without, is not the table. Not seen there: a branch on a value that the table \
                 recorded. The rule matches tokens, so a construct built to imitate the `FEATURES` \
                 table may pass; such a construct is evasion, which review covers \
                 (ADR-20261202-1638), not this rule. The `crates/` scope and this exemption depart \
                 from ADR-0033, point 10, which names `kernels::math` alone; ADR-20261206-0045 \
                 amends it. A name that starts with `target_`, or is `unix` or `windows`, is \
                 reported anywhere inside the parentheses of a `cfg(..)` or `cfg_attr(..)` that \
                 starts a token sequence or follows a comma, as in an attribute, of a `cfg!(..)`, \
                 and in the condition of each arm of a `cfg_select!`, macro bodies and the code \
                 of doctests included, as `float-literal-form` reads them. A function named \
                 `cfg` called with an argument named so is a false positive. Not seen: a \
                 manifest's `[target.'cfg(..)']` tables, a build script's `CARGO_CFG_TARGET_*` \
                 variables, branches at run time on `std::env::consts` or \
                 `is_*_feature_detected!`, a function compiled with `#[target_feature(enable = \
                 ..)]`, calls into `core::arch` or `std::arch`, and the code in doc comments \
                 that `float-literal-form` does not see either, which `doc-attribute-value` \
                 reports instead, but for the cases its detail lists as not seen.",
        reference: "ADR-20261206-0045",
    },
    Rule {
        identifier: "task-graph",
        kind: RuleKind::Workspace,
        summary: "Task ids are unique, every dependency exists, no task passes before its \
                  dependencies, and the dependencies form no cycle.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "task-owner-paths",
        kind: RuleKind::Workspace,
        summary: "Two unfinished tasks that can run at the same time own no common path.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "tasks-json",
        kind: RuleKind::Workspace,
        summary: "Every `tasks.json` is valid JSON with one `tasks` array, and every task has \
                  exactly the six fields of the schema.",
        detail: "",
        reference: "ADR-0011",
    },
    Rule {
        identifier: "taskui-doc-example",
        kind: RuleKind::Source,
        summary: "No doc comment below `apps/taskui/src` holds a code block, whatever its \
                  tags, and taskui writes its docs as `///` and `//!` lines: an example is a \
                  unit test.",
        detail: "Under Bazel, taskui's unit tests get `TASKUI_TEST_ENV` \
                 (`bazel/cargo_package.bzl`): the pinned lavapipe driver and fonts. rules_rust's \
                 doc-test runner starts rustdoc with `env -`, which clears the environment: it \
                 passes on only `TEST_*` and `RUNFILES_*` of the caller's, and adds fixed values \
                 of its own and, when `TEST_TMPDIR` is set, `TMPDIR`, `TMP` and `TEMP` set to \
                 it. So a taskui doc example that renders would load the host's Vulkan driver \
                 and fonts, and pass where the host has them. The rule reports each line, in a \
                 file below `apps/taskui/src`, that starts a block doc comment (`/**` or \
                 `/*!`, also the plain comments `/***` and \
                 `/**/`) or a doc attribute (`#[doc` or `#![doc`), whose text it does not read, \
                 and each `///` or `//!` line that holds a code fence (```` ``` ```` or `~~~`, \
                 anywhere in the line, whatever the tags, so `text` and `ignore` too) or is \
                 indented by four spaces or a tab past the one space after its marker, which \
                 Markdown reads as code. It reads lines, not tokens, so a line inside a string \
                 that looks like one is reported too. The test `taskui_has_no_doc_example` \
                 (`xtask/tests/bazel_hermetic.rs`) refuses the same lines, and also any code \
                 line with the word `doc` before `=`, `(` or the line's end, as in a \
                 `cfg_attr`, which this rule leaves to it; the rule reports in the edit hook, \
                 on the edited file, before the test runs.",
        reference: "ADR-20261207-0215",
    },
    Rule {
        identifier: "test-goal",
        kind: RuleKind::Source,
        summary: "Every test starts with a comment that states its goal.",
        detail: "",
        reference: "TIGER_STYLE.md, Comments, docs and commits",
    },
    Rule {
        identifier: "text-bytes",
        kind: RuleKind::Workspace,
        summary: "No text file holds a tab, a carriage return or trailing whitespace, and each \
                  one that is not empty ends in a newline.",
        detail: "Reads the bytes of every file of the tree walk (`executable` says which), \
                 so that a byte that is not UTF-8 hides nothing, but the binary files that \
                 `file-kind` allows (PNGs in `docs/branding/` and the apps' `tests/golden/`, \
                 `blocks` and `data-NNN` files in `crates/ndf/tests/fixtures/`; `file-kind` says \
                 under which conditions) and the two planted cases in \
                 `xtask/fixtures/workspace/text-bytes/`. Each line that holds a tab, a carriage \
                 return or trailing whitespace (an ASCII whitespace byte, or Unicode whitespace) \
                 is reported on its own line, and a missing final newline at line 0.",
        reference: "TIGER_STYLE.md, Tooling",
    },
    Rule {
        identifier: "unasserted-function",
        kind: RuleKind::Source,
        summary: "A function in a nami crate longer than 10 lines contains an assertion.",
        detail: "",
        reference: "ADR-0004",
    },
    Rule {
        identifier: "unbounded-loop",
        kind: RuleKind::Source,
        summary: "No `loop`, no `while`, and no `for` over a range without an end or an endless \
                  `core::iter` source: every loop has a fixed upper bound.",
        detail: "Every `loop` and `while` is reported. A `for` is reported when its iterable, \
                 under parentheses, references and any adaptor, starts from a range without an \
                 end (`start..`), from `cycle()` (also as `Iterator::cycle`), or from `repeat`, \
                 `repeat_with`, `from_fn` or `successors` called by a bare name or through a path \
                 that ends in `iter::`, and no `take` follows that source. A `zip` is endless only \
                 if both sides are, a `chain` if either side is. A bare `from_fn` imported from \
                 elsewhere, such as `core::array::from_fn`, is reported too: call it by a \
                 qualified path. An iterable that takes 256 steps or more to walk, counting each \
                 expression and each combine, is reported. Not \
                 seen, and for review: any other iterator that never ends, such as a custom one, \
                 one held in a variable, or one returned by a function.",
        reference: "TIGER_STYLE.md, Put a limit on everything",
    },
    Rule {
        identifier: "unbounded-parse",
        kind: RuleKind::Source,
        summary: "`xtask` parses a whole file only through the functions of \
                  `tidy::nesting`, which bound how deep the file nests before `syn` reads it \
                  by recursion.",
        detail: "Reports, in files under `xtask/` outside test code, the paths `syn::parse_file`, \
                 and `syn::parse_str`, `syn::parse2` or `syn::parse` unless their first generic \
                 argument names a type other than `File`: with `::<syn::File>`, or with the type \
                 left to inference, without a generic argument, with `::<_>` or with a \
                 `macro_rules!` fragment such as `::<$t>`, each may parse a whole file. Also \
                 reports a path that ends in `File::parse`, as in \
                 `Parser::parse_str(syn::File::parse, text)`, a qualified path \
                 `<syn::File>::parse` or `<syn::File as Parse>::parse`, and a method \
                 `parse::<syn::File>()`, the type ending in `File` or a fragment. Also reports an \
                 untyped parse, a method `parse` without a turbofish or with `::<_>`, or \
                 `Parse::parse` or `<_ as Parse>::parse`, where `File` may be its type: in the \
                 value of a `let` whose type mentions `File`, as in `let file: syn::File = \
                 input.parse()?;`, or in the body of a function or closure whose return type \
                 mentions `File`, outside the closures, items and `let`s annotated with a whole \
                 type, no `_` in it, inside, and in a macro's arguments there, where every untyped \
                 `.parse` is read, closures and `let`s included. Reads a macro's arguments too: \
                 the paths that start at `syn`, or at a `File` that no `::` precedes, and its \
                 methods, qualified paths, `let`s and functions. Also reports a `use` of \
                 `syn::parse_file`, `syn::parse_str` or `syn::parse2`, alone, in a group or \
                 renamed, and of `syn::*`, and a rename of `syn::File`, by `use syn::File as ..` \
                 or by a `type` alias of a type that mentions `File`, as `syn::Result<syn::File>` \
                 does. In a type that mentions `File`, of a `let`, a return type or an alias, a \
                 `File` that `std` qualifies, as in `std::fs::File`, is not `syn`'s. Only \
                 `tidy/nesting.rs`, the bound itself, may: the ratchet's spanned parse and tidy's \
                 reading of a macro's tokens go through its functions. Not seen, and for review: a \
                 parse through `syn` under another name, an untyped parse whose type comes from \
                 elsewhere, such as a struct's field, a function's argument or a later assignment, \
                 `let file: syn::File; file = input.parse()?;`, a closure with a return type in a \
                 macro's arguments, a `type` alias or a `use … as` rename in a macro's arguments, \
                 the method written as a path, as in `ParseBuffer::parse(input)`, a renamed \
                 `Parse`, `syn::parse::Parser` with a parser other than `File::parse` that reads a \
                 file, such as a closure, or an import from a group inside a group, as in `use \
                 syn::{{parse_file}};`.",
        reference: "ADR-0006",
    },
    Rule {
        identifier: "unsafe",
        kind: RuleKind::Source,
        summary: "`unsafe` appears only in `crates/alloc-guard`.",
        detail: "",
        reference: "ADR-0014",
    },
    Rule {
        identifier: "usize",
        kind: RuleKind::Source,
        summary: "In nami crates, `usize` appears in function signatures, fields, public constants \
                  and statics, and type aliases only in `base::index`.",
        detail: "Trait impls and const generics are exempt.",
        reference: "ADR-0002",
    },
    Rule {
        identifier: "vec-field",
        kind: RuleKind::Source,
        summary: "No `Vec` anywhere inside a field type in nami crates: fixed-size storage is \
                  `Box<[T]>`.",
        detail: "",
        reference: "ADR-0003",
    },
    Rule {
        identifier: "workflow-event",
        kind: RuleKind::Source,
        summary: "Every event under the top-level `on:` of a workflow in `.github/workflows/` is \
                  one that can trigger a GitHub Actions workflow. GitHub rejects a file that \
                  names any other, and the workflow never runs.",
        detail: "Reads `.yml` and `.yaml` files directly in `.github/workflows/`, without a YAML \
                 parser: `on: <event>`, a one-line `[a, b]` list, or a block of `event:` keys or \
                 `- event` items at the indentation of the first, which may be column 0 for \
                 items. Any other shape, such as one event on the line below `on:` or an \
                 indented line below a one-line `on:`, a missing or empty `on:` and a second \
                 `on:` are reported. The events are those of GitHub's \"Events that trigger \
                 workflows\", read on 2026-11-29. Activity types (`types:`) and filters are not \
                 checked.",
        reference: "ADR-0020",
    },
    Rule {
        identifier: "workflow-key-job",
        kind: RuleKind::Source,
        summary: "A job in `.github/workflows/` that names a secret other than `GITHUB_TOKEN` \
                  holds an app's key, and keeps it from a PR's code: it names an \
                  `environment:`, runs only on `workflow_run`, `schedule` or a `push` to \
                  `main`, reads no PR head, names its one secret in one step's `env:`, sets \
                  `NAMI_AGENT_PERMISSIONS` unless that secret is the review model's \
                  `CLAUDE_CODE_OAUTH_TOKEN`, and restores no cache. With the CI app's key, the \
                  step that mints the token runs one allowed `cargo xtask` command, and \
                  besides it only the mint, `rm`, `echo`, `export` of the token and a `trap` \
                  that deletes the key's file.",
        detail: "Reads `.yml` and `.yaml` files directly in `.github/workflows/` by \
                 indentation, without a YAML parser: the top-level keys, the jobs under \
                 `jobs:`, each job's keys, the `- ` items of its `steps:` and each step's keys. \
                 Blank lines and comments are skipped: a comment starts at a `#` after white \
                 space outside a quoted scalar (where a backslash or a doubled `'` escapes a \
                 quote), and a literal or folded block scalar (as under `run:` or `if: >-`) is \
                 read whole, `#` lines included. One pair of quotes comes off a key or value. \
                 A secret is `secrets.<NAME>`, in any case; `secrets` as an operand in an \
                 expression, such as `toJSON(secrets)` or `secrets[..]`, or the key \
                 `secrets:` at the start of a line, such as `secrets: inherit`, is reported as \
                 unreadable, and a secret outside every job and outside `on:` (where \
                 `workflow_call` declares its secrets) is reported. A job that names a secret \
                 is reported when: it has no `environment:` key; the workflow has a trigger \
                 other than `workflow_run`, `schedule` and a `push:` whose `branches:` is only \
                 `main` (with `paths:` or `paths-ignore:` at most; so `workflow_dispatch` and \
                 `workflow_call` are such triggers), and the job's `if:` lacks a top-level \
                 `&&` term `github.event_name == 'workflow_run'` or `.. == 'schedule'`, or \
                 has a top-level or-operator; no line of the job sets \
                 `NAMI_AGENT_PERMISSIONS:`, `\"NAMI_AGENT_PERMISSIONS\":` or \
                 `NAMI_AGENT_PERMISSIONS=`, unless every secret it names is \
                 `CLAUDE_CODE_OAUTH_TOKEN`, in any case (ADR-20261205-0519); a line reads, in \
                 any case and with an index read as a field (white space inside a `[` that a \
                 `]` closes on the line dropped, `['name']`, `[''name'']` and `[\"name\"]` \
                 read as `.name`) and white space around a `.` in a `${{ }}` expression \
                 dropped (so `github .event` is `github.event`), \
                 `github.event.pull_request.head`, `github.head_ref`, \
                 `$GITHUB_HEAD_REF`, the whole `github` context in a `${{ }}` expression \
                 outside a quoted literal, where each `'` opens or closes one (so `''` is an \
                 empty literal or a quote inside one), as in `toJSON(github)` or a computed \
                 index, the \
                 whole `github.event` or \
                 `$GITHUB_EVENT_PATH`, the whole `github.event.workflow_run` or any of its \
                 fields but `conclusion`, `event`, `id`, `name`, `path`, `run_attempt`, \
                 `run_number`, `status` and `workflow_id`, a `pull/<number>` ref, or \
                 `gh pr checkout`; a secret is named other than in a step's `env:`, in a second \
                 step, or beside a second secret, or is the agents' key (`NAMI_AGENT*`); \
                 `steps:` or a step is a flow collection; a step `uses:` \
                 `./.github/actions/setup` or an action whose name contains `cache`, in any \
                 case, or has a `cache:` key other than `cache: false`; an `actions/checkout` \
                 step has a `ref:` or `repository:` key, in any case. A job that names \
                 `NAMI_CI_PRIVATE_KEY` must have a step whose `run:` names `agent-token`, in \
                 any spelling (`target/debug/agent-token`, `cargo run -p agent-token`), other \
                 than a lone `cargo build`, and each such step sets `NAMI_AGENT_APP: ci` and \
                 `NAMI_AGENT_PERMISSIONS` in \
                 its block `env:`; runs exactly one cargo command, a `cargo xtask` command that \
                 with those permissions is on the allow-list (`queue failed` with issues write, \
                 ADR-20261205-1116), named once among the step's words, and with `xtask` as \
                 the second word of every `cargo` program, also inside `$(..)` and \
                 backticks, whose `cargo xtask` commands are the allowed one alone, so that a \
                 `cargo xtask` in an `echo`'s words or in another cargo program's arguments \
                 does not make that program allowed; runs no program \
                 but the mint (`target/debug/agent-token`, \
                 or `xtask/agent-token.sh`, a path that no file has, ADR-20261206-1451 point 5), \
                 `rm`, `export`, `trap` and `echo`, and no word `gh`, \
                 `curl` or `wget` after a separator or `/`; has no redirect; has no backtick, \
                 not even in a quote or a comment (write `$(..)`); has a `trap` only \
                 as `trap 'rm -f <file>' <SIGNALS>`, with no `$(`, backtick or separator in \
                 the action; exports only the variable that the mint is assigned to; and \
                 leaves no quote or `${..}` open at its end; and has no `'` inside a `${..}` \
                 within double quotes, also where those open inside another `${..}` (a `$(..)` \
                 starts unquoted). A \
                 `trap` or `export` is checked at every command start, with its first word \
                 read without quotes and backslashes (so `\"trap\"` is a `trap`): the whole \
                 script is cut at a line break, `;`, a pipe, `&`, `(`, `)`, `$(` and backticks \
                 outside quotes, and at `$(` inside double quotes; \
                 the `${` and `}` of an expansion cut nothing, and a `(` inside one opens \
                 nothing; a backslash \
                 outside single quotes escapes the next character (inside an ANSI-C `$'..'` \
                 too), and with a line break after it both are dropped; a `#` starts a \
                 comment up to the line break only at the start of a line or after white \
                 space, `;`, a pipe, `&`, `(` or a subshell's `)` that is neither quoted nor \
                 escaped, or after a \
                 line continuation where it could at the backslash (as in bash, `$(a)#`, \
                 `\\ #` and `${x:-a #}` are words), and leading assignments are \
                 skipped. A \
                 program is the first word of a shell command: at the start of a line that \
                 no `\\` joins to the one above, \
                 after a separator (glued to a word or not) or after assignments, and inside \
                 `$(..)` and backticks; \
                 separators inside quotes count too. Not seen: whether the environment is \
                 named after the app (rule 1); whether the job's `if:` also checks the \
                 triggering workflow's path (rule 4); whether the key's step does nothing else \
                 and a last step deletes the key's file (rule 3); a setup action that caches \
                 by default without a `cache:` input; a local action or script that restores \
                 a cache or checks out a PR; and the reviewer app's commands, which no \
                 allow-list narrows; and a whole-`github` read in an `if:` written without \
                 `${{ }}`, which yields only a boolean. Known limits: a word after a leading \
                 `$( )`, as in `$(echo) cargo run`, is read as an argument, not a program. A \
                 first word built from an expansion, as in `$a trap ..` or `${x:- export X}`, \
                 is not read as a `trap` or `export`, though as no allowed program it is \
                 still reported. A contrived nesting of quotes and expansions that hides a \
                 `trap` or `export` from the token step's reader is an accepted limit; a miss \
                 in a form that a workflow author would plausibly write is not \
                 (ADR-20261217-0752, point 3). A \
                 `''` \
                 inside a single-quoted YAML scalar is read as two quotes, so \
                 `'${{ x == ''github'' }}'` is reported, though `github` there is text.",
        reference: "ADR-0023",
    },
];

/// Which files a ban applies to, before its `allowed` list is consulted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanScope {
    /// Every Rust source file that tidy walks, tooling included.
    Everywhere,
    /// Only nami's own crates under `crates/`.
    NamiCrates,
}

impl BanScope {
    /// True if a ban with this scope applies to a file in `scope`.
    #[must_use]
    pub fn includes(self, scope: Scope) -> bool {
        self == Self::Everywhere || scope.is_nami()
    }
}

/// A ban on every path that starts with one segment: `libm::sqrt(x)`, `use libm::sqrt;`, a type
/// `libm::Foo`. It also applies inside macro invocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned leading path segment.
    pub segment: &'static str,
    /// Files or directories, relative to the root, where the path is allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// A ban on invoking macros by name. It also applies inside other macro invocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacroBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned macro names, without the `!`.
    pub names: &'static [&'static str],
    /// Files or directories, relative to the root, where the macros are allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// Banned leading path segments. Keep the rows sorted by id.
pub const PATH_BANS: &[PathBan] = &[
    // Known limits of `alloc-free-crate`, which checks only the leading segment of a path:
    // - it misses `extern crate alloc;` written out by a macro, whose tokens hold `alloc` with no
    //   `::` after it, and the raw identifier `r#alloc`; both need a deliberate act;
    // - it flags `alloc::Layout` after `use core::alloc;`, though that path is into `core`:
    //   stricter than the rule, so write `core::alloc::Layout` in full instead.
    PathBan {
        identifier: "alloc-free-crate",
        segment: "alloc",
        allowed: &["crates/alloc-guard", "crates/mesh", "crates/reference", "crates/solver"],
        scope: BanScope::NamiCrates,
        message: "`alloc` in a crate under `crates/` that is not in this ban's `allowed`. In \
                  `kernels` or `base`, which are `no_std` without `alloc` so that the kernels \
                  never allocate, take a slice or a fixed-size array from the caller, and \
                  allocate in `Solver::init`. In a `std` crate that may allocate, such as `ndf`, \
                  write the `std::` path instead: such a crate, a new one too, may stay out of \
                  `allowed` (ADR-0003, point 1; the crate doc of `base`)",
    },
    PathBan {
        identifier: "direct-libm",
        segment: "libm",
        allowed: &["crates/kernels/src/math.rs"],
        scope: BanScope::Everywhere,
        message: "direct use of `libm`; call a wrapper in `kernels::math`, or add one there: the \
                  wrapper asserts the domain, so an invalid argument fails loudly (ADR-0005)",
    },
];

/// Banned macros. Keep the rows sorted by id.
pub const MACRO_BANS: &[MacroBan] = &[
    MacroBan {
        identifier: "debug-assert-placement",
        names: &["debug_assert", "debug_assert_eq", "debug_assert_ne"],
        allowed: &["crates/kernels"],
        scope: BanScope::Everywhere,
        message: "`debug_assert!` outside `kernels`; use `assert!`. `debug_assert!` is only for \
                  per-cell checks inside hot loops in `kernels` (ADR-0004)",
    },
    MacroBan {
        identifier: "declarative-macro",
        names: &["macro_rules"],
        allowed: &[],
        scope: BanScope::NamiCrates,
        message: "`macro_rules!` in a nami crate; write a function, a generic or a trait \
                  instead: a declarative macro hides control flow and data flow from the reader \
                  and from tidy (ADR-0033)",
    },
];

/// A ban on an identifier anywhere in a path or a type: `Rc` in `Rc::new`, `std::rc::Rc<T>`
/// and `use std::rc::Rc;`. It also applies inside macro invocations, to every identifier there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameBan {
    /// Rule identifier, as for [`Rule::identifier`].
    pub identifier: &'static str,
    /// The banned identifiers.
    pub names: &'static [&'static str],
    /// Files or directories, relative to the root, where the identifiers are allowed.
    pub allowed: &'static [&'static str],
    /// Which files the ban applies to.
    pub scope: BanScope,
    /// The violation message: what is wrong, how to fix it, and where the reason is.
    pub message: &'static str,
}

/// Banned identifiers. Keep the rows sorted by id.
pub const NAME_BANS: &[NameBan] = &[
    NameBan {
        identifier: "shared-state-cell",
        names: &["Cell"],
        allowed: &["crates/alloc-guard"],
        scope: BanScope::NamiCrates,
        message: "`Cell` in a nami crate; give the value one owner and pass `&mut` to the code \
                  that changes it: shared mutable state hides data flow from the reader \
                  (ADR-0033)",
    },
    NameBan {
        identifier: "shared-state-type",
        names: &["Arc", "LazyLock", "Mutex", "OnceLock", "Rc", "RefCell", "RwLock"],
        allowed: &[],
        scope: BanScope::NamiCrates,
        message: "`Rc`, `Arc`, `RefCell`, `Mutex`, `RwLock`, `OnceLock` or `LazyLock` in a nami \
                  crate; give the value one owner and pass `&` or `&mut`: shared ownership and \
                  shared mutable state hide data flow from the reader (ADR-0033)",
    },
];

/// A mechanism that the documents promise and nobody has built yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planned {
    /// Identifier used in `[planned:<id>]` tags and as the id of the task that will build it.
    pub identifier: &'static str,
    /// The intended mechanism: `tidy`, `dylint`, `test`, `ci`, `codeowners` or `docs`.
    pub mechanism: &'static str,
    /// One line that says what the mechanism will check.
    pub description: &'static str,
    /// Where the promise is written down: an ADR or a `TIGER_STYLE.md` section.
    pub reference: &'static str,
}

/// One row of [`PLANNED`], with its fields in order, so that the table reads as rows.
const fn planned(
    identifier: &'static str,
    mechanism: &'static str,
    description: &'static str,
    reference: &'static str,
) -> Planned {
    Planned { identifier, mechanism, description, reference }
}

/// Mechanisms that are promised but not built. Keep the rows sorted by id. When one is built,
/// delete its row, retag the style guide and move its task to `docs/exec-plans/completed/`.
///
/// A built test or CI job also gets a row in [`BUILT`], which says what it sees and misses.
pub const PLANNED: &[Planned] = &[
    planned(
        "floor-activation-count",
        "test",
        "A floor or limiter that is part of a scheme counts its activations, and a reference \
         test fails on an unexpected count.",
        "TIGER_STYLE.md, Physical admissibility",
    ),
    planned(
        "glossary",
        "docs",
        "`docs/glossary.md` records the one meaning of each word that could be overloaded.",
        "TIGER_STYLE.md, Naming",
    ),
    planned(
        "recursion-cross-crate",
        "dylint",
        "Detect call cycles that cross crates through a generic callback; `nami_recursion` \
         checks each crate on its own.",
        "ADR-0006",
    ),
    planned(
        "reference-suite",
        "test",
        "The reference crate holds the tiered tests: invariants, symmetry, convergence order, \
         exact solutions and one reference per boundary-condition type.",
        "ADR-0007",
    ),
    planned(
        "thresholds-file",
        "codeowners",
        "`reference/thresholds.toml` is the one human-owned file that holds every test tolerance.",
        "ADR-0007",
    ),
    planned(
        "tier-tag",
        "tidy",
        "Every test under `tests/` carries its reference tier.",
        "ADR-0007",
    ),
    planned(
        "usize-alias",
        "dylint",
        "A type-aware `usize` rule, so that an alias such as `type Idx = usize;` or a local \
         variable cannot get around the tidy rule.",
        "ADR-0002",
    ),
];

/// A built mechanism that is neither a tidy rule nor a dylint lint: a test or a CI job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Built {
    /// Identifier, the same as the `PLANNED` row and the task that built it, if there were any.
    pub identifier: &'static str,
    /// The mechanism: `test` or `ci`.
    pub mechanism: &'static str,
    /// What the mechanism checks, and where it lives.
    pub description: &'static str,
    /// What the mechanism sees and what it misses: its exact reach and its known gaps.
    pub detail: &'static str,
    /// Where the reason is written down: an ADR, a `TIGER_STYLE.md` section or a document.
    pub reference: &'static str,
}

/// The built tests and CI jobs, with what each sees and misses. Keep the rows sorted by id.
/// When a planned test or CI job is built, its row moves here from [`PLANNED`].
pub const BUILT: &[Built] = &[
    Built {
        identifier: "alloc-after-init",
        mechanism: "test",
        description: "`crates/solver/tests/no_alloc_after_init.rs` installs \
                      `alloc_guard::CountingAllocator` as its binary's global allocator, runs \
                      `Solver::init`, and fails when `Solver::advance_to` allocates on the way \
                      to its time, inside `assert_no_allocations`.",
        detail: "It sees every allocation, zeroed allocation and reallocation on the test's \
                 thread in about 18 steps of M0's combination (advection, donor cell, LLF, \
                 forward Euler) on a 1D block of 32 cells along x, then y, then z, and fails if \
                 the counting allocator is not installed. The unit test \
                 `steps_after_init_do_not_allocate` in `crates/solver/src/time_loop.rs` guards \
                 one such run along y too. It misses: every other combination, until \
                 `m0b-no-alloc` runs each entry of `COMBINATIONS`; blocks of more than one \
                 active axis, or more than one block; `Solver::restore`, output and \
                 diagnostics, which this test does not guard; the error paths of a step, which \
                 the run does not take and which format their message, so allocate; frees, which \
                 the guard does not check; and allocations on any thread but the caller's.",
        reference: "ADR-0003",
    },
    Built {
        identifier: "clippy-fixtures",
        mechanism: "test",
        description: "`xtask/tests/clippy_fixtures.rs` plants a violation in \
                      `xtask/fixtures/clippy/` for every lint that the workspace lint tables \
                      switch on and every path that `clippy.toml` bans, runs clippy on them under \
                      the root's lint tables and `clippy.toml`, and fails when one does not fire.",
        detail: "It sees the lints that `[workspace.lints.rust]` and `[workspace.lints.clippy]` \
                 set to `warn`, `deny` or `forbid`, each of which needs a fixture, while a fixture \
                 for any other lint fails; the `[clippy:..]` and `[rustc:..]` tags of the style \
                 guide, each of which must name such a lint; and every entry of \
                 `disallowed-macros`, `disallowed-methods` and `disallowed-types`, which must be \
                 reported by its path. The lints of ADR-0033, point 2, that the lint tables switch \
                 on so far are also listed by name in the test, so dropping one of them fails \
                 even with its fixture deleted; the ones still to be switched on are not listed. \
                 It misses: a group, such as `pedantic`, is proven by one planted member, not \
                 lint by lint; each lint is proven on one planted form, not on every form it \
                 should catch; the level is not checked, since clippy runs with \
                 `--cap-lints=warn` and `-D warnings` in `just` and CI is what makes a `warn` \
                 gate; a lint left at its default level, or set in a crate's own source, such as \
                 `#![warn(..)]` in `lints/src/lib.rs`, is not planted; the settings of \
                 `clippy.toml` other than the ban lists, such as the thresholds, the \
                 `allow-*-in-tests` switches and `doc-valid-idents`, are not read: a threshold is \
                 held only as far as its fixture lies past it, and a loosened switch or list goes \
                 unseen.",
        reference: "ADR-0006",
    },
    Built {
        identifier: "determinism-hash",
        mechanism: "ci",
        description: "`cargo xtask determinism` (`xtask/src/determinism.rs`) runs the canonical \
                      problem set, configurations of the examples `advection` and `burgers`, \
                      twice, hashes the \
                      interior cells of every output in global order and the diagnostics file \
                      with FNV-1a 64, and fails when the rerun's hashes differ or when they \
                      differ from `crates/solver/determinism.txt`. `ci`'s gate runs it on Linux \
                      (`x86_64`) on both of its paths, and the macOS gate (`aarch64`) after \
                      merging; `ci`'s job `results label` labels a pull request that changes \
                      or removes a hash line that `main`'s file has, or changes the line that \
                      declares `RESULTS_VERSION`, `changes-results` (ADR-20261217-1026). \
                      `cargo xtask determinism --results-version <base>`, in `ci`'s jobs \
                      `gate (tests)` and `gate (bazel)` on every event but a push, fails a pull \
                      request or merge group that changes or removes a hash line \
                      that its base's file has unless `RESULTS_VERSION` is the base's plus one \
                      (ADR-20261217-0324).",
        detail: "It sees every bit of every interior value of every output of the set, the \
                 outputs' number and the domain's shape, whatever the cut into blocks and the \
                 ghost values, and every byte of the diagnostics: each step's time and time step \
                 and the conservation totals. It misses: code that the set does not run, such as \
                 another problem, scheme or equation system, until a problem that runs it joins \
                 the set; what a checkpoint's index holds beyond the layout of its data, such as \
                 its time, its step and the build; its `configuration.toml`; a change of \
                 more than one byte with a chance of 2^-64; a difference that only another \
                 profile, target CPU or platform than the gate's shows fails the post-merge \
                 workflow, not the pull request, and only for the builds which that workflow \
                 compares (`xtask/src/determinism.rs`, The matrix); before the merge, the gates \
                 compare the profiles on the kernels' probe \
                 (`crates/kernels/tests/determinism.rs`), not on this set. The label: a new \
                 problem's line or an edited comment alone does not add it, so a new problem's \
                 first hash is reviewed by no human through the label (ADR-20261217-1026); a pull \
                 request whose label is removed by hand is still held by the reviewer app when it \
                 changes an existing hash line or `RESULTS_VERSION` (ADR-20261216-1622); a \
                 fork's pull request is not labelled. The increment: it reads the two files' \
                 text and runs nothing, so it trusts the hash check above for the tree's \
                 hashes; it sees only the existing hash lines, so bits that move on a path no \
                 canonical problem runs keep `RESULTS_VERSION` (ADR-20261217-0324, \
                 Consequences); it does not fail an increment that no changed line calls for; \
                 a push to `main` is not checked, as the merge queue checked its commit. \
                 Nothing posts the before and after convergence numbers that ADR-0008 asks of \
                 a pull request that changes the hashes.",
        reference: "ADR-0005",
    },
    Built {
        identifier: "doc-example-sync",
        mechanism: "test",
        description: "`xtask/tests/style_guide_examples.rs` holds every code block of \
                      `docs/TIGER_STYLE.md` to the gate of a nami source file: a `rust` block \
                      must be formatted, compile with no clippy diagnostic under the workspace \
                      lint tables, pass tidy's source rules and average two assertions per \
                      non-trivial function; a `rust excerpt=<path>` block must equal consecutive \
                      lines of a compiled source file under `crates/`.",
        detail: "It rejects any other info string, another language among them, and any Markdown \
                 outside the subset on which it and `CommonMark` agree, so that no code hides \
                 from it. It rejects the attributes `expect`, `cfg` other than a whole \
                 `cfg(test)`, `rustfmt`, `rustfmt_skip`, `path` and `concat`, the macros \
                 `macro_rules!`, `include!`, `include_str!` and `include_bytes!`, and code blocks \
                 in doc comments. Planted canaries prove that the output of clippy and rustfmt \
                 is read. It misses: test functions are not counted for the assertion density; \
                 no example is run, so its tests and runtime assertions are compiled and linted, \
                 never executed; an excerpt is not compiled on its own, only its file is, and an \
                 excerpt of an item under a `cfg` is not compiled when its file is; a copy of \
                 real code that is not marked as an excerpt is checked as an example, not against \
                 its source; the rules for `crates/kernels` alone do not apply, and the scratch \
                 crate links `std`; the dylint lints do not run on the scratch crate.",
        reference: "ADR-0013",
    },
];

/// The tidy rules that compare the tree's documents with this binary's own registry.
///
/// A tree from another revision, whose registry differs, fails them by construction, so they
/// are skipped when tidy judges such a tree (`cargo xtask tidy --root <dir> --policy <dir>`).
/// A new rule that reads this registry, such as one that checks names against [`RULES`] or
/// [`PLANNED`], must be listed here, or the foreign gate fails every tree that changes the
/// registry. `doc-tag` is not listed: it reads the registry only for `[tidy:<name>]` and
/// `[planned:<name>]` tags, and a foreign gate skips those tags but checks the others.
pub const REGISTRY_BOUND_RULES: [&str; 1] = ["planned-task"];

/// True if `relative` is one of the `allowed` files or lies inside one of the directories.
#[must_use]
pub fn is_allowed(allowed: &[&str], relative: &Path) -> bool {
    allowed.iter().any(|prefix| relative.starts_with(prefix))
}

/// True if `rule_id` is a planned mechanism.
#[must_use]
pub fn is_planned(rule_id: &str) -> bool {
    PLANNED.iter().any(|planned| planned.identifier == rule_id)
}

/// True if some table in this registry defines `rule_id` as a tidy rule.
#[must_use]
pub fn is_registered(rule_id: &str) -> bool {
    rule_ids().any(|registered| registered == rule_id)
}

/// The id of every tidy rule, from every table.
pub fn rule_ids() -> impl Iterator<Item = &'static str> {
    RULES.iter().map(|rule| rule.identifier).chain(ban_ids())
}

/// The ids of the rules of one kind. Bans are source rules.
pub fn rule_ids_of(kind: RuleKind) -> impl Iterator<Item = &'static str> {
    let coded = RULES.iter().filter(move |rule| rule.kind == kind).map(|rule| rule.identifier);
    coded.chain(ban_ids().filter(move |_| kind == RuleKind::Source))
}

/// The id of every ban: path bans, then macro bans, then name bans.
fn ban_ids() -> impl Iterator<Item = &'static str> {
    let paths = PATH_BANS.iter().map(|ban| ban.identifier);
    let macros = MACRO_BANS.iter().map(|ban| ban.identifier);
    paths.chain(macros).chain(NAME_BANS.iter().map(|ban| ban.identifier))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        BUILT, BanScope, MACRO_BANS, NAME_BANS, PATH_BANS, PLANNED, REGISTRY_BOUND_RULES, RULES,
        RuleKind, is_allowed, is_planned, is_registered, rule_ids, rule_ids_of,
    };
    use crate::tidy::Scope;

    fn is_sorted_and_unique(ids: &[&str]) -> bool {
        ids.is_sorted_by(|left, right| left < right)
    }

    fn is_dashed(rule_id: &str) -> bool {
        !rule_id.is_empty()
            && rule_id.chars().all(|character| character.is_ascii_lowercase() || character == '-')
    }

    // Goal: ids are unique across the tables and sorted within each, so that a rule has one row
    // and each table reads like an index.
    #[test]
    fn rule_ids_are_sorted_and_unique() {
        let coded: Vec<&str> = RULES.iter().map(|rule| rule.identifier).collect();
        assert!(is_sorted_and_unique(&coded), "RULES must be sorted by id, without duplicates");
        let paths: Vec<&str> = PATH_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&paths), "PATH_BANS must be sorted by id");
        let macros: Vec<&str> = MACRO_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&macros), "MACRO_BANS must be sorted by id");
        let names: Vec<&str> = NAME_BANS.iter().map(|ban| ban.identifier).collect();
        assert!(is_sorted_and_unique(&names), "NAME_BANS must be sorted by id");
        let mut all: Vec<&str> = rule_ids().collect();
        assert_eq!(all.len(), coded.len() + paths.len() + macros.len() + names.len());
        all.sort_unstable();
        assert!(is_sorted_and_unique(&all), "a rule id appears in two tables");
        assert!(!is_sorted_and_unique(&["b", "a"]), "unsorted ids are detected");
        assert!(!is_sorted_and_unique(&["a", "a"]), "duplicate ids are detected");
    }

    // Goal: every row is complete: a lowercase dashed id, a summary sentence, a detail that is
    // empty or sentences, and a reference.
    #[test]
    fn rule_rows_are_complete() {
        for rule in RULES {
            assert!(
                is_dashed(rule.identifier),
                "id `{}` must be lowercase-dashed",
                rule.identifier
            );
            assert!(
                rule.summary.ends_with('.'),
                "summary of `{}` must be a sentence",
                rule.identifier
            );
            let detail_is_prose = rule.detail.is_empty() || rule.detail.ends_with('.');
            assert!(detail_is_prose, "detail of `{}` must be empty or sentences", rule.identifier);
            let cites = ["ADR-", "TIGER_STYLE.md, ", "docs/"]
                .iter()
                .any(|prefix| rule.reference.starts_with(prefix));
            assert!(
                cites,
                "reference of `{}` must be an ADR, a section or a document",
                rule.identifier
            );
        }
        assert!(is_dashed("line-length"));
        assert!(!is_dashed("Line_Length"));
        assert!(!is_dashed(""));
    }

    // Goal: every ban row is complete: its message says what to do and cites its reason, and it
    // names something to ban and somewhere it is allowed.
    #[test]
    fn ban_rows_are_complete() {
        for ban in PATH_BANS {
            assert!(is_dashed(ban.identifier), "id `{}` must be lowercase-dashed", ban.identifier);
            assert!(!ban.segment.is_empty(), "`{}` must ban a segment", ban.identifier);
            assert!(
                ban.message.contains("; "),
                "message of `{}` must name the fix",
                ban.identifier
            );
            assert!(
                ban.message.ends_with(')'),
                "message of `{}` must cite its reason",
                ban.identifier
            );
        }
        for ban in MACRO_BANS {
            assert!(is_dashed(ban.identifier), "id `{}` must be lowercase-dashed", ban.identifier);
            assert!(!ban.names.is_empty(), "`{}` must ban a macro", ban.identifier);
            assert!(
                ban.message.contains("; "),
                "message of `{}` must name the fix",
                ban.identifier
            );
            assert!(
                ban.message.ends_with(')'),
                "message of `{}` must cite its reason",
                ban.identifier
            );
        }
        for ban in NAME_BANS {
            let rule_id = ban.identifier;
            assert!(is_dashed(rule_id), "id `{rule_id}` must be lowercase-dashed");
            assert!(!ban.names.is_empty(), "`{rule_id}` must ban a name");
            assert!(ban.message.contains("; "), "message of `{rule_id}` must name the fix");
            assert!(ban.message.ends_with(')'), "message of `{rule_id}` must cite its reason");
        }
    }

    // Goal: planned mechanisms are sorted, complete, and distinct from the rules that exist: a
    // mechanism is either planned or built, never both.
    #[test]
    fn planned_rows_are_complete() {
        let ids: Vec<&str> = PLANNED.iter().map(|planned| planned.identifier).collect();
        assert!(is_sorted_and_unique(&ids), "PLANNED must be sorted by id, without duplicates");
        for planned in PLANNED {
            assert!(
                is_dashed(planned.identifier),
                "id `{}` must be lowercase-dashed",
                planned.identifier
            );
            assert!(
                !is_registered(planned.identifier),
                "`{}` is both planned and built",
                planned.identifier
            );
            assert!(is_planned(planned.identifier), "`{}` is found by its id", planned.identifier);
            assert!(
                is_dashed(planned.mechanism),
                "mechanism of `{}` is one word",
                planned.identifier
            );
            assert!(
                planned.description.ends_with('.'),
                "`{}` needs a sentence",
                planned.identifier
            );
            let cites = ["ADR-", "TIGER_STYLE.md, "]
                .iter()
                .any(|prefix| planned.reference.starts_with(prefix));
            assert!(cites, "reference of `{}` must be an ADR or a section", planned.identifier);
        }
        assert!(!is_planned("line-length"), "a built rule is not planned");
        assert!(!is_planned(""), "the empty id is not planned");
    }

    // Goal: built tests and CI jobs are sorted and complete, each detail with an `It misses:`, and
    // each is neither planned nor a tidy rule: a planned row that is built moves here.
    #[test]
    fn built_rows_are_complete() {
        let ids: Vec<&str> = BUILT.iter().map(|built| built.identifier).collect();
        assert!(is_sorted_and_unique(&ids), "BUILT must be sorted by id, without duplicates");
        assert!(ids.contains(&"clippy-fixtures"), "the built clippy fixtures have a row");
        for built in BUILT {
            assert!(
                is_dashed(built.identifier),
                "id `{}` must be lowercase-dashed",
                built.identifier
            );
            assert!(
                !is_planned(built.identifier),
                "`{}` is both planned and built",
                built.identifier
            );
            assert!(
                !is_registered(built.identifier),
                "`{}` is a tidy rule, not a test",
                built.identifier
            );
            let is_test_or_job = ["test", "ci"].contains(&built.mechanism);
            assert!(is_test_or_job, "mechanism of `{}` must be `test` or `ci`", built.identifier);
            assert!(built.description.ends_with('.'), "`{}` needs a sentence", built.identifier);
            let says_misses = built.detail.contains("It misses: ") && built.detail.ends_with('.');
            assert!(says_misses, "detail of `{}` must say `It misses: ...`", built.identifier);
            let cites = ["ADR-", "TIGER_STYLE.md, ", "docs/"]
                .iter()
                .any(|prefix| built.reference.starts_with(prefix));
            assert!(
                cites,
                "reference of `{}` must be an ADR, a section or a document",
                built.identifier
            );
        }
    }

    // Goal: the rules skipped by a foreign gate exist, so the list cannot go stale silently.
    #[test]
    fn registry_bound_rules_are_registered() {
        for rule_id in REGISTRY_BOUND_RULES {
            assert!(is_registered(rule_id), "`{rule_id}` must be a registered rule");
        }
        assert!(REGISTRY_BOUND_RULES.is_sorted(), "keep the list sorted");
    }

    // Goal: lookups see exactly the registered ids, and bans count as source rules.
    #[test]
    fn lookups_follow_the_tables() {
        assert!(is_registered("line-length"), "a coded rule is found");
        assert!(is_registered("direct-libm"), "a path ban is found");
        assert!(is_registered("debug-assert-placement"), "a macro ban is found");
        assert!(!is_registered("no-such-rule"), "an unknown id is rejected");
        assert!(!is_registered(""), "the empty id is rejected");
        let source: Vec<&str> = rule_ids_of(RuleKind::Source).collect();
        let workspace: Vec<&str> = rule_ids_of(RuleKind::Workspace).collect();
        assert_eq!(source.len() + workspace.len(), rule_ids().count());
        assert!(workspace.contains(&"expect-budget"));
        assert!(!source.contains(&"expect-budget"));
        assert!(source.contains(&"direct-libm"));
        assert!(!workspace.contains(&"direct-libm"));
        assert!(source.contains(&"debug-assert-placement"), "macro bans are source rules");
    }

    // Goal: a ban's scope and its allowed list decide where it applies: files and whole
    // directories match by path component, not by text prefix.
    #[test]
    fn ban_scopes_and_allowed_paths() {
        assert!(BanScope::Everywhere.includes(Scope::Tooling), "everywhere includes tooling");
        assert!(BanScope::Everywhere.includes(Scope::Kernels), "everywhere includes crates");
        assert!(BanScope::NamiCrates.includes(Scope::Crate), "nami crates are included");
        assert!(!BanScope::NamiCrates.includes(Scope::Tooling), "tooling is not a nami crate");
        let allowed = ["crates/kernels", "crates/base/src/index.rs"];
        assert!(is_allowed(&allowed, Path::new("crates/kernels/src/math.rs")), "inside");
        assert!(is_allowed(&allowed, Path::new("crates/base/src/index.rs")), "the file itself");
        assert!(!is_allowed(&allowed, Path::new("crates/kernels-extra/src/lib.rs")), "a sibling");
        assert!(!is_allowed(&allowed, Path::new("crates/base/src/lib.rs")), "another file");
        assert!(!is_allowed(&[], Path::new("crates/kernels/src/math.rs")), "nothing is allowed");
    }
}

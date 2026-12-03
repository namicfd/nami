//! The code blocks of the style guide pass the same gate as the code (ADR-0013).
//!
//! An example that breaks the rule beside it teaches the opposite of the rule. Every code block
//! in `docs/TIGER_STYLE.md` is Rust, fenced with three backticks, and is one of two kinds; any
//! other info string, another language among them, is rejected with the fix:
//!
//! - `rust`, a complete example: it becomes a module of a scratch crate under the root's lint
//!   tables, its `edition` and `rust-version`, `clippy.toml` and `rustfmt.toml`. It must be
//!   formatted, by the pinned nightly's rustfmt as the code is, compile with no diagnostic from
//!   clippy, and pass tidy's source rules as a file of a nami crate;
//! - `rust excerpt=<path>`: a copy of at least three lines of code, not counting comments, from a
//!   source file under `crates/` that a chain of `mod` from its crate's root reaches, which must
//!   equal consecutive lines of that file. The file is compiled and tidied in the tree.
//!
//! A planted canary module proves that the output of both tools is read: clippy must report
//! `missing_docs` in it, and rustfmt that it is not formatted. Tests on planted blocks prove
//! that the tidy and compiler paths report an example's own problems at the style guide's line.
//!
//! Beyond the code's own gate, each example averages two assertions per non-trivial function on its
//! own. No attribute of an example may hold `expect` (the expect budget does not count examples),
//! `cfg` other than a whole `cfg(test)` (its item would be dropped unchecked), `rustfmt`,
//! `rustfmt_skip` or `path`; no example may define a macro with `macro_rules!`, whose body is
//! compiled only where it expands, nor pull in a file with `include!`, `include_str!` or
//! `include_bytes!`; no doc comment may hold a code block, which rustdoc would run as a doctest
//! that the gate does not compile; and an example must tokenize, so that this scan can read it. The
//! reader accepts only a subset of Markdown on which it and `CommonMark` agree, so that no code can
//! hide from it: no white space but spaces and newlines; no line indented past its list item's text
//! or a quote's `>`, nor a list item whose text starts five columns after its marker; no list
//! marker inside a quote, none on a line that is also a thematic break, no empty item, and,
//! straight after any text, no numbered item other than 1 that continues no numbered list at its
//! indentation; fences of exactly three backticks at the start of a line, with no backtick in the
//! info string, closed bare at the opener's indentation; no other fence; code spans that open and
//! close on one line, with single backticks and none escaped; and no raw HTML outside code spans.
//!
//! What is not seen: functions under `#[test]` or `#[cfg(test)]` are not counted for the
//! density, as in the crates; an excerpt of an item under a `cfg` is not compiled when its
//! file is; no example is run, so its tests and runtime assertions are compiled and
//! linted, never executed; a copy of real code that is not marked as an excerpt is checked as an
//! example, not against its source; an excerpt is not compiled on its own, only its file is; the
//! rules for `crates/kernels` alone do not apply, and the scratch crate links `std`; the dylint
//! lints (`nami_recursion`, `nami_float_reduction`) do not run on the scratch crate.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::{fs, panic, process};

use xtask::fmt::{pinned_nightly, toolchain_argument};
use xtask::json::{self, Value};
use xtask::tidy::{self, AssertionStats};

/// The style guide, relative to the root.
const STYLE_GUIDE: &str = "docs/TIGER_STYLE.md";

/// The fence of a code block.
const FENCE: &str = "```";

/// The other fence of `CommonMark`, which the style guide does not use.
const TILDE_FENCE: &str = "~~~";

/// Words that no attribute of an example may hold ([`forbidden_construct`]).
const ATTRIBUTE_BANS: [&str; 6] = ["expect", "cfg", "rustfmt", "rustfmt_skip", "path", "concat"];

/// Words that no example may hold anywhere ([`forbidden_construct`]): a macro definition, and
/// the macros that pull in a file's text, which the scan does not read.
const ANYWHERE_BANS: [&str; 4] = ["macro_rules", "include", "include_str", "include_bytes"];

/// The most digits that `CommonMark` reads as an ordered list marker; more make a paragraph.
const ORDERED_DIGITS_MAX: usize = 9;

/// Upper bound on module files visited from a crate's root.
const MODULE_FILES_MAX: u32 = 10_000;

/// Upper bound on nested quote markers read on one line.
const QUOTE_DEPTH_MAX: u32 = 16;

/// Upper bound on token groups visited in one example.
const TOKEN_GROUPS_MAX: u32 = 100_000;

/// The marker of a block that copies real code, followed by the file's path.
const EXCERPT: &str = "excerpt=";

/// Where an excerpt's file lives: the sources of the nami crates, which the gate checks.
const EXCERPT_ROOT: &str = "crates";

/// The widest gap after a list marker; a wider one starts the item with code.
const LIST_GAP_MAX: usize = 4;

/// Where tidy files the complete examples: a nami crate outside `kernels`, so that the full style
/// applies, but not the rules for kernels only. The scratch crate links `std`.
const VIRTUAL_SOURCE: &str = "crates/style-guide-examples/src";

/// The planted module: clippy must report `missing_docs` in it and nothing else, and rustfmt
/// must report that it is not formatted.
const CANARY: &str = "canary";

/// The text of the canary module.
const CANARY_TEXT: &str = "pub fn undocumented( ) {}\n";

/// The fewest lines that an excerpt holds, so that a lone `}` cannot pass as a copy.
const EXCERPT_LINES_MIN: usize = 3;

/// The file of a diagnostic that has no primary span.
const NO_SPAN: &str = "(no span)";

/// The lint tables of the root manifest, as in `[workspace.lints.<table>]`.
const LINT_TABLES: [&str; 2] = ["rust", "clippy"];

/// One fenced code block of a Markdown document.
#[derive(Debug, PartialEq, Eq)]
struct Block {
    /// One-based line number of the opening fence. Line `n` of the block is `line + n`.
    line: u32,
    /// The info string after the opening fence, such as `rust` or `toml`.
    fence_label: String,
    /// The lines between the fences, without the fence's indentation.
    text: String,
}

/// What a block's info string says about it.
#[derive(Debug, PartialEq, Eq)]
enum Kind<'a> {
    /// A `rust` block that must pass the gate on its own.
    Example,
    /// A copy of the file at this path, relative to the root.
    Excerpt(&'a str),
}

/// One diagnostic from clippy's JSON output, with its primary span.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Diagnostic {
    /// The lint or error code, if the diagnostic has one.
    code: Option<String>,
    /// The file of the primary span, or [`NO_SPAN`].
    file: String,
    /// The first line of the primary span, or 0.
    line: u32,
    /// `error`, `warning` and so on.
    level: String,
    /// The message alone, without rustc's snippet and its location in the scratch crate.
    message: String,
}

impl Diagnostic {
    /// The diagnostic as a problem of the style guide, at its place.
    fn problem(&self, examples: &[&Block]) -> String {
        let place = place(examples, &self.file, self.line);
        let code = self.code.as_ref().map_or_else(String::new, |code| format!("[{code}]"));
        format!("{place}: {}{code}: {}", self.level, self.message)
    }
}

/// A crate under the root's `target/`, removed on drop, also when an assertion fails first.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // A leftover directory below `target/` is harmless, so a failed removal is reported,
        // not raised.
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove the scratch crate {}: {error}", self.0.display());
        }
    }
}

// Goal: every complete example of the style guide is formatted, compiles cleanly under the
// workspace lints and passes tidy's source rules, every excerpt is an exact copy of the code it
// shows, and no example silences a lint.
#[test]
fn every_code_block_passes_the_gate() {
    let root = xtask::workspace_root();
    let guide = read(&root.join(STYLE_GUIDE));
    let blocks = blocks(&guide);
    let mut problems = Vec::new();
    let mut examples = Vec::new();
    for block in &blocks {
        match kind(block) {
            Ok(Kind::Example) => examples.push(block),
            Ok(Kind::Excerpt(path)) => problems.extend(excerpt_problem(&root, block, path)),
            Err(problem) => problems.push(problem),
        }
    }
    let shows_update = |block: &&Block| {
        let is_update = matches!(kind(block), Ok(Kind::Excerpt("crates/kernels/src/update.rs")));
        is_update && block.text.contains("pub fn update_pencil")
    };
    let update = blocks.iter().filter(shows_update).count();
    assert_eq!(update, 1, "{STYLE_GUIDE} shows `update_pencil` as an excerpt of its source");
    assert!(!examples.is_empty(), "{STYLE_GUIDE} has complete examples to compile");
    problems.extend(tidy_problems(&examples));
    problems.extend(compiler_problems(&root, &examples, "guide"));
    assert!(
        problems.is_empty(),
        "code blocks of {STYLE_GUIDE} fail the gate:\n{}",
        problems.join("\n")
    );
}

// Goal: blocks are read with the line of their fence, their info string and their text without
// the indentation of a list item, and every kind of info string is told apart.
#[test]
fn blocks_are_read_with_their_lines_and_kinds() {
    let text = "# Title\n\n```rust\nfn a() {}\n```\n\n- An item:\n\n  \
                ```rust excerpt=crates/a.rs\n  \
                let x = 1;\n\n      nested();\n  ```\n\n```toml\n[a]\n```\n";
    let found = blocks(text);
    let expected = [
        Block { line: 3, fence_label: "rust".to_owned(), text: "fn a() {}\n".to_owned() },
        Block {
            line: 9,
            fence_label: "rust excerpt=crates/a.rs".to_owned(),
            text: "let x = 1;\n\n    nested();\n".to_owned(),
        },
        Block { line: 15, fence_label: "toml".to_owned(), text: "[a]\n".to_owned() },
    ];
    assert_eq!(found, expected);
    let kinds: Vec<Result<Kind<'_>, String>> = found.iter().map(kind).collect();
    assert_eq!(kinds.first(), Some(&Ok(Kind::Example)));
    assert_eq!(kinds.get(1), Some(&Ok(Kind::Excerpt("crates/a.rs"))));
    assert!(kinds.get(2).is_some_and(Result::is_err), "another language is rejected");
}

// Goal: an info string that hides Rust from the gate, or names an unknown marker, is reported
// with the forms to use instead.
#[test]
fn unknown_fence_labels_are_reported() {
    let rejected = [
        "",
        "rs",
        "RS",
        "Rs",
        "rs,ignore",
        "rust,ignore",
        "Rust",
        "{.rust}",
        ".rs",
        "{.rs}",
        "ignore",
        "no_run",
        "should_panic",
        "compile_fail",
        "test_harness",
        "standalone_crate",
        "edition2021",
        "text,no_run",
        "rust fragment",
        "rust excerpt",
        "ignore-x86_64",
        "rust excerpt=",
        "rust a b",
    ];
    for fence_label in rejected {
        let problem = kind(&block_with_label(fence_label)).expect_err(fence_label);
        assert!(problem.starts_with("docs/TIGER_STYLE.md:7: "), "{fence_label}: {problem}");
        let says = problem.contains("`rust excerpt=<path>`");
        assert!(says, "{fence_label}: says what to write: {problem}");
    }
    for other in ["text", "toml", "sh", "&#114;ust"] {
        assert!(kind(&block_with_label(other)).is_err(), "{other}: no other language");
    }
}

// Goal: an excerpt passes only when it equals consecutive whole lines of its file.
#[test]
fn excerpts_must_equal_their_source() {
    let root = xtask::workspace_root();
    let source = read(&root.join("crates/kernels/src/update.rs"));
    let lines: Vec<&str> = source.lines().collect();
    let found = lines.iter().position(|line| line.starts_with("pub fn update_pencil"));
    let function = found.expect("update.rs defines update_pencil");
    let copied =
        lines.iter().skip(function).take(3).fold(String::new(), |text, line| text + line + "\n");
    let mut block = block_with_label("rust excerpt=crates/kernels/src/update.rs");
    block.text = copied;
    assert_eq!(excerpt_problem(&root, &block, "crates/kernels/src/update.rs"), None);
    block.text = block.text.replacen("assert_eq!", "assert!", 1);
    let drifted = excerpt_problem(&root, &block, "crates/kernels/src/update.rs");
    assert!(drifted.is_some_and(|problem| problem.contains("is not a copy")), "a changed line");
    let comments = Block { text: "/// a\n// b\n/// c\n".to_owned(), ..block_with_label("rust") };
    let only_comments = excerpt_problem(&root, &comments, "crates/kernels/src/update.rs");
    assert!(only_comments.is_some_and(|problem| problem.contains("holds 0 lines")), "comments");
    let short = Block { text: "}\n\n}\n".to_owned(), ..block_with_label("rust") };
    let too_short = excerpt_problem(&root, &short, "crates/kernels/src/update.rs");
    assert!(
        too_short.is_some_and(|problem| problem.contains("holds 2 lines")),
        "a lone closing brace"
    );
    let missing = excerpt_problem(&root, &block, "crates/kernels/src/no_such_file.rs");
    assert!(missing.is_some_and(|problem| problem.contains("cannot read")), "a missing file");
    for unchecked in [
        "xtask/fixtures/tidy/usize.fires.fixture",
        "xtask/src/main.rs",
        "../x.rs",
        "/x.rs",
        "README.md",
    ] {
        let problem = excerpt_problem(&root, &block, unchecked);
        let says = problem.is_some_and(|report| report.contains("that the gate checks"));
        assert!(says, "{unchecked} is not a file that the gate checks");
    }
}

// Goal: tidy's source rules for a nami crate reach the examples, and each problem names the
// style guide's line: the fence's line plus the line in the block.
#[test]
fn tidy_problems_name_the_style_guide_line() {
    let mut block = block_with_label("rust");
    let counting = [
        "/// The number of values.",
        "pub fn count(values: &[f64]) -> usize {",
        "    let mut total = 0;",
        "    for _ in values {",
        "        total += 1;",
        "    }",
        "    total",
        "}",
    ];
    block.text = counting.map(|line| format!("{line}\n")).concat();
    let problems = tidy_problems(&[&block]);
    let found = problems.iter().find(|problem| problem.contains("error[usize]"));
    let usize_problem = found.unwrap_or_else(|| panic!("`usize` is reported: {problems:?}"));
    assert!(usize_problem.starts_with("docs/TIGER_STYLE.md:9: error[usize]: "), "{usize_problem}");
    let density = "docs/TIGER_STYLE.md:7: this example holds 0 assertions in 1 non-trivial";
    assert!(problems.iter().any(|problem| problem.starts_with(density)), "{problems:?}");
    let summing = [
        "/// The sum of a few values.",
        "pub fn total(values: &[f64]) -> f64 {",
        "    assert!(!values.is_empty(), \"one value at least\");",
        "    assert!(values.len() < 8, \"a few values\");",
        "    let mut total = 0.0;",
        "    for value in values {",
        "        total += value;",
        "    }",
        "    total",
        "}",
    ];
    block.text = summing.map(|line| format!("{line}\n")).concat();
    assert_eq!(tidy_problems(&[&block]), Vec::<String>::new(), "a clean block passes");
}

// Goal: an example that carries `expect`, a `cfg` other than `cfg(test)` or `rustfmt::skip`, in
// any attribute form, is reported; the same words elsewhere are not.
#[test]
fn forbidden_attributes_are_reported() {
    let forbidden = [
        ("#[expect(missing_docs, reason = \"r\")]\npub fn f() {}\n", "expect"),
        ("#![expect(missing_docs)]\n", "expect"),
        ("#[cfg_attr(all(), expect(missing_docs))]\npub fn f() {}\n", "expect"),
        ("/// Doc.\npub fn f() {\n    #[expect(unused_variables)]\n    let x = 1;\n}\n", "expect"),
        ("#[r#expect(missing_docs)]\npub fn f() {}\n", "expect"),
        ("#[cfg(any())]\npub fn broken() -> u32 { \"x\" }\n", "cfg"),
        ("#[cfg(target_os = \"windows\")]\npub fn f() {}\n", "cfg"),
        ("#[cfg(not(test))]\npub fn f() {}\n", "cfg"),
        ("#[rustfmt::skip]\npub fn  f() {}\n", "rustfmt"),
        ("#[cfg_attr(all(), cfg(any()))]\npub fn broken() -> u32 { \"x\" }\n", "cfg"),
        ("#[cfg_attr(all(), rustfmt::skip)]\npub fn  f() {}\n", "rustfmt"),
        ("macro_rules! gated { () => {} }\ngated!();\n", "macro_rules"),
        ("/// Text.\npub const TEXT: &str = include_str!(\"x.rs\");\n", "include_str"),
        ("#[path = \"x.rs\"]\nmod x;\n", "path"),
        ("#[rustfmt_skip]\npub fn  f() {}\n", "rustfmt_skip"),
        ("fn f( {\n", "tokens"),
        ("/// Run:\n/// ```\n/// hidden();\n/// ```\npub fn f() {}\n", "doctest"),
        ("/// Run:\n///\n///     hidden();\npub fn f() {}\n", "doctest"),
        ("/** Run:\n\n    hidden();\n*/\npub fn f() {}\n", "doctest"),
        ("#[doc = \"\\x60\\x60\\x60\"]\npub fn f() {}\n", "doctest"),
        ("#[doc = \"\\tcode\"]\npub fn f() {}\n", "doctest"),
        ("#[doc = concat!(\"``\", \"`\")]\npub fn f() {}\n", "concat"),
    ];
    for (text, name) in forbidden {
        assert_eq!(forbidden_construct(text), Some(name), "{text}");
        let block = Block { text: text.to_owned(), ..block_with_label("rust") };
        let problems = tidy_problems(&[&block, &counting_block()]);
        let says = format!("docs/TIGER_STYLE.md:7: this example uses `{name}`");
        assert!(problems.iter().any(|problem| problem.starts_with(&says)), "{problems:?}");
    }
    let allowed = [
        "/// Doc.\npub fn f(x: Option<u32>) -> u32 {\n    x.expect(\"some\")\n}\n",
        "#[should_panic(expected = \"x\")]\nfn f() {}\n",
        "#[cfg(test)]\nmod tests {}\n",
        "fn f() -> bool { cfg!(test) }\n",
    ];
    for text in allowed {
        assert_eq!(forbidden_construct(text), None, "{text}");
    }
}

// Goal: the reader takes only a subset of Markdown on which it and CommonMark agree, and
// rejects every other line, at its number, with the fix. Each case would show code that skips
// the gate.
#[test]
fn hidden_code_is_rejected() {
    let hidden = [
        ("~~~rust\nfn a() {}\n~~~\n", 1, "a fence is not read here"),
        ("- ```rust\nfn a() {}\n```\n", 1, "a fence is not read here"),
        ("1. ~~~rust\nfn a() {}\n~~~\n", 1, "a fence is not read here"),
        ("> ```rust\n> fn a() {}\n> ```\n", 1, "a fence is not read here"),
        ("Open a block with ``` and close it.\n", 1, "a fence is not read here"),
        ("A paragraph.\n\n    fn a() {}\n", 3, "indented past its list item's text"),
        ("## Example\n    let x = 1;\n", 2, "indented past its list item's text"),
        ("- An item.\n\n      fn a() {}\n", 3, "indented past its list item's text"),
        ("1234567890. x\n\n    fn hidden() {}\n", 3, "indented past its list item's text"),
        ("*   * * *\n\n    fn hidden() {}\n", 1, "a thematic break and as a list item"),
        ("Text.\n2.  x\n\n    fn hidden() {}\n", 2, "a numbered item other than 1"),
        ("Text.\n-   \n\n    fn hidden() {}\n", 2, "an empty list item"),
        ("-   \n\n    fn hidden() {}\n", 1, "an empty list item"),
        ("#hashtag\n2.  x\n\n    fn hidden() {}\n", 2, "a numbered item other than 1"),
        ("> Text.\n> - item\n", 2, "a list inside a quote"),
        ("1. An item.\n   - A nested item.\n\n         fn a() {}\n", 4, "indented past"),
        ("Text.\n\n    ```text\n    fn hidden() {}\n    ```\n", 3, "indented past"),
        (">     fn hidden() {}\n", 1, "indent no quote past its `>`"),
        ("> >     fn hidden() {}\n", 1, "indent no quote past its `>`"),
        (">>>>>>>>>>>>>>>>>     fn hidden() {}\n", 1, "quotes nested deeper than 16"),
        ("\tfn hidden() {}\n", 1, "the white space"),
        ("Text.\r\r    fn hidden() {}\n", 1, "the white space"),
        ("- a\n\n\u{a0}```text\n", 3, "the white space"),
        ("```x``` shows an inline fence.\n\n```\nfn hidden() {}\n", 1, "a backtick after a fence"),
        ("-     fn hidden() {}\n", 1, "starts 5 columns after its marker"),
        ("> 1.     fn hidden() {}\n", 1, "a list inside a quote"),
        ("<div>\n```text\n</div>\n", 1, "raw HTML"),
        ("Text <!-- a comment -->\n", 1, "raw HTML"),
        ("A `span\nthat closes` <div> `x` y`\n", 1, "do not pair up"),
        ("An escaped \\`<div>\\` tag.\n", 1, "one is escaped"),
        ("Runs ``a` b`` and `<pre>x</pre>`.\n", 1, "two touch"),
        ("````\nfn f() {}\n```\n", 1, "more than three backticks"),
        (
            "```rust\nfn a() {}\n    ```\nfn hidden() {}\n```\n",
            3,
            "at the indentation of its opener",
        ),
        ("```rust\nfn a() {}\n``` x\n", 3, "close a code block with a bare"),
        ("Text <pre>fn a() {}</pre>\n", 1, "raw HTML"),
        ("<CODE>fn a() {}</CODE>\n", 1, "raw HTML"),
    ];
    for (text, line, phrase) in hidden {
        let payload = panic::catch_unwind(|| blocks(text)).expect_err(text);
        let message = payload.downcast_ref::<String>().map_or("", String::as_str);
        let place = format!("docs/TIGER_STYLE.md:{line}: ");
        assert!(message.starts_with(&place), "{text}: {message}");
        assert!(message.contains(phrase), "{text}: {message}");
    }
}

// Goal: list items and their continuations, however deep, quotes and fenced blocks under a list
// item are prose the reader accepts, and a fence-like string inside a block is code.
#[test]
fn list_and_quote_prose_is_read() {
    let prose = "- An item\n  continued.\n  - A nested item\n    continued.\n\n    More of it.\n\n\
                 1. A numbered item\n\n   continued.\n10) Another.\n\n    More.\n\n**Bold** text.\n\
                 \n> A quote,\n> > nested.\n\n- A block:\n\n  ```rust\n      indented();\n  \
                 let fence = \"~~~ and ```\";\n  ```\n";
    let found = blocks(prose);
    assert_eq!(found.len(), 1, "one fenced block");
    assert!(found.iter().all(|block| block.text.contains("~~~ and ```")), "a string in a block");
    assert_eq!(list_marker("- item"), Some((1, 1)));
    assert_eq!(list_marker("12.   item"), Some((3, 3)));
    assert_eq!(list_marker("1)      item"), Some((2, 6)), "six spaces: the prose check rejects it");
    assert_eq!(list_marker("-"), Some((1, 1)), "an empty item");
    assert_eq!(list_marker("**bold**"), None);
    assert_eq!(list_marker("---"), None);
    assert_eq!(list_marker("2026 was"), None);
    assert_eq!(list_marker("123456789. item"), Some((10, 1)), "nine digits");
    assert_eq!(list_marker("1234567890. item"), None, "ten digits make a paragraph");
    assert!(!holds_raw_html("A `<path>`, a < b and x <= y."), "code spans and comparisons");
}

/// A tree of two crates whose modules are reached, gated, renamed by `#[path]` or orphaned.
fn planted_module_tree(root: &Path) -> Scratch {
    let tree = Scratch(root.join("target").join(format!("style-guide-modules-{}", process::id())));
    let files = [
        (
            "crates/a/src/lib.rs",
            "mod b;\nmod c;\n#[path = \"x.rs\"]\nmod hidden;\n#[cfg(any())]\nmod gated;\n\
             #[cfg(test)]\nmod tested;\n#[cfg_attr(all(), cfg(any()))]\nmod attr_gated;\n\
             mod inner_gated;\n#[cfg_attr(all(), path = \"x.rs\")]\nmod attr_path;\n",
        ),
        ("crates/a/src/b.rs", "mod d;\nmod lib;\n"),
        ("crates/a/src/b/lib.rs", "mod sibling;\n"),
        ("crates/a/src/b/sibling.rs", ""),
        ("crates/a/src/gated.rs", ""),
        ("crates/a/src/attr_gated.rs", ""),
        ("crates/a/src/inner_gated.rs", "#![cfg(any())]\n"),
        ("crates/a/src/tested.rs", ""),
        ("crates/a/src/b/d.rs", ""),
        ("crates/a/src/c/mod.rs", ""),
        ("crates/a/src/x.rs", ""),
        ("crates/a/src/orphan.rs", ""),
        ("crates/b/src/lib.rs", "mod orphan;\n"),
    ];
    for (relative, text) in files {
        let path = tree.0.join(relative);
        fs::create_dir_all(path.parent().expect("a file has a parent"))
            .expect("target/ is writable");
        fs::write(&path, text).expect("target/ is writable");
    }
    tree
}

/// A clean example with one non-trivial function, so that `tidy_problems` has a function.
fn counting_block() -> Block {
    let lines = [
        "/// The sum of a few values.",
        "pub fn total(values: &[f64]) -> f64 {",
        "    assert!(!values.is_empty(), \"one value at least\");",
        "    assert!(values.len() < 8, \"a few values\");",
        "    let mut total = 0.0;",
        "    for value in values {",
        "        total += value;",
        "    }",
        "    total",
        "}",
    ];
    Block { text: lines.map(|line| format!("{line}\n")).concat(), ..block_with_label("rust") }
}

// Goal: the compiler path reports an example's own problems at the style guide's lines, beside
// the canary's: a line that rustfmt would change and a lint that clippy reports.
#[test]
fn compiler_problems_name_the_style_guide_line() {
    let root = xtask::workspace_root();
    let mut block = block_with_label("rust");
    block.text = "/// Documented.\npub fn  spaced() {}\n\npub fn undocumented() {}\n".to_owned();
    let problems = compiler_problems(&root, &[&block], "planted");
    let starts = |prefix: &str| problems.iter().any(|problem| problem.starts_with(prefix));
    assert!(starts("docs/TIGER_STYLE.md:8: not formatted"), "rustfmt's hunk: {problems:?}");
    assert!(starts("docs/TIGER_STYLE.md:11: warning[missing_docs]"), "clippy: {problems:?}");
    assert_eq!(problems.len(), 2, "nothing else, and nothing from the canary: {problems:?}");
    block.text = "/// Broken.\npub fn broken() -> u32 {\n    \"x\"\n}\n".to_owned();
    let broken = compiler_problems(&root, &[&block], "broken");
    let mismatched = "docs/TIGER_STYLE.md:10: error[E0308]: mismatched types";
    let says = broken.iter().any(|problem| problem.starts_with(mismatched));
    assert!(says, "a compile error at its line, not a canary failure: {broken:?}");
}

// Goal: a file counts as compiled only when a chain of `mod name;` from its crate's root reaches
// it, through `name.rs` or `name/mod.rs`; a file that no `mod` names, only `#[path]` or a false
// `cfg` does, or that sits beside a nested `lib.rs` that names it, is not.
#[test]
fn excerpt_files_must_be_compiled() {
    let root = xtask::workspace_root();
    let tree = planted_module_tree(&root);
    let compiled = [
        "crates/a/src/lib.rs",
        "crates/a/src/b.rs",
        "crates/a/src/b/d.rs",
        "crates/a/src/b/lib.rs",
        "crates/a/src/c/mod.rs",
        "crates/a/src/tested.rs",
        "crates/b/src/lib.rs",
    ];
    for reached in compiled {
        assert!(is_compiled(&tree.0, Path::new(reached)), "{reached} is compiled");
    }
    let not_compiled = [
        "crates/a/src/x.rs",
        "crates/a/src/orphan.rs",
        "crates/a/src/gated.rs",
        "crates/a/src/attr_gated.rs",
        "crates/a/src/inner_gated.rs",
        "crates/a/src/b/sibling.rs",
    ];
    for unreached in not_compiled {
        assert!(!is_compiled(&tree.0, Path::new(unreached)), "{unreached} is not compiled");
    }
    assert!(
        is_compiled(&root, Path::new("crates/kernels/src/update.rs")),
        "the real excerpt's file"
    );
    let orphan =
        Block { text: "fn a() {}\nfn b() {}\nfn c() {}\n".to_owned(), ..block_with_label("rust") };
    let problem = excerpt_problem(&tree.0, &orphan, "crates/a/src/orphan.rs");
    let says = "docs/TIGER_STYLE.md:7: no `mod` from its crate's root reaches the excerpt's file";
    assert!(problem.is_some_and(|report| report.starts_with(says)), "the orphan's report");
}

// Goal: a diagnostic in an example names the style guide's line; one in a file that the
// harness wrote names that file.
#[test]
fn diagnostics_name_their_place() {
    let block = block_with_label("rust");
    assert_eq!(place(&[&block], "src/line_00007.rs", 3), "docs/TIGER_STYLE.md:10");
    assert_eq!(place(&[&block], "src/lib.rs", 3), "the scratch crate's src/lib.rs:3");
}

fn block_with_label(fence_label: &str) -> Block {
    Block { line: 7, fence_label: fence_label.to_owned(), text: "fn a() {}\n".to_owned() }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// The fenced code blocks of `text`, in order. The reader accepts only a strict subset of
/// Markdown, in which it and `CommonMark` agree on what is code, and panics at any other line
/// with the fix: an opener is exactly three backticks and an info string, a closer is bare and
/// at its opener's indentation, and the prose rules of [`check_prose_line`] hold outside blocks.
/// A block inside a list item loses the item's indentation.
fn blocks(text: &str) -> Vec<Block> {
    let mut found = Vec::new();
    let mut open: Option<(Block, usize)> = None;
    let mut lists = Lists { items: Vec::new(), after_text: false };
    for (index, line) in text.lines().enumerate() {
        let number = u32::try_from(index + 1).expect("documents have < 2^32 lines");
        let odd_space = line.chars().find(|mark| mark.is_whitespace() && *mark != ' ');
        assert!(
            odd_space.is_none(),
            "{STYLE_GUIDE}:{number}: the white space {odd_space:?}, which Markdown may count as a \
             line break or as more columns than this reader does (a tab, a carriage return or a \
             no-break space); use only spaces and newlines"
        );
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let fence = fence_label(trimmed, number);
        open = match (open.take(), fence) {
            (Some((block, opener)), Some(rest)) => {
                lists.after_text = false;
                // The message is the report, which starts with the place, so it stays in
                // `assert!`, whose message is not prefixed as `assert_eq!`'s is.
                let at_opener = indent == opener;
                assert!(
                    at_opener,
                    "{STYLE_GUIDE}:{number}: close a code block with a bare `{FENCE}` at the \
                     indentation of its opener, which is {opener} spaces"
                );
                assert!(
                    rest.trim().is_empty(),
                    "{STYLE_GUIDE}:{number}: close a code block with a bare `{FENCE}` at the \
                     indentation of its opener, which is {opener} spaces"
                );
                found.push(block);
                None
            }
            (Some((mut block, opener)), None) => {
                block.text.push_str(dedent(line, opener, number));
                block.text.push('\n');
                Some((block, opener))
            }
            (None, fence_label) => {
                check_prose_line(trimmed, indent, &mut lists, number);
                lists.after_text &= fence_label.is_none();
                let opened = fence_label.map(|words| words.trim().to_owned());
                opened.map(|words| {
                    (Block { line: number, fence_label: words, text: String::new() }, indent)
                })
            }
        };
    }
    assert!(open.is_none(), "{STYLE_GUIDE}: the last code block is never closed");
    found
}

/// The info string of a fence that starts `trimmed`, or `None` if no fence starts it. A run of
/// four or more backticks closes only on as many, which this reader does not track: rejected.
fn fence_label(trimmed: &str, number: u32) -> Option<&str> {
    let fence_label = trimmed.strip_prefix(FENCE)?;
    assert!(
        !fence_label.starts_with('`'),
        "{STYLE_GUIDE}:{number}: a fence of more than three backticks; fence with exactly three"
    );
    assert!(
        !fence_label.contains('`'),
        "{STYLE_GUIDE}:{number}: a backtick after a fence makes the line prose with a code span \
         to a renderer; start a code block's line with `{FENCE}` and its language only"
    );
    Some(fence_label)
}

/// Panics at a line outside code blocks that Markdown might show as code: a line indented past
/// the content of its list item (an indented code block, whatever comes before it, and a fence
/// inside one), a quote indented past its marker, a fence the reader does not open (`~~~`, after
/// a list or quote marker, or inside prose), a list item whose text starts five or more
/// columns after its marker, and raw HTML.
/// List markers that the reader does not model are rejected too ([`check_list_marker`]).
fn check_prose_line(trimmed: &str, indent: usize, lists: &mut Lists, number: u32) {
    if trimmed.is_empty() {
        lists.after_text = false;
        return;
    }
    let code_advice = format!(
        "{STYLE_GUIDE}:{number}: Markdown may show this line as code, which would skip the gate"
    );
    check_list_marker(trimmed, indent, lists, &code_advice);
    let contents = &mut lists.items;
    let outer =
        contents.iter().rposition(|item| indent >= item.content).map_or(0, |position| position + 1);
    contents.truncate(outer);
    let content = contents.last().map_or(0, |item| item.content);
    assert!(
        indent <= content,
        "{code_advice}: it is indented past its list item's text, at column {content}; indent a \
         continuation as far as the item's text, and fence code with `{FENCE}`"
    );
    let quoted = unquoted(trimmed, &code_advice);
    let gap = list_marker(quoted).map_or(1, |(_, spaces)| spaces);
    assert!(
        gap <= LIST_GAP_MAX,
        "{code_advice}: a list item whose text starts {gap} columns after its marker begins \
         with code; leave one space after the marker"
    );
    let is_fence = trimmed.starts_with(FENCE);
    let holds_a_fence = trimmed.contains(FENCE) || trimmed.contains(TILDE_FENCE);
    assert!(
        is_fence || !holds_a_fence,
        "{code_advice}: a fence is not read here: a `{TILDE_FENCE}` fence, one after a list or \
         quote marker, or one inside prose. Open code blocks with `{FENCE}` at the start of \
         their own line, and describe fences in words"
    );
    assert!(
        is_fence
            || (trimmed.matches('`').count().is_multiple_of(2)
                && !trimmed.contains("\\`")
                && !trimmed.contains("``")),
        "{code_advice}: its backticks do not pair up, one is escaped or two touch, so a code span \
         may run across lines, not be one, or close elsewhere than the reader thinks; open and \
         close each code span on one line with single backticks"
    );
    assert!(
        !holds_raw_html(trimmed),
        "{code_advice}: raw HTML, which a renderer may show as code or as a block the reader \
         cannot follow; write Markdown, and put a `<` that starts no tag in a code span"
    );
    if !is_fence && quoted.len() == trimmed.len() {
        let ordered = trimmed.starts_with(|first: char| first.is_ascii_digit());
        let opened = list_marker(trimmed).map(|(marker, spaces)| ListItem {
            content: indent + marker + spaces,
            marker: indent,
            ordered,
        });
        contents.extend(opened);
    }
    // A heading counts as text too: that rejects more, and spares telling a heading from `#text`.
    lists.after_text = !is_fence;
}

/// The list items open at a line, and whether the line before it was paragraph text.
struct Lists {
    /// The open list items, innermost last.
    items: Vec<ListItem>,
    /// True if the previous line was paragraph text, which some list markers cannot interrupt.
    after_text: bool,
}

/// One open list item.
struct ListItem {
    /// The column at which the item's text starts.
    content: usize,
    /// The column of the item's marker.
    marker: usize,
    /// True for a numbered item.
    ordered: bool,
}

/// Panics at a list marker whose reading depends on more of `CommonMark` than the reader models,
/// so that it fails closed: a marker inside a quote, a line that is also a thematic break such as
/// `* * *`, an empty item anywhere, and, straight after any text, a numbered item other than 1
/// that continues no numbered list open at its indentation. `CommonMark` starts no list there,
/// so the reader's list column would be wrong.
fn check_list_marker(trimmed: &str, indent: usize, lists: &Lists, code_advice: &str) {
    let quoted = trimmed.trim_start_matches(['>', ' ']);
    let in_quote = quoted.len() != trimmed.len();
    assert!(
        !in_quote || list_marker(quoted).is_none(),
        "{code_advice}: a list inside a quote, which the reader does not follow; write the quote \
         as plain lines"
    );
    let Some((marker, _spaces)) = list_marker(trimmed) else { return };
    let marks: Vec<char> = trimmed.chars().filter(|mark| *mark != ' ').collect();
    let is_rule = marks.len() >= 3
        && marks.iter().all(|mark| matches!(mark, '-' | '*' | '_'))
        && marks.windows(2).all(|pair| pair.first() == pair.last());
    assert!(
        !is_rule,
        "{code_advice}: it reads as a thematic break and as a list item; write a heading"
    );
    let is_empty = trimmed.get(marker..).is_none_or(|text| text.trim().is_empty());
    assert!(
        !is_empty,
        "{code_advice}: an empty list item, whose text column CommonMark sets apart from the \
         reader's; give the item its text on the marker's line"
    );
    if !lists.after_text {
        return;
    }
    let number =
        trimmed.get(..marker.saturating_sub(1)).and_then(|digits| digits.parse::<u32>().ok());
    let continues = lists.items.iter().any(|item| item.ordered && item.marker == indent);
    let is_late_number = number.is_some_and(|value| value != 1) && !continues;
    assert!(
        !is_late_number,
        "{code_advice}: straight after text, a numbered item other than 1 starts no list in \
         CommonMark; put a blank line before it, or number the list from 1"
    );
}

/// `trimmed` without its quote markers, each with one optional space. Panics if the text of a
/// quote is indented, or if there are more markers than the reader follows.
fn unquoted<'a>(trimmed: &'a str, code_advice: &str) -> &'a str {
    let mut quoted = trimmed;
    for _ in 0..QUOTE_DEPTH_MAX {
        let Some(rest) = quoted.strip_prefix('>') else { break };
        quoted = rest.strip_prefix(' ').unwrap_or(rest);
        assert!(!quoted.starts_with(' '), "{code_advice}: indent no quote past its `>`");
    }
    assert!(
        !quoted.starts_with('>'),
        "{code_advice}: quotes nested deeper than {QUOTE_DEPTH_MAX}; nest them less"
    );
    quoted
}

/// True if `trimmed`, outside its code spans, holds a `<` that may start an HTML tag, comment or
/// declaration. A line whose backticks do not pair up is read as if none were code.
fn holds_raw_html(trimmed: &str) -> bool {
    let pairs = trimmed.matches('`').count().is_multiple_of(2) && !trimmed.contains("\\`");
    let prose =
        trimmed.split('`').enumerate().filter(|(index, _)| !pairs || index.is_multiple_of(2));
    let starts_tag = |piece: &str| {
        let after = piece.split('<').skip(1);
        after
            .filter_map(|rest| rest.chars().next())
            .any(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?'))
    };
    prose.map(|(_, piece)| piece).any(starts_tag)
}

/// The list marker that starts `trimmed`, as its width and the number of spaces after it, or
/// `None` if the line is no list item.
fn list_marker(trimmed: &str) -> Option<(usize, usize)> {
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > ORDERED_DIGITS_MAX {
        return None;
    }
    let after_digits = trimmed.get(digits..).unwrap_or_default();
    let marker = match digits {
        0 => usize::from(trimmed.starts_with(['-', '*', '+'])),
        _ => usize::from(after_digits.starts_with(['.', ')'])) * (digits + 1),
    };
    let rest = trimmed.get(marker..).filter(|_| marker > 0)?;
    let spaces = rest.chars().take_while(|character| *character == ' ').count();
    if spaces == 0 && !rest.is_empty() {
        return None;
    }
    Some((marker, spaces.max(1)))
}

/// `line` without the `indent` spaces of its fence. A blank line may be shorter.
fn dedent(line: &str, indent: usize, number: u32) -> &str {
    if line.trim().is_empty() {
        return "";
    }
    let prefix = " ".repeat(indent);
    assert!(!line.starts_with('\t'), "{STYLE_GUIDE}:{number}: indent code blocks with spaces");
    line.strip_prefix(prefix.as_str()).unwrap_or_else(|| {
        panic!("{STYLE_GUIDE}:{number}: indent each line of a code block as far as its fence")
    })
}

/// What the info string of `block` makes it, or what is wrong with the info string.
fn kind(block: &Block) -> Result<Kind<'_>, String> {
    let mut words = block.fence_label.split_whitespace();
    let language = words.next().unwrap_or_default();
    let markers: Vec<&str> = words.collect();
    let advice = format!(
        "{STYLE_GUIDE}:{}: code block info string `{}`: write `rust` for a complete example, or \
         `rust {EXCERPT}<path>` for a copy of real code under `{EXCERPT_ROOT}/`. No other \
         language is allowed: the gate would trust its block to hold no Rust. Describe it in \
         prose, or add the language to this test with a check of its own",
        block.line, block.fence_label
    );
    if language != "rust" {
        return Err(advice);
    }
    match markers.as_slice() {
        [] => Ok(Kind::Example),
        [marker] => match marker.strip_prefix(EXCERPT) {
            Some(path) if !path.is_empty() => Ok(Kind::Excerpt(path)),
            _ => Err(advice),
        },
        _ => Err(advice),
    }
}

/// The construct that an example may not use, if it uses one, found on tokens without
/// recursion: in any attribute, inner or outer, at any depth (so inside `cfg_attr` too),
/// `expect`, which silences a lint and which the expect budget does not count; `cfg`, whose item
/// the compiler drops unchecked, except a whole `#[cfg(test)]`, which `--all-targets` compiles;
/// and `rustfmt`, as in `rustfmt::skip`, which exempts it from formatting. Anywhere,
/// `macro_rules`: a macro's body is compiled only where it expands, and it can build attributes
/// that this scan does not see. Text that does not tokenize is left to the compiler.
fn forbidden_construct(text: &str) -> Option<&'static str> {
    let Ok(stream) = text.parse::<proc_macro2::TokenStream>() else {
        return Some("tokens");
    };
    // Each pending stream says whether it is inside an attribute, and whether it is the whole
    // of one, which may be `cfg(test)`.
    let mut pending = vec![(stream, false, false)];
    for _ in 0..TOKEN_GROUPS_MAX {
        let (group_stream, in_attribute, is_attribute) = pending.pop()?;
        if is_attribute && is_test_only(group_stream.clone()) {
            continue;
        }
        let mut after_hash = false;
        let extra_bans = if in_attribute { ATTRIBUTE_BANS.as_slice() } else { &[] };
        for tree in group_stream {
            match tree {
                proc_macro2::TokenTree::Ident(ident)
                    if banned_name(&ident, extra_bans).is_some() =>
                {
                    return banned_name(&ident, extra_bans);
                }
                proc_macro2::TokenTree::Punct(punct) if punct.as_char() == '#' => {
                    after_hash = true;
                    continue;
                }
                proc_macro2::TokenTree::Punct(punct) if punct.as_char() == '!' && after_hash => {
                    continue;
                }
                proc_macro2::TokenTree::Group(group) => {
                    let opens = after_hash && group.delimiter() == proc_macro2::Delimiter::Bracket;
                    pending.push((group.stream(), in_attribute || opens, opens));
                }
                proc_macro2::TokenTree::Literal(literal)
                    if in_attribute && doc_holds_code(&literal.to_string()) =>
                {
                    return Some("doctest");
                }
                proc_macro2::TokenTree::Ident(_)
                | proc_macro2::TokenTree::Punct(_)
                | proc_macro2::TokenTree::Literal(_) => {}
            }
            after_hash = false;
        }
    }
    panic!("an example holds more than {TOKEN_GROUPS_MAX} token groups");
}

/// True if the source text of a string literal in an attribute, such as a doc comment's
/// `" text"`, holds a code block that rustdoc would run as a doctest: a fence of backticks or
/// tildes, or a line indented four or more spaces, which also rejects four spaces after `///`.
/// A literal with an escape other than `\n` is read as holding code, since an escape can spell a
/// fence or a tab that this reading would not see.
fn doc_holds_code(literal: &str) -> bool {
    let escapes = ["\\x", "\\u", "\\t", "\\r", "\\\\"];
    if escapes.iter().any(|escape| literal.contains(escape)) {
        return true;
    }
    let text = literal.replace("\\n", "\n");
    let fenced = text.contains(FENCE) || text.contains(TILDE_FENCE);
    let indented = text.lines().any(|line| {
        let unquoted = line.trim_start_matches(['"', 'r', '#']);
        unquoted.starts_with("    ") && !unquoted.trim().is_empty()
    });
    fenced || indented
}

/// The forbidden name that `ident` is: an [`ANYWHERE_BANS`] word anywhere, or a word of
/// `extra_bans`, which inside an attribute are the [`ATTRIBUTE_BANS`].
fn banned_name(ident: &proc_macro2::Ident, extra_bans: &[&'static str]) -> Option<&'static str> {
    extra_bans.iter().chain(&ANYWHERE_BANS).find(|name| is_named(ident, name)).copied()
}

/// True if an attribute's tokens are exactly `cfg(test)`.
fn is_test_only(attribute: proc_macro2::TokenStream) -> bool {
    let trees: Vec<proc_macro2::TokenTree> = attribute.into_iter().collect();
    let is_test = |tree: &proc_macro2::TokenTree| match tree {
        proc_macro2::TokenTree::Group(group) => group.stream().to_string() == "test",
        proc_macro2::TokenTree::Ident(_)
        | proc_macro2::TokenTree::Punct(_)
        | proc_macro2::TokenTree::Literal(_) => false,
    };
    let is_condition = |tree: &proc_macro2::TokenTree| match tree {
        proc_macro2::TokenTree::Ident(ident) => is_named(ident, "cfg"),
        proc_macro2::TokenTree::Group(_)
        | proc_macro2::TokenTree::Punct(_)
        | proc_macro2::TokenTree::Literal(_) => false,
    };
    trees.len() == 2 && trees.first().is_some_and(is_condition) && trees.last().is_some_and(is_test)
}

/// True for the identifier `name`, raw or not.
fn is_named(ident: &proc_macro2::Ident, name: &str) -> bool {
    let text = ident.to_string();
    text.strip_prefix("r#").unwrap_or(&text) == name
}

/// The problem with an example that uses a forbidden construct, if it uses one.
fn attribute_problem(block: &Block) -> Option<String> {
    let name = forbidden_construct(&block.text)?;
    let reason = match name {
        "expect" => "it silences a lint, and the expect budget does not count examples",
        "cfg" => "the compiler drops an item that is configured out unchecked",
        "rustfmt" | "rustfmt_skip" => "it exempts the item from formatting",
        "tokens" => "its text does not tokenize, so the scan cannot read it",
        "doctest" => "a code block in a doc comment is a doctest, which the gate does not compile",
        "concat" => "it builds an attribute's text, which the scan does not read",
        "path" | "include" | "include_str" | "include_bytes" => {
            "it pulls in a file's text, which the scan does not read"
        }
        _ => "a macro's body is compiled only where it expands, and may build hidden attributes",
    };
    Some(format!(
        "{STYLE_GUIDE}:{}: this example uses `{name}`: {reason}. Show code that needs none",
        block.line
    ))
}

/// True if a `mod` chain from the root of the crate that holds `relative` (`src/lib.rs` or
/// `src/main.rs`) reaches it, so that the compiler builds it. Only `mod name;` without `#[path]`
/// is followed, to `name.rs` or `name/mod.rs`, with no `cfg_attr`, which may set a path, and
/// neither it nor the file may be gated ([`is_gated`]); a file reached otherwise reads as not
/// compiled. Only the crate's own roots and `mod.rs` files own their directory; a nested
/// `lib.rs` or `main.rs` is an ordinary module file.
fn is_compiled(root: &Path, relative: &Path) -> bool {
    let crate_dir: PathBuf = relative.components().take(2).collect();
    let roots = ["src/lib.rs", "src/main.rs"].map(|file| crate_dir.join(file));
    let mut pending: Vec<PathBuf> =
        roots.iter().filter(|file| root.join(file).is_file()).cloned().collect();
    for _ in 0..MODULE_FILES_MAX {
        let Some(file) = pending.pop() else {
            return false;
        };
        let text = read(&root.join(&file));
        let parsed = syn::parse_file(&text)
            .unwrap_or_else(|error| panic!("{} does not parse: {error}", file.display()));
        if is_gated(&parsed.attrs) {
            continue;
        }
        if file == relative {
            return true;
        }
        let is_root =
            roots.contains(&file) || file.file_name().is_some_and(|name| name == "mod.rs");
        let parent = file.parent().unwrap_or(&crate_dir).to_path_buf();
        let directory =
            if is_root { parent } else { parent.join(file.file_stem().unwrap_or_default()) };
        for item in &parsed.items {
            let syn::Item::Mod(module) = item else { continue };
            let has_path = module.attrs.iter().any(|attribute| attribute.path().is_ident("path"));
            let has_conditional_attribute =
                module.attrs.iter().any(|attribute| attribute.path().is_ident("cfg_attr"));
            if module.content.is_some()
                || has_path
                || has_conditional_attribute
                || is_gated(&module.attrs)
            {
                continue;
            }
            let name = module.ident.to_string();
            let candidates =
                [directory.join(format!("{name}.rs")), directory.join(&name).join("mod.rs")];
            pending
                .extend(candidates.into_iter().filter(|candidate| root.join(candidate).is_file()));
        }
    }
    panic!("the crate of {} holds more than {MODULE_FILES_MAX} module files", relative.display());
}
/// True if `attributes` may switch their item off: a `cfg` other than `cfg(test)`, which
/// `--all-targets` compiles, or a `cfg_attr` that applies a `cfg`.
fn is_gated(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let syn::Meta::List(list) = &attribute.meta else { return false };
        let applies_condition = list.tokens.clone().into_iter().any(
            |tree| matches!(tree, proc_macro2::TokenTree::Ident(ident) if is_named(&ident, "cfg")),
        );
        let path = attribute.path();
        let is_test = list.tokens.to_string() == "test";
        (path.is_ident("cfg") && !is_test) || (path.is_ident("cfg_attr") && applies_condition)
    })
}

/// Why `block` is not a copy of consecutive whole lines of the file at `path`, if it is not.
fn excerpt_problem(root: &Path, block: &Block, path: &str) -> Option<String> {
    let place = format!("{STYLE_GUIDE}:{}", block.line);
    let relative = Path::new(path);
    let is_inside = relative.components().all(|part| matches!(part, Component::Normal(_)));
    let is_rust = relative.extension().is_some_and(|extension| extension == "rs");
    let is_crate_source = relative.starts_with(EXCERPT_ROOT) && tidy::is_walked(root, relative);
    if !is_inside || !is_rust || !is_crate_source {
        return Some(format!(
            "{place}: the excerpt's file {path} must be a `.rs` file under `{EXCERPT_ROOT}/` that \
             the gate checks, so that the copy passes the gate too; name the file relative to \
             the root"
        ));
    }
    let source = match fs::read_to_string(root.join(path)) {
        Ok(source) => source,
        Err(error) => {
            return Some(format!("{place}: cannot read the excerpt's file {path}: {error}"));
        }
    };
    if !is_compiled(root, relative) {
        return Some(format!(
            "{place}: no `mod` from its crate's root reaches the excerpt's file {path}, so the \
             compiler never builds it; copy code from a file that is compiled"
        ));
    }
    let wanted: Vec<&str> = block.text.lines().collect();
    let is_code = |line: &&&str| !line.trim().is_empty() && !line.trim_start().starts_with("//");
    let code_lines = wanted.iter().filter(is_code).count();
    if code_lines < EXCERPT_LINES_MIN {
        return Some(format!(
            "{place}: this excerpt holds {code_lines} lines of code; copy at least \
             {EXCERPT_LINES_MIN}, such as a whole item, or show the code as a `rust` example"
        ));
    }
    let lines: Vec<&str> = source.lines().collect();
    let is_copy = lines.windows(wanted.len()).any(|window| window == wanted.as_slice());
    (!is_copy).then(|| {
        format!(
            "{place}: this excerpt is not a copy of consecutive lines of {path}; copy the code \
             again, or change the code first"
        )
    })
}

/// The module that holds the example whose fence is on line `line`. The number is padded, so
/// that the modules sort by name in the order of their fences, as rustfmt orders them.
fn module_name(line: u32) -> String {
    format!("line_{line:05}")
}

/// Tidy's source rules on each example, filed in a nami crate; the assertion density of each
/// example on its own, which is stricter than the crate-wide average; and no `expect`.
fn tidy_problems(examples: &[&Block]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut stats = AssertionStats::zero();
    for block in examples {
        let virtual_path =
            Path::new(VIRTUAL_SOURCE).join(format!("{}.rs", module_name(block.line)));
        let (violations, block_stats) = tidy::check_rust_source(&virtual_path, &block.text);
        stats.add(block_stats);
        for violation in violations {
            let line = block.line + violation.line;
            problems.push(format!(
                "{STYLE_GUIDE}:{line}: error[{}]: {}",
                violation.rule, violation.message
            ));
        }
        if !block_stats.meets_density() {
            problems.push(format!(
                "{STYLE_GUIDE}:{}: this example holds {} assertions in {} non-trivial functions; \
                 average at least two",
                block.line, block_stats.assertions, block_stats.functions
            ));
        }
        problems.extend(attribute_problem(block));
    }
    assert!(stats.functions > 0, "the examples hold a function, so the density means something");
    problems
}

/// Formats and lints the examples in a scratch crate, and returns what fails.
fn compiler_problems(root: &Path, examples: &[&Block], label: &str) -> Vec<String> {
    let name = format!("style-guide-{label}-{}", process::id());
    let scratch = Scratch(root.join("target").join(name));
    write_crate(root, &scratch.0, examples);
    let mut problems = format_problems(root, &scratch.0, examples);
    problems.extend(clippy_problems(&scratch.0, examples));
    let names_a_place = |problem: &String| {
        problem.starts_with(STYLE_GUIDE) || problem.starts_with("the scratch crate's ")
    };
    assert!(problems.iter().all(names_a_place), "every problem names its place: {problems:?}");
    problems
}

/// Where the line `line` of the scratch crate's file `file` comes from: a line of the style
/// guide for an example, or the file itself for what the harness wrote.
fn place(examples: &[&Block], file: &str, line: u32) -> String {
    let found = examples.iter().find(|block| file == format!("src/{}.rs", module_name(block.line)));
    found.map_or_else(
        || format!("the scratch crate's {file}:{line}"),
        |block| format!("{STYLE_GUIDE}:{}", block.line + line),
    )
}

/// What `cargo fmt --check` would change in the examples, with the rustfmt of the nightly that
/// the checkout at `root` pins, as `just fmt-check` formats the code (ADR-0033). The canary is
/// unformatted and must be reported, so that a change in rustfmt's output cannot pass every
/// example silently.
fn format_problems(root: &Path, directory: &Path, examples: &[&Block]) -> Vec<String> {
    let nightly = pinned_nightly(root).expect("the checkout pins a nightly");
    let toolchain = toolchain_argument(&nightly);
    let format = cargo(directory, &[toolchain.as_str(), "fmt", "--check"]);
    let stdout = String::from_utf8(format.stdout).expect("rustfmt writes UTF-8");
    let prefix = format!("Diff in {}/", directory.display());
    let mut canary_fired = false;
    let mut problems = Vec::new();
    for chunk in stdout.split(prefix.as_str()).skip(1) {
        let (heading, hunk) = chunk.split_once('\n').unwrap_or((chunk, ""));
        let parsed = heading.strip_suffix(':').and_then(|rest| rest.rsplit_once(':'));
        let (file, digits) = parsed.unwrap_or_else(|| panic!("rustfmt's heading `{heading}`"));
        let line = digits.parse().unwrap_or_else(|_| panic!("rustfmt's line number `{digits}`"));
        if file == format!("src/{CANARY}.rs") {
            canary_fired = true;
        } else {
            let place = place(examples, file, line);
            problems.push(format!(
                "{place}: not formatted; from this line, rustfmt would change it so (- is the \
                 block, + what to write):\n{hunk}"
            ));
        }
    }
    if !canary_fired {
        // The formatter reports nothing when an example does not parse: say so at the examples.
        let stderr = String::from_utf8_lossy(&format.stderr);
        assert!(!stderr.trim().is_empty(), "rustfmt must report the canary; it said: {stdout}");
        problems.push(format!("{STYLE_GUIDE}: rustfmt cannot read the examples:\n{stderr}"));
    }
    assert!(!format.status.success(), "rustfmt fails on the canary");
    problems
}

/// What clippy reports on the examples. The canary must fire `missing_docs` and nothing else,
/// so that a change in cargo's output cannot pass every example silently.
fn clippy_problems(directory: &Path, examples: &[&Block]) -> Vec<String> {
    let clippy = cargo(
        directory,
        &["clippy", "--all-targets", "--locked", "--offline", "--quiet", "--message-format=json"],
    );
    let stdout = String::from_utf8(clippy.stdout).expect("cargo writes UTF-8 JSON");
    let mut diagnostics: Vec<Diagnostic> = stdout.lines().filter_map(diagnostic).collect();
    // `--all-targets` lints the library twice, once as its test target.
    diagnostics.sort();
    diagnostics.dedup();
    let canary_file = format!("src/{CANARY}.rs");
    let problems: Vec<String> = diagnostics
        .iter()
        .filter(|found| found.file != canary_file)
        .map(|found| found.problem(examples))
        .collect();
    // An error in an example can stop the build before the canary's lint runs: report the
    // examples' problems first, and hold the canary to firing only when there are none.
    if !problems.is_empty() {
        return problems;
    }
    let canary = diagnostics.iter().filter(|found| found.file == canary_file);
    let canary_fired = canary.clone().any(|found| found.code.as_deref() == Some("missing_docs"));
    let stderr = String::from_utf8_lossy(&clippy.stderr);
    assert!(canary_fired, "the canary must fire `missing_docs`; cargo said: {stderr}{stdout}");
    assert_eq!(canary.count(), 1, "the canary fires `missing_docs` and nothing else");
    assert!(clippy.status.success(), "clippy failed: {stderr}");
    problems
}

/// Runs cargo in `directory` with `arguments`, outside the caller's `RUSTFLAGS`.
fn cargo(directory: &Path, arguments: &[&str]) -> Output {
    assert!(directory.join("Cargo.toml").is_file(), "cargo runs in the scratch crate");
    Command::new("cargo")
        .args(arguments)
        .current_dir(directory)
        .env("CARGO_TARGET_DIR", directory.join("target"))
        .env_remove("RUSTFLAGS")
        .output()
        .expect("cargo runs")
}

/// Writes the scratch crate: a manifest with the root's lint tables, a lockfile for `--locked`,
/// the root's `clippy.toml` and `rustfmt.toml`, and a library with one public module per example
/// and the canary.
fn write_crate(root: &Path, directory: &Path, examples: &[&Block]) {
    let manifest = read(&root.join("Cargo.toml"));
    if directory.exists() {
        fs::remove_dir_all(directory).expect("a stale scratch crate is removable");
    }
    fs::create_dir_all(directory.join("src")).expect("target/ is writable");
    let package = section(&manifest, "[workspace.package]");
    let setting = |key: &str| {
        let prefix = format!("{key} = ");
        let value = package.iter().find_map(|line| line.strip_prefix(prefix.as_str()));
        value.unwrap_or_else(|| panic!("[workspace.package] sets {key}")).to_owned()
    };
    let (edition, rust_version) = (setting("edition"), setting("rust-version"));
    let lint_tables: Vec<String> = LINT_TABLES
        .iter()
        .map(|table| {
            let lines = section(&manifest, &format!("[workspace.lints.{table}]"));
            format!("\n[lints.{table}]\n{}\n", lines.join("\n"))
        })
        .collect();
    let crate_manifest = format!(
        "[package]\nname = \"style-guide-examples\"\nversion = \"0.0.0\"\nedition = {edition}\n\
         rust-version = {rust_version}\npublish = false\n\n\
         # Not a member of the nami workspace.\n[workspace]\n{}",
        lint_tables.concat()
    );
    let lockfile =
        "version = 4\n\n[[package]]\nname = \"style-guide-examples\"\nversion = \"0.0.0\"\n";
    let mut library = vec![format!(
        "//! The code blocks of `{STYLE_GUIDE}`.\n\n/// A planted violation.\npub mod {CANARY};\n"
    )];
    let mut files = vec![(format!("src/{CANARY}.rs"), CANARY_TEXT.to_owned())];
    for block in examples {
        let name = module_name(block.line);
        library
            .push(format!("/// The block at `{STYLE_GUIDE}:{}`.\npub mod {name};\n", block.line));
        files.push((format!("src/{name}.rs"), block.text.clone()));
    }
    files.push(("src/lib.rs".to_owned(), library.concat()));
    files.push(("Cargo.toml".to_owned(), crate_manifest));
    files.push(("Cargo.lock".to_owned(), lockfile.to_owned()));
    for configuration in ["clippy.toml", "rustfmt.toml"] {
        files.push((configuration.to_owned(), read(&root.join(configuration))));
    }
    for (relative, text) in files {
        fs::write(directory.join(relative), text).expect("the scratch crate is writable");
    }
    assert!(directory.join("src/lib.rs").is_file(), "the scratch crate has its library");
}

/// The lines of the manifest section that `header` opens, up to the next section.
fn section<'a>(manifest: &'a str, header: &str) -> Vec<&'a str> {
    let mut lines = manifest.lines().skip_while(|line| line.trim() != header);
    assert!(lines.next().is_some(), "Cargo.toml has no {header} section");
    lines.take_while(|line| !line.starts_with('[')).collect()
}

/// The diagnostic in one line of cargo's JSON output, if the line holds a compiler message that
/// is not a summary ([`is_summary`]), which has neither a primary span nor a code. Any other
/// message without a primary span is kept, at [`NO_SPAN`]. Every line of the
/// output must be JSON, so that nothing is dropped unread.
fn diagnostic(output_line: &str) -> Option<Diagnostic> {
    let value = json::parse(output_line).unwrap_or_else(|_| {
        panic!("cargo's JSON output holds a line that is not JSON: {output_line}")
    });
    if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
        return None;
    }
    let message = value.get("message").expect("a compiler message holds its message");
    let code = message.get("code").and_then(|code| code.get("code")).and_then(Value::as_str);
    let spans = message.get("spans").and_then(Value::as_array).unwrap_or_default();
    let primary =
        spans.iter().find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true));
    let text = |key: &str| message.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    if primary.is_none() && code.is_none() && is_summary(&text("level"), &text("message")) {
        return None;
    }
    let file = primary.and_then(|span| span.get("file_name")).and_then(Value::as_str);
    let line = primary.and_then(|span| match span.get("line_start") {
        Some(Value::Number(number)) => number.parse().ok(),
        _ => None,
    });
    Some(Diagnostic {
        code: code.map(str::to_owned),
        file: file.unwrap_or(NO_SPAN).to_owned(),
        line: line.unwrap_or(0),
        level: text("level"),
        message: text("message"),
    })
}

/// True for rustc's summary of a build: "2 warnings emitted", "aborting due to 1 previous
/// error", or a `failure-note` such as "For more information about this error, try ...".
fn is_summary(level: &str, message: &str) -> bool {
    let counts_warnings =
        message.ends_with(" warning emitted") || message.ends_with(" warnings emitted");
    level == "failure-note" || message.starts_with("aborting due to ") || counts_warnings
}

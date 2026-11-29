//! The code blocks of the style guide pass the same gate as the code (ADR-0013).
//!
//! An example that breaks the rule beside it teaches the opposite of the rule. Every code block
//! in `docs/TIGER_STYLE.md` is fenced with backticks and names its language. A `rust` block is
//! one of two kinds:
//!
//! - a complete example, with nothing after `rust`: it becomes a module of a scratch crate under
//!   the root's lint tables, `clippy.toml` and `rustfmt.toml`. It must be formatted, compile
//!   with no diagnostic from clippy, and pass tidy's source rules as a file of a nami crate;
//! - `rust excerpt=<path>`: a copy of at least three lines of a source file under `crates/`,
//!   which must equal consecutive lines of that file. The file passes the gate in the tree.
//!
//! A planted canary module proves that the output of both tools is read: clippy must report
//! `missing_docs` in it, and rustfmt that it is not formatted. Tidy's part is proved by a test on
//! a planted block. Every problem names the style guide's line.
//!
//! Beyond the code's own gate, each example averages two assertions per non-trivial function on
//! its own, and none may use `expect` to silence a lint, because the expect budget does not
//! count examples. Rejected, so that a `rust` block cannot be mislabelled or hidden: an info
//! string whose first word could read as Rust (`rs`, `Rust`, `rust,ignore`, a rustdoc word
//! such as `ignore`, `ignore-<target>` or `edition2021`) unless it is exactly `rust`, an
//! unknown marker, and code that the reader would not see: a `~~~` fence, a fence after a list
//! or quote marker or inside prose, an indented code block and an HTML code element.
//!
//! What is not seen: a block labelled with another language, such as `text`, is trusted to hold
//! no Rust; an excerpt is not compiled on its own, only its file is; the rules for
//! `crates/kernels` alone do not apply, and the scratch crate links `std`; the dylint lints
//! (`nami_recursion`, `nami_float_reduction`) do not run on the scratch crate.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use xtask::json::{self, Value};
use xtask::tidy::{self, AssertionStats};

/// The style guide, relative to the root.
const STYLE_GUIDE: &str = "docs/TIGER_STYLE.md";

/// The fence of a code block.
const FENCE: &str = "```";

/// The other fence of `CommonMark`, which the style guide does not use.
const TILDE_FENCE: &str = "~~~";

/// Words of rustdoc's info strings, which rustdoc reads as Rust even alone. The style guide
/// writes none of them: a block names one of this test's kinds instead. `ignore-<target>` is
/// matched by its prefix.
const RUSTDOC_WORDS: [&str; 6] =
    ["ignore", "no_run", "should_panic", "compile_fail", "test_harness", "standalone_crate"];

/// Upper bound on token groups visited in one example.
const TOKEN_GROUPS_MAX: u32 = 100_000;

/// The marker of a block that copies real code, followed by the file's path.
const EXCERPT: &str = "excerpt=";

/// Where an excerpt's file lives: the sources of the nami crates, which the gate checks.
const EXCERPT_ROOT: &str = "crates";

/// Columns past its container's content from which a line after a blank line is code.
const INDENTED_CODE_COLUMNS: usize = 4;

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
    info: String,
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
    /// A block in another language.
    Other,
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
        // A leftover directory below `target/` is harmless, so a failed removal is ignored.
        let _removed = fs::remove_dir_all(&self.0);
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
            Ok(Kind::Other) => {}
            Err(problem) => problems.push(problem),
        }
    }
    let excerpts = blocks.iter().filter(|block| matches!(kind(block), Ok(Kind::Excerpt(_))));
    assert!(excerpts.count() > 0, "{STYLE_GUIDE} shows real code, so it has an excerpt block");
    assert!(!examples.is_empty(), "{STYLE_GUIDE} has complete examples to compile");
    problems.extend(tidy_problems(&examples));
    problems.extend(compiler_problems(&root, &examples));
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
        Block { line: 3, info: "rust".to_owned(), text: "fn a() {}\n".to_owned() },
        Block {
            line: 9,
            info: "rust excerpt=crates/a.rs".to_owned(),
            text: "let x = 1;\n\n    nested();\n".to_owned(),
        },
        Block { line: 15, info: "toml".to_owned(), text: "[a]\n".to_owned() },
    ];
    assert_eq!(found, expected);
    let kinds: Vec<Kind<'_>> = found.iter().map(|block| kind(block).expect("valid")).collect();
    assert_eq!(kinds, [Kind::Example, Kind::Excerpt("crates/a.rs"), Kind::Other]);
}

// Goal: an info string that hides Rust from the gate, or names an unknown marker, is reported
// with the forms to use instead.
#[test]
fn unknown_info_strings_are_reported() {
    let rejected = [
        "",
        "rs",
        "RS",
        "Rs",
        "rs,ignore",
        "rust,ignore",
        "Rust",
        "{.rust}",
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
    for info in rejected {
        let problem = kind(&block_with_info(info)).expect_err(info);
        assert!(problem.starts_with("docs/TIGER_STYLE.md:7: "), "{info}: {problem}");
        let says = problem.contains("`rust excerpt=<path>`");
        assert!(says, "{info}: says what to write: {problem}");
    }
    assert_eq!(kind(&block_with_info("text")), Ok(Kind::Other), "other languages are allowed");
}

// Goal: an excerpt passes only when it equals consecutive whole lines of its file.
#[test]
fn excerpts_must_equal_their_source() {
    let root = xtask::workspace_root();
    let source = read(&root.join("crates/kernels/src/update.rs"));
    let lines: Vec<&str> = source.lines().collect();
    let function = lines.iter().position(|line| line.starts_with("pub fn update_pencil"));
    let function = function.expect("update.rs defines update_pencil");
    let copied =
        lines.iter().skip(function).take(3).fold(String::new(), |text, line| text + line + "\n");
    let mut block = block_with_info("rust excerpt=crates/kernels/src/update.rs");
    block.text = copied;
    assert_eq!(excerpt_problem(&root, &block, "crates/kernels/src/update.rs"), None);
    block.text = block.text.replacen("assert_eq!", "assert!", 1);
    let drifted = excerpt_problem(&root, &block, "crates/kernels/src/update.rs");
    assert!(drifted.is_some_and(|problem| problem.contains("is not a copy")), "a changed line");
    let short = Block { text: "}\n\n}\n".to_owned(), ..block_with_info("rust") };
    let too_short = excerpt_problem(&root, &short, "crates/kernels/src/update.rs");
    assert!(
        too_short.is_some_and(|problem| problem.contains("holds 2 lines")),
        "a lone closing brace"
    );
    let missing = excerpt_problem(&root, &block, "crates/kernels/src/no_such_file.rs");
    assert!(missing.is_some_and(|problem| problem.contains("cannot read")), "a missing file");
    for unchecked in
        ["xtask/fixtures/tidy/usize.fail.rs", "xtask/src/main.rs", "../x.rs", "/x.rs", "README.md"]
    {
        let problem = excerpt_problem(&root, &block, unchecked);
        let says = problem.is_some_and(|problem| problem.contains("that the gate checks"));
        assert!(says, "{unchecked} is not a file that the gate checks");
    }
}

// Goal: tidy's source rules for a nami crate reach the examples, and each problem names the
// style guide's line: the fence's line plus the line in the block.
#[test]
fn tidy_problems_name_the_style_guide_line() {
    let mut block = block_with_info("rust");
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
    let usize_problem = problems.iter().find(|problem| problem.contains("error[usize]"));
    let usize_problem =
        usize_problem.unwrap_or_else(|| panic!("`usize` is reported: {problems:?}"));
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

// Goal: an example that silences a lint with `expect`, in any attribute form, is reported,
// because the expect budget does not count the examples; the word elsewhere is not.
#[test]
fn examples_that_silence_a_lint_are_reported() {
    let silenced = [
        "#[expect(missing_docs, reason = \"r\")]\npub fn f() {}\n",
        "#![expect(missing_docs)]\n",
        "#[cfg_attr(all(), expect(missing_docs))]\npub fn f() {}\n",
        "/// Doc.\npub fn f() {\n    #[expect(unused_variables)]\n    let x = 1;\n}\n",
        "#[r#expect(missing_docs)]\npub fn f() {}\n",
    ];
    for text in silenced {
        assert!(silences_a_lint(text), "silenced: {text}");
        let block = Block { text: text.to_owned(), ..block_with_info("rust") };
        let problems = tidy_problems(&[&block, &counting_block()]);
        let says = "docs/TIGER_STYLE.md:7: this block silences a lint with `expect`";
        assert!(problems.iter().any(|problem| problem.starts_with(says)), "{problems:?}");
    }
    let clean = "/// Doc.\npub fn f(x: Option<u32>) -> u32 {\n    x.expect(\"some\")\n}\n";
    assert!(!silences_a_lint(clean), "a method named `expect` is no attribute");
    assert!(!silences_a_lint("#[should_panic(expected = \"x\")]\nfn f() {}\n"), "`expected`");
}

// Goal: a fence that the reader would not open hides its code from the gate, so it is rejected
// with the fix: a tilde fence, one after a list or quote marker, and one inside prose.
#[test]
fn unread_fences_are_rejected() {
    let unread = [
        "~~~rust\nfn a() {}\n~~~\n",
        "- ```rust\nfn a() {}\n```\n",
        "1. ~~~rust\nfn a() {}\n~~~\n",
        "> ```rust\n> fn a() {}\n> ```\n",
        "Open a block with ``` and close it.\n",
    ];
    for text in unread {
        let payload = std::panic::catch_unwind(|| blocks(text)).expect_err(text);
        let message = payload.downcast_ref::<String>().map_or("", String::as_str);
        let expected = "docs/TIGER_STYLE.md:1: a fence is not read here";
        assert!(message.starts_with(expected), "{text}: {message}");
    }
    let inside = blocks("```rust\nlet fence = \"~~~\";\n```\n");
    assert_eq!(inside.len(), 1, "inside a block, a fence-like string is code");
}

// Goal: code that Markdown shows without a fence is rejected, at its line; list items and their
// continuations, however deep, are prose.
#[test]
fn unfenced_code_is_rejected() {
    let unfenced = [
        ("A paragraph.\n\n    fn a() {}\n", 3),
        ("- An item.\n\n      fn a() {}\n", 3),
        ("1. An item.\n   - A nested item.\n\n         fn a() {}\n", 4),
        ("Text <pre>fn a() {}</pre>\n", 1),
        ("<CODE>fn a() {}</CODE>\n", 1),
    ];
    for (text, line) in unfenced {
        let payload = std::panic::catch_unwind(|| blocks(text)).expect_err(text);
        let message = payload.downcast_ref::<String>().map_or("", String::as_str);
        let expected = format!("docs/TIGER_STYLE.md:{line}: Markdown shows this line as code");
        assert!(message.starts_with(&expected), "{text}: {message}");
    }
    let prose = "- An item\n  continued.\n  - A nested item\n    continued.\n\n    More of it.\n\n\
                 1. A numbered item\n\n   continued.\n10) Another.\n\n    More.\n\n**Bold** text.\n\
                 \n- A block:\n\n  ```rust\n      indented();\n  ```\n";
    assert_eq!(blocks(prose).len(), 1, "list items, their continuations and a fenced block");
    assert_eq!(list_marker_width("- item"), Some(2));
    assert_eq!(list_marker_width("12.   item"), Some(6));
    assert_eq!(list_marker_width("1)      item"), Some(3), "five spaces or more: code after one");
    assert_eq!(list_marker_width("**bold**"), None);
    assert_eq!(list_marker_width("---"), None);
    assert_eq!(list_marker_width("2026 was"), None);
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
    Block { text: lines.map(|line| format!("{line}\n")).concat(), ..block_with_info("rust") }
}

// Goal: a diagnostic in an example names the style guide's line; one in a file that the
// harness wrote names that file.
#[test]
fn diagnostics_name_their_place() {
    let block = block_with_info("rust");
    assert_eq!(place(&[&block], "src/line_00007.rs", 3), "docs/TIGER_STYLE.md:10");
    assert_eq!(place(&[&block], "src/lib.rs", 3), "the scratch crate's src/lib.rs:3");
}

fn block_with_info(info: &str) -> Block {
    Block { line: 7, info: info.to_owned(), text: "fn a() {}\n".to_owned() }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// The fenced code blocks of `text`, in order. A fence may be indented, as inside a list item;
/// the block's lines lose that indentation. Code that Markdown shows without such a fence is
/// rejected first ([`assert_no_unfenced_code`]).
fn blocks(text: &str) -> Vec<Block> {
    assert_no_unfenced_code(text);
    let mut found = Vec::new();
    let mut open: Option<(Block, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let number = u32::try_from(index + 1).expect("documents have < 2^32 lines");
        let trimmed = line.trim_start();
        let holds_a_fence = line.contains(FENCE) || line.contains(TILDE_FENCE);
        let is_unread = open.is_none() && holds_a_fence && !trimmed.starts_with(FENCE);
        assert!(
            !is_unread,
            "{STYLE_GUIDE}:{number}: a fence is not read here, so its code would skip the gate: \
             a `{TILDE_FENCE}` fence, one after a list or quote marker, or one inside prose. Open \
             code blocks with `{FENCE}` at the start of their own line, indented under the list \
             item, and describe fences in words"
        );
        let fence = trimmed.strip_prefix(FENCE);
        open = match (open.take(), fence) {
            (None, None) => None,
            (None, Some(info)) => {
                let block =
                    Block { line: number, info: info.trim().to_owned(), text: String::new() };
                Some((block, line.len() - trimmed.len()))
            }
            (Some((block, _indent)), Some(rest)) => {
                assert!(rest.trim().is_empty(), "{STYLE_GUIDE}:{number}: a closing fence is bare");
                found.push(block);
                None
            }
            (Some((mut block, indent)), None) => {
                block.text.push_str(dedent(line, indent, number));
                block.text.push('\n');
                Some((block, indent))
            }
        };
    }
    assert!(open.is_none(), "{STYLE_GUIDE}: the last code block is never closed");
    found
}

/// Panics at a line, outside backtick fences, that Markdown would show as code: an indented code
/// block, which starts after a blank line at [`INDENTED_CODE_COLUMNS`] or more past the content
/// of its list item, or an HTML `<pre>` or `<code>` element. Its code would skip the gate.
fn assert_no_unfenced_code(text: &str) {
    let mut in_fence = false;
    let mut after_blank = true;
    let mut contents: Vec<usize> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let is_fence = trimmed.starts_with(FENCE);
        in_fence ^= is_fence;
        if in_fence || is_fence || trimmed.is_empty() {
            after_blank = trimmed.is_empty() && !in_fence;
            continue;
        }
        let indent = line.len() - trimmed.len();
        let outer = contents.iter().rposition(|content| indent >= *content).map_or(0, |at| at + 1);
        contents.truncate(outer);
        let content = contents.last().copied().unwrap_or(0);
        let lower = trimmed.to_lowercase();
        let is_html_code = lower.contains("<pre") || lower.contains("<code");
        let is_indented_code = after_blank && indent >= content + INDENTED_CODE_COLUMNS;
        assert!(
            !is_html_code && !is_indented_code,
            "{STYLE_GUIDE}:{}: Markdown shows this line as code without a fence, so its code would \
             skip the gate: an indented code block or an HTML code element. Fence code with \
             `{FENCE}` and name its language, or indent prose no further than its list item",
            index + 1
        );
        contents.extend(list_marker_width(trimmed).map(|width| indent + width));
        after_blank = false;
    }
}

/// The width of the list marker that starts `trimmed`, with the spaces after it: where the
/// item's content starts, counted from the marker. `None` if the line is no list item.
fn list_marker_width(trimmed: &str) -> Option<usize> {
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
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
    let gap = if (1..=INDENTED_CODE_COLUMNS).contains(&spaces) { spaces } else { 1 };
    Some(marker + gap)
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
    let mut words = block.info.split_whitespace();
    let language = words.next().unwrap_or_default();
    let markers: Vec<&str> = words.collect();
    let advice = format!(
        "{STYLE_GUIDE}:{}: code block info string `{}`: write `rust` for a complete example, \
         `rust {EXCERPT}<path>` for a copy of real code under `{EXCERPT_ROOT}/`, or another \
         language's name",
        block.line, block.info
    );
    if language.is_empty() || (reads_as_rust(language) && language != "rust") {
        return Err(advice);
    }
    if language != "rust" {
        return Ok(Kind::Other);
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

/// True if a renderer or rustdoc could read the first word of an info string as Rust: `rs` or
/// anything containing `rust`, in any case, or a rustdoc word, alone or before a comma.
fn reads_as_rust(language: &str) -> bool {
    assert!(!language.is_empty(), "an empty language is reported before this");
    let lower = language.to_lowercase();
    let words: Vec<&str> = lower.split(',').collect();
    let is_rustdoc_word = |word: &str| {
        RUSTDOC_WORDS.contains(&word)
            || word.starts_with("edition20")
            || word.starts_with("ignore-")
    };
    lower.contains("rust") || words.iter().any(|word| *word == "rs" || is_rustdoc_word(word))
}

/// True if the example has an `expect` attribute, as `#[expect(..)]`, `#![expect(..)]` or
/// inside `cfg_attr`: it would silence a lint, and the expect budget does not count examples.
fn silences_a_lint(text: &str) -> bool {
    let Ok(stream) = text.parse::<proc_macro2::TokenStream>() else {
        return false; // The compiler reports what does not tokenize.
    };
    let mut pending = vec![(stream, false)];
    for _ in 0..TOKEN_GROUPS_MAX {
        let Some((group_stream, in_attribute)) = pending.pop() else {
            return false;
        };
        let mut after_hash = false;
        for tree in group_stream {
            match tree {
                proc_macro2::TokenTree::Ident(ident) if in_attribute && is_expect(&ident) => {
                    return true;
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
                    pending.push((group.stream(), in_attribute || opens));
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

/// True for the identifier `expect`, raw or not.
fn is_expect(ident: &proc_macro2::Ident) -> bool {
    let name = ident.to_string();
    name.strip_prefix("r#").unwrap_or(&name) == "expect"
}

/// The problem with an example that silences a lint with `expect`, if it does.
fn expect_problem(block: &Block) -> Option<String> {
    silences_a_lint(&block.text).then(|| {
        format!(
            "{STYLE_GUIDE}:{}: this block silences a lint with `expect`; show code that needs no \
             suppression",
            block.line
        )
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
    let wanted: Vec<&str> = block.text.lines().collect();
    let code_lines = wanted.iter().filter(|line| !line.trim().is_empty()).count();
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
        problems.extend(expect_problem(block));
    }
    assert!(stats.functions > 0, "the examples hold a function, so the density means something");
    problems
}

/// Formats and lints the examples in a scratch crate, and returns what fails.
fn compiler_problems(root: &Path, examples: &[&Block]) -> Vec<String> {
    let scratch = Scratch(root.join("target").join(format!("style-guide-{}", std::process::id())));
    write_crate(root, &scratch.0, examples);
    let mut problems = format_problems(&scratch.0, examples);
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
    let block = examples.iter().find(|block| file == format!("src/{}.rs", module_name(block.line)));
    block.map_or_else(
        || format!("the scratch crate's {file}:{line}"),
        |block| format!("{STYLE_GUIDE}:{}", block.line + line),
    )
}

/// What `cargo fmt --check` would change in the examples. The canary is unformatted and must be
/// reported, so that a change in rustfmt's output cannot pass every example silently.
fn format_problems(directory: &Path, examples: &[&Block]) -> Vec<String> {
    let format = cargo(directory, &["fmt", "--check"]);
    let stdout = String::from_utf8(format.stdout).expect("rustfmt writes UTF-8");
    let prefix = format!("Diff in {}/", directory.display());
    let mut canary_fired = false;
    let mut problems = Vec::new();
    for chunk in stdout.split(prefix.as_str()).skip(1) {
        let (heading, hunk) = chunk.split_once('\n').unwrap_or((chunk, ""));
        let parsed = heading.strip_suffix(':').and_then(|rest| rest.rsplit_once(':'));
        let (file, line) = parsed.unwrap_or_else(|| panic!("rustfmt's heading `{heading}`"));
        let line = line.parse().unwrap_or_else(|_| panic!("rustfmt's line number `{line}`"));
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
    assert!(canary_fired, "rustfmt must report the canary; it said: {stdout}");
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
    let canary = diagnostics.iter().filter(|found| found.file == canary_file);
    let canary_fired = canary.clone().any(|found| found.code.as_deref() == Some("missing_docs"));
    assert!(
        canary_fired,
        "the canary must fire `missing_docs`; cargo said: {}{stdout}",
        String::from_utf8_lossy(&clippy.stderr)
    );
    assert_eq!(canary.count(), 1, "the canary fires `missing_docs` and nothing else");
    let problems: Vec<String> = diagnostics
        .iter()
        .filter(|found| found.file != canary_file)
        .map(|found| found.problem(examples))
        .collect();
    if problems.is_empty() {
        let stderr = String::from_utf8_lossy(&clippy.stderr);
        assert!(clippy.status.success(), "clippy failed: {stderr}");
    }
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
    let edition = section(&manifest, "[workspace.package]")
        .into_iter()
        .find_map(|line| line.strip_prefix("edition = "))
        .expect("[workspace.package] sets the edition");
    let lint_tables: Vec<String> = LINT_TABLES
        .iter()
        .map(|table| {
            let lines = section(&manifest, &format!("[workspace.lints.{table}]"));
            format!("\n[lints.{table}]\n{}\n", lines.join("\n"))
        })
        .collect();
    let crate_manifest = format!(
        "[package]\nname = \"style-guide-examples\"\nversion = \"0.0.0\"\nedition = {edition}\n\
         publish = false\n\n# Not a member of the nami workspace.\n[workspace]\n{}",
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
/// is not a summary. A summary, such as "2 warnings emitted", has neither a primary span nor a
/// code; any other message without a primary span is kept, at [`NO_SPAN`]. Every line of the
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
    if primary.is_none() && code.is_none() {
        return None;
    }
    let file = primary.and_then(|span| span.get("file_name")).and_then(Value::as_str);
    let line = primary.and_then(|span| match span.get("line_start") {
        Some(Value::Number(number)) => number.parse().ok(),
        _ => None,
    });
    let text = |key: &str| message.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    Some(Diagnostic {
        code: code.map(str::to_owned),
        file: file.unwrap_or(NO_SPAN).to_owned(),
        line: line.unwrap_or(0),
        level: text("level"),
        message: text("message"),
    })
}

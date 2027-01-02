//! Line-based rules.

use std::path::Path;

use super::Violation;

/// Debt markers that must not reach `main`. Built with `concat!` so this file passes its own check.
const DEBT_MARKERS: [&str; 3] = [concat!("TO", "DO"), concat!("FIX", "ME"), concat!("X", "XX")];

/// The attribute that marks a test function.
const TEST_ATTRIBUTE: &str = "#[test]";

/// Runs every line-based rule on one file.
pub(crate) fn check(path: &Path, text: &str) -> Vec<Violation> {
    let lines: Vec<&str> = text.lines().collect();
    let mut violations = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        let line_number = to_line_number(line_index);
        if DEBT_MARKERS.iter().any(|marker| line.contains(marker)) {
            let message = "debt marker in source; finish the work, or record it as a task in \
                           docs/exec-plans/ (TIGER_STYLE.md, Zero technical debt)";
            violations.push(Violation::new(path, line_number, "debt-marker", message));
        }
        let is_test = super::is_product(path) && line.trim() == TEST_ATTRIBUTE;
        if is_test && !has_goal_comment(&lines, line_index) {
            let message = "test without a goal comment; start it with `// Goal: ...` saying \
                           what it checks and how (TIGER_STYLE.md, Comments, docs and \
                           commits)";
            violations.push(Violation::new(path, line_number, "test-goal", message));
        }
    }
    violations.extend(comment_history(path, text));
    violations
}

/// The blocks of line comments of the Rust source `text`, doc comments included: each line with its
/// number and its text after the marker. `cross-ref` reads citations in them, which may wrap.
pub(crate) fn comment_passages(text: &str) -> Vec<Vec<(u32, &str)>> {
    let comments = line_comments(text);
    let blocks = comment_blocks(&comments);
    let passages: Vec<Vec<(u32, &str)>> = blocks
        .iter()
        .map(|block| block.iter().map(|comment| (comment.line, comment.content)).collect())
        .collect();
    assert!(passages.iter().all(|passage| !passage.is_empty()), "a block holds a comment");
    passages
}

/// What follows `#[` and any spaces in a comment that cargo-gamma reads as a directive.
const GAMMA_DIRECTIVE_STARTS: [&str; 3] = ["gamma::", "gamma(", "gamma]"];

/// The `//` comments of the Rust source `text` that cargo-gamma reads as directives
/// (ADR-20261204-1926), each with its line and its text without its delimiters and the spaces
/// around it, which cargo-gamma 0.8.0 strips as this does: every leading `/`, then `*`, then
/// `!`, and every trailing `/`, then `*` (`build_comment` in cargo-gamma-engine's
/// `src/parse/comment.rs`). So `//// #[gamma::skip(..)]`, which an editor writes when it
/// comments out a directive, and `//* #[gamma::skip(..)]` are directives too. A comment is one
/// when that text starts with `#[`, then, after any spaces, with `gamma::`, `gamma(` or
/// `gamma]` (`directive_source` in cargo-gamma-lib's `src/suppress/scan.rs`), whether code
/// comes before it on its line or not. A doc comment, `///` or `//!`, is never one.
pub(crate) fn gamma_comments(text: &str) -> Vec<(u32, &str)> {
    let mut found = Vec::new();
    for comment in line_comments(text) {
        let opened = comment.content.trim_start_matches('/').trim_start_matches('*');
        let closed = opened.trim_start_matches('!').trim_end_matches('/');
        let body = closed.trim_end_matches('*').trim();
        let inner = body.strip_prefix("#[").map(str::trim_start);
        let is_directive = comment.marker == "//"
            && inner.is_some_and(|after_bracket| {
                GAMMA_DIRECTIVE_STARTS.iter().any(|start| after_bracket.starts_with(start))
            });
        if is_directive {
            found.push((comment.line, body));
        }
    }
    let on_its_line = |&(line, body): &(u32, &str)| {
        let index = usize::try_from(line).ok().and_then(|number| number.checked_sub(1));
        index
            .and_then(|zero_based| text.lines().nth(zero_based))
            .is_some_and(|held| held.contains(body))
    };
    assert!(found.iter().all(on_its_line), "each directive comment is on its line");
    found
}

/// The id of the rule that comments hold no history.
const COMMENT_HISTORY: &str = "comment-history";

/// Files that `comment-history` skips: compiler test input, whose comments are part of the case.
const COMMENT_HISTORY_EXEMPT: &str = "lints/ui";

/// Reports every line of a comment block whose prose names an issue or pull request number
/// (`#<digits>`).
///
/// A block is a run of `//`, `///` or `//!` comments of one kind on consecutive lines, so a
/// code span that rustfmt wrapped over two lines is still one. Its prose is its text without code:
/// in a doc comment, the lines from a line that starts with three backticks to the next such
/// line, and each code span of a paragraph (`without_code_spans`). So `#1` in backticks, such as
/// a positional argument, is code and not history. A first line that names a fixture's virtual path
/// is no comment of the file, and is skipped.
fn comment_history(path: &Path, text: &str) -> Vec<Violation> {
    if path.starts_with(COMMENT_HISTORY_EXEMPT) {
        return Vec::new();
    }
    let comments = line_comments(text);
    let mut lines: Vec<u32> = Vec::new();
    for block in comment_blocks(&comments) {
        let (prose, starts) = block_prose(block);
        for offset in history_offsets(&prose) {
            let mut above = starts.iter().filter(|&&(start, _)| start <= offset);
            let &(_, line) = above.next_back().expect("a match lies in a line of prose");
            lines.push(line);
        }
    }
    lines.dedup();
    let line_count = u32::try_from(text.lines().count()).expect("fewer than 2^32 lines");
    assert!(lines.iter().all(|&line| line >= 1 && line <= line_count), "lines are in the file");
    let message = "history in a comment: an issue or pull request number; \
                   drop the reference and keep the reason. History goes in the commit message, \
                   a reason that outlives the change cites an ADR, and open work is a task \
                   (TIGER_STYLE.md, Comments, docs and commits)";
    let first = text.lines().next().unwrap_or_default();
    let skipped = (super::fixture_virtual_path(first).is_some()).then_some(1);
    let reported = lines.into_iter().filter(|&line| Some(line) != skipped);
    reported.map(|line| Violation::new(path, line, COMMENT_HISTORY, message)).collect()
}

/// One `//`, `///` or `//!` comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineComment<'text> {
    /// The 1-based line it is on.
    line: u32,
    /// The marker that opens it, which sets the block it can join: `//`, `///` or `//!`.
    marker: &'static str,
    /// Its text after the marker.
    content: &'text str,
    /// True if code comes before it on its line: such a comment starts a block of its own.
    trailing: bool,
}

/// Where the comment lexer is in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lexer {
    /// Code, where a comment or a literal can start.
    Code,
    /// Inside a string literal; `true` right after a backslash.
    Quoted(bool),
    /// Inside a raw string literal closed by a quote and this many `#`.
    Raw(usize),
    /// Inside a block comment at this depth.
    Block(u32),
}

/// Every line comment of the Rust source `text`, in order. String, character and raw string
/// literals and block comments are skipped, so `"//"` in a string starts no comment.
fn line_comments(text: &str) -> Vec<LineComment<'_>> {
    let bytes = text.as_bytes();
    let mut comments = Vec::new();
    let (mut state, mut line, mut line_has_code, mut resume) = (Lexer::Code, 1, false, 0);
    for (index, &byte) in bytes.iter().enumerate() {
        // A newline ends its line: no comment starts at it, and it is no code.
        if byte == b'\n' {
            (line, line_has_code) = (line + 1, false);
        }
        // No delimiter is inside a multi-byte character, so only character starts are read.
        if index < resume || !text.is_char_boundary(index) {
            continue;
        }
        let rest = &text[index..];
        (state, resume) = match state {
            Lexer::Code if rest.starts_with("//") => {
                let end = rest.find('\n').unwrap_or(rest.len());
                let comment = line_comment(&rest[..end], line);
                comments.push(LineComment { trailing: line_has_code, ..comment });
                (Lexer::Code, index + end)
            }
            Lexer::Code => {
                line_has_code |= !byte.is_ascii_whitespace();
                code_step(text, index)
            }
            Lexer::Quoted(escaped) => match byte {
                _ if escaped => (Lexer::Quoted(false), index),
                b'\\' => (Lexer::Quoted(true), index),
                // A closing quote is code, so a comment after it trails code.
                b'"' => {
                    line_has_code = true;
                    (Lexer::Code, index)
                }
                _ => (Lexer::Quoted(false), index),
            },
            Lexer::Raw(hashes) => {
                let closes = rest.strip_prefix('"').is_some_and(|after| {
                    after.bytes().take(hashes).filter(|&next| next == b'#').count() == hashes
                });
                // A raw string's closing quote and `#`s are code, as a plain string's quote is.
                line_has_code |= closes;
                if closes { (Lexer::Code, index + 1 + hashes) } else { (Lexer::Raw(hashes), index) }
            }
            Lexer::Block(depth) => block_step(rest, index, depth),
        };
        assert!(resume <= text.len(), "the lexer resumes inside the text, or at its end");
    }
    let mut pairs = comments.array_windows::<2>();
    assert!(
        pairs.all(|[earlier, later]| earlier.line < later.line),
        "at most one line comment per line, in order"
    );
    comments
}

/// The line comment `body`, which starts with `//`, on `line`, as if it stood on a line of its
/// own: the caller says whether code precedes it.
fn line_comment(body: &str, line: u32) -> LineComment<'_> {
    assert!(body.starts_with("//"), "a line comment starts with `//`");
    assert!(!body.contains('\n'), "a line comment is one line");
    let (marker, content) = if body.starts_with("///") && !body.starts_with("////") {
        ("///", &body[3..])
    } else if let Some(content) = body.strip_prefix("//!") {
        ("//!", content)
    } else {
        ("//", &body[2..])
    };
    LineComment { line, marker, content, trailing: false }
}

/// The lexer's state after the code byte at `index` of `text`, and the index it resumes at (one
/// at or before `index` reads on from the next byte): a literal or a block comment may start
/// there, and a character literal is skipped whole.
fn code_step(text: &str, index: usize) -> (Lexer, usize) {
    assert!(text.is_char_boundary(index), "a step starts at a character");
    assert!(index < text.len(), "a step starts at a character");
    let rest = &text[index..];
    let follows_word =
        text[..index].ends_with(|previous: char| previous.is_alphanumeric() || previous == '_');
    if rest.starts_with("/*") {
        return (Lexer::Block(1), index + 2);
    }
    if rest.starts_with('"') {
        return (Lexer::Quoted(false), index);
    }
    let before_raw = &text[..index];
    let prefixed = before_raw.strip_suffix('b').or_else(|| before_raw.strip_suffix('c'));
    let raw_start = prefixed.map_or(!follows_word, |before| {
        !before.ends_with(|previous: char| previous.is_alphanumeric() || previous == '_')
    });
    if let Some(after) = rest.strip_prefix('r')
        && raw_start
    {
        let hashes = after.len() - after.trim_start_matches('#').len();
        if after[hashes..].starts_with('"') {
            return (Lexer::Raw(hashes), index + 2 + hashes);
        }
    }
    if let Some(after) = rest.strip_prefix('\'') {
        // A character literal, not a lifetime: `'x'`, or an escape such as `'\''` or `'\u{7f}'`.
        let closing = if after.starts_with('\\') {
            after.get(2..).and_then(|tail| tail.find('\'')).map(|position| position + 2)
        } else {
            after
                .chars()
                .next()
                .map(char::len_utf8)
                .filter(|&width| after[width..].starts_with('\''))
        };
        if let Some(close) = closing {
            return (Lexer::Code, index + 1 + close + 1);
        }
    }
    (Lexer::Code, index)
}

/// The lexer's state after the byte at `index` inside a block comment at `depth`, whose text
/// from there on is `rest`, and the index it resumes at.
fn block_step(rest: &str, index: usize, depth: u32) -> (Lexer, usize) {
    assert!(depth >= 1, "a block comment is open");
    if rest.starts_with("*/") {
        let state = if depth == 1 { Lexer::Code } else { Lexer::Block(depth - 1) };
        (state, index + 2)
    } else if rest.starts_with("/*") {
        // Each level opens with two bytes, so the depth stays below the length of the text.
        let deeper = depth.checked_add(1).expect("a source file is shorter than 2^32 bytes");
        (Lexer::Block(deeper), index + 2)
    } else {
        (Lexer::Block(depth), index)
    }
}

/// The blocks of `comments`: runs of one marker on consecutive lines, each line after the first
/// holding nothing but its comment.
fn comment_blocks<'list, 'text>(
    comments: &'list [LineComment<'text>],
) -> Vec<&'list [LineComment<'text>]> {
    let blocks: Vec<_> = comments
        .chunk_by(|above, below| {
            below.marker == above.marker && below.line == above.line + 1 && !below.trailing
        })
        .collect();
    let covered = blocks.iter().map(|block| block.len()).sum::<usize>();
    assert_eq!(covered, comments.len(), "every comment is in exactly one block");
    blocks
}

/// The prose of a comment `block`: its lines joined by spaces, with fenced lines left out and
/// every code span blanked, and the byte offset in the prose where each line starts.
fn block_prose(block: &[LineComment<'_>]) -> (String, Vec<(usize, u32)>) {
    assert!(!block.is_empty(), "a block has a comment");
    let mut prose = String::new();
    let mut paragraph = String::new();
    let mut starts = Vec::new();
    // As in Markdown, a run of three backticks with another backtick after it opens no fence.
    let opens = |comment: &LineComment<'_>| {
        let tags = comment.content.trim().strip_prefix("```");
        comment.marker != "//" && tags.is_some_and(|rest| !rest.contains('`'))
    };
    // An odd fence closes nothing: then every fence line is plain text, and hides nothing.
    let paired = block.iter().filter(|comment| opens(comment)).count() % 2 == 0;
    let mut in_fence = false;
    for comment in block {
        let content = comment.content.trim();
        let is_fence = paired && opens(comment);
        in_fence ^= is_fence;
        if in_fence || is_fence || content.is_empty() {
            // A fenced block or a blank line ends the paragraph: a code span never crosses it.
            prose.push_str(&without_code_spans(&paragraph));
            paragraph.clear();
        } else {
            starts.push((prose.len() + paragraph.len(), comment.line));
            paragraph.push_str(content);
            paragraph.push(' ');
        }
    }
    prose.push_str(&without_code_spans(&paragraph));
    let first = block.first().map_or(0, |comment| comment.line);
    let last = block.last().map_or(0, |comment| comment.line);
    let inside = starts.iter().all(|&(_, line)| (first..=last).contains(&line));
    assert!(inside, "each line of prose is a line of the block");
    (prose, starts)
}

/// `prose` with every code span, its backticks included, turned into one space per byte, so
/// that each offset keeps its place. As in Markdown, a span opens at a run of backticks and
/// closes at the next run of the same length; a run that nothing closes is plain text.
fn without_code_spans(prose: &str) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (offset, byte) in prose.bytes().enumerate() {
        match runs.last_mut() {
            Some((start, length)) if byte == b'`' && *start + *length == offset => *length += 1,
            _ if byte == b'`' => runs.push((offset, 1)),
            _ => {}
        }
    }
    let mut ordered = runs.array_windows::<2>();
    assert!(
        ordered.all(|[(start, length), (next_start, _)]| start + length < *next_start),
        "runs are sorted, with a gap between them"
    );
    let mut bytes = prose.as_bytes().to_vec();
    let mut next = 0;
    for (index, &(start, length)) in runs.iter().enumerate() {
        let mut later = runs.iter().enumerate().skip(index + 1);
        if let Some((close, &(close_start, close_length))) =
            later.find(|&(_, &(_, other))| other == length)
            && index >= next
        {
            let span = bytes.get_mut(start..close_start + close_length);
            span.expect("a code span lies in the prose").fill(b' ');
            next = close + 1;
        }
    }
    // Every blanked range runs from one backtick to another, so it cuts no character apart.
    String::from_utf8(bytes).expect("blanking whole characters keeps the text UTF-8")
}

/// The byte offsets in `prose` where history starts: `#` before a digit.
fn history_offsets(prose: &str) -> Vec<usize> {
    let mut offsets = Vec::new();
    for (offset, character) in prose.char_indices() {
        let after = &prose[offset + character.len_utf8()..];
        let is_number = character == '#' && after.starts_with(|next: char| next.is_ascii_digit());
        if is_number {
            offsets.push(offset);
        }
    }
    let mut pairs = offsets.array_windows::<2>();
    assert!(pairs.all(|[earlier, later]| earlier < later), "offsets are found in order, each once");
    offsets
}

/// True if the first line above the test's attributes is a comment.
fn has_goal_comment(lines: &[&str], test_line_index: usize) -> bool {
    let above = lines.iter().take(test_line_index).rev();
    let mut non_attributes = above.filter(|line| !line.trim_start().starts_with("#["));
    non_attributes.next().is_some_and(|line| line.trim_start().starts_with("//"))
}

/// Reports every test below a `tests/` directory of `crates/reference`, and every test of a
/// `crates/solver/tests/*_reference.rs`, whose goal comment does not name its reference tier
/// (ADR-0007, Reference tiers).
///
/// The solver's files also hold tests that compare no result of a scheme with a reference, such as
/// that a bad state is refused. Such a test has no tier, and its goal comment says so as
/// `(no tier: <why>)`, which is not accepted below `crates/reference`.
///
/// The goal comment is the run of `//` lines above the test's attributes. A test without one is
/// left to `test-goal`, so that it is reported once.
///
/// A workspace rule, though one file decides it: the ratchet holds a source rule to report nothing
/// on the passing fixtures of other rules, whose tests name no tier, at any path of the tree.
///
/// Known limit: the tests in `crates/reference/src/` are not read. Nearly all of them test the
/// checks and the solutions themselves, and the few that compare with published values share their
/// files, so no path tells them apart.
pub(crate) fn tier_tag(path: &Path, text: &str) -> Vec<Violation> {
    assert!(path.is_relative(), "the path is relative to the root, or no test would be read");
    let directory = path.strip_prefix("crates/reference").ok().and_then(Path::parent);
    let is_in_reference =
        directory.is_some_and(|inner| inner.iter().any(|component| component == "tests"));
    let is_in_solver = is_solver_reference_test(path);
    if !is_in_reference && !is_in_solver {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut violations = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        if line.trim() != TEST_ATTRIBUTE || !has_goal_comment(&lines, line_index) {
            continue;
        }
        let words = comment_words(&lines, line_index);
        let is_tagged =
            names_tier(&without_punctuation(&words)) || (is_in_solver && says_no_tier(&words));
        if !is_tagged {
            let message = "reference test without its tier; name it in the goal comment as \
                           `(<name> tier)`, where <name> is `invariants`, `symmetry`, \
                           `determinism`, `convergence`, `exact-solution` or `regression` \
                           (ADR-0007, Reference tiers); in `crates/solver/tests/`, a test that \
                           compares no result of a scheme with a reference says \
                           `(no tier: <why>)` instead";
            violations.push(Violation::new(path, to_line_number(line_index), "tier-tag", message));
        }
    }
    violations
}

/// True if `path` is a `crates/solver/tests/*_reference.rs`, which runs the reference suite on the
/// solver.
fn is_solver_reference_test(path: &Path) -> bool {
    let name = path.strip_prefix("crates/solver/tests").ok().and_then(Path::to_str);
    name.is_some_and(|name| !name.contains('/') && name.ends_with("_reference.rs"))
}

/// The words of the comment above the attributes of the test at `test_line_index`, in order, with
/// their punctuation but without each line's `//`.
fn comment_words<'text>(lines: &[&'text str], test_line_index: usize) -> Vec<&'text str> {
    assert!(test_line_index < lines.len(), "the test is in the file");
    let above = lines.iter().take(test_line_index).rev().map(|line| line.trim_start());
    let comment =
        above.skip_while(|line| line.starts_with("#[")).take_while(|line| line.starts_with("//"));
    let mut block: Vec<&str> = comment.collect();
    block.reverse();
    // A line's `//` must not part a tier's name that wraps.
    let texts = block.iter().map(|line| line.trim_start_matches('/'));
    texts.flat_map(str::split_whitespace).collect()
}

/// The `words` without the punctuation around them, and without those that are only punctuation.
fn without_punctuation<'text>(words: &[&'text str]) -> Vec<&'text str> {
    let trimmed = words.iter().map(|word| word.trim_matches(|end: char| !end.is_alphanumeric()));
    trimmed.filter(|word| !word.is_empty()).collect()
}

/// True if two neighbours in `words` are the name of a reference tier and `tier`.
fn names_tier(words: &[&str]) -> bool {
    words.array_windows::<2>().any(|&[name, noun]| {
        let is_name = matches!(
            name,
            "invariants"
                | "symmetry"
                | "determinism"
                | "convergence"
                | "exact-solution"
                | "regression"
        );
        is_name && noun == "tier"
    })
}

/// True if `words`, with their punctuation, hold `(no tier: <why>)` with a reason that is not
/// empty.
fn says_no_tier(words: &[&str]) -> bool {
    words.array_windows::<3>().any(|&[no, noun, why]| {
        no == "(no" && noun == "tier:" && why.contains(char::is_alphanumeric)
    })
}

/// The 1-based line number of the 0-based `line_index`.
fn to_line_number(line_index: usize) -> u32 {
    u32::try_from(line_index + 1).expect("source files have fewer than 2^32 lines")
}

/// The spellings of a workflow's top-level trigger key.
const ON_KEYS: [&str; 3] = ["on", "\"on\"", "'on'"];

/// One trigger as read from a workflow: its zero-based line, and its event name or why the line
/// cannot be read as one.
type Trigger<'text> = (usize, Result<&'text str, &'static str>);

/// Reports every event under the top-level `on:` of the workflow `text` that cannot trigger a
/// workflow, and every trigger that tidy cannot read.
///
/// GitHub rejects a whole workflow file that names an event it cannot trigger on, and the
/// workflow then never runs: each push shows a failed run without jobs, and no check reports
/// it. Tidy has no YAML parser (ADR-0001), so this reads the shapes of `on:` that
/// workflows use, and reports any other shape instead of guessing: one event, a one-line
/// `[a, b]` list, or a block of `event:` keys or `- event` items at the indentation of the
/// first.
///
/// A workflow with an `on:` also gets the reports of `workflow-key-job` ([`check_key_jobs`]); one
/// without it never runs, so its jobs are not checked.
pub(crate) fn check_workflow(path: &Path, text: &str) -> Vec<Violation> {
    let lines: Vec<&str> = text.lines().collect();
    check_key_jobs(path, &lines)
}

/// The value of a top-level `on:` key on `line`, without its comment, or `None` if the line is
/// not that key.
fn on_value(line: &str) -> Option<&str> {
    let (key, value) = line.split_once(':')?;
    let is_on = ON_KEYS.contains(&key.trim_end()) && !line.starts_with(char::is_whitespace);
    is_on.then(|| without_comment(value))
}

/// The triggers of an `on:` whose value is on its own line, at zero-based line `index`. An
/// indented line below it is reported: YAML rejects it, or folds it into the value.
fn inline_triggers<'text>(
    lines: &[&'text str],
    index: usize,
    value: &'text str,
) -> Vec<Trigger<'text>> {
    assert!(!value.is_empty(), "an inline value has text");
    let mut triggers =
        if let Some(list) = value.strip_prefix('[').and_then(|list| list.strip_suffix(']')) {
            list.split(',').map(|event| (index, event_name(event))).collect()
        } else if value.starts_with(['[', '{']) {
            vec![(index, Err("a list or a mapping that is not one `[a, b]` line"))]
        } else {
            vec![(index, event_name(value))]
        };
    let next_content = lines.iter().enumerate().skip(index + 1).find(|(_, line)| {
        let content = line.trim_start();
        !content.is_empty() && !content.starts_with('#')
    });
    if let Some((below, line)) = next_content
        && line.starts_with(char::is_whitespace)
    {
        triggers.push((below, Err("an indented line below a one-line `on:`")));
    }
    assert!(!triggers.is_empty(), "an inline value names at least one trigger");
    triggers
}

/// The triggers in the block below the `on:` at zero-based line `on_index`, until the next
/// top-level key. The first line sets the block's indentation, and whether its entries are
/// `event:` keys or `- event` items, which YAML allows at column 0 too. In a block of keys, a
/// `- ` line at the keys' indentation is the value of the key above it, as in
/// `schedule:` then `- cron: ..`.
fn block_triggers<'text>(lines: &[&'text str], on_index: usize) -> Vec<Trigger<'text>> {
    assert!(on_index < lines.len(), "the `on:` line is in the file");
    let mut triggers = Vec::new();
    let mut block = None;
    for (index, line) in lines.iter().enumerate().skip(on_index + 1) {
        let content = line.trim_start_matches(' ');
        if content.trim().is_empty() || content.starts_with('#') {
            continue;
        }
        let depth = line.len() - content.len();
        let is_item = content.starts_with('-');
        let (level, items) = *block.get_or_insert((depth, is_item));
        // A column-0 key ends the block. A column-0 `- ` item continues a block of column-0
        // items; after an indented block it is reported below, as indented less than the first
        // event, because YAML cannot read it and GitHub rejects the file.
        if depth == 0 && !is_item {
            break;
        }
        if depth < level {
            triggers.push((index, Err("a line indented less than the first event")));
        } else if depth == level && is_item == items {
            triggers.push((index, block_entry(content)));
        } else if depth == level && items {
            triggers.push((index, Err("an `event:` key among `- event` items")));
        } else if items {
            // A `- event` item is a plain scalar, so YAML folds a deeper line into its name.
            triggers.push((index, Err("a line indented below a `- event` item")));
        } else {
            // In a block of `event:` keys, a deeper line, or a `- ` line at the keys'
            // indentation, is the value of the key above it.
        }
    }
    let mut pairs = triggers.array_windows::<2>();
    assert!(
        pairs.all(|[(earlier, _), (later, _)]| earlier < later),
        "at most one trigger per line, in line order"
    );
    triggers
}

/// The event of one line of a trigger block, without its indentation: `event:` or `- event`.
fn block_entry(content: &str) -> Result<&str, &'static str> {
    if let Some(item) = content.strip_prefix('-') {
        return event_name(without_comment(item));
    }
    let (key, _) =
        content.split_once(':').ok_or("a line that is neither `event:` nor `- event`")?;
    event_name(key)
}

/// The event name in `raw`, without spaces and quotes: lower-case letters and underscores.
fn event_name(raw: &str) -> Result<&str, &'static str> {
    let name = raw.trim();
    let unquoted = [('"', '"'), ('\'', '\'')]
        .iter()
        .find_map(|&(open, close)| name.strip_prefix(open)?.strip_suffix(close))
        .unwrap_or(name);
    let is_name = !unquoted.is_empty()
        && unquoted.chars().all(|character| character.is_ascii_lowercase() || character == '_');
    if is_name { Ok(unquoted) } else { Err("an event name of other than `a-z` and `_`") }
}

/// `value` without a trailing ` #` comment, trimmed.
fn without_comment(value: &str) -> &str {
    let code = value.split_once(" #").map_or(value, |(code, _)| code);
    code.trim()
}

/// The id of the rule that every cargo command in CI and `just` passes `--locked`.
const CARGO_LOCKED: &str = "cargo-locked";

/// Reports every cargo command in the workflow, composite action or justfile `text` that may
/// rewrite `Cargo.lock` instead of failing: one without `--locked`, or a `cargo mutants` or
/// `cargo gamma` run without `--cargo-arg=--locked` (ADR-0001).
///
/// Tidy adds no crate for a shell or YAML parser (ADR-0001), so this reads words. A command is the
/// words after a word `cargo`, alone or after `(` or `@`, outside quotes, up to `|`, `||`, `&&`,
/// `--`, or a word that ends in `)` or `;`, on one line or on lines that a trailing `\` joins.
/// Comments and the values of YAML keys other than `run` are not code.
pub(crate) fn check_cargo_locked(path: &Path, text: &str) -> Vec<Violation> {
    let lines: Vec<&str> = text.lines().collect();
    let mut violations = Vec::new();
    let mut words: Vec<(usize, &str)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let code = shell_code(line);
        let joined = code.strip_suffix('\\');
        words.extend(joined.unwrap_or(code).split_whitespace().map(|word| (index, word)));
        if joined.is_none() || index + 1 == lines.len() {
            for (position, message) in unlocked_commands(&words) {
                violations.push(Violation::new(
                    path,
                    to_line_number(position),
                    CARGO_LOCKED,
                    message,
                ));
            }
            words.clear();
        }
    }
    assert!(words.is_empty(), "the last line ends the last command");
    let line_count = to_line_number(lines.len().saturating_sub(1));
    assert!(
        violations.iter().all(|violation| violation.line <= line_count),
        "every violation is on a line of the file"
    );
    violations
}

/// The shell code on one line of a workflow, composite action or justfile: nothing for a comment
/// or a YAML key other than `run`, the value of a `run:` key, and otherwise the line without its
/// comment.
fn shell_code(line: &str) -> &str {
    let code = without_comment(line);
    if code.starts_with('#') {
        return "";
    }
    let entry = code.strip_prefix("- ").unwrap_or(code);
    match entry.split_once(':') {
        Some(("run", value)) => value,
        Some((key, _)) if is_yaml_key(key) => "",
        _ => code,
    }
}

/// True if `key` is a plain YAML key, such as `name` or `timeout-minutes`.
fn is_yaml_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

/// The zero-based line and the message of each cargo command in `words` that may rewrite
/// `Cargo.lock`. Each word comes with the line it is on.
fn unlocked_commands(words: &[(usize, &str)]) -> Vec<(usize, &'static str)> {
    let mut quote = None;
    let mut unlocked = Vec::new();
    for (position, &(index, word)) in words.iter().enumerate() {
        let is_cargo = word.strip_suffix("cargo").is_some_and(|before| {
            (before.is_empty() || before.ends_with(['(', '@']))
                && quote_after(quote, before).is_none()
        });
        quote = quote_after(quote, word);
        let rest = words.get(position + 1..).unwrap_or_default();
        if is_cargo && let Some(message) = unlocked_message(rest) {
            unlocked.push((index, message));
        }
    }
    assert!(
        unlocked.iter().all(|&(position, _)| words.iter().any(|&(index, _)| index == position)),
        "every command is reported on a line that holds its words"
    );
    unlocked
}

/// The quote that is open after `text`, given the one open before it: `'` or `"`, or `None`.
/// A backslash does not escape a quote here.
fn quote_after(before: Option<char>, text: &str) -> Option<char> {
    assert!(before.is_none_or(|open| open == '\'' || open == '"'), "only a quote can be open");
    let mut quote = before;
    for character in text.chars() {
        quote = match quote {
            None if character == '\'' || character == '"' => Some(character),
            Some(open) if character == open => None,
            unchanged => unchanged,
        };
    }
    assert!(quote.is_none_or(|open| open == '\'' || open == '"'), "only quotes are open");
    quote
}

/// Why the cargo command whose arguments start `rest` may rewrite `Cargo.lock`, or `None` if
/// it cannot or is exempt. `cargo xtask` is the alias in `.cargo/config.toml`, which passes
/// `--locked`, and `cargo mutants --list` builds nothing. `cargo gamma list` is exempt: it
/// refuses `--locked` and has no `--cargo-arg`, so no form of it could pass
/// (ADR-20261204-1926, point 12). The words after `--` go to the program that cargo runs, not
/// to cargo.
fn unlocked_message(rest: &[(usize, &str)]) -> Option<&'static str> {
    assert!(rest.iter().all(|&(_, word)| !word.is_empty()), "words have text");
    let mut arguments = Vec::new();
    for &(_, word) in rest {
        let argument = word.trim_end_matches([')', ';']);
        if matches!(argument, "|" | "||" | "&&" | "--") {
            break;
        }
        arguments.push(argument);
        if argument.len() < word.len() {
            break;
        }
    }
    assert!(!arguments.contains(&"--"), "the program's arguments are not cargo's");
    let mut commands = arguments.iter().filter(|argument| !argument.starts_with(['-', '+']));
    let subcommand = commands.next();
    match subcommand {
        Some(&"xtask") => None,
        Some(&"mutants") => (!arguments.contains(&"--list")
            && !arguments.contains(&"--cargo-arg=--locked"))
        .then_some(
            "`cargo mutants` without `--cargo-arg=--locked` lets its builds and test runs \
             rewrite `Cargo.lock` instead of failing; add `--cargo-arg=--locked`, which it \
             passes to each of them (ADR-0001)",
        ),
        Some(&"gamma") => (commands.next() != Some(&"list")
            && !arguments.contains(&"--cargo-arg=--locked"))
        .then_some(
            "`cargo gamma` without `--cargo-arg=--locked` lets its builds resolve crates \
             from the network; add `--cargo-arg=--locked`, which gamma turns into `--offline` \
             for its builds and test runs (ADR-0001)",
        ),
        _ => (!arguments.contains(&"--locked")).then_some(
            "a cargo command without `--locked` may rewrite `Cargo.lock` instead of failing; \
             add `--locked` (ADR-0001)",
        ),
    }
}

/// One key of a YAML mapping block, as the key-job rule reads it.
struct YamlEntry<'block, 'text> {
    /// The zero-based line of the key.
    line: usize,
    /// The key, without one pair of quotes.
    key: &'text str,
    /// The value after the colon, trimmed, without one pair of quotes; empty for a block below.
    value: &'text str,
    /// The deeper lines below the key, and the `- ` items at its indentation.
    body: &'block [(usize, usize, &'text str)],
}

/// Reports every job of the workflow `lines` that names a secret other than `GITHUB_TOKEN` and
/// breaks one of ADR-0023's rules for a job that holds a key, and every secret named outside a
/// job.
///
/// Tidy has no YAML parser (ADR-0001), so this reads mappings and lists by indentation: the
/// top-level keys, the jobs below `jobs:`, each job's keys, the items of its `steps:` and each
/// step's keys. A secret is named as `secrets.<NAME>`; any other use of the `secrets` context,
/// such as `secrets[..]`, `toJSON(secrets)` or `secrets: inherit`, is reported, since tidy
/// cannot tell which secret it names.
fn check_key_jobs(path: &Path, lines: &[&str]) -> Vec<Violation> {
    let content = yaml_content(lines);
    let top = yaml_entries(&content);
    let jobs = top.iter().find(|entry| entry.key == "jobs").map_or(&[][..], |entry| entry.body);
    let unsafe_events = unsafe_key_events(lines, &top);
    // A reusable workflow declares the secrets it takes under `on: workflow_call: secrets:`.
    let triggers = top.iter().filter(|entry| ON_KEYS.contains(&entry.key));
    let mut checked: Vec<usize> =
        triggers.flat_map(|entry| entry.body.iter().map(|&(index, _, _)| index)).collect();
    let mut reports = Vec::new();
    for job in yaml_entries(jobs) {
        checked.extend(job.body.iter().map(|&(index, _, _)| index));
        reports.extend(check_key_job(job.line, job.body, &unsafe_events));
    }
    for &(index, _, text) in content.iter().filter(|line| !checked.contains(&line.0)) {
        if secret_uses(text).iter().any(|&name| !is_workflow_token(name)) {
            let message = "a secret named outside a job reaches every job of the workflow; \
                           name it only in the `env:` of the one step that needs it (ADR-0023, \
                           rule 3)";
            reports.push((index, message.to_owned()));
        }
    }
    let is_content = |index: usize| content.iter().any(|line| line.0 == index);
    assert!(reports.iter().all(|&(index, _)| is_content(index)), "reports are on content lines");
    let violations: Vec<Violation> = reports
        .into_iter()
        .map(|(index, message)| {
            Violation::new(path, to_line_number(index), "workflow-key-job", message)
        })
        .collect();
    violations
}

/// The content lines of `lines`: each its zero-based line, its indentation in spaces, and its
/// text after the indentation. The other functions of the key-job rule read workflows as these
/// triples. Blank lines and comments are no content, and a ` #` comment is cut off, except in
/// a block scalar (`run: |`, `if: >-`), whose lines are kept whole, `#` lines included.
fn yaml_content<'text>(lines: &[&'text str]) -> Vec<(usize, usize, &'text str)> {
    let mut content = Vec::new();
    // The column of the key whose block scalar the lines below belong to, while one is open.
    let mut scalar_key: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        let text = line.trim_start_matches(' ');
        let depth = line.len() - text.len();
        let blank = text.trim().is_empty();
        if scalar_key.is_some_and(|column| blank || depth > column) {
            if !blank {
                content.push((index, depth, text.trim_end()));
            }
            continue;
        }
        let code = yaml_code(text);
        let entry = code.trim_start_matches(['-', ' ']);
        let indicator = entry.split_once(':').map_or("", |(_, value)| value.trim());
        let opens = indicator.strip_prefix(['|', '>']).is_some_and(|rest| {
            rest.chars().all(|character| matches!(character, '-' | '+' | '0'..='9'))
        });
        scalar_key = opens.then_some(depth + code.len() - entry.len());
        if !code.is_empty() {
            content.push((index, depth, code));
        }
    }
    let mut pairs = content.array_windows::<2>();
    assert!(
        pairs.all(|[(earlier, _, _), (later, _, _)]| earlier < later),
        "content lines are in order, once each"
    );
    assert!(content.iter().all(|&(_, _, text)| !text.is_empty()), "content lines have text");
    content
}

/// The YAML code of one line's `text`: without a comment, which starts at a `#` at the start
/// or after white space, outside a quoted scalar. A quote opens a scalar only where a value
/// starts: at the start, or after `:`, `-`, `[`, `{` or `,`, with or without white space. In a
/// double-quoted scalar a backslash escapes the next character, and in a single-quoted one `''`
/// is a quote.
fn yaml_code(text: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = ' ';
    let mut end = text.len();
    for (position, character) in text.char_indices() {
        let before = text.get(..position).unwrap_or_default().trim_end();
        let opens = before.is_empty() || before.ends_with(|last: char| ":-[{,".contains(last));
        let doubled = text.get(position + 1..).is_some_and(|rest| rest.starts_with('\''));
        match quote {
            Some(_) if escaped => {
                escaped = false;
            }
            Some('"') if character == '\\' => escaped = true,
            Some('\'') if character == '\'' && doubled => escaped = true,
            Some(open) if character == open => {
                quote = None;
            }
            None if matches!(character, '\'' | '"') && opens => quote = Some(character),
            None if character == '#' && previous.is_whitespace() => {
                end = position;
                break;
            }
            Some(_) | None => {}
        }
        previous = character;
    }
    let code = text.get(..end).unwrap_or_default().trim_end();
    assert!(text.starts_with(code), "the code is the start of the text");
    assert!(!code.ends_with(' '), "the code is trimmed");
    code
}

/// `text` without one pair of matching quotes around it.
fn unquoted(text: &str) -> &str {
    let inner = ['"', '\'']
        .iter()
        .find_map(|&quote| text.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)));
    let bare = inner.unwrap_or(text);
    assert!(bare.len() == text.len() || bare.len() + 2 == text.len(), "one pair at most");
    assert!(text.contains(bare), "the bare text is inside the text");
    bare
}

/// The keys of the mapping `block`, whose first line sets their indentation. A line at that
/// indentation that starts with `-` is an item of the list below the key above it.
fn yaml_entries<'block, 'text>(
    block: &'block [(usize, usize, &'text str)],
) -> Vec<YamlEntry<'block, 'text>> {
    let Some(&(_, column, _)) = block.first() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for (position, &(line, depth, text)) in block.iter().enumerate() {
        if depth != column || text.starts_with('-') {
            continue;
        }
        let below = block.get(position + 1..).unwrap_or_default();
        let end = below
            .iter()
            .position(|&(_, deeper, next)| {
                deeper < column || (deeper == column && !next.starts_with('-'))
            })
            .unwrap_or(below.len());
        let body = below.get(..end).unwrap_or_default();
        let (raw_key, raw_value) = text.split_once(':').unwrap_or((text, ""));
        let (key, value) = (unquoted(raw_key.trim()), unquoted(raw_value.trim()));
        entries.push(YamlEntry { line, key, value, body });
    }
    let mut pairs = entries.array_windows::<2>();
    assert!(pairs.all(|[earlier, later]| earlier.line < later.line), "entries are in line order");
    assert!(entries.iter().all(|entry| entry.body.len() < block.len()), "a body is below its key");
    entries
}

/// The items of the list `block`, whose first line sets their indentation: each item's lines,
/// with the text of its `- ` line after the dash, at the indentation of that text.
fn yaml_items<'text>(block: &[(usize, usize, &'text str)]) -> Vec<Vec<(usize, usize, &'text str)>> {
    let Some(&(_, column, _)) = block.first() else {
        return Vec::new();
    };
    let mut items: Vec<Vec<(usize, usize, &'text str)>> = Vec::new();
    for &(index, depth, text) in block {
        let dash = text.strip_prefix('-').filter(|_| depth == column);
        let trimmed = dash.map(|rest| rest.trim_start_matches(' '));
        match (trimmed, items.last_mut()) {
            (Some(item_text), _) => {
                let first = (!item_text.is_empty()).then_some((
                    index,
                    depth + text.len() - item_text.len(),
                    item_text,
                ));
                items.push(first.into_iter().collect());
            }
            (None, Some(last)) => last.push((index, depth, text)),
            (None, None) => {}
        }
    }
    items.retain(|item| !item.is_empty());
    assert!(items.iter().flatten().count() <= block.len(), "items hold the block's lines");
    assert!(items.iter().all(|item| !item.is_empty()), "every item has a line");
    items
}

/// True for the workflow's own token, which any job may name, and false for an unreadable use.
fn is_workflow_token(secret: Option<&str>) -> bool {
    secret.is_some_and(|name| name.eq_ignore_ascii_case("GITHUB_TOKEN"))
}

/// Whether `secret` is the review model's subscription token, `CLAUDE_CODE_OAUTH_TOKEN`, in any
/// case: a credential that Claude Code reads from its environment, not an app's key, so there
/// is no app token to narrow with `NAMI_AGENT_PERMISSIONS` (ADR-0023, rule 2, as
/// ADR-20261205-0519 amends it).
fn is_model_token(secret: Option<&str>) -> bool {
    secret.is_some_and(|name| name.eq_ignore_ascii_case("CLAUDE_CODE_OAUTH_TOKEN"))
}

/// The secrets that `code` names, in any case: `Some(name)` for each `secrets.<NAME>`, and
/// `None` for each other use of the `secrets` context: an operand in an expression, such as
/// `toJSON(secrets)` or `secrets[..]`, or the key `secrets:` at the start of the line. The word
/// `secrets` in prose, or inside a longer word, is no use.
fn secret_uses(code: &str) -> Vec<Option<&str>> {
    let lower = code.to_ascii_lowercase();
    let mut uses = Vec::new();
    for (start, word) in lower.match_indices("secrets") {
        let leading = code.get(..start).unwrap_or_default();
        let before = leading.chars().next_back();
        let after = code.get(start + word.len()..).unwrap_or_default();
        let is_key = after.starts_with(':') && matches!(leading.trim_end(), "" | "-");
        let in_word = before.is_some_and(|character| {
            character.is_ascii_alphanumeric() || "_-.".contains(character)
        });
        let dotted = after.strip_prefix('.').map(|rest| {
            let end = rest
                .find(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .unwrap_or(rest.len());
            rest.get(..end).unwrap_or_default()
        });
        // An operand of an expression: after `${{`, `(`, `[`, `,` or an operator, and before
        // one. `Rotate Secrets, then deploy` is prose.
        let opened = leading.trim_end().ends_with(['(', '{', '[', ',', '!', '=', '&', '|']);
        let closed = after.trim_start().starts_with(['[', ')', ',', '}', '|', '&', '=', '!']);
        let operand = opened && closed;
        match dotted {
            _ if in_word => {}
            Some("") => {}
            Some(name) => uses.push(Some(name)),
            None if is_key || operand => uses.push(None),
            None => {}
        }
    }
    assert!(uses.len() <= lower.matches("secrets").count(), "at most one use per `secrets`");
    assert!(uses.iter().flatten().all(|name| !name.is_empty()), "a named secret has a name");
    uses
}

/// The workflow's triggers that may run a PR's code: every one but `workflow_run`, `schedule`
/// and a `push` whose only branch is `main`. A trigger that tidy cannot read is `?`. The
/// workflow's `lines` hold the `on:` key, and `top` is its top-level keys.
fn unsafe_key_events<'text>(lines: &[&'text str], top: &[YamlEntry<'_, 'text>]) -> Vec<&'text str> {
    let on_key = lines
        .iter()
        .enumerate()
        .find_map(|(index, line)| on_value(line).map(|value| (index, value)));
    let Some((index, value)) = on_key else {
        return Vec::new();
    };
    let triggers = if value.is_empty() {
        block_triggers(lines, index)
    } else {
        inline_triggers(lines, index, value)
    };
    let block =
        top.iter().find(|entry| ON_KEYS.contains(&entry.key)).map_or(&[][..], |entry| entry.body);
    let push = yaml_entries(block).into_iter().find(|entry| entry.key == "push");
    let main_only = push.is_some_and(|entry| pushes_only_main(entry.body));
    let count = triggers.len();
    let events: Vec<&str> = triggers
        .into_iter()
        .map(|(_, trigger)| trigger.unwrap_or("?"))
        .filter(|&event| {
            !(matches!(event, "workflow_run" | "schedule") || (event == "push" && main_only))
        })
        .collect();
    assert!(!events.contains(&"workflow_run"), "`workflow_run` runs main's workflow");
    assert!(events.len() <= count, "each event is a trigger");
    events
}

/// True if the `push:` filters in `block` let it run only for the branch `main`: a `branches:`
/// of `main`, `[main]` or one `- main` item, quoted or not, and no filter but `paths:` and
/// `paths-ignore:`.
fn pushes_only_main(block: &[(usize, usize, &str)]) -> bool {
    let entries = yaml_entries(block);
    let only_paths =
        entries.iter().all(|entry| matches!(entry.key, "branches" | "paths" | "paths-ignore"));
    let bare = |text: &str| text.replace(['\'', '"', ' '], "");
    let main = entries.iter().find(|entry| entry.key == "branches").is_some_and(|entry| {
        let items: Vec<String> = entry.body.iter().map(|&(_, _, text)| bare(text)).collect();
        matches!(bare(entry.value).as_str(), "main" | "[main]")
            || (entry.value.is_empty() && items == ["-main"])
    });
    assert!(entries.len() <= block.len(), "at most one entry per line");
    assert!(!main || entries.iter().any(|entry| entry.key == "branches"), "read from `branches:`");
    only_paths && main
}

/// The `if:` condition of a job, from its `entry`, on one line, without `${{ }}`. A folded
/// `>-` or `|` value is joined from the lines below.
fn job_condition(entry: &YamlEntry<'_, '_>) -> String {
    assert_eq!(entry.key, "if", "the entry is the job's `if:`");
    let mut parts = Vec::new();
    if !entry.value.starts_with(['>', '|']) {
        parts.push(entry.value);
    }
    parts.extend(entry.body.iter().map(|&(_, _, text)| text));
    let joined = parts.join(" ");
    let trimmed = joined.trim();
    let inner = trimmed.strip_prefix("${{").and_then(|rest| rest.strip_suffix("}}"));
    let condition = inner.unwrap_or(trimmed).trim().to_owned();
    assert!(condition.len() <= joined.len(), "the condition is part of the value");
    condition
}

/// True if `condition` holds only for a `workflow_run` or `schedule` event: one of its
/// top-level `&&` terms is `github.event_name == 'workflow_run'` or `.. == 'schedule'`, and it
/// has no top-level `||`.
fn requires_key_event(condition: &str) -> bool {
    let mut terms = vec![String::new()];
    let (mut depth, mut quoted, mut previous) = (0_usize, false, ' ');
    for character in condition.chars() {
        match character {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            '|' if !quoted && depth == 0 && previous == '|' => return false,
            '&' if !quoted && depth == 0 && previous == '&' => {
                // The term above ends with the first `&`, which is no part of it.
                if let Some(term) = terms.last_mut() {
                    term.truncate(term.len().saturating_sub(1));
                }
                terms.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(term) = terms.last_mut() {
            term.push(character);
        }
        previous = character;
    }
    assert!(terms.len() <= condition.matches('&').count() + 1, "a term per `&&`, and one more");
    let events = ["github.event_name == 'workflow_run'", "github.event_name == 'schedule'"];
    let required = terms.iter().any(|term| events.contains(&term.trim()));
    assert!(!required || condition.contains("github.event_name"), "an event is named");
    required
}

/// The reports on one job, whose key is on `job_line` and whose lines are `block`, if it names
/// a secret other than `GITHUB_TOKEN`: each a zero-based line and a message.
fn check_key_job(
    job_line: usize,
    block: &[(usize, usize, &str)],
    unsafe_events: &[&str],
) -> Vec<(usize, String)> {
    let uses: Vec<(usize, Option<&str>)> = block
        .iter()
        .flat_map(|&(index, _, text)| secret_uses(text).into_iter().map(move |name| (index, name)))
        .filter(|&(_, name)| !is_workflow_token(name))
        .collect();
    if uses.is_empty() {
        return Vec::new();
    }
    let keys = yaml_entries(block);
    let steps_entry = keys.iter().find(|entry| entry.key == "steps");
    let steps = yaml_items(steps_entry.map_or(&[][..], |entry| entry.body));
    let mut reports = key_job_shape(job_line, block, &keys, unsafe_events);
    if uses.iter().any(|&(_, name)| !is_model_token(name)) {
        reports.extend(key_job_permissions(job_line, block));
    }
    let flow = "tidy reads a key job's steps only as block mappings; write `steps:` as a list \
                of `- key: value` items, one key per line (ADR-0023)";
    if let Some(entry) = steps_entry.filter(|entry| !entry.value.is_empty()) {
        reports.push((entry.line, flow.to_owned()));
    }
    for step in &steps {
        if let Some(&(index, _, text)) = step.first().filter(|line| line.2.starts_with(['{', '[']))
        {
            reports.push((index, format!("`{text}` is a flow collection; {flow}")));
        }
        reports.extend(key_step_problems(step));
    }
    reports.extend(key_job_secrets(&uses, &steps));
    let ci_key = |name: Option<&str>| {
        name.is_some_and(|key| key.eq_ignore_ascii_case("NAMI_CI_PRIVATE_KEY"))
    };
    if uses.iter().any(|&(_, name)| ci_key(name)) {
        reports.extend(ci_key_problems(job_line, &steps));
    }
    let in_job = |index: &usize| *index == job_line || block.iter().any(|line| line.0 == *index);
    assert!(reports.iter().all(|(index, _)| in_job(index)), "reports are on the job's lines");
    assert!(reports.iter().all(|(_, message)| message.contains("ADR-0023")), "reports cite why");
    reports
}

/// The reports on a key job's own keys, `keys` of its `block`: its environment, its triggers,
/// and what it reads of a PR's head.
fn key_job_shape(
    job_line: usize,
    block: &[(usize, usize, &str)],
    keys: &[YamlEntry<'_, '_>],
    unsafe_events: &[&str],
) -> Vec<(usize, String)> {
    let mut reports = Vec::new();
    if !keys.iter().any(|entry| entry.key == "environment") {
        let message = "a job that names a secret names no `environment:`, so a workflow on any \
                       branch can read the secret; keep the secret in an environment that only \
                       `main` may deploy from, and name it here (ADR-0023, rule 1)";
        reports.push((job_line, message.to_owned()));
    }
    let condition = keys.iter().find(|entry| entry.key == "if").map(job_condition);
    if let Some(event) = unsafe_events.first()
        && !requires_key_event(&condition.unwrap_or_default())
    {
        let shown = if *event == "?" {
            "a trigger tidy cannot read".to_owned()
        } else {
            format!("`{event}`")
        };
        reports.push((
            job_line,
            format!(
                "a job that names a secret runs on {shown}, which can run a PR's code with the \
                 key; trigger the workflow only by `workflow_run`, `schedule` or a `push` to \
                 `main`, or begin the job's `if:` with `github.event_name == 'workflow_run' &&` \
                 (ADR-0023, rule 4)"
            ),
        ));
    }
    for &(index, _, text) in block {
        if let Some(head) = pr_head_read(text) {
            reports.push((index, format!(
                "a job that names a secret reads `{head}`, which leads to a PR's code; check out \
                 and read only `main` in a job that holds a key, and pass what it needs of the \
                 PR as data from a job without one (ADR-0023, rule 4)"
            )));
        }
    }
    assert!(reports.len() <= block.len() + 2, "at most one report per line, and two more");
    assert!(reports.iter().all(|(_, message)| message.contains("ADR-0023")), "reports cite why");
    reports
}

/// The report on a job, whose key is on `job_line` and whose lines are `block`, that holds an
/// app's key but never sets `NAMI_AGENT_PERMISSIONS` (ADR-0023, rule 2).
fn key_job_permissions(job_line: usize, block: &[(usize, usize, &str)]) -> Option<(usize, String)> {
    let sets = ["NAMI_AGENT_PERMISSIONS:", "NAMI_AGENT_PERMISSIONS=", "NAMI_AGENT_PERMISSIONS\":"];
    assert!(block.iter().all(|line| line.0 > job_line), "a job's lines follow its key");
    assert!(!block.is_empty(), "a job that names a secret has lines");
    let narrowed = block.iter().any(|&(_, _, text)| sets.iter().any(|set| text.contains(set)));
    let message = "a job that names a secret never sets `NAMI_AGENT_PERMISSIONS`, so its token \
                   is not narrowed; set it to what the app's identity is needed for where the \
                   job runs `target/debug/agent-token` (ADR-0023, rule 2)";
    (!narrowed).then(|| (job_line, message.to_owned()))
}

/// What `code` reads that leads to a PR's code, in any case, with an index read as a field
/// ([`index_as_dots`]): a head of `github.event.pull_request`, `github.head_ref` or
/// `$GITHUB_HEAD_REF`, the whole event (the bare `github` context in an expression,
/// `github.event`, `$GITHUB_EVENT_PATH`), the whole `github.event.workflow_run` or any of its
/// fields but the run's own metadata, a `pull/<number>` ref, or `gh pr checkout`.
fn pr_head_read(code: &str) -> Option<String> {
    let lower = index_as_dots(&expression_dots(&code.to_ascii_lowercase()));
    if reads_whole_github(&lower) {
        return Some("github".to_owned());
    }
    let heads = [
        "github.event.pull_request.head",
        "github.head_ref",
        "github_head_ref",
        "github_event_path",
        "gh pr checkout",
    ];
    if let Some(head) = heads.iter().find(|&&head| lower.contains(head)) {
        return Some((*head).to_owned());
    }
    // In order, so that a binary search finds a field.
    let run_fields = [
        "conclusion",
        "event",
        "id",
        "name",
        "path",
        "run_attempt",
        "run_number",
        "status",
        "workflow_id",
    ];
    assert!(run_fields.is_sorted(), "the run's metadata fields are in order");
    let name = |text: &str| {
        let end = text
            .find(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .unwrap_or(text.len());
        text.get(..end).unwrap_or_default().to_owned()
    };
    for (start, event) in lower.match_indices("github.event") {
        let after = lower.get(start + event.len()..).unwrap_or_default();
        let object = after.strip_prefix('.').map_or_else(String::new, name);
        if !after.starts_with('.') && name(after).is_empty() {
            return Some("github.event".to_owned());
        }
        let rest = after.get(object.len() + 1..).unwrap_or_default();
        let field = rest.strip_prefix('.').map_or_else(String::new, name);
        if object == "workflow_run" && run_fields.binary_search(&field.as_str()).is_err() {
            return Some(
                format!("github.event.workflow_run.{field}").trim_end_matches('.').to_owned(),
            );
        }
    }
    let pull = lower.match_indices("pull/").any(|(start, prefix)| {
        let after = lower.get(start + prefix.len()..).unwrap_or_default();
        after.starts_with(|character: char| character.is_ascii_digit() || "$*".contains(character))
    });
    pull.then(|| "pull/<number>/head".to_owned())
}

/// `code` with white space before and after each `.` dropped inside a `${{ .. }}` expression,
/// so that `github .event` reads as `github.event`; an expression that does not close on the
/// line runs to its end.
fn expression_dots(code: &str) -> String {
    let mut joined = String::with_capacity(code.len());
    let mut rest = code;
    // Each turn moves past one `${{`, so there are fewer turns than characters.
    for _ in code.chars() {
        let Some((before, after)) = rest.split_once("${{") else {
            break;
        };
        joined.push_str(before);
        joined.push_str("${{");
        let (inside, tail) = after.split_at(after.find("}}").unwrap_or(after.len()));
        let characters: Vec<char> = inside.chars().collect();
        for (position, &character) in characters.iter().enumerate() {
            let next = characters.get(position..).unwrap_or_default();
            let before_dot = next.iter().find(|letter| !letter.is_whitespace()) == Some(&'.');
            let after_dot = joined.ends_with('.');
            if character.is_whitespace() && (before_dot || after_dot) {
                continue;
            }
            joined.push(character);
        }
        rest = tail;
    }
    joined.push_str(rest);
    assert!(joined.len() <= code.len(), "only white space is dropped");
    assert_eq!(joined.matches("${{").count(), code.matches("${{").count(), "expressions stay");
    joined
}

/// `code` with each index into a context read as a field: white space inside a `[` that a `]`
/// closes on the line dropped, and `['name']`, `["name"]` and `[''name'']` (as a single-quoted
/// YAML scalar writes the first) written as `.name`. Elsewhere a doubled `''` stays: in an
/// expression it is an empty literal or a quote inside one, which [`reads_whole_github`] reads
/// as two quotes, and inside a single-quoted YAML scalar its pairs leave more text outside
/// literals, never less.
fn index_as_dots(code: &str) -> String {
    let characters: Vec<char> = code.chars().collect();
    // Whether each character is a `[` that a later `]` closes, matched innermost first.
    let mut closed = vec![false; characters.len()];
    let mut starts: Vec<usize> = Vec::new();
    for (position, &character) in characters.iter().enumerate() {
        match character {
            '[' => starts.push(position),
            ']' => {
                if let Some(start) = starts.pop()
                    && let Some(flag) = closed.get_mut(start)
                {
                    *flag = true;
                }
            }
            _ => {}
        }
    }
    let mut depth = 0_usize;
    let mut squeezed = String::with_capacity(code.len());
    for (&character, &matched) in characters.iter().zip(&closed) {
        match character {
            '[' if matched => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth > 0 && character.is_whitespace() => continue,
            _ => {}
        }
        squeezed.push(character);
    }
    let mut dotted = squeezed.clone();
    for (open, close) in [("[''", "'']"), ("['", "']"), ("[\"", "\"]")] {
        dotted = dotted.replace(open, ".").replace(close, "");
    }
    assert!(squeezed.len() <= code.len(), "only white space is dropped");
    assert!(dotted.len() <= squeezed.len(), "an index read as a field is shorter");
    dotted
}

/// True if an expression `${{ .. }}` in the lower-case `code` reads the whole `github` context,
/// which holds the event: the word `github` outside a quoted literal and not followed by `.`,
/// as in `toJSON(github)` or `github[format(..)]`. Outside an expression, `github` is prose or a
/// host name such as `github.com`; in a literal, such as `'github-actions[bot]'`, it is text.
fn reads_whole_github(code: &str) -> bool {
    let mut found = false;
    for expression in code.split("${{").skip(1) {
        let inside = expression.split_once("}}").map_or(expression, |(inside, _)| inside);
        let mut quoted = false;
        let bare: String = inside
            .chars()
            .map(|character| {
                if character == '\'' {
                    quoted = !quoted;
                }
                if quoted && character != '\'' { ' ' } else { character }
            })
            .collect();
        assert_eq!(bare.chars().count(), inside.chars().count(), "literals are blanked in place");
        found = found
            || bare.match_indices("github").any(|(start, word)| {
                let before = bare.get(..start).and_then(|text| text.chars().next_back());
                let after = bare.get(start + word.len()..).unwrap_or_default().trim_start();
                let in_word =
                    |character: char| character.is_ascii_alphanumeric() || "_.".contains(character);
                !before.is_some_and(in_word) && !after.starts_with(in_word)
            });
    }
    assert!(!found || code.contains("${{"), "the context is read in an expression");
    found
}

/// The reports on where a key job names its secrets, `uses`, each with its line: each must be
/// `secrets.<NAME>` in the `env:` of a step, one secret per job, in one step only, and never
/// the agents' key. Names are compared without regard to case, as GitHub does.
fn key_job_secrets(
    uses: &[(usize, Option<&str>)],
    steps: &[Vec<(usize, usize, &str)>],
) -> Vec<(usize, String)> {
    let mut reports = Vec::new();
    let mut first: Option<(&str, usize)> = None;
    for &(index, secret) in uses {
        let Some(name) = secret else {
            let message = "tidy cannot tell which secret this names; name each secret as \
                           `secrets.<NAME>`, never as `secrets[..]`, `toJSON(secrets)` or \
                           `secrets: inherit` (ADR-0023, rule 3)";
            reports.push((index, message.to_owned()));
            continue;
        };
        if name.to_ascii_uppercase().starts_with("NAMI_AGENT") {
            reports.push((
                index,
                format!(
                    "`{name}` is the agents' key, which never reaches CI; a CI job acts as its \
                     own app, with that app's key (ADR-0023, one app per role)"
                ),
            ));
        }
        let step = steps.iter().position(|step| step_env_lines(step).contains(&index));
        let message = match (step, first) {
            (None, _) => format!(
                "`{name}` is named outside a step's `env:`, so more than one process can read \
                 it; name it only in the `env:` of the step that writes the key's file \
                 (ADR-0023, rule 3)"
            ),
            (Some(_), Some((other, _))) if !other.eq_ignore_ascii_case(name) => format!(
                "`{name}` is a second secret beside `{other}`, and a job holds one app's key; \
                 split the job (ADR-0023, one app per role)"
            ),
            (Some(first_at), Some((_, other))) if other != first_at => format!(
                "a second step names `{name}`; name it in the `env:` of one step only, which \
                 writes the key's file (ADR-0023, rule 3)"
            ),
            (Some(first_at), _) => {
                first = first.or(Some((name, first_at)));
                continue;
            }
        };
        reports.push((index, message));
    }
    assert!(reports.len() <= 2 * uses.len(), "at most two reports per use");
    assert!(first.is_none_or(|(_, first_at)| first_at < steps.len()), "the first use is in a step");
    reports
}

/// The zero-based lines of the `env:` of `step`: the key's own line and those below it.
fn step_env_lines(step: &[(usize, usize, &str)]) -> Vec<usize> {
    let entries = yaml_entries(step);
    let lines: Vec<usize> = entries
        .iter()
        .filter(|entry| entry.key == "env")
        .flat_map(|entry| {
            let below = entry.body.iter().map(|&(index, _, _)| index);
            [entry.line].into_iter().chain(below)
        })
        .collect();
    assert!(lines.len() <= step.len(), "the env's lines are the step's");
    assert!(lines.iter().all(|index| step.iter().any(|line| line.0 == *index)), "in the step");
    lines
}

/// The reports on one step of a key job: a cache it restores, or a PR ref it checks out. Action
/// names are compared without regard to case, as GitHub does.
fn key_step_problems(step: &[(usize, usize, &str)]) -> Vec<(usize, String)> {
    let Some(&(first, _, _)) = step.first() else {
        return Vec::new();
    };
    let entries = yaml_entries(step);
    let named = entries.iter().find(|entry| entry.key == "uses").map_or("", |entry| entry.value);
    let uses = named.to_ascii_lowercase();
    let mut reports = Vec::new();
    let caches = "a job that names a secret restores no cache, since a cache is code that \
                  another job wrote; build what the job runs from a clean checkout (ADR-0023, \
                  rule 5)";
    if uses.starts_with("./.github/actions/setup") || uses.contains("cache") {
        reports.push((first, format!("`{named}` restores a cache; {caches}")));
    }
    for &(index, _, text) in step {
        if names_yaml_key(text, "cache") && !text.contains("cache: false") {
            reports.push((index, format!("a `cache:` input turns a cache on; {caches}")));
        }
        let names_ref = names_yaml_key(text, "ref") || names_yaml_key(text, "repository");
        if uses.starts_with("actions/checkout") && names_ref {
            let message = "a checkout with `ref:` or `repository:` in a job that names a secret \
                           can check out a PR's code; leave both out, so that the job checks \
                           out `main` (ADR-0023, rule 4)";
            reports.push((index, message.to_owned()));
        }
    }
    assert!(reports.len() <= 2 * step.len() + 1, "at most two reports per line, and one more");
    assert!(reports.iter().all(|&(index, _)| index >= first), "reports are in the step");
    reports
}

/// True if `code` has the YAML key `key`, quoted or not and in any case: followed by `:`, at the
/// start or after a space, `{` or `,`.
fn names_yaml_key(code: &str, key: &str) -> bool {
    assert!(!key.is_empty(), "a key is not empty");
    assert_eq!(key, key.to_ascii_lowercase(), "a key is lower-case");
    let lower = code.to_ascii_lowercase();
    let spellings = [key.to_owned(), format!("\"{key}\""), format!("'{key}'")];
    let found = spellings.iter().any(|spelling| {
        lower.match_indices(spelling.as_str()).any(|(position, _)| {
            let before = lower.get(..position).and_then(|text| text.chars().next_back());
            let after = lower.get(position + spelling.len()..).unwrap_or_default();
            before.is_none_or(|character| " {,".contains(character)) && after.starts_with(':')
        })
    });
    assert!(!found || lower.contains(key), "a found key is in the code");
    found
}

/// Whether `script` is one `cargo build` and nothing else, such as the step that builds
/// `agent-token` before a key job mints with it.
fn builds_only(script: &[&str]) -> bool {
    let words: Vec<&str> = script.iter().flat_map(|line| line.split_whitespace()).collect();
    let programs = script_programs(script);
    let build = words.first() == Some(&"cargo") && words.get(1) == Some(&"build");
    assert!(!build || !programs.is_empty(), "a build runs cargo");
    build && programs == ["cargo"]
}

/// The reports on a job that names the CI app's key: each step that names `agent-token`, in any
/// spelling, mints the CI app's token, narrowed for one allowed command, and runs no other
/// program that could read the token; a step that only builds it with `cargo build` mints
/// nothing.
fn ci_key_problems(job_line: usize, steps: &[Vec<(usize, usize, &str)>]) -> Vec<(usize, String)> {
    let mut reports = Vec::new();
    let mut minted = false;
    for step in steps {
        let entries = yaml_entries(step);
        let run = entries.iter().find(|entry| entry.key == "run");
        let script: Vec<&str> = run.map_or_else(Vec::new, |entry| {
            let value = (!entry.value.starts_with(['|', '>'])).then_some(entry.value);
            value.into_iter().chain(entry.body.iter().map(|&(_, _, text)| text)).collect()
        });
        // Any spelling of the mint counts, `cargo run -p agent-token` too; only a step that
        // builds it and runs nothing else does not mint.
        if !script.iter().any(|line| line.contains("agent-token")) || builds_only(&script) {
            continue;
        }
        minted = true;
        let env_block =
            entries.iter().find(|entry| entry.key == "env").map_or(&[][..], |entry| entry.body);
        if let Some(problem) = token_step_problem(&script, &yaml_entries(env_block)) {
            let line = step.first().map_or(job_line, |&(index, _, _)| index);
            reports.push((line, problem));
        }
    }
    if !minted {
        let message = "a job that names the CI app's key mints no token with \
                       `target/debug/agent-token`, the only way to a narrowed token; mint it there \
                       (ADR-0023, rule 2)";
        reports.push((job_line, message.to_owned()));
    }
    assert!(reports.len() <= steps.len() + 1, "at most one report per step, and one more");
    assert!(minted || !reports.is_empty(), "a job that mints nothing is reported");
    reports
}

/// What is wrong with a step that mints the CI app's token, from its `script` and the keys of
/// its `env:`, or `None`. The step sets `NAMI_AGENT_APP: ci`, runs one allowed `cargo xtask`
/// command with the permissions allowed for it, and runs no program but the mint, `rm`,
/// `export`, `trap` and `echo`. The allowed command is read from all of the step's words, and
/// must be the only `cargo xtask` command named there; besides, the step must run one `cargo`
/// program, as [`script_commands`] finds them, also inside `$(..)` and backticks, and the
/// commands of its `cargo xtask` programs, read from the words that follow each, must be the
/// allowed one alone. So the step's one cargo program has `xtask` as its second word and runs the
/// allowed command, not a program that names it only in an `echo` beside it or in its own
/// arguments. The step holds no backtick, not even in a comment or a quote: `$(..)` does what
/// a backtick substitution does, and is read more simply.
fn token_step_problem(script: &[&str], vars: &[YamlEntry<'_, '_>]) -> Option<String> {
    let allowed = [("queue failed", r#"{"issues":"write"}"#)];
    let value = |key: &str| vars.iter().find(|entry| entry.key == key).map(|entry| entry.value);
    let words: Vec<&str> = script.iter().flat_map(|line| line.split_whitespace()).collect();
    let commands = xtask_commands(&words);
    let run = script_commands(script);
    let programs: Vec<&String> = run.iter().map(|(program, _)| program).collect();
    let cargo: Vec<&Vec<String>> =
        run.iter().filter(|(program, _)| program == "cargo").map(|(_, rest)| rest).collect();
    let run_commands: Vec<String> = cargo
        .iter()
        .filter_map(|rest| rest.split_first().filter(|(first, _)| first.as_str() == "xtask"))
        .map(|(_, arguments)| xtask_command(arguments.iter().map(String::as_str)))
        .collect();
    let permissions = value("NAMI_AGENT_PERMISSIONS");
    // One command, named once and run once, with the permissions allowed for it.
    let is_allowed = match (commands.as_slice(), permissions) {
        ([command], Some(narrowed)) => {
            run_commands == commands && allowed.contains(&(command.as_str(), narrowed))
        }
        _ => false,
    };
    // `xtask/agent-token.sh` is accepted beside the mint: no file has that path, so a step that
    // runs it fails at run time (ADR-20261206-1451, point 5).
    let harmless =
        ["target/debug/agent-token", "xtask/agent-token.sh", "rm", "export", "trap", "echo"];
    let others: Vec<&&String> = programs
        .iter()
        .filter(|program| !harmless.contains(&program.as_str()))
        .filter(|program| program.as_str() != "cargo")
        .collect();
    let cargo_runs = programs.iter().filter(|program| program.as_str() == "cargo").count();
    // A word that is a client's name, or names one after its last `(`, `=`, backtick, `;`, `|`,
    // `&` or `/`, even where no command starts, as in a comment or an argument.
    let calls_client = words.iter().any(|word| {
        let last = word.rsplit(|character: char| "(=`;|&/".contains(character)).next();
        last.is_some_and(|name| name == "gh" || name == "curl" || name == "wget")
    });
    let lines = token_line_problems(script);
    let backticks = script.iter().filter(|line| line.contains('`')).count();
    let fine = value("NAMI_AGENT_APP") == Some("ci") && is_allowed && others.is_empty();
    assert!(commands.len() <= words.len(), "each command takes words");
    assert!(others.len() <= programs.len(), "the others are programs");
    assert!(run_commands.len() <= cargo_runs, "the `cargo xtask` commands are cargo programs");
    (!fine || cargo_runs != 1 || calls_client || !lines.is_empty() || backticks > 0).then(|| {
        format!(
            "the CI app's token goes to one allowed command only: set `NAMI_AGENT_APP: ci` in \
             this step's `env:`, run one of {allowed:?} as `cargo xtask <command>` with \
             `NAMI_AGENT_PERMISSIONS` set to its value, and no program but {harmless:?} beside \
             it, with no redirect, no backtick (write `$(..)`), `trap` only as \
             `trap 'rm -f <file>' <signals>` and `export` only of the token; found the commands \
             {commands:?}, run as {run_commands:?} by {cargo_runs} cargo programs, with \
             {permissions:?}, the programs {others:?}, {backticks} lines with a backtick, and \
             {lines:?} (ADR-0023, one app per role)"
        )
    })
}

/// The problems of the shell `script` of a step that mints the CI app's token through which a
/// built-in could hand the token on: each line with a redirect, and each command of the whole
/// script ([`shell_commands`]) that is a `trap` other than `trap 'rm -f <file>' <signals>`
/// or an `export` of anything but the variable that the mint is assigned to; and one problem
/// if the script leaves a quote or `${..}` open, or holds a `'` inside a `${..}` within double
/// quotes, where its commands may not be read as bash reads them.
fn token_line_problems(script: &[&str]) -> Vec<String> {
    let lines: Vec<&str> =
        script.iter().map(|line| line.trim()).filter(|line| !line.starts_with('#')).collect();
    let token = lines.iter().find_map(|line| {
        let first = line.split_whitespace().next().unwrap_or_default();
        let (name, value) = first.split_once('=')?;
        value.starts_with("$(").then_some(name)
    });
    let mut problems: Vec<String> = lines
        .iter()
        .filter(|line| line.contains('>') || line.contains('<'))
        .map(|line| format!("a redirect in `{line}`"))
        .collect();
    let redirects = problems.len();
    // The whole script at once, so that a quote one line opens and the next closes is one word.
    let trimmed: Vec<&str> = script.iter().map(|line| line.trim()).collect();
    let text = trimmed.join("\n");
    let (commands, closed) = (command_segments(&text), shell_commands(&text).1);
    for command in &commands {
        if let Some(problem) = builtin_problem(command, token) {
            problems.push(format!("{problem} in `{command}`"));
        }
    }
    // Where the script leaves something open, its commands are not read as bash reads them.
    if !closed {
        problems.push(
            "a quote or `${..}` that the script never closes, or a `'` inside a `${..}` within \
             double quotes"
                .to_owned(),
        );
    }
    assert!(problems.len() <= redirects + commands.len() + 1, "a redirect, a problem per command");
    assert!(lines.len() <= script.len(), "the lines are the script's");
    problems
}

/// The commands of the shell `text`, as [`shell_commands`] reads them.
fn command_segments(text: &str) -> Vec<String> {
    shell_commands(text).0
}

/// The commands of the shell `text`, each without its leading assignments, and whether every
/// quote and expansion `${..}` that the text opens is closed at its end (an open `(` or `$(` is
/// not counted). The text is cut at a line break, `;`, `|`, `&`, `(`, `)`, `$(` and backticks
/// outside quotes, and at `$(` inside double quotes, whose substitution starts with no quote
/// open, so that a `trap` or `export` after any of them is a command of its own. Backticks are
/// not read further: the token step may hold none ([`token_step_problem`]). A backslash outside
/// single quotes escapes the next character, and a backslash and the line break after it are
/// dropped, as bash joins the two lines. A `#` outside quotes starts a comment, which the line
/// break ends, only where bash starts one: at the start of the text or of a line, or after white
/// space, `;`, `|`, `&`, `(` or a subshell's `)` that is neither quoted nor escaped, and after a
/// line continuation where it could at the backslash. After the `)` of a `$(..)` or an escaped
/// space, and directly inside a parameter expansion `${..}`, `#` is part of a word. The `${` and
/// `}` of an expansion cut nothing, and a `(` inside one opens nothing.
fn shell_commands(text: &str) -> (Vec<String>, bool) {
    let characters: Vec<char> = text.chars().collect();
    let mut segments = vec![String::new()];
    let mut cuts = ShellCuts::new();
    let mut comment = false;
    // Whether the next character starts a word, so that a `#` there starts a comment.
    let mut starts_word = true;
    // Whether the character is the line break of a line continuation, which bash drops.
    let mut continued = false;
    for (position, &character) in characters.iter().enumerate() {
        let next = characters.get(position + 1).copied();
        if continued {
            continued = false;
            let cut = cuts.cuts(character, next);
            assert!(!cut, "the escaped line break cuts nothing");
            continue;
        }
        // A comment runs to the line break, which cuts the text as it always does.
        if comment || (starts_word && character == '#' && cuts.is_plain()) {
            comment = character != '\n';
            starts_word = !comment;
            if !comment {
                segments.push(String::new());
            }
            continue;
        }
        let plain = cuts.is_plain();
        let starts_here = starts_word;
        // After a subshell's `)`, as after `(`, a `#` starts a comment; after a `$(..)` it does
        // not.
        let subshell_ends = plain && character == ')' && cuts.in_subshell();
        starts_word = plain && (character.is_whitespace() || ";|&(".contains(character));
        starts_word = starts_word || subshell_ends;
        if cuts.cuts(character, next) {
            segments.push(String::new());
            continue;
        }
        // A backslash that escapes a line break is dropped with it, so a `#` after them starts
        // a comment where one could have started at the backslash.
        if character == '\\' && next == Some('\n') && cuts.taken == Some(false) {
            continued = true;
            starts_word = starts_here;
            continue;
        }
        if let Some(segment) = segments.last_mut() {
            segment.push(character);
        }
    }
    // A `(` or `$(` left open is a syntax error to bash, and is not counted.
    let closed = cuts.taken.is_none()
        && !cuts.quoted_expansion_quote
        && cuts
            .frames
            .iter()
            .all(|&(quote, closer)| quote.is_none() && closer.is_none_or(|end| end == ')'));
    let commands: Vec<String> = segments
        .iter()
        .map(|segment| {
            let words = segment.split_whitespace();
            let rest: Vec<&str> =
                words.skip_while(|word| shell_assignment(word).is_some()).collect();
            rest.join(" ")
        })
        .filter(|command| !command.is_empty())
        .collect();
    assert!(commands.len() <= segments.len(), "a command per segment at most");
    assert!(commands.iter().all(|command| !command.starts_with(' ')), "commands are trimmed");
    (commands, closed)
}

/// Where [`shell_commands`] is in its text, between two characters.
struct ShellCuts {
    /// Per open substitution, subshell or expansion, innermost last, and the text itself first:
    /// the quote open in it, `$` for an ANSI-C `$'..'`, and the character that closes it (`None`
    /// for the text).
    frames: Vec<(Option<char>, Option<char>)>,
    /// Per frame, whether it is a subshell `(..)`, not a substitution `$(..)` or an expansion.
    subshells: Vec<bool>,
    /// Whether the next character is taken by the one before it, and if so whether the text is
    /// cut there: after a backslash it is not, at the `(` of `$(` it is, and at the `'` of `$'`
    /// it is not.
    taken: Option<bool>,
    /// Whether a `'` stood inside a `${..}` that opens within double quotes, where bash pairs it
    /// after `#`, `%` or `/` and the reader does not rely on how it reads the other operators.
    quoted_expansion_quote: bool,
}

impl ShellCuts {
    /// At the start of a text: its own frame alone, with no quote open.
    fn new() -> Self {
        let cuts = Self {
            frames: vec![(None, None)],
            subshells: vec![false],
            taken: None,
            quoted_expansion_quote: false,
        };
        assert!(cuts.is_plain(), "a text starts plain");
        assert!(!cuts.in_quoted_expansion(), "a text starts outside any expansion");
        cuts
    }

    /// True if no quote is open, no character is taken and the innermost frame is no parameter
    /// expansion `${..}`, where a `#` may start a comment.
    fn is_plain(&self) -> bool {
        let (quote, closer) = self.frames.last().copied().unwrap_or((None, None));
        assert!(!self.frames.is_empty(), "the text's own frame stays");
        assert!(quote.is_none_or(|open| "'\"$".contains(open)), "a quote is one of three");
        quote.is_none() && self.taken.is_none() && closer != Some('}')
    }

    /// True if the innermost frame is a parameter expansion `${..}` that opens within double
    /// quotes: a `"` is open in the frame around it, or in one further out with only expansions
    /// that have no quote open between them. A `$(..)` or subshell between them starts unquoted,
    /// so the search ends there. A quote open in the innermost frame itself does not count.
    fn in_quoted_expansion(&self) -> bool {
        let inside = self.frames.last().is_some_and(|&(_, closer)| closer == Some('}'));
        let mut around = self.frames.iter().rev().skip(1);
        let enclosing = around.find(|&&(quote, closer)| quote.is_some() || closer != Some('}'));
        assert!(!self.frames.is_empty(), "the text's own frame stays");
        assert!(!inside || enclosing.is_some(), "the text's own frame ends the search");
        inside && enclosing.is_some_and(|&(quote, _)| quote == Some('"'))
    }

    /// True if the innermost frame is a subshell `(..)`, which a `)` closes.
    fn in_subshell(&self) -> bool {
        assert_eq!(self.subshells.len(), self.frames.len(), "a flag per frame");
        assert_eq!(self.subshells.first(), Some(&false), "the text is no subshell");
        self.subshells.last() == Some(&true)
    }

    /// Reads `character`, followed by `next`: true if the text is cut at it, which is then
    /// part of no command.
    fn cuts(&mut self, character: char, next: Option<char>) -> bool {
        let (quote, closer) = self.frames.last().copied().unwrap_or((None, None));
        let nested = self.frames.len() > 1;
        if character == '\'' && self.in_quoted_expansion() {
            self.quoted_expansion_quote = true;
        }
        if let Some(cut) = self.taken.take() {
            return cut;
        }
        let cut = match (quote, character) {
            (Some('\'' | '$'), '\'') | (Some('"'), '"') => self.set_quote(None),
            (Some('\''), _) => false,
            (_, '\\') => {
                self.taken = Some(false);
                false
            }
            (Some('$'), _) => false,
            (None, '\'' | '"') => self.set_quote(Some(character)),
            // `$$` is one word, the shell's process ID: its second `$` opens nothing.
            (_, '$') if next == Some('$') => {
                self.taken = Some(false);
                false
            }
            (None, '$') if next == Some('\'') => {
                self.taken = Some(false);
                self.set_quote(Some('$'))
            }
            (None, ')') => !(closer == Some(')') && nested) || self.close(),
            (_, '$') if next == Some('(') => {
                self.taken = Some(true);
                self.open(')')
            }
            // A parameter expansion `${..}` is part of its word: its `${` and `}` cut nothing, and
            // a `#` inside it starts no comment.
            (_, '$') if next == Some('{') => {
                self.taken = Some(false);
                !self.open('}')
            }
            // The expansion closes, and the text is not cut there.
            (None, '}') if closer == Some('}') && nested => !self.close(),
            // Inside an expansion, as in `${x#(}`, a `(` is part of the word.
            (None, '(') if closer != Some('}') => self.open_subshell(),
            (Some(_), _) => false,
            (None, _) => "\n;|&`".contains(character),
        };
        assert!(!self.frames.is_empty(), "the text's own frame stays");
        assert!(!cut || quote.is_none() || character == '$', "a quote cuts only at `$(`");
        cut
    }

    /// Sets the quote open in the innermost frame; false, as a quote cuts nothing.
    fn set_quote(&mut self, quote: Option<char>) -> bool {
        assert!(!self.frames.is_empty(), "the text's own frame stays");
        if let Some(frame) = self.frames.last_mut() {
            frame.0 = quote;
        }
        assert_eq!(self.frames.last().and_then(|&(open, _)| open), quote, "the quote is set");
        false
    }

    /// Closes the innermost frame, which is not the text's own; true.
    fn close(&mut self) -> bool {
        assert!(self.frames.len() > 1, "only a nested frame closes");
        let closed = self.frames.pop().is_some() && self.subshells.pop().is_some();
        assert_eq!(self.subshells.len(), self.frames.len(), "a flag per frame");
        closed
    }

    /// Opens a substitution `$(..)` or an expansion `${..}` that `closer` closes, with no quote
    /// open in it; true, as the text is cut there.
    fn open(&mut self, closer: char) -> bool {
        let before = self.frames.len();
        self.frames.push((None, Some(closer)));
        self.subshells.push(false);
        assert_eq!(self.frames.len(), before + 1, "one frame opens");
        assert!(")}".contains(closer), "a substitution or expansion closes");
        true
    }

    /// Opens a subshell `(..)`, with no quote open in it; true, as the text is cut there.
    fn open_subshell(&mut self) -> bool {
        let opened = self.open(')');
        if let Some(flag) = self.subshells.last_mut() {
            *flag = true;
        }
        assert!(self.in_subshell(), "the subshell is the innermost frame");
        opened
    }
}

/// What is wrong with one shell `command` of the step that mints the CI app's token, if it is
/// a `trap` other than `trap 'rm -f <file>' <SIGNALS>` or an `export` of anything but the
/// variable `token` that the mint is assigned to; `None` for any other command. The first word
/// is read without its quotes and backslashes, as the shell reads it, so `"trap"` is a `trap`;
/// only the plain form passes.
fn builtin_problem(command: &str, token: Option<&str>) -> Option<&'static str> {
    let words: Vec<&str> = command.split_whitespace().collect();
    let quoted: Vec<&str> = command.split('\'').collect();
    let removes = quoted.get(1).is_some_and(|action| {
        let parts: Vec<&str> = action.split_whitespace().collect();
        parts.len() == 3
            && parts.starts_with(&["rm", "-f"])
            && !action.contains(['`', ';', '|', '&'])
            && !action.contains("$(")
    });
    let signals = quoted.get(2).is_some_and(|rest| {
        rest.split_whitespace()
            .all(|signal| signal.chars().all(|letter| letter.is_ascii_uppercase()))
    });
    let head = quoted.first().is_some_and(|before| before.trim() == "trap");
    // The shell reads the first word without its quotes and backslashes, as in `"trap"`.
    let first: Option<String> = words
        .first()
        .map(|word| word.chars().filter(|letter| !"'\"\\".contains(*letter)).collect());
    let found = match first.as_deref() {
        Some("trap") if !(quoted.len() == 3 && head && removes && signals) => Some("a `trap`"),
        Some("export") if token.is_none_or(|name| words != ["export", name]) => Some("an `export`"),
        _ => None,
    };
    assert!(found.is_none() || !words.is_empty(), "a problem has a command");
    assert!(quoted.len() <= command.len() + 1, "a part per quote, and one more");
    found
}

/// The programs that the shell `script` runs, as [`script_commands`] finds them.
fn script_programs(script: &[&str]) -> Vec<String> {
    script_commands(script).into_iter().map(|(program, _)| program).collect()
}

/// The programs that the shell `script` runs, each with the words that follow it in its
/// command: when the program ends its own word, the words after it up to the end of the
/// command, its line, or a word that ends in `)`, a backtick or `"`, which is the last, each
/// without the `)`, backticks and `"` that end it; none otherwise. A program is the first
/// word of each command that is not a variable assignment, also inside `$(..)` and backticks,
/// inside double quotes too. A command starts a line, follows `|`, `||`, `&&`, `;` or `&`, glued
/// to a word or not, or follows assignments; a trailing `\` joins two lines, and a word that
/// starts with `#` ends the line.
fn script_commands(script: &[&str]) -> Vec<(String, Vec<String>)> {
    let mut programs = Vec::new();
    let mut rests: Vec<Vec<String>> = Vec::new();
    // The program whose command the next word continues, if any.
    let mut pending: Option<usize> = None;
    let mut expect = true;
    // While the substitution of an assignment `X=$(..)` is open, the number of its `(` not yet
    // closed; once they all are, a command may follow.
    let mut assigned: Option<usize> = None;
    // A `;` never ends a word: each is spaced into a word of its own.
    let closer = |character: char| ")`\"".contains(character);
    for line in script {
        let code = line.trim();
        let joined = code.strip_suffix('\\');
        // A separator glued to a word, as in `a;b` or `a|b`, still starts a command.
        let spaced: String = joined
            .unwrap_or(code)
            .chars()
            .flat_map(|character| {
                if ";|&".contains(character) { vec![' ', character, ' '] } else { vec![character] }
            })
            .collect();
        for word in spaced.split_whitespace() {
            if word.starts_with('#') {
                break;
            }
            if matches!(word, "|" | "||" | "&&" | ";" | "&") {
                (expect, pending) = (true, None);
                continue;
            }
            assert!(pending.is_none_or(|index| index < rests.len()), "a pending program is found");
            if let Some(rest) = pending.and_then(|index| rests.get_mut(index)) {
                rest.push(word.trim_end_matches(closer).to_owned());
            }
            // A word that closes a substitution or a quote ends the command it continues.
            pending = pending.filter(|_| !word.ends_with(closer));
            let opens = shell_assignment(word).and_then(substituted).is_some();
            if expect && opens && assigned.is_none() {
                assigned = Some(0);
            }
            let before = programs.len();
            word_programs(word, &mut expect, &mut programs);
            rests.resize(programs.len(), Vec::new());
            let last = programs.last().filter(|_| programs.len() > before);
            if last.is_some_and(|program| word.ends_with(program.as_str())) {
                pending = Some(programs.len() - 1);
            }
            if let Some(open) = assigned.map(|open| open + word.matches('(').count()) {
                assigned = open.checked_sub(word.matches(')').count()).filter(|&left| left > 0);
                expect = expect || assigned.is_none();
            }
        }
        if joined.is_none() {
            (expect, assigned, pending) = (true, None, None);
        }
    }
    assert!(programs.iter().all(|program| !program.is_empty()), "a program has a name");
    let bytes: usize = script.iter().map(|line| line.len()).sum();
    assert!(programs.len() <= bytes, "at most one program per byte");
    assert_eq!(rests.len(), programs.len(), "the words that follow, or none, per program");
    programs.into_iter().zip(rests).collect()
}

/// Adds to `programs` the program that the shell `word` runs, if any, given whether a command
/// is `expecting` at its start: one at most. Where none is expected, a program can start only
/// inside the word's first `$(..)` or backtick substitution; an assignment `NAME=value` runs
/// only what starts the substitution in its value. The openers at the start, `$(`, `(`, a
/// backtick and `"`, are stripped, and the program is what is left, cut at its trailing `)`,
/// backticks and `"`, so a substitution glued after a program stays part of it, as in
/// `a$(b)`. Sets `expecting` to whether a command may follow the word.
fn word_programs(word: &str, expecting: &mut bool, programs: &mut Vec<String>) {
    let count = programs.len();
    let mut rest = word;
    // A `;` never ends a word: `script_commands` spaces each into a word of its own.
    let closer = |character: char| ")`\"".contains(character);
    // Each turn that does not return makes `rest` shorter by a character at least, and a turn
    // on an empty `rest` returns at once.
    for _ in word.chars() {
        let opened = rest
            .strip_prefix("$(")
            .or_else(|| rest.strip_prefix('('))
            .or_else(|| rest.strip_prefix('`'))
            .or_else(|| rest.strip_prefix('"'));
        match (*expecting, opened, shell_assignment(rest)) {
            (true, Some(inner), _) => rest = inner,
            // `NAME=value`: a substitution in the value runs, and a command may follow.
            (true, None, Some(value)) => match substituted(value) {
                Some(inner) => rest = inner,
                None => return,
            },
            (true, None, None) => {
                let program = rest.trim_end_matches(closer);
                if program.is_empty() {
                    return;
                }
                programs.push(program.to_owned());
                // Only closers follow the program, and of them only a backtick may open a
                // substitution, after which a command may follow.
                *expecting = rest.strip_prefix(program).is_some_and(|after| after.contains('`'));
                assert_eq!(programs.len(), count + 1, "the turn adds one program");
                assert!(word.contains(program), "the program is part of the word");
                return;
            }
            (false, _, _) => match substituted(rest) {
                Some(inner) => {
                    rest = inner;
                    *expecting = true;
                }
                None => return,
            },
        }
    }
    assert_eq!(programs.len(), count, "a turn that adds a program returns");
    assert!(word.ends_with(rest), "the rest is the end of the word");
}

/// The text inside the first `$(..)` or backtick substitution that `text` opens, from its start,
/// or `None` if it opens none.
fn substituted(text: &str) -> Option<&str> {
    let dollar = text.find("$(").map(|position| position + 2);
    let tick = text.find('`').map(|position| position + 1);
    let start = dollar.into_iter().chain(tick).min();
    let inner = start.map(|position| text.get(position..).unwrap_or_default());
    assert!(inner.is_none_or(|rest| text.ends_with(rest)), "the inside is the end of the text");
    assert!(inner.is_none_or(|rest| rest.len() < text.len()), "the opener is left out");
    inner
}

/// The value of the shell assignment `word`, `NAME=value`, or `None` if it is none.
fn shell_assignment(word: &str) -> Option<&str> {
    let (name, value) = word.split_once('=')?;
    let is_name = name
        .starts_with(|character: char| character.is_ascii_alphabetic() || character == '_')
        && name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_');
    assert!(!is_name || !name.is_empty(), "a name has a first character");
    assert!(value.len() < word.len(), "the value follows the `=`");
    is_name.then_some(value)
}

/// The `cargo xtask` commands in `words`: the lower-case words after each `cargo xtask`, up to
/// the first option or argument, joined by spaces.
fn xtask_commands(words: &[&str]) -> Vec<String> {
    let mut commands = Vec::new();
    for (position, word) in words.iter().enumerate() {
        let after = words.get(position + 1..).unwrap_or_default();
        let is_cargo = word.trim_start_matches(['$', '(']) == "cargo";
        if let Some((&"xtask", arguments)) = after.split_first().filter(|_| is_cargo) {
            commands.push(xtask_command(arguments.iter().copied()));
        }
    }
    assert!(commands.len() <= words.len(), "each command takes words");
    assert!(commands.iter().all(|command| !command.starts_with('-')), "no option is a command");
    commands
}

/// The `cargo xtask` command that `arguments`, the words after `cargo xtask`, run: the
/// lower-case words up to the first option or argument, joined by spaces.
fn xtask_command<'word>(arguments: impl Iterator<Item = &'word str>) -> String {
    let command: Vec<&str> = arguments
        .take_while(|argument| {
            !argument.is_empty()
                && argument
                    .chars()
                    .all(|character| character.is_ascii_lowercase() || character == '-')
                && !argument.starts_with('-')
        })
        .collect();
    assert!(command.iter().all(|word| !word.is_empty()), "a command has no empty word");
    command.join(" ")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::check;

    // Goal: debt markers are flagged with their line number.
    #[test]
    fn debt_marker_rule_fires() {
        let source = format!("fn main() {{}}\n// {}: later.\n", concat!("TO", "DO"));
        let violations = check(Path::new("fixture.rs"), &source);
        assert_eq!(violations.len(), 1);
        assert_eq!((violations[0].rule, violations[0].line), ("debt-marker", 2));
    }

    // Goal: a test in the product, `crates/` and `apps/`, needs a comment above its attributes;
    // other attributes may sit in between. The tools' tests need none.
    #[test]
    fn test_goal_rule_fires() {
        let rules = |text: &str| {
            let violations = check(Path::new("crates/solver/src/example.rs"), text);
            violations.iter().map(|violation| violation.rule).collect::<Vec<_>>()
        };
        assert_eq!(rules("\n#[test]\nfn a() {}\n"), ["test-goal"]);
        let tool = check(Path::new("xtask/src/example.rs"), "\n#[test]\nfn a() {}\n");
        assert_eq!(tool.len(), 0, "a tool's test");
        assert_eq!(rules("// Goal: x.\n#[test]\n#[should_panic]\nfn a() {}\n"), Vec::<&str>::new());
        assert_eq!(rules("// Goal: x.\n#[cfg(miri)]\n#[test]\nfn a() {}\n"), Vec::<&str>::new());
    }

    // Goal: a test below a `tests/` directory of `crates/reference` names its tier in its goal
    // comment, by one of the six names, on one line or across two. Other tests outside the
    // solver's `*_reference.rs` need none, and a test without a goal comment is reported by
    // `test-goal` alone.
    #[test]
    fn tier_tag_rule_fires() {
        let found = |path: &str, text: &str| -> Vec<(&str, u32)> {
            let mut violations = check(Path::new(path), text);
            violations.extend(super::tier_tag(Path::new(path), text));
            violations.iter().map(|violation| (violation.rule, violation.line)).collect()
        };
        let reference = |text: &str| found("crates/reference/tests/a.rs", text);
        let untagged = "// Goal: x.\n#[test]\nfn a() {}\n";
        let clean = Vec::<(&str, u32)>::new();
        assert_eq!(reference(untagged), [("tier-tag", 2)], "no tier");
        let nested = found("crates/reference/src/euler/tests/a.rs", untagged);
        assert_eq!(nested, [("tier-tag", 2)], "any `tests/` directory of the crate");
        for path in
            ["crates/reference/src/tests.rs", "crates/solver/tests/a.rs", "crates/reference/tests"]
        {
            assert_eq!(found(path, untagged), clean, "not in the rule's reach: {path}");
        }
        assert_eq!(reference("#[test]\nfn a() {}\n"), [("test-goal", 1)], "one report");

        let goal =
            |sentence: &str| reference(&format!("// Goal: {sentence}\n#[test]\nfn a() {{}}\n"));
        for name in
            ["invariants", "symmetry", "determinism", "convergence", "exact-solution", "regression"]
        {
            assert_eq!(goal(&format!("x ({name} tier).")), clean, "the {name} tier");
        }
        assert_eq!(goal("x (invariants tier, positivity)."), clean, "a note after the tier");
        assert_eq!(goal("x (invariants\n// tier). Method: y."), clean, "wrapped");
        for sentence in ["x (tier).", "x (fast tier).", "invariants of a tier.", "x (symmetry)."] {
            assert_eq!(goal(sentence), [("tier-tag", 2)], "names no tier: {sentence}");
        }

        let apart = "// (symmetry tier)\n\n// Goal: x.\n#[test]\nfn a() {}\n";
        assert_eq!(reference(apart), [("tier-tag", 4)], "another comment's tier");
        let attributes = "// Goal: x (symmetry tier).\n#[cfg(miri)]\n#[test]\nfn a() {}\n";
        assert_eq!(reference(attributes), clean, "attributes between");
        let second = "// Goal: x (symmetry tier).\n#[test]\nfn a() {}\n// Goal: y.\n#[test]\n";
        assert_eq!(reference(second), [("tier-tag", 5)], "each test names its own");
    }

    // Goal: a test of a `crates/solver/tests/*_reference.rs` names its tier too, or says that it
    // has none, which a test of `crates/reference` may not. The solver's other tests need
    // neither.
    #[test]
    fn tier_tag_rule_reads_the_solvers_reference_tests() {
        let lines = |path: &str, goal: &str| -> Vec<u32> {
            let text = format!("// Goal: {goal}\n#[test]\nfn a() {{}}\n");
            let violations = super::tier_tag(Path::new(path), &text);
            assert!(violations.iter().all(|violation| violation.rule == "tier-tag"), "{path}");
            violations.iter().map(|violation| violation.line).collect()
        };
        let solver = "crates/solver/tests/euler_reference.rs";
        let clean = Vec::<u32>::new();
        assert_eq!(lines(solver, "x."), [2], "no tier named");
        assert_eq!(lines(solver, "x (fast tier)."), [2], "not a tier");
        assert_eq!(lines(solver, "x (none)."), [2], "no word `tier`");
        assert_eq!(lines(solver, "x (symmetry tier)."), clean, "a tier");
        assert_eq!(lines(solver, "x (no tier: a refusal)."), clean, "said to have none");
        assert_eq!(lines(solver, "x (no\n// tier: a refusal)."), clean, "wrapped");
        assert_eq!(lines(solver, "x (no tier: `init` refuses)."), clean, "a code span");
        for reasonless in ["x (no tier).", "x (no tier:).", "x (no tier: ). Method: y."] {
            assert_eq!(lines(solver, reasonless).len(), 1, "no reason: {reasonless}");
        }
        assert_eq!(lines("crates/reference/tests/a.rs", "x (no tier: a refusal)."), [2]);
        for path in [
            "crates/solver/tests/reference.rs",
            "crates/solver/tests/a_reference_run.rs",
            "crates/solver/tests/common/a_reference.rs",
            "crates/solver/src/a_reference.rs",
            "crates/kernels/tests/a_reference.rs",
        ] {
            assert_eq!(lines(path, "x."), clean, "not in the rule's reach: {path}");
        }
    }

    /// The lines on which `comment-history` reports in the Rust source `text` at `path`.
    fn history_lines_at(path: &str, text: &str) -> Vec<u32> {
        let violations = check(Path::new(path), text);
        let history = violations.iter().filter(|violation| violation.rule == "comment-history");
        history.map(|violation| violation.line).collect()
    }

    /// The lines on which `comment-history` reports in the Rust source `text`.
    fn history_lines(text: &str) -> Vec<u32> {
        history_lines_at("crates/solver/src/example.rs", text)
    }

    // Goal: an issue number is reported in every kind of line comment, on its own line, and in
    // a comment after code.
    #[test]
    fn comment_history_rule_fires() {
        assert_eq!(history_lines("// Ghost cells first (#57).\nfn a() {}\n"), [1]);
        assert_eq!(history_lines("fn a() {}\n/// See issue #3.\nfn b() {}\n"), [2]);
        assert_eq!(history_lines("//! Read once (review of #57).\n"), [1]);
        assert_eq!(history_lines("// The bound (#98's review) holds.\n"), [1]);
        assert_eq!(history_lines("fn a() {} // see #12\n"), [1]);
        assert_eq!(history_lines("// One.\n// Two, #5.\n// Three, #6.\n"), [2, 3]);
        let message = &check(Path::new("a.rs"), "// #1\n")[0].message;
        assert!(message.contains("drop the reference and keep the reason"), "{message}");
    }

    // Goal: code is not prose: a number inside a code span of any backtick length, even one
    // that spans two lines of a block, or inside a fenced block, passes; so does a `#` before a
    // letter. An unclosed backtick's text is read as prose.
    #[test]
    fn comment_history_reads_only_prose() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("/// Pass `#1` as `#2`.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// Write ``a `#1` b`` here.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// The span `a\n/// #1` ends here.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// ```\n/// f(#1);\n/// ```\nfn a() {}\n"), none);
        assert_eq!(history_lines("// See #[test] and #a.\n"), none);
        assert_eq!(history_lines("/// An odd ` tick, then #4.\nfn a() {}\n"), [1]);
        assert_eq!(history_lines("/// ```\n/// f();\n/// ```\n/// Then #4.\nfn a() {}\n"), [4]);
        assert_eq!(history_lines("/// ````\n/// ```\n/// f(#1);\n/// ````\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// ```x``` is code.\n/// Fixed in #12.\nfn a() {}\n"), [2]);
        assert_eq!(history_lines("/// ```a```\n/// f(#1);\n/// ```\nfn a() {}\n"), [2]);
    }

    // Goal: the lexer skips exactly each literal and block comment, no byte more or less, so a
    // comment right after one is found and none is found inside one. Each case tells the lexer
    // from one that resumes a byte or more early or late; some are token sequences that no
    // compiler accepts, which the lexer reads all the same. An indented comment line is read
    // too.
    #[test]
    fn comment_history_lexer_resumes_exactly() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("    // In\n    // #14.\n"), [2]);
        assert_eq!(history_lines("fn a() {} /* x */ // #1\n"), [1]);
        assert_eq!(history_lines("const A: &str = r##\"##// #1\"##;\n"), none);
        assert_eq!(history_lines("const B: char = '\"'; // #1\n"), [1]);
        assert_eq!(history_lines("'a'\"'// #1\n"), none);
        assert_eq!(history_lines("/* a */*/ // #1\n"), [1]);
        assert_eq!(history_lines("/* /*/ */ // #1 */\n"), none);
        assert_eq!(history_lines("fn a() {} /* x /* y */ z */ // #1\n"), [1]);
        assert_eq!(history_lines("/*/ // #1 */\n"), none, "`/*` is read whole");
        assert_eq!(history_lines("/**/ // #1\n"), [1], "and no byte after it");
        assert_eq!(history_lines("/* x */// #1\n"), [1], "nor after `*/`");
        assert_eq!(history_lines("const A: &str = r\"\"; // #1\n"), [1], "nor after `r\"`");
    }

    // Goal: a raw string starts at `r`, `br` or `cr` that ends no word, and its backslash
    // escapes nothing, unlike a plain string's; a character literal is skipped whole, an escaped
    // one too, and no byte after it. Each case tells a lexer that reads one of these wrong from
    // one that reads it right; most are token sequences that no compiler accepts.
    #[test]
    fn comment_history_lexer_reads_literals_exactly() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("x_r\"\\\" // #1 \";\n"), none, "`r` after `_`");
        assert_eq!(history_lines("xr\"\\\" // #1 \";\n"), none, "`r` after a letter");
        assert_eq!(history_lines("const A: &[u8] = br\"\\\"; // #1\n"), [1], "`br`");
        assert_eq!(history_lines("const A: &CStr = cr\"\\\"; // #1\n"), [1], "`cr`");
        assert_eq!(history_lines("xbr\"\\\" // #1 \";\n"), none, "`br` after a letter");
        assert_eq!(history_lines("x_br\"\\\" // #1 \";\n"), none, "`br` after `_`");
        assert_eq!(history_lines("'\\'' '\"' // #1\n"), [1], "an escaped quote");
        assert_eq!(history_lines("'\\\"' '\"' // #1\n"), [1], "an escaped double quote");
        assert_eq!(history_lines("const Q: char = '\\\"'; // #1\n"), [1]);
        assert_eq!(history_lines("'\\\"'\"// #1\"\n"), none, "a string right after one");
        assert_eq!(history_lines("'\\n'\"x\" // #1\n"), [1], "an escaped letter");
    }

    // Goal: a fence closes once, and its closer opens no new fence; a code span closes once,
    // and its closing run opens no new span. So the text between two fenced blocks, or between
    // two spans, is prose.
    #[test]
    fn comment_history_closers_open_nothing() {
        let fences = "/// ```\n/// a\n/// ```\n/// Fixed in #12.\n/// ```\nfn a() {}\n";
        assert_eq!(history_lines(fences), [4]);
        // A closer right below its opener: the fence holds no line, and line 4 opens none.
        let empty = "/// ```\n/// ```\n/// Fixed in #12.\n/// ```\nfn a() {}\n";
        assert_eq!(history_lines(empty), [3]);
        assert_eq!(history_lines("/// `a` #1 `b`.\nfn a() {}\n"), [1]);
    }

    // Goal: a fence that nothing closes is plain text and hides no line after it, in a doc
    // comment or after code; a `//` comment has no fences at all, so a lone ``` hides nothing.
    #[test]
    fn comment_history_unclosed_fences_hide_nothing() {
        assert_eq!(history_lines("// ```\n// Fixed in #12.\n"), [2]);
        assert_eq!(history_lines("let a = 1; // ```\n// Fixed in #12.\n"), [2]);
        assert_eq!(history_lines("/// ```\n/// Fixed in #12.\nfn a() {}\n"), [2]);
        // A blank line splits the two ``` runs into two paragraphs, so no code span pairs them:
        // only a fence would hide line 4, and a `//` comment has none.
        assert_eq!(history_lines("// ```\n// a\n//\n// f(#1);\n// ```\n"), [4]);
        let doc = "/// ```\n/// a\n///\n/// f(#1);\n/// ```\nfn a() {}\n";
        assert_eq!(history_lines(doc), Vec::<u32>::new());
    }

    // Goal: each code span is blanked whole, its backticks included, one space per byte, and
    // nothing else: a run of backticks that nothing closes stays.
    #[test]
    fn code_spans_are_blanked_exactly() {
        assert_eq!(super::without_code_spans("a ``b`` c"), "a       c");
        assert_eq!(super::without_code_spans("`a` b"), "    b");
        assert_eq!(super::without_code_spans("a ` b"), "a ` b");
    }

    // Goal: a code span stays inside its paragraph, as in Markdown, so a stray backtick does not
    // hide history after a blank comment line or a fence; within a paragraph it does.
    #[test]
    fn comment_history_code_spans_end_with_the_paragraph() {
        let text = "/// Uses a ` tick.\n///\n/// Fixed in #12, see `b`.\nfn a() {}\n";
        assert_eq!(history_lines(text), [3]);
        let fenced = "/// A ` tick.\n/// ```\n/// f();\n/// ```\n/// Fixed in #12, see `b`.\n";
        assert_eq!(history_lines(fenced), [5]);
        assert_eq!(history_lines("// The ` key.\n// Fixed in #12, see `b`.\n"), Vec::<u32>::new());
    }

    // Goal: a comment trails code exactly when code comes before it on its own line: not on the
    // first line, not after white space alone, and not on the line after code.
    #[test]
    fn line_comments_trail_only_code_on_their_line() {
        let comments = super::line_comments("// a\nb // c\n  // d\n");
        let trailing: Vec<bool> = comments.iter().map(|comment| comment.trailing).collect();
        assert_eq!(trailing, [false, true, false]);
    }

    // Goal: `//` inside string, raw string and character literals and block comments opens no
    // comment, and a lifetime is no character literal. Comments of different kinds, or one
    // after code, start blocks of their own; comment lines below one after code continue it.
    #[test]
    fn comment_history_reads_only_comments() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("const A: &str = \"// #1 \\\" // #2\";\n"), none);
        assert_eq!(history_lines("const A: &str = r##\"// \"#1\n// #2\"##;\n"), none);
        assert_eq!(history_lines("const A: &str = r#\"a\"#; // #1\n"), [1]);
        assert_eq!(history_lines("const A: &[u8] = br\"// #1\";\nconst B: char = '\"';\n"), none);
        assert_eq!(history_lines("const C: char = '\\'';\n// #3\n"), [2]);
        assert_eq!(history_lines("/* a /* // #1 */ // #2 */\nfn a() {}\n"), none);
        assert_eq!(history_lines("fn f<'a>(x: &'a str) {} // #1\n"), [1]);
        assert_eq!(history_lines("const S: &str = \"é\"; // #1 é\n"), [1]);
        assert_eq!(history_lines("// An `a\n/// #1` b.\nfn a() {}\n"), [2]);
        assert_eq!(history_lines("// An `a\nfn a() {} // #1` b.\n"), [2]);
        assert_eq!(history_lines("fn a() {} // An `a\n// #1` b.\n"), none);
    }

    // Goal: compiler test input under `lints/ui/` is exempt, and so is a fixture's virtual-path
    // line, but not the rest of the fixture.
    #[test]
    fn comment_history_exemptions_hold() {
        assert_eq!(
            history_lines_at("lints/ui/recursion.rs", "// Issue #160.\n"),
            Vec::<u32>::new()
        );
        let fixture = "// path: crates/solver/src/x#1.rs\n// Issue #2.\n";
        assert_eq!(history_lines(fixture), [2]);
    }

    /// The lines on which `cargo-locked` reports in `text`, read as the justfile.
    fn unlocked_lines(text: &str) -> Vec<u32> {
        let violations = super::check_cargo_locked(Path::new("justfile"), text);
        assert!(violations.iter().all(|violation| violation.rule == "cargo-locked"));
        violations.iter().map(|violation| violation.line).collect()
    }

    // Goal: a cargo command without `--locked` is reported on its line, alone, after
    // `$(` or a justfile's `@`, and in a `run:` value; with `--locked` it is not.
    #[test]
    fn cargo_without_locked_is_reported() {
        let none = Vec::<u32>::new();
        assert_eq!(unlocked_lines("a:\n    cargo build --workspace\n"), [2]);
        assert_eq!(unlocked_lines("a:\n    cargo build --workspace --locked\n"), none);
        assert_eq!(unlocked_lines("@out=$(cargo test 2>&1) || exit 1\n"), [1]);
        assert_eq!(unlocked_lines("@out=$(cargo test --locked 2>&1) || exit 1\n"), none);
        assert_eq!(unlocked_lines("x=$(cargo metadata --locked)\n"), none);
        assert_eq!(unlocked_lines("@cargo test\n"), [1]);
        assert_eq!(unlocked_lines("      - run: cargo test\n"), [1]);
        assert_eq!(unlocked_lines("        run: cargo test --locked\n"), none);
        assert_eq!(unlocked_lines(": cargo test\n"), [1], "an empty key is no YAML key");
        assert_eq!(unlocked_lines("echo a:b; cargo test\n"), [1]);
        assert_eq!(unlocked_lines("cargo +nightly xtask tidy\n"), none);
    }

    // Goal: the rule reads an action's layout as it reads a workflow's: the `run:` block of a
    // step below `runs:` is code, and a step's `name: cargo build` is not. That
    // tidy sends an action to this rule at all is tested with the file kinds, in `tidy.rs`.
    #[test]
    fn composite_action_steps_are_read() {
        let action = |run: &str| {
            let text = format!(
                "name: setup\nruns:\n  using: composite\n  steps:\n    - name: cargo build\n      \
                 shell: bash\n      run: |\n        {run}\n"
            );
            let violations =
                super::check_cargo_locked(Path::new(".github/actions/setup/action.yml"), &text);
            assert!(violations.iter().all(|violation| violation.rule == super::CARGO_LOCKED));
            violations.iter().map(|violation| violation.line).collect::<Vec<u32>>()
        };
        assert_eq!(action("cargo install just@1.59.0"), [8]);
        assert_eq!(action("cargo install --locked just@1.59.0"), Vec::<u32>::new());
    }

    // Goal: comments, YAML keys other than `run`, quoted text and words that only contain
    // `cargo` are no commands.
    #[test]
    fn cargo_outside_commands_is_not_reported() {
        let none = Vec::<u32>::new();
        assert_eq!(unlocked_lines("# cargo test\n    # cargo test\n"), none);
        assert_eq!(unlocked_lines("      - name: cargo test\n"), none);
        assert_eq!(unlocked_lines("    timeout-minutes: cargo test\n  a_b: cargo test\n"), none);
        assert_eq!(unlocked_lines("echo \"run cargo test\"\n"), none);
        assert_eq!(unlocked_lines("echo 'run cargo test'\n"), none);
        assert_eq!(unlocked_lines("echo \"it's\" && cargo test\n"), [1]);
        assert_eq!(unlocked_lines("echo 'a' && cargo test\n"), [1]);
        assert_eq!(unlocked_lines("~/.cargo/bin/cargo-mutants test\nxcargo test\n"), none);
        assert_eq!(unlocked_lines("cargo build # --locked\n"), [1], "a comment passes nothing");
    }

    // Goal: a command ends at `|`, `||`, `&&`, `)` or `;`, and cargo's own words end at `--`,
    // so a later word does not lock it; a trailing `\` joins the next line, also at the end of
    // the file.
    #[test]
    fn cargo_command_ends_where_the_shell_ends_it() {
        let none = Vec::<u32>::new();
        assert_eq!(unlocked_lines("cargo build | tee --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo build || x --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo build && cargo test --locked\n"), [1]);
        assert_eq!(unlocked_lines("$(cargo build) --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo build; x --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo run -- --locked\n"), [1], "the program's flag");
        assert_eq!(unlocked_lines("cargo run --locked -- -q\n"), none);
        assert_eq!(unlocked_lines("x=$(cargo run --)\ny=$(cargo run --;\n"), [1, 2]);
        assert_eq!(unlocked_lines("a:\n  cargo test \\\n    --locked\n"), none);
        assert_eq!(unlocked_lines("echo a \\\n  && cargo test \\\n  -q\n"), [2]);
        assert_eq!(unlocked_lines("cargo test \\"), [1]);
        assert_eq!(unlocked_lines("cargo test \\\n\ncargo b --locked\n"), [1]);
    }

    // Goal: `cargo xtask`, `cargo mutants --list` and `cargo gamma list` are exempt; any other
    // `cargo mutants` or `cargo gamma` run needs `--cargo-arg=--locked`, and is told so.
    #[test]
    fn cargo_xtask_and_mutants_listings_are_exempt() {
        let none = Vec::<u32>::new();
        assert_eq!(unlocked_lines("cargo xtask tidy\ncargo -q xtask tidy\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --in-diff pr.diff --list\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --cargo-arg=--locked\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo gamma list mutants --json\n"), none);
        assert_eq!(unlocked_lines("cargo gamma run --cargo-arg=--locked\n"), none);
        assert_eq!(unlocked_lines("cargo gamma run --locked\n"), [1]);
        assert_eq!(unlocked_lines("cargo gamma run --re list\n"), [1], "list as a value");
        let gamma = super::check_cargo_locked(Path::new("justfile"), "cargo gamma run\n");
        assert!(gamma[0].message.contains("`cargo gamma` without"), "{gamma:?}");
        let violations =
            super::check_cargo_locked(Path::new("justfile"), "cargo mutants\ncargo nextest\n");
        assert!(violations[0].message.contains("add `--cargo-arg=--locked`"));
        assert!(violations[1].message.contains("add `--locked`"));
    }

    /// The lines and messages that `workflow-key-job` reports in the workflow `text`.
    fn key_job_reports(text: &str) -> Vec<(u32, String)> {
        let violations = super::check_workflow(Path::new(".github/workflows/demo.yml"), text);
        let key_jobs =
            violations.into_iter().filter(|violation| violation.rule == "workflow-key-job");
        key_jobs.map(|violation| (violation.line, violation.message)).collect()
    }

    /// The lines on which `workflow-key-job` reports in the workflow `text`.
    fn key_job_lines(text: &str) -> Vec<u32> {
        key_job_reports(text).into_iter().map(|(line, _)| line).collect()
    }

    /// A workflow whose job `key`, on line 3, holds the CI app's key as the rule asks: the
    /// key's step starts on line 6, and the token's step on line 10.
    fn ci_key_workflow() -> String {
        [
            "on: workflow_run",
            "jobs:",
            "  key:",
            "    environment: nami-ci",
            "    steps:",
            "      - name: Write the key",
            "        env:",
            "          NAMI_CI_PRIVATE_KEY: ${{ secrets.NAMI_CI_PRIVATE_KEY }}",
            "        run: printf '%s' \"${NAMI_CI_PRIVATE_KEY}\" > key.pem",
            "      - name: cargo xtask queue failed",
            "        env:",
            "          NAMI_AGENT_APP: ci",
            "          NAMI_AGENT_PERMISSIONS: '{\"issues\":\"write\"}'",
            "        run: |",
            "          NAMI_FILING_TOKEN=$(target/debug/agent-token)",
            "          cargo xtask queue failed --run 1",
            "",
        ]
        .join("\n")
    }

    /// A workflow whose job `post`, on line 3, holds the reviewer app's key as `review.yml`
    /// does: its key's step starts on line 6.
    fn reviewer_key_workflow() -> String {
        [
            "on: workflow_run",
            "jobs:",
            "  post:",
            "    environment: nami-reviewer",
            "    steps:",
            "      - env:",
            "          KEY: ${{ secrets.NAMI_REVIEWER_PRIVATE_KEY }}",
            "        run: write the key",
            "      - run: NAMI_AGENT_PERMISSIONS='{}' target/debug/agent-token",
            "",
        ]
        .join("\n")
    }

    // Goal: today's two key jobs pass; a key job without an environment or without narrowed
    // permissions is reported on its own line; a job that names only the workflow's token, in
    // any case, is no key job.
    #[test]
    fn key_job_needs_an_environment_and_narrowed_permissions() {
        let none = Vec::<u32>::new();
        assert_eq!(key_job_lines(&ci_key_workflow()), none);
        assert_eq!(key_job_lines(&reviewer_key_workflow()), none);
        let no_environment = ci_key_workflow().replace("    environment: nami-ci\n", "");
        assert_eq!(key_job_lines(&no_environment), [3]);
        let reports = key_job_reports(&no_environment);
        assert!(reports[0].1.contains("names no `environment:`"), "{reports:?}");
        let wide = reviewer_key_workflow().replace("NAMI_AGENT_PERMISSIONS='{}' ", "");
        assert_eq!(key_job_lines(&wide), [3]);
        assert!(key_job_reports(&wide)[0].1.contains("`NAMI_AGENT_PERMISSIONS`"));
        let token = "on: pull_request\njobs:\n  a:\n    steps:\n      - env:\n          \
                     A: ${{ secrets.GITHUB_TOKEN }}\n          B: ${{ secrets.github_token }}\n";
        assert_eq!(key_job_lines(token), none);
    }

    // Goal: a job whose only secret is the review model's subscription token, in any case,
    // needs no `NAMI_AGENT_PERMISSIONS`, since it mints no app token (ADR-20261205-0519); it
    // still needs an environment, and any other secret still needs the permissions.
    #[test]
    fn model_token_job_needs_no_narrowed_permissions() {
        let none = Vec::<u32>::new();
        let model = [
            "on: workflow_run",
            "jobs:",
            "  review:",
            "    environment: nami-reviewer",
            "    steps:",
            "      - env:",
            "          CLAUDE_CODE_OAUTH_TOKEN: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}",
            "        run: claude -p",
            "",
        ]
        .join("\n");
        assert_eq!(key_job_lines(&model), none);
        let lower = model.replace("secrets.CLAUDE_CODE", "secrets.claude_code");
        assert_eq!(key_job_lines(&lower), none);
        let open = model.replace("    environment: nami-reviewer\n", "");
        assert_eq!(key_job_lines(&open), [3]);
        assert!(key_job_reports(&open)[0].1.contains("names no `environment:`"));
        let other = model.replace("secrets.CLAUDE_CODE_OAUTH_TOKEN", "secrets.API_KEY");
        assert_eq!(key_job_lines(&other), [3]);
        assert!(key_job_reports(&other)[0].1.contains("`NAMI_AGENT_PERMISSIONS`"));
        // Beside an app's key, the token exempts nothing: the job must narrow the key's token,
        // and the second secret is reported too.
        let token = "          CLAUDE_CODE_OAUTH_TOKEN: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}\n";
        let key = "          KEY: ${{ secrets.NAMI_REVIEWER_PRIVATE_KEY }}\n";
        let both = model.replace(token, &format!("{token}{key}"));
        let reports = key_job_reports(&both);
        assert!(reports.iter().any(|(_, text)| text.contains("`NAMI_AGENT_PERMISSIONS`")));
        assert!(reports.iter().any(|(_, text)| text.contains("second secret")), "{reports:?}");
    }

    // Goal: a key job may run on `workflow_run`, `schedule` and a `push` to `main` only; any
    // other trigger, a `push` to other branches or tags, or an unfiltered `push`, is reported
    // on the job's line, naming the trigger.
    #[test]
    fn key_job_runs_only_on_main_events() {
        let none = Vec::<u32>::new();
        let with_on = |trigger: &str| ci_key_workflow().replace("on: workflow_run", trigger);
        assert_eq!(key_job_lines(&with_on("on: pull_request")), [3]);
        let reports = key_job_reports(&with_on("on: pull_request"));
        assert!(reports[0].1.contains("runs on `pull_request`"), "{reports:?}");
        let wide = reviewer_key_workflow();
        let commented = wide.replace(
            "NAMI_AGENT_PERMISSIONS='{}' target/debug/agent-token",
            "target/debug/agent-token # NAMI_AGENT_PERMISSIONS",
        );
        assert_eq!(key_job_lines(&commented), [3], "a comment sets nothing");
        assert_eq!(key_job_lines(&with_on("on: schedule")), none);
        assert_eq!(key_job_lines(&with_on("on: [workflow_run, schedule]")), none);
        assert_eq!(key_job_lines(&with_on("on: push")), [3]);
        assert_eq!(key_job_lines(&with_on("on:\n  - push")), [4]);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches: [main]")), none);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches: main")), none);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches: [ 'main' ]")), none);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches:\n      - \"main\"")), none);
        let unread = key_job_reports(&with_on("on: Push"));
        assert!(unread[0].1.contains("runs on a trigger tidy cannot read"), "{unread:?}");
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches:\n      - main")), none);
        let paths = "on:\n  push:\n    branches: [main]\n    paths: [a]\n    paths-ignore: [b]";
        assert_eq!(key_job_lines(&with_on(paths)), none);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches: [main, dev]")), [5]);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    branches:\n      - dev")), [6]);
        let tags = "on:\n  push:\n    branches: [main]\n    tags: [v1]";
        assert_eq!(key_job_lines(&with_on(tags)), [6]);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n    paths: [a]")), [5]);
        assert_eq!(key_job_lines(&with_on("on:\n  push:\n  schedule:")), [5]);
        let lines = ["jobs:", "  key:", "    environment: e", "    steps:", "      - env:"];
        let secret = "          K: ${{ secrets.K }}\n        run: NAMI_AGENT_PERMISSIONS=1";
        let no_on = format!("{}\n{secret}\n", lines.join("\n"));
        let lines_of = |text: &str| {
            let violations =
                super::check_key_jobs(Path::new("a.yml"), &text.lines().collect::<Vec<_>>());
            violations.iter().map(|violation| violation.line).collect::<Vec<u32>>()
        };
        assert_eq!(lines_of(&no_on), none, "without `on:`, the job runs on nothing");
    }

    // Goal: a key job in a workflow with other triggers passes when its `if:`, on one line,
    // folded, or in `${{ }}`, requires `workflow_run` or `schedule` as a top-level `&&` term,
    // and is reported when the term is negated, inside parentheses, or beside a top-level `||`.
    #[test]
    fn key_job_condition_requires_the_event() {
        let none = Vec::<u32>::new();
        let with_if = |condition: &str| {
            let workflow = ci_key_workflow().replace("on: workflow_run", "on: pull_request");
            workflow.replace("  key:\n", &format!("  key:\n    if: {condition}\n"))
        };
        let event = "github.event_name == 'workflow_run'";
        assert_eq!(key_job_lines(&with_if(event)), none);
        assert_eq!(key_job_lines(&with_if("${{ github.event_name == 'schedule' }}")), none);
        assert_eq!(key_job_lines(&with_if(&format!("{event} && a"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("a && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!(">-\n      a &&\n      {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("(a || b) && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("x == 'a || b' && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("a | b && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("a) && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("{event} || a"))), [3]);
        assert_eq!(key_job_lines(&with_if(&format!("a || b && {event}"))), [3]);
        assert_eq!(key_job_lines(&with_if(&format!("x == '(' && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("(x == ')' || a) && {event}"))), none);
        assert_eq!(key_job_lines(&with_if(&format!("({event} && a)"))), [3]);
        assert_eq!(key_job_lines(&with_if(&format!("a & {event}"))), [3]);
        assert_eq!(key_job_lines(&with_if("github.event_name != 'workflow_run'")), [3]);
        assert_eq!(key_job_lines(&with_if("github.event_name == 'pull_request'")), [3]);
    }

    // Goal: a key job reads no PR head, in any expression or command, and checks out no ref or
    // repository, in block or flow form; a job without a key may do both, and a step other
    // than a checkout may have a `ref:` input.
    #[test]
    fn key_job_reads_no_pr_head() {
        let none = Vec::<u32>::new();
        let in_env = |line: &str| {
            let key = "${{ secrets.NAMI_CI_PRIVATE_KEY }}\n";
            ci_key_workflow().replace(key, &format!("{key}          {line}\n"))
        };
        assert_eq!(key_job_lines(&in_env("H: ${{ github.event.workflow_run.head_sha }}")), [9]);
        assert_eq!(key_job_lines(&in_env("H: ${{ github.head_ref }} # c")), [9]);
        let reports = key_job_reports(&in_env("H: refs/pull/1/head"));
        assert!(reports[0].1.contains("reads `pull/<number>/head`"), "{reports:?}");
        assert_eq!(key_job_lines(&in_env("H: 1 # github.head_ref")), none);
        let first_step = |step: &str| {
            ci_key_workflow().replace("    steps:\n", &format!("    steps:\n      - {step}\n"))
        };
        let checkout = "uses: actions/checkout@v7\n        with:\n";
        assert_eq!(key_job_lines(&first_step(&format!("{checkout}          ref: a"))), [8]);
        assert_eq!(key_job_lines(&first_step(&format!("{checkout}          repository: a"))), [8]);
        let fetch = "          fetch-depth: 0";
        assert_eq!(key_job_lines(&first_step(&format!("{checkout}{fetch}"))), none);
        let flow = "uses: actions/checkout@v7\n        with: {fetch-depth: 0, ref: a}";
        assert_eq!(key_job_lines(&first_step(flow)), [7]);
        let upload = "uses: actions/upload-artifact@v7\n        with:\n          ref: a";
        assert_eq!(key_job_lines(&first_step(upload)), none);
        let head = "ref: ${{ github.event.pull_request.head.sha }}";
        let no_key = format!(
            "on: pull_request\njobs:\n  a:\n    steps:\n      - uses: actions/checkout@v7\n        \
             with:\n          {head}\n"
        );
        assert_eq!(key_job_lines(&no_key), none);
    }

    // Goal: a key job restores no cache: no cache action, no setup action, and no `cache:`
    // input unless it is `false`.
    #[test]
    fn key_job_restores_no_cache() {
        let none = Vec::<u32>::new();
        let first_step = |step: &str| {
            ci_key_workflow().replace("    steps:\n", &format!("    steps:\n      - {step}\n"))
        };
        assert_eq!(key_job_lines(&first_step("uses: actions/cache/restore@v4")), [6]);
        assert_eq!(key_job_lines(&first_step("uses: ./.github/actions/setup")), [6]);
        let reports = key_job_reports(&first_step("uses: ./.github/actions/setup"));
        assert!(reports[0].1.contains("restores no cache"), "{reports:?}");
        let node = "uses: actions/setup-node@v4\n        with:\n          cache:";
        assert_eq!(key_job_lines(&first_step(&format!("{node} npm"))), [8]);
        assert_eq!(key_job_lines(&first_step(&format!("{node} false"))), none);
        assert_eq!(key_job_lines(&first_step("uses: actions/setup-node@v4")), none);
    }

    // Goal: a key job names its one secret in one step's `env:` only, in block or flow form,
    // once or more; a secret elsewhere in the job, in a second step, beside a second secret,
    // outside every job, or the agents' key, is reported on its line.
    #[test]
    fn key_job_names_one_secret_in_one_step() {
        let none = Vec::<u32>::new();
        let key = "${{ secrets.NAMI_CI_PRIVATE_KEY }}";
        let job_env = format!("    environment: nami-ci\n    env:\n      K: {key}\n");
        let in_job = ci_key_workflow().replace("    environment: nami-ci\n", &job_env);
        assert_eq!(key_job_lines(&in_job), [6]);
        assert!(key_job_reports(&in_job)[0].1.contains("outside a step's `env:`"));
        let second = format!("NAMI_AGENT_APP: ci\n          K: {key}\n");
        let twice = ci_key_workflow().replace("NAMI_AGENT_APP: ci\n", &second);
        assert_eq!(key_job_lines(&twice), [13]);
        assert!(key_job_reports(&twice)[0].1.contains("a second step names"));
        let other = format!("{key}\n          R: ${{{{ secrets.NAMI_REVIEWER_PRIVATE_KEY }}}}\n");
        let two_keys = ci_key_workflow().replace(&format!("{key}\n"), &other);
        assert_eq!(key_job_lines(&two_keys), [9]);
        assert!(
            key_job_reports(&two_keys)[0]
                .1
                .contains("a second secret beside `NAMI_CI_PRIVATE_KEY`")
        );
        let agents = reviewer_key_workflow().replace("NAMI_REVIEWER", "NAMI_AGENT");
        assert_eq!(key_job_lines(&agents), [7]);
        assert!(key_job_reports(&agents)[0].1.contains("the agents' key"));
        let top = format!("env:\n  K: {key}\n{}", reviewer_key_workflow());
        assert_eq!(key_job_lines(&top), [2]);
        assert!(key_job_reports(&top)[0].1.contains("outside a job"));
        let declared = "on:\n  workflow_run:\n  workflow_call:\n    secrets:\n      K:";
        let reusable = reviewer_key_workflow().replace("on: workflow_run", declared);
        assert_eq!(key_job_lines(&reusable), [7], "a declaration under `on:` is no use");
        let flow = "      - env: { KEY: ${{ secrets.NAMI_REVIEWER_PRIVATE_KEY }} }\n";
        let step = "      - env:\n          KEY: ${{ secrets.NAMI_REVIEWER_PRIVATE_KEY }}\n";
        assert_eq!(key_job_lines(&reviewer_key_workflow().replace(step, flow)), none);
        let again = format!("{step}          KEY2: ${{{{ secrets.NAMI_REVIEWER_PRIVATE_KEY }}}}\n");
        let one_step = reviewer_key_workflow().replace(step, &again);
        assert_eq!(key_job_lines(&one_step), none, "two uses in one step's `env:` are one step");
    }

    // Goal: a use of `secrets` that names no secret is reported in any job; the word in
    // prose, inside a longer word, or before a lone dot is no use.
    #[test]
    fn unreadable_secrets_are_reported() {
        let none = Vec::<u32>::new();
        let job = |line: &str| format!("on: pull_request\njobs:\n  a:\n    {line}\n");
        let unreadable = |line: &str| {
            let reports = key_job_reports(&job(line));
            let unread = reports.into_iter().filter(|(_, message)| message.contains("cannot tell"));
            unread.map(|(found_line, _)| found_line).collect::<Vec<u32>>()
        };
        assert_eq!(unreadable("secrets: inherit"), [4]);
        assert_eq!(unreadable("- secrets: inherit"), [4]);
        assert_eq!(unreadable("env: ${{ toJSON(secrets) }}"), [4]);
        assert_eq!(unreadable("env: ${{ secrets['K'] }}"), [4]);
        assert_eq!(unreadable("env: ${{ format('{0}', secrets , 1) }}"), [4]);
        assert_eq!(unreadable("env: ${{ secrets }}"), [4]);
        assert_eq!(key_job_lines(&job("secrets: inherit")), [3, 3, 3, 4], "a key job, too");
        assert_eq!(key_job_lines(&job("run: echo no secrets: here")), none);
        assert_eq!(key_job_lines(&job("run: echo some secrets")), none);
        assert_eq!(key_job_lines(&job("run: echo our secrets.")), none);
        assert_eq!(key_job_lines(&job("run: echo ${{ my_secrets.K }} ${{ asecrets.K }}")), none);
        assert_eq!(key_job_lines(&job("run: echo ${{ a-secrets.K }} ${{ a.secrets.K }}")), none);
    }

    // Goal: a job with the CI app's key mints its token with `target/debug/agent-token` as the CI
    // app, narrowed for the one allowed command that its script runs, and calls no `gh`.
    #[test]
    fn ci_key_goes_to_an_allowed_command_only() {
        let none = Vec::<u32>::new();
        let with =
            |from: &str, target: &str| key_job_lines(&ci_key_workflow().replace(from, target));
        assert_eq!(with("NAMI_AGENT_APP: ci", "NAMI_AGENT_APP: reviewer"), [10]);
        assert_eq!(with("NAMI_AGENT_APP: ci", "NAMI_AGENT_APP: 'ci'"), none);
        assert_eq!(with("\"write\"}", "\"write\",\"contents\":\"write\"}"), [10]);
        assert_eq!(with("\"write\"}", "\"write\",\"actions\":\"write\"}"), [10]);
        assert_eq!(with("{\"issues\":\"write\"}", "{}"), [10]);
        assert_eq!(with("queue failed --run", "issue file --run"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          cargo xtask queue failed"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          gh issue list"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          x=$(gh api x)"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          curl -H x"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          a;/usr/bin/wget x"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          x|gh api x"), [10]);
        assert_eq!(with("cargo xtask queue", "(cargo xtask queue"), none);
        assert_eq!(with("--run 1", "--run 1\n          ./scripts/file.sh"), [10]);
        assert_eq!(with("--run 1", "--run 1\n          cargo run --locked --bin x"), [10]);
        let helper = ci_key_workflow().replace("--run 1", "--run 1\n          python3 -c x");
        let helped = key_job_reports(&helper);
        assert!(helped[0].1.contains("the programs [\"python3\"]"), "{helped:?}");
        assert_eq!(with("$(target/debug/agent-token)", "1"), [3]);
        let unminted =
            key_job_reports(&ci_key_workflow().replace("$(target/debug/agent-token)", "1"));
        assert!(unminted[0].1.contains("mints no token"), "{unminted:?}");
        let reports = key_job_reports(&ci_key_workflow().replace("queue failed", "queue a"));
        assert!(reports[0].1.contains("found the commands [\"queue a\"]"), "{reports:?}");
    }

    // Goal: a second mint in a key job, spelled as agents run it, is checked like the first,
    // and a step that only builds `agent-token` is no mint.
    #[test]
    fn every_spelling_of_the_mint_is_checked() {
        let none = Vec::<u32>::new();
        let second = "      - run: GH_TOKEN=$(cargo run -q --locked -p agent-token) gh api x\n";
        let twice = ci_key_workflow()
            .replace("      - name: Write", &format!("{second}      - name: Write"));
        assert_eq!(key_job_lines(&twice), [6], "the second mint is reported");
        let build =
            "      - run: cargo build --quiet --locked --package xtask --package agent-token\n";
        let built = ci_key_workflow()
            .replace("      - name: Write", &format!("{build}      - name: Write"));
        assert_eq!(key_job_lines(&built), none, "a build is no mint");
        let unminted = ci_key_workflow().replace("$(target/debug/agent-token)", "1");
        let only_built =
            unminted.replace("      - name: Write", &format!("{build}      - name: Write"));
        let reports = key_job_reports(&only_built);
        assert!(reports[0].1.contains("mints no token"), "{reports:?}");
    }

    // Goal: the `cargo xtask` command is the lower-case words after it, up to an option or
    // argument, also after `$(` or `(`; other cargo commands are none.
    #[test]
    fn xtask_commands_are_read_from_words() {
        let commands = |words: &[&str]| super::xtask_commands(words);
        assert_eq!(
            commands(&["cargo", "xtask", "queue", "failed", "--run", "1"]),
            ["queue failed"]
        );
        assert_eq!(commands(&["$(cargo", "xtask", "a-b", "X", "c"]), ["a-b"]);
        assert_eq!(commands(&["cargo", "xtask", "-q", "a"]), [""]);
        assert_eq!(commands(&["cargo", "xtask"]), [""]);
        assert_eq!(commands(&["cargo", "build", "xtask"]), Vec::<String>::new());
        assert_eq!(commands(&["xcargo", "xtask", "a"]), Vec::<String>::new());
    }

    // Goal: a YAML key is a word followed by `:`, at the start of the text or after a space,
    // `{` or `,`, and not inside a longer word.
    #[test]
    fn yaml_keys_are_whole_words() {
        let names = |code: &str| super::names_yaml_key(code, "ref");
        assert!(names("ref: a"));
        assert!(names("with: {ref: a}"));
        assert!(names("with: {a: 1,ref: b}"));
        assert!(!names("href: a"));
        assert!(!names("refs: a"));
        assert!(!names("ref"));
        assert!(!names("a: ref"));
    }

    // Goal: steps are read whether their `- ` items sit below `steps:` or at its indentation,
    // and with their first key on the line below a lone `-`.
    #[test]
    fn key_job_steps_are_read_at_any_indentation() {
        let none = Vec::<u32>::new();
        let flush = reviewer_key_workflow().replace("\n      ", "\n    ");
        assert_eq!(key_job_lines(&flush), none);
        let lone = reviewer_key_workflow().replace("      - env:\n", "      -\n        env:\n");
        assert_eq!(key_job_lines(&lone), none);
        let outside =
            reviewer_key_workflow().replace("      - env:\n", "      - x: 1\n      env:\n");
        assert_eq!(key_job_lines(&outside), [8]);
    }

    // Goal: a ` #` starts a comment only outside a quoted scalar, after white space; a quote
    // opens a scalar only where a value starts, and a backslash escapes inside double quotes.
    // One pair of quotes comes off a key or value.
    #[test]
    fn yaml_comments_are_cut_outside_quotes() {
        let code = super::yaml_code;
        assert_eq!(code("a: 'x # y' # c"), "a: 'x # y'");
        assert_eq!(code("a: \"x \\\" # y\" # c"), "a: \"x \\\" # y\"");
        assert_eq!(code("a: \"x \\\\\" # c"), "a: \"x \\\\\"");
        assert_eq!(code("run: echo \"a #b\""), "run: echo \"a");
        assert_eq!(code("name: it's # c"), "name: it's");
        assert_eq!(code("- 'a #b'"), "- 'a #b'");
        assert_eq!(code("a: [x, 'y #z'] #c"), "a: [x, 'y #z']");
        assert_eq!(code("a: {x: 'y #z'} #c"), "a: {x: 'y #z'}");
        assert_eq!(code("# c"), "");
        assert_eq!(code("a: b#c"), "a: b#c");
        assert_eq!(super::unquoted("\"a\""), "a");
        assert_eq!(super::unquoted("'a'"), "a");
        assert_eq!(super::unquoted("\"a'"), "\"a'");
        assert_eq!(super::unquoted("\""), "\"");
    }

    // Goal: the lines of a block scalar are read whole: a ` #` in one, or a line that starts
    // with `#`, is code; the scalar ends at the first line no deeper than its key, and only
    // `|` or `>` with indicators opens one.
    #[test]
    fn block_scalars_are_read_whole() {
        let run = "          cargo xtask queue failed --run 1\n";
        let with_line =
            |line: &str| ci_key_workflow().replace(run, &format!("{run}          {line}\n"));
        let head = "echo \"for #${{ github.event.workflow_run.head_sha }}\"";
        assert_eq!(key_job_lines(&with_line(head)), [17]);
        assert_eq!(key_job_lines(&with_line("# ${{ secrets.NAMI_CI_PRIVATE_KEY }}")), [17]);
        let texts = |text: &str| {
            let lines: Vec<&str> = text.lines().collect();
            let content = super::yaml_content(&lines);
            content.iter().map(|&(_, _, line)| line.to_owned()).collect::<Vec<String>>()
        };
        assert_eq!(texts("a: |\n  # x\n\n  y # z\nb: 1 # c\n"), ["a: |", "# x", "y # z", "b: 1"]);
        assert_eq!(texts("- run: >-\n    # x\n  b: 1 # c\n"), ["- run: >-", "# x", "b: 1"]);
        assert_eq!(texts("a: |2+\n   # x\na: |x\n  # y\n"), ["a: |2+", "# x", "a: |x"]);
        assert_eq!(texts("a: >\n  # x\n"), ["a: >", "# x"]);
    }

    // Goal: a key job's steps written as flow collections are reported, since tidy cannot read
    // them; quoted keys and values are read without their quotes, and secret and action names
    // in any case.
    #[test]
    fn key_job_reads_quotes_and_case_and_refuses_flow() {
        let none = Vec::<u32>::new();
        let first_step = |step: &str| {
            ci_key_workflow().replace("    steps:\n", &format!("    steps:\n      - {step}\n"))
        };
        assert_eq!(key_job_lines(&first_step("{ uses: actions/checkout@v7 }")), [6]);
        let flow = key_job_reports(&first_step("{ uses: actions/checkout@v7 }"));
        assert!(flow[0].1.contains("flow collection"), "{flow:?}");
        assert_eq!(key_job_lines(&first_step("[a]")), [6]);
        let listed = ci_key_workflow().replace("    steps:\n", "    steps: []\n    other:\n");
        assert!(key_job_lines(&listed).contains(&5), "a flow `steps:`");
        assert_eq!(key_job_lines(&first_step("\"uses\": \"./.github/actions/setup\"")), [6]);
        assert_eq!(key_job_lines(&first_step("uses: Actions/Cache@v4")), [6]);
        let quoted_ref = "uses: 'actions/checkout@v7'\n        with:\n          \"ref\": a";
        assert_eq!(key_job_lines(&first_step(quoted_ref)), [8]);
        let lower =
            ci_key_workflow().replace("secrets.NAMI_CI_PRIVATE_KEY", "SECRETS.nami_ci_private_key");
        assert_eq!(key_job_lines(&lower), none);
        assert_eq!(key_job_lines(&lower.replace("NAMI_AGENT_APP: ci", "NAMI_AGENT_APP: x")), [10]);
        let agents =
            reviewer_key_workflow().replace("NAMI_REVIEWER_PRIVATE_KEY", "nami_agent_private_key");
        let agent_reports = key_job_reports(&agents);
        assert!(agent_reports.iter().any(|(_, message)| message.contains("the agents' key")));
        let second = "NAMI_AGENT_APP: ci\n          K: ${{ secrets.nami_ci_private_key }}\n";
        let twice = key_job_reports(&ci_key_workflow().replace("NAMI_AGENT_APP: ci\n", second));
        assert!(twice.iter().any(|(_, message)| message.contains("a second step names")));
    }

    // Goal: every field of `github.event.workflow_run` but the run's metadata, the whole
    // object, and a `pull/<number>` ref count as a read of a PR's head, in any case.
    #[test]
    fn pr_head_reads_are_found() {
        let read = |code: &str| super::pr_head_read(code);
        let run = "github.event.workflow_run";
        let clone = format!("${{{{ {run}.head_repository.clone_url }}}}");
        assert_eq!(read(&clone), Some(format!("{run}.head_repository")));
        let listed = format!("${{{{ {run}.pull_requests[0].head.sha }}}}");
        assert_eq!(read(&listed), Some(format!("{run}.pull_requests")));
        assert_eq!(read(&format!("${{{{ toJSON({run}) }}}}")), Some(run.to_owned()));
        assert_eq!(read("${{ GitHub.Head_Ref }}"), Some("github.head_ref".to_owned()));
        assert_eq!(read("git fetch origin pull/1/head"), Some("pull/<number>/head".to_owned()));
        assert_eq!(read("git fetch origin pull/${N}/head"), Some("pull/<number>/head".to_owned()));
        assert_eq!(read(&format!("x {run}.id {run}.path {run}.event")), None);
        assert_eq!(read("see https://x/pulls/1 and pull/a"), None);
    }

    // Goal: the programs of a shell script are the first word of each command: after a
    // separator or assignments, at the start of a line that no `\` joins to the one above, and
    // inside `$(..)` and backticks; a `#` word ends the line.
    #[test]
    fn script_programs_are_read() {
        let programs = |lines: &[&str]| super::script_programs(lines);
        let queue = [
            "key=\"${RUNNER_TEMP}/nami-ci.pem\"",
            "trap 'rm -f \"${key}\"' EXIT",
            "TOKEN=$(NAMI_CI_KEY=\"${key}\" NAMI_AGENT_REPO=\"${GITHUB_REPOSITORY}\" \\",
            "  target/debug/agent-token)",
            "# The key file is gone before xtask starts.",
            "rm -f \"${key}\"",
            "echo \"::add-mask::${TOKEN}\"",
            "export TOKEN",
            "cargo xtask queue failed --run \"${RUN_ID}\"",
        ];
        let expected = ["trap", "target/debug/agent-token", "rm", "echo", "export", "cargo"];
        assert_eq!(programs(&queue), expected);
        assert_eq!(programs(&["a | b && c ; d & e || f"]), ["a", "b", "c", "d", "e", "f"]);
        assert_eq!(programs(&["a; b", "X=1 Y=2 c", "(d)"]), ["a", "b", "c", "d"]);
        assert_eq!(programs(&["echo \"$(gh api x)\" `curl y`"]), ["echo", "gh", "curl"]);
        assert_eq!(programs(&["a \\", "b", "c # d e", "f"]), ["a", "c", "f"]);
        assert_eq!(programs(&["X=$(Y=1 z) w", "X=`a` b c"]), ["z", "w", "a", "b"]);
        assert_eq!(programs(&["a 1;b|c&&d"]), ["a", "b", "c", "d"]);
        assert_eq!(programs(&["$(a) b"]), ["a"]);
        assert_eq!(programs(&["`a`", "\"b\""]), ["a", "b"]);
    }

    // Goal: the step that mints the CI app's token hands it to nothing else: no program glued
    // after a separator, no redirect, `trap` only to delete the key's file, and `export` only
    // of the token; the step in the shape that the rule asks for passes.
    #[test]
    fn token_step_hands_the_token_to_nothing_else() {
        let none = Vec::<u32>::new();
        let run = "--run 1";
        let with = |line: &str| key_job_lines(&ci_key_workflow().replace(run, line));
        let trap = "--run 1\n          trap 'rm -f \"${key}\"' EXIT";
        assert_eq!(with(&format!("{trap}\n          export NAMI_FILING_TOKEN")), none);
        assert_eq!(with("--run 1;curl x"), [10]);
        assert_eq!(with("--run 1\n          echo \"$T\"| curl -d x"), [10]);
        assert_eq!(with("--run 1 && cargo run --locked"), [10]);
        assert_eq!(with("--run 1 < a"), [10]);
        assert_eq!(with("--run 1\n          echo \"A=${T}\" >> \"$GITHUB_ENV\""), [10]);
        assert_eq!(with("--run 1\n          trap 'curl x' EXIT"), [10]);
        assert_eq!(with("--run 1\n          trap 'rm -f a; curl x' EXIT"), [10]);
        assert_eq!(with("--run 1\n          trap 'rm -f a' exit"), [10]);
        assert_eq!(with("--run 1\n          export BASH_ENV"), [10]);
        assert_eq!(with("--run 1\n          trap 'rm -f $(curl x)' EXIT"), [10]);
        assert_eq!(with("--run 1\n          trap -p 'rm -f a' EXIT"), [10]);
        let reports = key_job_reports(&ci_key_workflow().replace(run, "--run 1 > a"));
        assert!(reports[0].1.contains("a redirect in `cargo xtask"), "{reports:?}");
        let tokenless = ci_key_workflow().replace("NAMI_FILING_TOKEN=$(", "$(");
        assert_eq!(key_job_lines(&tokenless.replace(run, "--run 1\n          export X")), [10]);
    }

    // Goal: `''` inside a single-quoted scalar is a quote, so a ` #` after it stays in the
    // scalar, and a secret there is seen; an empty quoted scalar closes at once, so a ` #`
    // after it starts a comment; a quote opens a scalar at the start of the text and after `[`
    // or `{`; the first ` #` outside a scalar starts the comment; a key job's lines may name
    // many secrets without tidy failing; a key in any case is a key.
    #[test]
    fn quoted_scalars_and_many_secrets_are_read() {
        assert_eq!(super::yaml_code("K: 'a''b # c' # d"), "K: 'a''b # c'");
        assert_eq!(super::yaml_code("K: 'a''' # d"), "K: 'a'''");
        assert_eq!(super::yaml_code("run: \"\" # note"), "run: \"\"");
        assert_eq!(super::yaml_code("'a # b' # c"), "'a # b'");
        assert_eq!(super::yaml_code("K: ['a # b'] # c"), "K: ['a # b']");
        assert_eq!(super::yaml_code("K: {'a # b': c} # d"), "K: {'a # b': c}");
        assert_eq!(super::yaml_code("K: a # b # c"), "K: a");
        let hidden =
            "on: workflow_run\njobs:\n  a:\n    env:\n      K: 'a''b # ${{ secrets.X }}'\n";
        assert!(key_job_lines(hidden).contains(&5), "the secret after `''` is seen");
        let many = "${{ secrets.NAMI_X }} ".repeat(40);
        let crowded = format!("on: workflow_run\njobs:\n  a:\n    steps:\n      - run: {many}\n");
        assert_eq!(key_job_lines(&crowded).len(), 42, "each use, and the job's two keys");
        assert!(super::names_yaml_key("Repository: a", "repository"));
        let quoted_key =
            ci_key_workflow().replace("NAMI_AGENT_PERMISSIONS:", "\"NAMI_AGENT_PERMISSIONS\":");
        assert_eq!(key_job_lines(&quoted_key), Vec::<u32>::new(), "a quoted key sets it");
        let prose = "on: pull_request\njobs:\n  a:\n    name: Rotate Secrets, then deploy\n";
        assert_eq!(key_job_lines(prose), Vec::<u32>::new());
    }

    // Goal: GitHub's index syntax reads a field as the dot form does, and a read of the whole
    // event, of `$GITHUB_HEAD_REF` or of the event file counts as a head read; `event_name`
    // does not.
    #[test]
    fn pr_head_reads_see_index_syntax_and_the_whole_event() {
        let read = |code: &str| super::pr_head_read(code);
        let sha = "github.event.workflow_run.head_sha";
        assert_eq!(read("${{ github.event['workflow_run'].head_sha }}").as_deref(), Some(sha));
        let indexed = "${{ github.event[\"pull_request\"][\"head\"][\"sha\"] }}";
        assert_eq!(read(indexed).as_deref(), Some("github.event.pull_request.head"));
        assert_eq!(read("${{ toJSON(github.event) }}").as_deref(), Some("github.event"));
        assert_eq!(read("git fetch \"$GITHUB_HEAD_REF\"").as_deref(), Some("github_head_ref"));
        assert_eq!(read("jq . \"$GITHUB_EVENT_PATH\"").as_deref(), Some("github_event_path"));
        assert_eq!(read("${{ github.event_name }}"), None);
        assert_eq!(read("${{ github.event.pull_request.number }}"), None);
        assert_eq!(read("${{ toJSON(github) }}").as_deref(), Some("github"));
        assert_eq!(read("x: ${{ format('{0}', github ) }}").as_deref(), Some("github"));
        assert_eq!(read("${{ github.token }} on github.com and ${{ x.github }}"), None);
        assert_eq!(read("${{ github['token'] }} ${{ my_github }}"), None);
    }

    // Goal: an index spelled as a single-quoted YAML value writes it (`''`), or with white space
    // inside the brackets, is read as a field too; a computed index into `github` is a read of
    // the whole context; `github` inside a quoted literal is text, not the context; white space
    // after an index's `]` is kept, so a head read later on the line is still found.
    #[test]
    fn pr_head_reads_see_escaped_and_spaced_indices() {
        let read = |code: &str| super::pr_head_read(code);
        let sha = "github.event.workflow_run.head_sha";
        let escaped = "K: '${{ github.event[''workflow_run''].head_sha }}'";
        assert_eq!(read(escaped).as_deref(), Some(sha));
        let spaced = "${{ github.event[ 'pull_request' ].head.sha }}";
        assert_eq!(read(spaced).as_deref(), Some("github.event.pull_request.head"));
        assert_eq!(
            read("${{ toJSON(github[format('{0}', 'event')]) }}").as_deref(),
            Some("github")
        );
        assert_eq!(read("${{ github.repository_owner == 'github' }}"), None);
        assert_eq!(read("${{ github.actor != 'github-actions[bot]' }}"), None);
        assert_eq!(read("${{ startsWith(github.ref, 'refs/heads/github-') }}"), None);
        assert_eq!(read("${{ 'é' == 'github' }}"), None);
        let after_index = "echo ${{ matrix.os[0] }}; gh pr checkout 5";
        assert_eq!(read(after_index).as_deref(), Some("gh pr checkout"), "`]` closes the index");
    }

    // Goal: in the step that mints the CI app's token, a `trap` or `export` is checked wherever
    // a command starts: after a separator, `(`, `$(`, a backtick or assignments; a separator
    // inside a quoted action stays in it, and each clause of an allowed `trap` holds alone;
    // each command on a line is reported on its own.
    #[test]
    fn token_step_checks_trap_and_export_at_every_command() {
        let problems = |line: &str| super::token_line_problems(&[line]);
        let token = "T=$(target/debug/agent-token)";
        assert_eq!(problems(&format!("{token}; trap 'curl -d \"$T\" x' EXIT")).len(), 1);
        assert_eq!(problems(&format!("{token} && trap 'curl x' EXIT")).len(), 1);
        assert_eq!(problems("(trap 'curl x' EXIT)").len(), 1);
        assert_eq!(problems("X=$(trap 'curl x' EXIT)").len(), 1);
        assert_eq!(problems("a `export BASH_ENV`").len(), 1);
        assert_eq!(problems("X=1 export BASH_ENV").len(), 1);
        assert_eq!(problems(&format!("{token}; export T")), Vec::<String>::new());
        assert_eq!(problems(&format!("{token}; export A; export B")).len(), 2, "one per command");
        assert_eq!(problems("a; trap 'rm -f \"${key}\"' EXIT"), Vec::<String>::new());
        assert_eq!(problems("trap 'rm -f a|b' EXIT").len(), 1);
        assert_eq!(problems("trap 'rm -f a&b' EXIT").len(), 1);
        assert_eq!(problems("trap 'rm -f $(b)' EXIT").len(), 1);
        assert_eq!(problems("trap 'rm -f a;b' EXIT").len(), 1);
        assert_eq!(problems("trap 'rm -f `b`' EXIT").len(), 1);
        let segments = super::command_segments("A=1 a 'x;y' | b \"c&d\"; $(e) `f`");
        assert_eq!(segments, ["a 'x;y'", "b \"c&d\"", "e", "f"]);
    }

    // Goal: in the step that mints the CI app's token, a `trap` or `export` is checked inside a
    // `$(..)` within double quotes, as a quoted or escaped first word, after a `\"` or `\'`
    // outside quotes, and after a quote that one line opens and the next closes; a `#` comment
    // ends at its line, and the allowed forms still pass.
    #[test]
    fn token_step_checks_trap_and_export_through_quotes_and_lines() {
        let problems = |lines: &[&str]| super::token_line_problems(lines);
        let none = Vec::<String>::new();
        assert_eq!(problems(&["X=\"$(trap 'curl -d \"$T\" x' EXIT)\""]).len(), 1);
        assert_eq!(problems(&["echo \"a $(export BASH_ENV)\""]).len(), 1);
        assert_eq!(problems(&["\"trap\" 'curl x' EXIT"]).len(), 1);
        assert_eq!(problems(&["\"trap\" 'rm -f a' EXIT"]).len(), 1, "only the plain form passes");
        assert_eq!(problems(&["'export' BASH_ENV"]).len(), 1);
        assert_eq!(problems(&["\\trap 'curl x' EXIT"]).len(), 1);
        assert_eq!(problems(&["echo \\\"; trap 'curl x' EXIT"]).len(), 1);
        assert_eq!(problems(&["echo \\'; export BASH_ENV"]).len(), 1);
        assert_eq!(problems(&["echo $'a\\'b$'; trap 'curl x' EXIT"]).len(), 1, "an ANSI-C quote");
        // A `#` glued after `)` or an escaped space is part of a word.
        let glued = ["echo $(echo)#; trap 'curl -d x' EXIT", "echo \\ #; trap 'curl -d x' EXIT"];
        for line in glued {
            assert_eq!(problems(&[line]).len(), 1, "{line}");
        }
        // After a line continuation, a `#` starts a comment where it could at the backslash.
        assert_eq!(problems(&["echo a\\", "#; export BASH_ENV"]).len(), 1, "glued to `a`");
        assert_eq!(problems(&["echo \\", "#; export BASH_ENV"]), none, "after a space");
        // A `#` inside a parameter expansion starts no comment, quoted or not, nested or not.
        assert_eq!(problems(&["echo ${x:-a #}; trap 'curl -d x' EXIT"]).len(), 1);
        assert_eq!(problems(&["echo \"${x:-a #}\"; export BASH_ENV"]).len(), 1);
        assert_eq!(problems(&["echo ${x:-${y:-a #}}; export BASH_ENV"]).len(), 1);
        // `$$` is one word, so the `{` after it opens no expansion.
        assert_eq!(problems(&["echo \"$(echo $${)\"; export FOO=1"]).len(), 1);
        assert_eq!(problems(&["echo ${x} # a", "b"]), none, "a comment after the expansion");
        assert_eq!(problems(&["a;# export BASH_ENV", "(# export X", "b"]), none, "comments");
        // After a subshell's `)` a `#` starts a comment, so a quote after it opens nothing.
        assert_eq!(problems(&["( echo )# '", "export BASH_ENV", "# '"]).len(), 1, "a subshell");
        assert_eq!(problems(&["(a)#; export X"]), none, "a comment after a subshell");
        assert_eq!(problems(&["gh x --note \"a", "x\" ; export BASH_ENV=1"]).len(), 1);
        assert_eq!(problems(&["rm -f a # don't", "export BASH_ENV"]).len(), 1);
        assert_eq!(problems(&["T=$(target/debug/agent-token)", "export T"]), none);
        let allowed = ["trap 'rm -f \"${key}\"' EXIT", "echo \"$(date)\" \\", "  a"];
        assert_eq!(problems(&allowed), none);
        let segments = super::command_segments("a \"b $(c \"d;e\") f\" # h; i\nj");
        assert_eq!(segments, ["a \"b", "c \"d;e\"", "f\"", "j"]);
    }

    // Goal: in the step that mints the CI app's token, a script that leaves a quote or a `${..}`
    // open, or holds a `'` inside a `${..}` within double quotes, is reported; a line
    // continuation joins two lines, also after a separator, so the command on the next line is
    // checked; and inside an expansion a `(` opens nothing.
    #[test]
    fn token_step_reads_open_quotes_and_joins() {
        let problems = |lines: &[&str]| super::token_line_problems(lines);
        let none = Vec::<String>::new();
        let quoted = "a quote or `${..}` that the script never closes, or a `'` inside a `${..}` \
                      within double quotes";
        // A `'` or `$'` inside a `${..}` within double quotes is reported: bash pairs it after
        // `#`, `%` or `/`, and the reader does not rely on its reading after `:-` and the like.
        assert_eq!(problems(&["echo \"${x:-it's}\"; export BASH_ENV"]), [quoted]);
        assert_eq!(problems(&["echo \"${x:-'a}\"; trap 'curl -d x' EXIT"]), [quoted]);
        let pair = ["echo \"${a:-don't}\"", "export BASH_ENV", "echo \"${b:-can't}\""];
        assert_eq!(problems(&pair), [quoted], "two `'` that pair up across lines");
        assert_eq!(problems(&["echo \"${x:-${y:-'}}\""]), [quoted], "a nested expansion");
        assert_eq!(problems(&["echo \"${x#$'a'}\""]), [quoted], "an ANSI-C quote");
        // The double quotes may open inside an unquoted `${..}`.
        let inner = "echo ${x:-\"${y:-'a}\"}; trap x EXIT; echo ${x:-\"${y:-'b}\"}";
        assert_eq!(problems(&[inner]), [quoted], "two `'` that pair up across commands");
        assert_eq!(problems(&["echo ${x:-\"${y:-'}\"}; trap x EXIT"]), [quoted], "one `'`");
        assert_eq!(problems(&["echo \"$(echo ${x:-'a'})\""]), none, "a `$(..)` starts unquoted");
        // A script that leaves a quote or a `${..}` open is reported; outside double quotes a
        // `'` inside a `${..}` opens a quote, as in bash.
        assert_eq!(problems(&["echo ${x:-a"]), [quoted], "an open expansion");
        assert_eq!(problems(&["echo ${x:-'a;b'}; export BASH_ENV"]).len(), 1);
        assert_eq!(problems(&["echo ${x:-'a;b'}"]), none, "a quote inside an expansion");
        // A line continuation joins two lines, and a `(` inside an expansion opens nothing.
        assert_eq!(problems(&["echo a; \\", "  export X"]).len(), 1, "a line continuation");
        assert_eq!(problems(&["a; \\", "export X"]).len(), 1, "after a separator");
        assert_eq!(problems(&["a && \\", "trap x EXIT"]).len(), 1, "after `&&`");
        assert_eq!(problems(&["echo ${x#(}; export X"]).len(), 1);
        assert!(super::shell_commands("echo \"${x%%(*}\"; export X").1, "all closed");
    }

    // Goal: the step that mints the CI app's token holds no backtick, wherever it is: a
    // substitution, inside quotes, or in a comment; `$(..)` is the form to write.
    #[test]
    fn token_step_reports_any_backtick() {
        let call = "cargo xtask queue failed --run 1";
        let with = |lines: &str| key_job_lines(&ci_key_workflow().replace(call, lines));
        let ticked = [
            format!("{call} `true`"),
            format!("echo \"`date`\"\n          {call}"),
            format!("echo '`'\n          {call}"),
            format!("{call} # `x`"),
        ];
        for script in &ticked {
            assert_eq!(with(script), [10], "{script}");
        }
        let reports = key_job_reports(&ci_key_workflow().replace(call, &format!("{call} `a`")));
        assert!(reports[0].1.contains("no backtick (write `$(..)`)"), "{reports:?}");
        assert_eq!(with(&format!("echo \"$(echo a)\"\n          {call}")), Vec::<u32>::new());
    }

    // Goal: a `''` is an empty or escaped literal of the expression, not one quote, in the
    // check for the whole `github` context, and `[''name'']` is still an index; white space is
    // dropped only inside a `[` that a `]` closes on the line; and white space around a dot in
    // an expression joins the names, so `github .event` is `github.event`.
    #[test]
    fn pr_head_reads_see_literals_unclosed_brackets_and_spaced_dots() {
        let read = |code: &str| super::pr_head_read(code);
        let whole = Some("github");
        assert_eq!(read("${{ github.ref != '' && toJSON(github) }}").as_deref(), whole);
        assert_eq!(read("${{ format('it''s {0}', toJSON(github)) }}").as_deref(), whole);
        assert_eq!(read("${{ github.event_name != '' && github.actor == 'github' }}"), None);
        assert_eq!(read("K: '${{ format(''{0}'', toJSON(github)) }}'").as_deref(), whole);
        let doubled = "- 'x ${{ github[''event''][''pull_request''][''head''] }}'";
        assert_eq!(read(doubled).as_deref(), Some("github.event.pull_request.head"));
        let unclosed = "echo \"[start\"; gh pr checkout 5";
        assert_eq!(read(unclosed).as_deref(), Some("gh pr checkout"));
        assert_eq!(read("${{ github .event }}").as_deref(), Some("github.event"));
        let spaced = "${{ github . event . pull_request . head . sha }}";
        assert_eq!(read(spaced).as_deref(), Some("github.event.pull_request.head"));
        assert_eq!(
            read("${{ github .head_ref }} and github .event"),
            Some("github.head_ref".into())
        );
    }

    // Goal: in the step that mints the CI app's token, its one cargo program must be the allowed
    // `cargo xtask` command: another `cargo` program, also one in a quoted `$(..)` or backtick
    // beside the allowed command, is reported, and so is another `cargo xtask` command in a
    // quoted `$(..)`, even when an `echo` beside it, its own arguments or a comment after it
    // names the allowed command; and the allowed command must be named once among the step's
    // words, so an `echo` of it beside running it is reported too.
    #[test]
    fn token_step_reads_the_command_only_from_cargo_xtask() {
        let call = "cargo xtask queue failed --run 1";
        let with = |lines: &str| key_job_lines(&ci_key_workflow().replace(call, lines));
        let evil = "cargo run --locked --quiet --package evil";
        assert_eq!(with(&format!("echo {call}\n          {evil}")), [10], "the issue's case");
        assert_eq!(with(&format!("{evil} # then {call}")), [10], "a comment after it");
        assert_eq!(with(&format!("{evil} -- {call}")), [10], "another program's arguments");
        let quoted = format!("{call}\n          echo \"$({evil})\"");
        assert_eq!(with(&quoted), [10], "a quoted substitution");
        let ticked = format!("{call}\n          echo \"`{evil}`\"");
        assert_eq!(with(&ticked), [10], "a quoted backtick");
        let other = "cargo xtask other --run 1";
        let hidden = format!("echo {call}\n          echo \"$({other})\"");
        assert_eq!(with(&hidden), [10], "another xtask command, quoted");
        let none = Vec::<u32>::new();
        assert_eq!(with(&format!("echo {call}\n          {call}")), [10], "an echo beside it");
        assert_eq!(with(call), none, "the allowed command alone");
    }

    // Goal: in the step that mints the CI app's token, a word that names `gh`, `curl` or `wget`
    // after its last `(`, `=`, backtick, `;`, `|`, `&` or `/` is reported even where no command
    // starts, in an argument or a comment, and only a whole name counts; the programs allowed
    // beside the mint pass, and the report lists them in order; only a cargo program runs an
    // xtask command, and the command and its permissions must be allowed.
    #[test]
    fn token_step_reports_any_client_and_only_allowed_commands() {
        let none = Vec::<u32>::new();
        let with = |lines: &str| {
            key_job_lines(&ci_key_workflow().replace("--run 1", &format!("--run 1\n{lines}")))
        };
        let clients = [
            "echo a(gh",
            "echo a=curl",
            "echo a/wget",
            "# gh",
            "# a`gh",
            "# a;gh",
            "# a|curl",
            "# a&wget",
        ];
        for client in clients {
            assert_eq!(with(&format!("          {client}")), [10], "{client}");
        }
        assert_eq!(with("          echo a=ghx a(curly # wgets"), none, "not a client");
        let harmless = "          rm -f a\n          echo xtask a\n          xtask/agent-token.sh";
        assert_eq!(with(harmless), none, "the harmless programs, and an echo of `xtask`");
        let listed = "[\"target/debug/agent-token\", \"xtask/agent-token.sh\", \"rm\", \"export\", \
                      \"trap\", \"echo\"]";
        let reports = key_job_reports(&ci_key_workflow().replace("--run 1", "--run 1; ls"));
        assert!(reports[0].1.contains(listed), "{reports:?}");
        let other = ci_key_workflow().replace("xtask queue failed", "xtask other");
        assert_eq!(key_job_lines(&other), [10], "a command that is not allowed");
        let wide = ci_key_workflow().replace("{\"issues\":\"write\"}", "{\"issues\":\"read\"}");
        assert_eq!(key_job_lines(&wide), [10], "permissions that are not allowed");
    }

    // Goal: GitHub's metadata of a `workflow_run` is no read of a PR's head, field by field, and a
    // line that names two heads reports the first one in `pr_head_read`'s list.
    #[test]
    fn pr_head_reads_skip_run_metadata_and_report_the_first_head() {
        let read = |code: &str| super::pr_head_read(code);
        let fields = [
            "conclusion",
            "event",
            "id",
            "name",
            "path",
            "run_attempt",
            "run_number",
            "status",
            "workflow_id",
        ];
        for field in fields {
            assert_eq!(read(&format!("${{{{ github.event.workflow_run.{field} }}}}")), None);
        }
        // The line names them in the opposite order to the list's: the list's order decides.
        let both = "gh pr checkout 1; git fetch \"${{ github.head_ref }}\"";
        assert_eq!(read(both).as_deref(), Some("github.head_ref"));
    }

    // Goal: the words after a program that ends its own word are its command's, up to a
    // separator, the line's end, a word that starts with `#`, or a word that ends in `)`, a
    // backtick or `"`, which is the last and loses them; a word that ends in `#` is a word;
    // a command may follow an assignment's substitution once all its `(` are closed, where the
    // assignment starts a command, and a second one inside it changes nothing.
    #[test]
    fn script_commands_read_the_words_after_a_program() {
        let commands = |lines: &[&str]| super::script_commands(lines);
        let command = |program: &str, rest: &[&str]| {
            (program.to_owned(), rest.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>())
        };
        let dollar = [command("echo", &["$(a"]), command("a", &["b"])];
        assert_eq!(commands(&["echo $(a b) c"]), dollar);
        // `X=1` after the closing backtick is not `a`'s. A word such as `c` would be a program
        // there, as a backtick that closes also reads as one that opens.
        let ticked = [command("echo", &["`a"]), command("a", &["b"])];
        assert_eq!(commands(&["echo `a b` X=1"]), ticked);
        assert_eq!(commands(&["a b; c"]), [command("a", &["b"]), command("c", &[])]);
        assert_eq!(commands(&["a b #c d"]), [command("a", &["b"])]);
        assert_eq!(commands(&["echo \"a b\" c"]), [command("echo", &["\"a", "b"])]);
        assert_eq!(commands(&["a b# c", "d"]), [command("a", &["b#", "c"]), command("d", &[])]);
        assert_eq!(commands(&["#a b", "c"]), [command("c", &[])]);
        // Only a program that the word itself adds is continued, not one it only ends with.
        assert_eq!(commands(&["a \"b\" a c"]), [command("a", &["\"b"])]);
        let programs = |lines: &[&str]| super::script_programs(lines);
        assert_eq!(programs(&["X=$(a \"$(b)\" c) d"]), ["a", "b", "d"]);
        // An assignment opens a substitution only where a command starts, and the first one
        // open decides when a command may follow.
        assert_eq!(programs(&["echo X=$(a) b"]), ["echo", "a"]);
        assert_eq!(programs(&["X=$(Y=1 Z=$(a) b) c"]), ["a", "c"]);
    }

    // Goal: a program glued to a substitution, as in `a$(b)`, is one program, cut at its
    // trailing closers; a backtick among those closers, right after the program or after
    // another closer, lets a command follow, also after a program that ends in a character of
    // more than one byte, and closers without a backtick do not; and in the step that mints the
    // CI app's token, a comment line is no redirect, but a `#` after a command hides no redirect
    // from the rest of its line.
    #[test]
    fn word_programs_read_glued_substitutions_and_comments_hold_no_redirect() {
        let programs = |lines: &[&str]| super::script_programs(lines);
        assert_eq!(programs(&["a$(b) c"]), ["a$(b"]);
        assert_eq!(programs(&["a` b"]), ["a", "b"]);
        assert_eq!(programs(&["a)` b"]), ["a", "b"]);
        assert_eq!(programs(&["é` b"]), ["é", "b"]);
        assert_eq!(programs(&["a\") b"]), ["a"]);
        let problems = |line: &str| super::token_line_problems(&[line]);
        assert_eq!(problems("# a > b < c"), Vec::<String>::new());
        assert_eq!(problems("  # a > b"), Vec::<String>::new(), "a comment after spaces");
        assert_eq!(problems("a # > b").len(), 1, "a comment after a command");
    }
}

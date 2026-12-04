//! Line-based rules.

use std::path::Path;

use super::Violation;

/// Maximum line length in Rust sources (`TIGER_STYLE.md`, Style by the numbers).
const LINE_COLUMNS_MAX: usize = 100;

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
        if line.chars().count() > LINE_COLUMNS_MAX {
            let message = "line is longer than 100 columns; wrap it (TIGER_STYLE.md)";
            violations.push(Violation::new(path, line_number, "line-length", message));
        }
        if DEBT_MARKERS.iter().any(|marker| line.contains(marker)) {
            let message = "debt marker in source; finish the work, or record it as a task in \
                           docs/exec-plans/ (TIGER_STYLE.md, Zero technical debt)";
            violations.push(Violation::new(path, line_number, "debt-marker", message));
        }
        if line.trim() == TEST_ATTRIBUTE && !has_goal_comment(&lines, line_index) {
            let message = "test without a goal comment; start it with `// Goal: ...` saying \
                           what it checks and how (TIGER_STYLE.md, Comments)";
            violations.push(Violation::new(path, line_number, "test-goal", message));
        }
    }
    violations.extend(comment_history(path, text));
    violations
}

/// The id of the rule that comments hold no history.
const COMMENT_HISTORY: &str = "comment-history";

/// Files that `comment-history` skips: compiler test input, whose comments are part of the case.
const COMMENT_HISTORY_EXEMPT: &str = "lints/ui";

/// Reports every line of a comment block whose prose names an issue or pull request number
/// (`#<digits>`) or a review round (`round <n>`, `rounds <n>`).
///
/// A block is a run of `//`, `///` or `//!` comments of one kind on consecutive lines, so a
/// reference that rustfmt wrapped over two lines is still found. Its prose is its text without
/// code: in a doc comment, the lines of a fenced code block that a matching fence closes
/// (`fenced_lines`), and each code span, read as Markdown reads them within each paragraph of
/// the block (`without_code_spans`). Unlike Markdown, a fence that nothing closes is plain text,
/// and a `//` comment, which is not rendered, has no fences: either would hide the lines below
/// it. So `#1` in backticks, such as a
/// positional argument, is code and not history. A first line that names a fixture's virtual path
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
    let message = "history in a comment: an issue or pull request number, or a review round; \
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
        if index.checked_sub(1).and_then(|previous| bytes.get(previous)) == Some(&b'\n') {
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
                b'"' => (Lexer::Code, index),
                _ => (Lexer::Quoted(false), index),
            },
            Lexer::Raw(hashes) => {
                let closes = rest.strip_prefix('"').is_some_and(|after| {
                    after.bytes().take(hashes).filter(|&next| next == b'#').count() == hashes
                });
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
    assert!(body.starts_with("//") && !body.contains('\n'), "a line comment is one line");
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
    assert!(text.is_char_boundary(index) && index < text.len(), "a step starts at a character");
    let rest = &text[index..];
    let follows_word =
        text[..index].ends_with(|previous: char| previous.is_alphanumeric() || previous == '_');
    if rest.starts_with("/*") {
        return (Lexer::Block(1), index + 2);
    }
    if rest.starts_with('"') {
        return (Lexer::Quoted(false), index);
    }
    let raw_start = text[..index].strip_suffix(['b', 'c']).map_or(!follows_word, |before| {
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
    let fenced = fenced_lines(block);
    for (comment, &is_code) in block.iter().zip(&fenced) {
        let content = comment.content.trim();
        if is_code || content.is_empty() {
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

/// For each line of a doc comment `block`, whether it belongs to a fenced code block, its two
/// fence lines included. A fence closes at a line of the same character, at least as long, with
/// nothing after it. A fence that nothing closes is plain text, as an unpaired backtick is, so it
/// hides no line after it. A `//` comment is no Markdown, so none of its lines is fenced.
fn fenced_lines(block: &[LineComment<'_>]) -> Vec<bool> {
    let mut fenced = vec![false; block.len()];
    if block.first().is_none_or(|comment| comment.marker == "//") {
        return fenced;
    }
    let mut resume = 0;
    for (index, comment) in block.iter().enumerate() {
        let Some((open, length)) = fence_run(comment.content.trim()).filter(|_| index >= resume)
        else {
            continue;
        };
        let mut later = block.iter().enumerate().skip(index + 1);
        let closer = later.find(|(_, below)| {
            let content = below.content.trim();
            fence_run(content).is_some_and(|(close, count)| {
                close == open && count >= length && content[count..].trim().is_empty()
            })
        });
        if let Some((close, _)) = closer {
            fenced.get_mut(index..=close).expect("the fence lies in the block").fill(true);
            resume = close + 1;
        }
    }
    let previous = [false].iter().chain(&fenced);
    let mut lines = block.iter().zip(&fenced).zip(previous);
    let opened = lines.all(|((comment, &opens), &before)| {
        !opens || before || fence_run(comment.content.trim()).is_some()
    });
    assert!(opened, "every fenced run starts at a fence line");
    fenced
}

/// The fence that `content` opens or closes, as its character and length: a run of at least
/// three backticks with no backtick after it, or of at least three tildes, as in Markdown.
fn fence_run(content: &str) -> Option<(char, usize)> {
    let opening = ["```", "~~~"].into_iter().find(|&opening| content.starts_with(opening))?;
    let fence = opening.chars().next().expect("a fence has a character");
    let count = content.len() - content.trim_start_matches(fence).len();
    assert!(count >= 3, "a fence is at least three characters long");
    let is_fence = fence == '~' || !content[count..].contains('`');
    is_fence.then_some((fence, count))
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

/// The byte offsets in `prose` where history starts: `#` before a digit, or the word `round`
/// or `rounds`, in any case, before white space and a digit.
fn history_offsets(prose: &str) -> Vec<usize> {
    let mut offsets = Vec::new();
    for (offset, character) in prose.char_indices() {
        let rest = &prose[offset..];
        let after = &rest[character.len_utf8()..];
        let is_number = character == '#' && after.starts_with(|next: char| next.is_ascii_digit());
        let starts_word = !prose[..offset].ends_with(char::is_alphanumeric);
        if is_number || (starts_word && starts_with_round(rest)) {
            offsets.push(offset);
        }
    }
    let mut pairs = offsets.array_windows::<2>();
    assert!(pairs.all(|[earlier, later]| earlier < later), "offsets are found in order, each once");
    offsets
}

/// True if `text` starts with `round` or `rounds`, in any case, then white space and a digit:
/// `round 14` or `Rounds 3`, but not `round-trip` or `rounded`.
fn starts_with_round(text: &str) -> bool {
    let Some(tail) = text.get(..5).filter(|head| head.eq_ignore_ascii_case("round")).map(|_| {
        let tail = &text[5..];
        tail.strip_prefix(['s', 'S']).unwrap_or(tail)
    }) else {
        return false;
    };
    let number = tail.trim_start();
    let spaced = number.len() < tail.len();
    let digits = number.len() - number.trim_start_matches(|next: char| next.is_ascii_digit()).len();
    // A decimal such as `2.5` is a value that rounds, not a review round.
    let after = &number[digits..];
    let is_decimal =
        after.starts_with('.') && after[1..].starts_with(|next: char| next.is_ascii_digit());
    assert!(digits <= number.len(), "the digits are a prefix of the number");
    spaced && digits > 0 && !is_decimal
}

/// True if the first line above the test's attributes is a comment.
fn has_goal_comment(lines: &[&str], test_line_index: usize) -> bool {
    let above = lines.iter().take(test_line_index).rev();
    let mut non_attributes = above.filter(|line| !line.trim_start().starts_with("#["));
    non_attributes.next().is_some_and(|line| line.trim_start().starts_with("//"))
}

/// The 1-based line number of the 0-based `line_index`.
fn to_line_number(line_index: usize) -> u32 {
    u32::try_from(line_index + 1).expect("source files have fewer than 2^32 lines")
}

/// The id of the rule that every workflow trigger is an event that can trigger a workflow.
const WORKFLOW_EVENT: &str = "workflow-event";

/// Every event that can trigger a workflow, sorted: the sections of GitHub's "Events that
/// trigger workflows" (docs.github.com, read on 2026-11-29). A webhook event that is missing
/// here, such as `pull_request_review_thread`, cannot trigger a workflow.
const WORKFLOW_EVENTS: [&str; 33] = [
    "branch_protection_rule",
    "check_run",
    "check_suite",
    "create",
    "delete",
    "deployment",
    "deployment_status",
    "discussion",
    "discussion_comment",
    "fork",
    "gollum",
    "image_version",
    "issue_comment",
    "issues",
    "label",
    "merge_group",
    "milestone",
    "page_build",
    "public",
    "pull_request",
    "pull_request_review",
    "pull_request_review_comment",
    "pull_request_target",
    "push",
    "registry_package",
    "release",
    "repository_dispatch",
    "schedule",
    "status",
    "watch",
    "workflow_call",
    "workflow_dispatch",
    "workflow_run",
];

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
pub(crate) fn check_workflow(path: &Path, text: &str) -> Vec<Violation> {
    let lines: Vec<&str> = text.lines().collect();
    let keys: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| on_value(line).map(|value| (index, value)))
        .collect();
    let Some(&(first, value)) = keys.first() else {
        let message = "the workflow has no top-level `on:`, so it never runs; name the events \
                       that trigger it (ADR-0020, issue #140)";
        return vec![Violation::new(path, 0, WORKFLOW_EVENT, message)];
    };
    let mut violations: Vec<Violation> = keys
        .iter()
        .skip(1)
        .map(|&(index, _)| {
            let message = "a second top-level `on:`, and GitHub rejects a duplicate key; merge \
                           the triggers into the first (ADR-0020, issue #140)";
            Violation::new(path, to_line_number(index), WORKFLOW_EVENT, message)
        })
        .collect();
    let triggers = if value.is_empty() {
        block_triggers(&lines, first)
    } else {
        inline_triggers(&lines, first, value)
    };
    if triggers.is_empty() {
        let message = "`on:` names no event, so the workflow never runs; name the events that \
                       trigger it (ADR-0020, issue #140)";
        violations.push(Violation::new(path, to_line_number(first), WORKFLOW_EVENT, message));
    }
    for (index, trigger) in triggers {
        if let Some(message) = trigger_problem(trigger) {
            violations.push(Violation::new(path, to_line_number(index), WORKFLOW_EVENT, message));
        }
    }
    let line_count = to_line_number(lines.len().saturating_sub(1));
    assert!(
        violations.iter().all(|violation| violation.line <= line_count),
        "every violation is on a line of the workflow"
    );
    violations
}

/// What is wrong with one trigger, or `None` for an event that can trigger a workflow.
fn trigger_problem(trigger: Result<&str, &'static str>) -> Option<String> {
    match trigger {
        Ok(event) if WORKFLOW_EVENTS.binary_search(&event).is_ok() => None,
        Ok(event) => Some(format!(
            "`{event}` is not an event that can trigger a workflow, so GitHub rejects the whole \
             file and the workflow never runs; use an event from GitHub's \"Events that trigger \
             workflows\", or drop it (ADR-0020, issue #140)"
        )),
        Err(reason) => Some(format!(
            "tidy cannot read this trigger ({reason}); write `on:` as one event, a one-line \
             `[a, b]` list, or a block of `event:` keys or `- event` items at one indentation \
             (ADR-0020, issue #140)"
        )),
    }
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
/// rewrite `Cargo.lock` instead of failing: one without `--locked`, or a `cargo mutants` run
/// without `--cargo-arg=--locked` (ADR-0001).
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
/// it cannot. `cargo xtask` is the alias in `.cargo/config.toml`, which passes `--locked`, and
/// `cargo mutants --list` builds nothing. The words after `--` go to the program that cargo
/// runs, not to cargo.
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
    let subcommand = arguments.iter().find(|argument| !argument.starts_with(['-', '+']));
    match subcommand {
        Some(&"xtask") => None,
        Some(&"mutants") => (!arguments.contains(&"--list")
            && !arguments.contains(&"--cargo-arg=--locked"))
        .then_some(
            "`cargo mutants` without `--cargo-arg=--locked` lets its builds and test runs \
             rewrite `Cargo.lock` instead of failing; add `--cargo-arg=--locked`, which it \
             passes to each of them (ADR-0001)",
        ),
        _ => (!arguments.contains(&"--locked")).then_some(
            "a cargo command without `--locked` may rewrite `Cargo.lock` instead of failing; \
             add `--locked` (ADR-0001)",
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::check;

    fn rules(text: &str) -> Vec<&'static str> {
        check(Path::new("fixture.rs"), text).iter().map(|violation| violation.rule).collect()
    }

    // Goal: lines over 100 columns are flagged, lines of exactly 100 are not.
    #[test]
    fn line_length_rule_fires() {
        assert_eq!(rules(&"x".repeat(101)), ["line-length"]);
        assert_eq!(rules(&"x".repeat(100)), Vec::<&str>::new());
    }

    // Goal: debt markers are flagged with their line number.
    #[test]
    fn debt_marker_rule_fires() {
        let source = format!("fn main() {{}}\n// {}: later\n", concat!("TO", "DO"));
        let violations = check(Path::new("fixture.rs"), &source);
        assert_eq!(violations.len(), 1);
        assert_eq!((violations[0].rule, violations[0].line), ("debt-marker", 2));
    }

    // Goal: a test needs a comment above its attributes; other attributes may sit in between.
    #[test]
    fn test_goal_rule_fires() {
        assert_eq!(rules("\n#[test]\nfn a() {}\n"), ["test-goal"]);
        assert_eq!(rules("// Goal: x.\n#[test]\n#[should_panic]\nfn a() {}\n"), Vec::<&str>::new());
        assert_eq!(rules("// Goal: x.\n#[cfg(miri)]\n#[test]\nfn a() {}\n"), Vec::<&str>::new());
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

    // Goal: an issue number and a review round are reported in every kind of line comment, on
    // the line where they start, also when rustfmt wrapped "round" and its number apart, and in
    // a comment after code.
    #[test]
    fn comment_history_rule_fires() {
        assert_eq!(history_lines("// Ghost cells first (#57).\nfn a() {}\n"), [1]);
        assert_eq!(history_lines("fn a() {}\n/// See issue #3.\nfn b() {}\n"), [2]);
        assert_eq!(history_lines("//! Read once (review of #57, round 14).\n"), [1]);
        assert_eq!(history_lines("// The bound (#98's review) holds.\n"), [1]);
        assert_eq!(history_lines("/// Kept, as asked in\n/// round\n/// 14.\nfn a() {}\n"), [2]);
        assert_eq!(history_lines("// Asked in Rounds 2 and 3.\n"), [1]);
        assert_eq!(history_lines("fn a() {} // see #12\n"), [1]);
        assert_eq!(history_lines("// One.\n// Two, #5.\n// Three, #6.\n"), [2, 3]);
        let message = &check(Path::new("a.rs"), "// #1\n")[0].message;
        assert!(message.contains("drop the reference and keep the reason"), "{message}");
    }

    // Goal: code is not prose: a number inside a code span of any backtick length, even one
    // that spans two lines of a block, or inside a fenced block, passes; so do the words
    // "round-trip" and "rounded", a `#` before a letter, and an unclosed backtick's text is
    // read as prose.
    #[test]
    fn comment_history_reads_only_prose() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("/// Pass `#1` as `round 2`.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// Write ``a `#1` b`` here.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// The span `a\n/// #1` ends here.\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// ```\n/// f(#1);\n/// ```\nfn a() {}\n"), none);
        assert_eq!(history_lines("// Values round-trip; sums are rounded to 2 places.\n"), none);
        assert_eq!(history_lines("// The round of 2025 is over; see #[test] and #a.\n"), none);
        assert_eq!(history_lines("/// An odd ` tick, then #4.\nfn a() {}\n"), [1]);
        assert_eq!(history_lines("/// ```\n/// f();\n/// ```\n/// Then #4.\nfn a() {}\n"), [4]);
        assert_eq!(history_lines("/// ~~~\n/// f(#1);\n/// ~~~\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// ````\n/// ```\n/// f(#1);\n/// ````\nfn a() {}\n"), none);
        assert_eq!(history_lines("/// ```x``` is code.\n/// Fixed in #12.\nfn a() {}\n"), [2]);
        assert_eq!(history_lines("// f64::round rounds 2.5 away from zero; Round 0.5 up.\n"), none);
    }

    // Goal: the lexer skips exactly each literal and block comment, no byte more or less, so a
    // comment right after one is found and none is found inside one. Each case tells the lexer
    // from one that resumes a byte or more early or late; some are token sequences that no
    // compiler accepts, which the lexer reads all the same. An indented comment line joins the
    // block above it, and `round` must be followed by white space.
    #[test]
    fn comment_history_lexer_resumes_exactly() {
        let none = Vec::<u32>::new();
        assert_eq!(history_lines("    // In round\n    // 14.\n"), [1]);
        assert_eq!(history_lines("fn a() {} /* x */ // #1\n"), [1]);
        assert_eq!(history_lines("const A: &str = r##\"##// #1\"##;\n"), none);
        assert_eq!(history_lines("const B: char = '\"'; // #1\n"), [1]);
        assert_eq!(history_lines("'a'\"'// #1\n"), none);
        assert_eq!(history_lines("/* a */*/ // #1\n"), [1]);
        assert_eq!(history_lines("/* /*/ */ // #1 */\n"), none);
        assert_eq!(history_lines("fn a() {} /* x /* y */ z */ // #1\n"), [1]);
        assert_eq!(history_lines("// round14 and rounds2.\n"), none);
    }

    // Goal: a fence closes once, and its closer opens no new fence; a code span closes once,
    // and its closing run opens no new span. So the text between two fenced blocks, or between
    // two spans, is prose.
    #[test]
    fn comment_history_closers_open_nothing() {
        let fences = "/// ```\n/// a\n/// ```\n/// Fixed in #12.\n/// ```\nfn a() {}\n";
        assert_eq!(history_lines(fences), [4]);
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
        assert_eq!(history_lines("// round\n/// 14 is kept.\nfn a() {}\n"), none);
        assert_eq!(history_lines("// In round\nfn a() {} // 14.\n"), none);
        assert_eq!(history_lines("fn a() {} // In round\n// 14.\n"), [1]);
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

    /// The lines on which `workflow-event` reports in the workflow `text`.
    fn workflow_lines(text: &str) -> Vec<u32> {
        let violations = super::check_workflow(Path::new(".github/workflows/demo.yml"), text);
        assert!(violations.iter().all(|violation| violation.rule == "workflow-event"));
        violations.iter().map(|violation| violation.line).collect()
    }

    /// The one message that `workflow-event` reports in the workflow `text`.
    fn workflow_message(text: &str) -> String {
        let violations = super::check_workflow(Path::new(".github/workflows/demo.yml"), text);
        assert_eq!(violations.len(), 1, "one violation in {text:?}");
        violations[0].message.clone()
    }

    // Goal: the event table is sorted and has no duplicates, so the binary search finds every
    // event in it.
    #[test]
    fn workflow_events_are_sorted_and_unique() {
        let mut pairs = super::WORKFLOW_EVENTS.array_windows::<2>();
        assert!(pairs.all(|[first, second]| first < second), "the events are sorted and unique");
    }

    // Goal: an unsupported event in a block of keys is reported on its own line,
    // whatever its activity types, and the supported events around it are not.
    #[test]
    fn unsupported_block_event_is_reported() {
        let text = "name: x\non:\n  # c\n  pull_request_review:\n    types: [submitted]\n  \
                    pull_request_review_thread:\n    types: [resolved]\n\njobs:\n  a:\n";
        assert_eq!(workflow_lines(text), [6]);
        assert_eq!(workflow_lines("on:\n  push:\n  merge_group:\njobs:\n"), Vec::<u32>::new());
    }

    // Goal: the one-event and one-line-list forms, quoted keys and names, items at any
    // indentation, compact sequences under a key, and comments are read; an unknown event in
    // any of them is reported.
    #[test]
    fn every_supported_trigger_shape_is_read() {
        let none = Vec::<u32>::new();
        assert_eq!(workflow_lines("on: push # c\n"), none);
        assert_eq!(workflow_lines("\"on\": [push, 'pull_request']\n"), none);
        assert_eq!(workflow_lines("on:\n  - push # c\n  - \"schedule\"\n"), none);
        assert_eq!(workflow_lines("on:\n- push\n# c\n- schedule\njobs:\n"), none);
        assert_eq!(workflow_lines("on:\n  schedule:\n  - cron: '0 0 * * *'\n  push:\n"), none);
        assert_eq!(workflow_lines("on: pull_request_review_thread\n"), [1]);
        assert_eq!(workflow_lines("on: [push, pull_request_review_thread]\n"), [1]);
        assert_eq!(workflow_lines("on:\n  - push\n  - pull_request_review_thread\n"), [3]);
        assert_eq!(workflow_lines("on:\n- push\n- pull_request_review_thread\n"), [3]);
    }

    // Goal: a shape that tidy cannot read, a missing or empty `on:` and a duplicate `on:` are
    // reported rather than passed.
    #[test]
    fn unreadable_triggers_are_reported() {
        assert_eq!(workflow_lines("on: [push,\n  merge_group]\n"), [1, 2]);
        assert_eq!(workflow_lines("on: {push: {}}\n"), [1]);
        assert_eq!(workflow_lines("on:\n    push:\n  merge_group:\n"), [3]);
        assert_eq!(workflow_lines("on:\n  - push\n  merge_group:\n"), [3]);
        assert_eq!(workflow_lines("on:\n- push\n  pull_request_review_thread\n"), [3]);
        assert_eq!(workflow_lines("on:\n  - push\n    - merge_group\n"), [3]);
        assert_eq!(workflow_lines("on:\n  - push\n- pull_request_review_thread\n"), [3]);
        assert_eq!(workflow_lines("on:\n  push:\n- merge_group\njobs:\n"), [3]);
        assert_eq!(workflow_lines("on: [push, ]\n"), [1]);
        assert_eq!(workflow_lines("on: push\n  pull_request_review_thread:\njobs:\n"), [2]);
        assert_eq!(workflow_lines("on: push\n\n# c\n  merge_group\n"), [4]);
        assert_eq!(workflow_lines("on:\n  push\n"), [2], "one event below `on:` is not read");
        assert_eq!(workflow_lines("name: x\n"), [0]);
        assert_eq!(workflow_lines("on:\njobs:\n"), [1]);
        assert_eq!(workflow_lines("on: push\non: merge_group\n"), [2]);
    }

    // Goal: a name that is no event name gets the "cannot read" message, and a well-formed name
    // that is no trigger gets the "not an event" message, so the reader is told the right fix.
    #[test]
    fn workflow_messages_name_the_fix() {
        assert!(workflow_message("on:\n  Push:\n").starts_with("tidy cannot read"));
        assert!(workflow_message("on: [push, \"\"]\n").starts_with("tidy cannot read"));
        assert!(workflow_message("on: foo\n").starts_with("`foo` is not an event"));
        assert!(workflow_message("on:\n  - foo_bar\n").starts_with("`foo_bar` is not an event"));
        assert!(workflow_message("on:\n  - push\n  merge_group:\n").contains("key among"));
        assert!(workflow_message("on:\n- push\n  merge_group\n").contains("indented below"));
        assert!(workflow_message("on:\n  - push\n- merge_group\n").contains("indented less"));
    }

    // Goal: an indented `on:` key, such as a job's `on` input, is not the trigger key.
    #[test]
    fn only_the_top_level_on_key_counts() {
        let text = "on: push\njobs:\n  a:\n    on: nonsense\n";
        assert_eq!(workflow_lines(text), Vec::<u32>::new());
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

    // Goal: `cargo xtask` and `cargo mutants --list` are exempt; any other `cargo mutants` run
    // needs `--cargo-arg=--locked`, and is told so.
    #[test]
    fn cargo_xtask_and_mutants_listings_are_exempt() {
        let none = Vec::<u32>::new();
        assert_eq!(unlocked_lines("cargo xtask tidy\ncargo -q xtask tidy\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --in-diff pr.diff --list\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --cargo-arg=--locked\n"), none);
        assert_eq!(unlocked_lines("cargo mutants --locked\n"), [1]);
        let violations =
            super::check_cargo_locked(Path::new("justfile"), "cargo mutants\ncargo nextest\n");
        assert!(violations[0].message.contains("add `--cargo-arg=--locked`"));
        assert!(violations[1].message.contains("add `--locked`"));
    }
}

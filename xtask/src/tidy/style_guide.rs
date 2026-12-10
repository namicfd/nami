//! The mechanism tags of the style guide (`docs/TIGER_STYLE.md`).
//!
//! Every rule in the style guide ends with tags in backticks, such as `[tidy:usize]` or
//! `[review]`, that name what enforces it. The rule `doc-tag` checks each tag against the tree:
//! a tag may claim only what the tooling does today. That makes the tags a snapshot of the lint
//! table too: a lint that a tag names cannot be removed or set to `allow` without tidy failing.
//!
//! The legend above the first `## ` heading describes the forms with placeholders, so tags are
//! read from that heading on. Fence lines are checked from the top of the guide, because a fence
//! in the legend decides which lines after it are code.
//!
//! A rule in the style guide states the rule, its reason and its tag, with an example where one
//! helps. What a mechanism sees and misses lives in the registry (a rule's `detail`) or in a
//! lint's `### What it does` doc, and `cargo xtask rules` shows it. Then tightening a rule changes
//! only the rule paths, not the code-owned style guide. The rule `doc-tool-name` holds that
//! line: rule prose that names a checking tool is describing the tool.

use std::path::Path;
use std::{fs, io};

// Which file is the style guide decides what `doc-tag` checks, so it is core (ADR-0022).
pub(crate) use super::STYLE_GUIDE;
use super::{Violation, lints, manifest, registry};

/// The tag of a rule that no tool checks.
const REVIEW: &str = "review";

/// Tags that stand alone.
const PLAIN_MECHANISMS: [&str; 4] = ["compiler", "fmt", "deny", REVIEW];

/// Tags that name a rule, a lint or a planned mechanism after a colon.
const NAMED_MECHANISMS: [&str; 5] = ["tidy", "clippy", "rustc", "dylint", "planned"];

/// Named mechanisms whose names this binary's registry decides, not the tree's lint tables.
const REGISTRY_MECHANISMS: [&str; 2] = ["tidy", "planned"];

/// Former tags, each with what to write now.
const RETIRED_MECHANISMS: [(&str, &str); 2] = [
    ("hook", "hooks only give feedback and gate nothing; name what gates the rule, or `[review]`"),
    (
        "reference",
        "the reference suite is not built yet; write the `[planned:<id>]` that covers it",
    ),
];

/// Where the reason for the tag rules is written down.
const REFERENCE: &str = "(TIGER_STYLE.md, How rules are enforced)";

/// Words and phrases, in lower case, that name a checking tool. Rule prose that names one is
/// describing what the tool sees, which belongs in the registry (`doc-tool-name`). `just` is
/// left out: it is an everyday English word.
const TOOL_NAMES: [&str; 15] = [
    "tidy",
    "clippy",
    "dylint",
    "rustfmt",
    "rustc",
    "lints",
    "nextest",
    "miri",
    "cargo-deny",
    "cargo deny",
    "cargo-mutants",
    "cargo mutants",
    "cargo-gamma",
    "cargo gamma",
    "the lint",
];

/// Which tags `doc-tag` checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagScope {
    /// Every tag: tidy judges the tree it was built from.
    All,
    /// Every tag but `[tidy:<name>]` and `[planned:<name>]`: a foreign gate judges another
    /// revision's tree, whose registry may differ from this binary's. The other tags are read
    /// against the tree's own lint tables and `lints/` declarations, with this binary's
    /// parsers, so a tree that changes the form of a declaration fails closed.
    WithoutRegistry,
}

/// One mechanism tag in the style guide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tag<'a> {
    /// One-based line number.
    pub line: u32,
    /// The text between `[` and `]`, such as `tidy:usize`.
    pub content: &'a str,
}

/// What exists in the tree for a tag to name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mechanisms {
    /// Lints switched on under `[workspace.lints.clippy]`.
    pub clippy: Vec<String>,
    /// Lints switched on under `[workspace.lints.rust]`.
    pub rustc: Vec<String>,
    /// Lints that the dylint library declares at a level that fails the gate.
    pub dylint: Vec<String>,
}

impl Mechanisms {
    /// Reads the lint tables of the root manifest and the lint declarations in `lints/src/`.
    pub(crate) fn load(root: &Path) -> io::Result<Self> {
        let manifest = fs::read_to_string(root.join("Cargo.toml"))?;
        let declared = lints::declared(root)?;
        let enforced = declared.into_iter().filter(lints::DylintLint::is_enforced);
        Ok(Self {
            clippy: manifest::enforced_lints(&manifest, &["workspace", "lints", "clippy"]),
            rustc: manifest::enforced_lints(&manifest, &["workspace", "lints", "rust"]),
            dylint: enforced.map(|lint| lint.name).collect(),
        })
    }
}

/// The mechanism tags in the rules of the style guide: every `[tag]` in backticks from the
/// first `## ` heading on, outside fenced code blocks.
pub(crate) fn tags(text: &str) -> Vec<Tag<'_>> {
    let mut found = Vec::new();
    for (line_number, line) in rule_lines(text) {
        let spans = line.split("`[").skip(1).filter_map(|piece| piece.split_once("]`"));
        let contents = spans.map(|(content, _rest)| content).filter(|content| is_tag(content));
        found.extend(contents.map(|content| Tag { line: line_number, content }));
    }
    found
}

/// The lines of the rules, with their one-based numbers: from the first `## ` heading on,
/// outside fenced code blocks and their fence lines.
fn rule_lines(text: &str) -> Vec<(u32, &str)> {
    scan(text).0
}

/// A fence of tildes, or of more than three backticks.
const FENCE_OF_OTHER_FORM: &str = "this fence is not three backticks";
/// A fence-like line inside a code block that is not a plain three-backtick closing fence.
const FENCE_INSIDE_A_BLOCK: &str = "this fence-like line is inside a code block and is not a \
                                    bare three-backtick fence that closes it";
/// A line that starts with three backticks and holds another backtick: inline code.
const FENCE_LIKE_INLINE_CODE: &str = "this line starts like a fence but is inline code";
/// A fence-like line indented four or more columns: indented code at the top level, but a
/// fence in a list item, and [`scan`] does not follow lists.
const FENCE_INDENTED: &str = "this fence-like line is indented four or more columns, which \
                              Markdown reads as indented code at the top level but as a fence \
                              in a list item, and this check does not follow lists";
/// A fence after a list or block-quote marker, which opens a code block in that container.
const FENCE_AFTER_MARKER: &str = "this fence follows a list or block-quote marker on its line, \
                                  which opens a code block in Markdown but not for this check";
/// A fence after a whitespace character other than a space or a tab: text, not a fence.
const FENCE_AFTER_ODD_SPACE: &str = "this fence follows a whitespace character other than a \
                                     space or a tab, so Markdown reads it as text";
/// A line in a code block indented less than its opening fence, which ends a block in a list.
const FENCE_BLOCK_OUTDENTED: &str = "this line is indented less than the fence that opened its \
                                     code block, which in a list item ends the block";
/// A fence whose code block runs to the end of the guide.
const FENCE_NEVER_CLOSED: &str = "this fence opens a code block that is never closed, so the \
                                  rest of the guide reads as code";

/// A line outside a code block that starts an HTML block, which reads the lines after it as raw
/// HTML in Markdown, fences included.
const HTML_BLOCK: &str = "this line starts an HTML block, which Markdown reads as raw HTML up \
                          to its end, fences included, while this check reads it as text";

/// The problems that may fall on a line that is a rule line all the same.
const PROSE_FENCE_PROBLEMS: [&str; 5] =
    [FENCE_LIKE_INLINE_CODE, FENCE_INDENTED, FENCE_AFTER_MARKER, FENCE_AFTER_ODD_SPACE, HTML_BLOCK];

/// A code fence: its character, a backtick or a tilde, and how many of them it has.
type Fence = (char, usize);

/// A numbered line of the guide, and what [`scan`] reports on it: a fence line, or a line that
/// starts an HTML block.
type FenceProblem = (u32, &'static str);

/// The rule lines of `text`, as [`rule_lines`] gives them, and every fence line that readers
/// may take differently and every line that starts an HTML block, with what is wrong with it.
///
/// A code block closes as in `CommonMark`, at a bare fence of the opening fence's character
/// that is at least as long. Only plain three-backtick fences, alone on their lines after
/// fewer than four columns of spaces or tabs, with no fence-like line between them and no line
/// inside indented less than the opening fence, and no HTML block before them, are read alike
/// by every reader: by `CommonMark`, at the top level or in a list item, and by a reader that
/// toggles at each line that starts with three backticks. So every other fence-like line, and
/// every line that may start an HTML block ([`starts_an_html_block`]), is reported, from the top
/// of the guide on, because a fence in the legend decides which rule lines are code. A guide
/// with no report has no line that one reader takes as fenced code and another as a rule.
/// Indented code, which has no fence, is read as rule lines, so it is checked as prose.
fn scan(text: &str) -> (Vec<(u32, &str)>, Vec<FenceProblem>) {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    let mut in_rules = false;
    let mut open_fence: Option<(Fence, usize)> = None;
    let mut opened_at = 0;
    for (line_index, line) in text.lines().enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("documents have < 2^32 lines");
        in_rules |= line.starts_with("## ");
        let run = fence_and_rest(line).map(|(fence, _)| fence);
        let is_plain = run == Some(PLAIN_FENCE);
        let mut line_problems = fence_line_problems(line, run);
        let in_code = if let Some((opening, opened_indent)) = open_fence {
            let closes = closes_fence(line, opening);
            if closes {
                open_fence = None;
            }
            if run.is_some() && !(closes && is_plain) {
                line_problems.push(FENCE_INSIDE_A_BLOCK);
            }
            if !line.trim_matches([' ', '\t']).is_empty() && indentation(line) < opened_indent {
                line_problems.push(FENCE_BLOCK_OUTDENTED);
            }
            true
        } else {
            open_fence = opening_fence(line).map(|fence| (fence, indentation(line)));
            opened_at = line_number;
            match (run, open_fence) {
                (Some(_), None) => line_problems.push(FENCE_LIKE_INLINE_CODE),
                (Some(_), Some(_)) if !is_plain => line_problems.push(FENCE_OF_OTHER_FORM),
                (None, None) if starts_an_html_block(line) => line_problems.push(HTML_BLOCK),
                _ => {}
            }
            open_fence.is_some()
        };
        problems.extend(line_problems.into_iter().map(|problem| (line_number, problem)));
        if in_rules && !in_code {
            found.push((line_number, line));
        }
    }
    if open_fence.is_some() {
        problems.push((opened_at, FENCE_NEVER_CLOSED));
    }
    let is_code = |line: &u32| found.iter().all(|(number, _)| number != line);
    assert!(
        problems
            .iter()
            .all(|(line, problem)| { PROSE_FENCE_PROBLEMS.contains(problem) || is_code(line) }),
        "a reported line is code, unless it is inline code, indented, after a marker or an odd \
         space, or starts an HTML block"
    );
    (found, problems)
}

/// What [`scan`] reports on `line` whether or not it is in a code block: `run` is the fence
/// that starts it after its indentation, if any.
fn fence_line_problems(line: &str, run: Option<Fence>) -> Vec<&'static str> {
    let mut problems = Vec::new();
    if run.is_some() && indentation(line) >= 4 {
        problems.push(FENCE_INDENTED);
    }
    let after_any_space = line.trim_start();
    if starts_like_a_fence(after_any_space) && run.is_none() {
        problems.push(FENCE_AFTER_ODD_SPACE);
    }
    let after_markers = without_markers(line);
    if starts_like_a_fence(after_markers) && after_markers.len() < after_any_space.len() {
        problems.push(FENCE_AFTER_MARKER);
    }
    assert!(problems.len() <= 3, "each problem at most once");
    problems
}

/// True if `line` may start an HTML block in `CommonMark`: after its indentation and list and
/// block-quote markers, `<` and then a letter, `/`, `!` or `?`. This is wider than
/// `CommonMark`'s start conditions, so some lines that it reads as text are reported too, such
/// as a paragraph line that starts with `<span>`. An HTML comment that closes on its line (the
/// line holds `-->`, as `<!-->` does) ends its block there, so it starts none that reaches the
/// next line.
fn starts_an_html_block(line: &str) -> bool {
    let rest = without_markers(line);
    let after = rest.strip_prefix('<').and_then(|tail| tail.chars().next());
    let opens = after.is_some_and(|next| next.is_ascii_alphabetic() || "/!?".contains(next));
    let closed_comment = rest.starts_with("<!--") && rest.contains("-->");
    assert!(!closed_comment || opens, "a comment starts like an HTML block");
    opens && !closed_comment
}

/// True if `text` starts with three or more backticks or tildes.
fn starts_like_a_fence(text: &str) -> bool {
    ["```", "~~~"].iter().any(|fence| text.starts_with(fence))
}

/// `line` after its indentation and the list and block-quote markers that start it, such as
/// `- `, `1. ` and `> `, however they nest.
fn without_markers(line: &str) -> &str {
    let blank = [' ', '\t'];
    let mut rest = line.trim_start_matches(blank);
    for _ in 0..line.len() {
        let bullet = ["-", "*", "+"].iter().find_map(|bullet| rest.strip_prefix(bullet));
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let number = rest.get(digits..).filter(|_| (1..=9).contains(&digits));
        let ordered = number.and_then(|after| after.strip_prefix(['.', ')']));
        let item = bullet.or(ordered).filter(|after| after.starts_with(blank));
        let Some(after) = rest.strip_prefix('>').or(item) else {
            break;
        };
        rest = after.trim_start_matches(blank);
    }
    assert!(line.ends_with(rest), "only a prefix is removed");
    rest
}

/// The columns of `line`'s indentation of spaces and tabs, each tab counting four. `CommonMark`'s
/// tab stops count a tab after a space as fewer, but a line with a tab in its indentation is at
/// four columns or more either way.
fn indentation(line: &str) -> usize {
    let blank = line.chars().take_while(|character| [' ', '\t'].contains(character));
    blank.map(|character| if character == '\t' { 4 } else { 1 }).sum()
}

/// The only fence that every reader takes alike: three backticks, indented less than four
/// columns ([`scan`] checks the indentation).
const PLAIN_FENCE: Fence = ('`', 3);

/// The fence that `line` opens, if any: at least three backticks or tildes after the
/// indentation. The info string after a backtick fence has no backtick, or the line is inline
/// code, not a fence.
fn opening_fence(line: &str) -> Option<Fence> {
    let (fence, label) = fence_and_rest(line)?;
    let is_fence = fence.0 == '~' || !label.contains('`');
    is_fence.then_some(fence)
}

/// True if `line` closes a code block that `opening` opened: a fence of the same character, at
/// least as long, with nothing after it but spaces and tabs.
fn closes_fence(line: &str, opening: Fence) -> bool {
    assert!(opening.1 >= 3, "only a fence opens a code block");
    fence_and_rest(line).is_some_and(|((character, length), rest)| {
        character == opening.0 && length >= opening.1 && rest.trim_matches([' ', '\t']).is_empty()
    })
}

/// The run of at least three backticks or tildes that starts `line` after its indentation of
/// spaces and tabs, and the text after it.
fn fence_and_rest(line: &str) -> Option<(Fence, &str)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let character = trimmed.chars().next().filter(|character| ['`', '~'].contains(character))?;
    let rest = trimmed.trim_start_matches(character);
    let length = trimmed.len() - rest.len();
    let counted = trimmed.chars().take_while(|next| *next == character).count();
    assert_eq!(length, counted, "a fence character is one byte");
    (length >= 3).then_some(((character, length), rest))
}

/// The number of `[review]` tags: rules that no tool checks.
pub(crate) fn review_count(text: &str) -> usize {
    tags(text).iter().filter(|tag| tag.content == REVIEW).count()
}

/// The rules of the style guide: `doc-tag`, every tag in `scope` has a known form and names
/// something that exists, and `doc-tool-name` ([`check_tool_names`]). Both report every fence
/// line that readers may take differently and every line that may start an HTML block
/// ([`scan`]), in either scope.
pub(crate) fn check(
    relative: &Path,
    text: &str,
    mechanisms: &Mechanisms,
    scope: TagScope,
) -> Vec<Violation> {
    let mut violations = check_tool_names(relative, text);
    violations.extend(fence_violations(relative, text, "doc-tag"));
    let in_scope = |tag: &Tag<'_>| scope == TagScope::All || !names_a_registry_entry(tag.content);
    for tag in tags(text).into_iter().filter(in_scope) {
        if let Some(problem) = problem(tag.content, mechanisms) {
            let message = format!("{problem} {REFERENCE}");
            violations.push(Violation::new(relative, tag.line, "doc-tag", message));
        }
    }
    violations
}

/// The rule `doc-tool-name`: the prose of a rule names no checking tool, and no code span in it
/// is a command of one. Other code spans, tags among them, are not prose. A line with an odd
/// number of backticks is reported, because a code span across lines would swap code and prose,
/// and so is every fence line that readers may take differently and every line that may start
/// an HTML block ([`scan`]).
pub(crate) fn check_tool_names(relative: &Path, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (line_number, line) in rule_lines(text) {
        let lower = line.to_lowercase();
        if !lower.matches('`').count().is_multiple_of(2) {
            let message = format!(
                "this rule line has an odd number of backticks: a code span runs across lines or \
                 is not closed. Keep each code span on one line, so that code and prose can be \
                 told apart {REFERENCE}"
            );
            violations.push(Violation::new(relative, line_number, "doc-tool-name", message));
            continue;
        }
        let (prose, spans) = split_code_spans(&lower);
        let named = |name: &str| {
            contains_word(&prose, name) || spans.iter().any(|span| is_command_of(span, name))
        };
        for name in TOOL_NAMES.into_iter().filter(|name| named(name)) {
            let message = format!(
                "rule prose names the tool `{name}`; the tag already names the mechanism. Keep \
                 the rule, its reason and an example here, and put what the mechanism sees and \
                 misses in the `detail` of its row in xtask/src/tidy/registry.rs, or in the \
                 `### What it does` doc of a dylint lint, which `cargo xtask rules` prints \
                 {REFERENCE}"
            );
            violations.push(Violation::new(relative, line_number, "doc-tool-name", message));
        }
    }
    violations.extend(fence_violations(relative, text, "doc-tool-name"));
    violations.sort_by_key(|violation| violation.line);
    violations
}

/// The fence lines of `text` that readers may take differently and the lines that may start an
/// HTML block ([`scan`]), reported under `rule`. Both rules of the style guide report them,
/// because each reads only the lines that are not code, and such a line decides which lines
/// those are.
fn fence_violations(relative: &Path, text: &str, rule: &'static str) -> Vec<Violation> {
    assert!(["doc-tag", "doc-tool-name"].contains(&rule), "a rule of the style guide");
    let violations: Vec<Violation> = scan(text)
        .1
        .into_iter()
        .map(|(line_number, problem)| {
            let message = format!(
                "{problem}. Write each code block between two bare lines of three backticks, \
                 alone on their lines and indented less than four columns with spaces, an info \
                 string such as `rust` after the first allowed, and its lines indented at least \
                 as far as that fence, none of them starting with three backticks or tildes, and \
                 write no HTML blocks, so that every reader agrees which lines are code and no \
                 rule is hidden from the check {REFERENCE}"
            );
            Violation::new(relative, line_number, rule, message)
        })
        .collect();
    assert_eq!(violations.len(), scan(text).1.len(), "one violation per fence problem");
    violations
}

/// `line` split into its prose, with each code span replaced by a space, and the contents of
/// its code spans. The line has an even number of backticks, so they pair up.
fn split_code_spans(line: &str) -> (String, Vec<&str>) {
    assert!(
        line.matches('`').count().is_multiple_of(2),
        "only a line whose backticks pair up is split"
    );
    let mut prose = String::with_capacity(line.len());
    let mut spans = Vec::new();
    for (index, piece) in line.split('`').enumerate() {
        if index.is_multiple_of(2) {
            prose.push_str(piece);
        } else {
            spans.push(piece);
            prose.push(' ');
        }
    }
    (prose, spans)
}

/// True if the code span `span` runs the tool `name`, alone or with arguments, in any of its
/// commands ([`commands`]). Leading `VAR=value` words, wrappers such as `env` and `rustup run
/// <toolchain>` ([`WRAPPERS`]), a runner (`just`, `cargo`, `cargo xtask`) and the options before
/// the tool (`+nightly`, `--locked`, `--color always`) are skipped. `clippy.toml` and
/// `clippy::float_cmp` do not run it.
fn is_command_of(span: &str, name: &str) -> bool {
    assert!(!name.is_empty(), "every span starts with the empty name");
    assert_eq!(name.trim(), name, "a tool's name has no outer spaces");
    let candidates: Vec<String> =
        commands(span).iter().flat_map(|words| command_candidates(words)).collect();
    candidates.iter().any(|text| {
        text.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

/// The characters that end a command, outside quotes.
const COMMAND_ENDS: [char; 5] = [';', '&', '|', '(', ')'];

/// The commands of a code span, each as its words. A command ends at `;`, `&`, `|`, `(` and `)`
/// and a word at whitespace, outside quotes, and the quotes around a word are dropped, so that
/// `"cargo" clippy` runs `cargo`. A quote that never closes is no shell: then words end at
/// whitespace and at those characters wherever they are, and the quotes around a word are still
/// dropped, so `'tidy` runs `tidy`.
fn commands(span: &str) -> Vec<Vec<&str>> {
    let quoted = split_commands(span, &QUOTES);
    let commands = quoted.unwrap_or_else(|| {
        split_commands(span, &[]).expect("without quotes, every quote is closed")
    });
    assert!(!commands.is_empty(), "every span has a command, if an empty one");
    commands
}

/// The characters that quote, in a shell.
const QUOTES: [char; 2] = ['"', '\''];

/// The commands of `span` as [`commands`] reads them, with `quotes` the characters that quote.
/// The quotes around each word are dropped either way. `None` if a quote never closes.
fn split_commands<'a>(span: &'a str, quotes: &[char]) -> Option<Vec<Vec<&'a str>>> {
    let mut commands = vec![Vec::new()];
    let mut start = None;
    let mut quote = None;
    for (index, character) in span.char_indices() {
        if let Some(open) = quote {
            if character == open {
                quote = None;
            }
            continue;
        }
        let ends_command = COMMAND_ENDS.contains(&character);
        if ends_command || character.is_whitespace() {
            let word = start.take().and_then(|from| span.get(from..index));
            commands.last_mut().expect("one command is open").extend(word.map(unquoted));
            if ends_command {
                commands.push(Vec::new());
            }
        } else {
            start = start.or(Some(index));
        }
        if quotes.contains(&character) {
            quote = Some(character);
        }
    }
    let word = start.and_then(|from| span.get(from..));
    commands.last_mut().expect("one command is open").extend(word.map(unquoted));
    let unbroken = |text: &&str| !quotes.is_empty() || !text.contains(char::is_whitespace);
    assert!(commands.iter().flatten().all(unbroken), "only a quote holds whitespace in a word");
    quote.is_none().then_some(commands)
}

/// `word` without the quotes around it.
fn unquoted(word: &str) -> &str {
    word.trim_matches(QUOTES)
}

/// Commands that run the command after them, each with the number of words it takes after its
/// options: `timeout <duration>` and `rustup run <toolchain>` take one. A second word is a
/// subcommand, read after the command's own options, as in `rustup -v run stable`.
const WRAPPERS: [(&str, usize); 8] = [
    ("command", 0),
    ("env", 0),
    ("exec", 0),
    ("nice", 0),
    ("rustup run", 1),
    ("sudo", 0),
    ("time", 0),
    ("timeout", 1),
];

/// The texts that the command `words` may run, each to be matched against a tool's name: every
/// reading of the command without its environment and wrappers and, after a runner, every
/// reading of the tool it runs. After `cargo`, each reading is also given with `cargo ` in
/// front, for `cargo deny`.
fn command_candidates(words: &[&str]) -> Vec<String> {
    let mut candidates = Vec::new();
    for command in unwrapped(words) {
        candidates.push(command.join(" "));
        let run = command.split_first().filter(|&(&word, _)| word == "just" || word == "cargo");
        let Some((runner, rest)) = run else {
            continue;
        };
        let is_cargo = *runner == "cargo";
        let mut tools = after_options(rest);
        let xtask_tails: Vec<&[&str]> = tools
            .iter()
            .filter_map(|tool| tool.split_first())
            .filter_map(|(word, tail)| (is_cargo && *word == "xtask").then_some(tail))
            .collect();
        tools.extend(xtask_tails.into_iter().flat_map(after_options));
        for tool in tools {
            candidates.push(tool.join(" "));
            if is_cargo {
                candidates.push(format!("cargo {}", tool.join(" ")));
            }
        }
    }
    let whole = words.join(" ");
    assert!(
        candidates.iter().all(|text| whole.ends_with(text.trim_start_matches("cargo "))),
        "each reading is a tail of the command"
    );
    candidates
}

/// Every reading of `words` without its leading `VAR=value` words and wrappers ([`WRAPPERS`]),
/// however they nest. A wrapper's options are read as [`after_options`] reads a runner's, so
/// `env -u NAME cargo clippy` runs `cargo clippy`. Where a wrapper's own words end the
/// command, that reading of it gives none: `timeout 5` and `rustup run nightly` give no
/// reading, though `timeout -s KILL 5` gives `5`, read as if `-s` took no value and `KILL`
/// were the duration. An empty command gives none either; a command of assignments alone, such
/// as `A=1` or `env A=1`, gives the empty one.
fn unwrapped<'w, 'a>(words: &'w [&'a str]) -> Vec<&'w [&'a str]> {
    let is_assignment = |word: &&str| word.contains('=') && !word.starts_with('-');
    // Every reading is a tail of `words`, so its length names it, and a wrapper's command is a
    // shorter tail than the wrapper's: one pass from the longest tail reads each non-empty tail
    // that `words` or a wrapper reaches, once. The pass never visits the empty tail.
    let mut reached = vec![words.len()];
    let mut readings = Vec::new();
    for (start, _) in words.iter().enumerate() {
        let tail = words.get(start..).unwrap_or_default();
        if !reached.contains(&tail.len()) {
            continue;
        }
        let assignments = tail.iter().take_while(|word| is_assignment(word)).count();
        let rest = tail.get(assignments..).unwrap_or_default();
        match wrapped(rest) {
            Some(inner_commands) => {
                let lengths = inner_commands.iter().map(|inner| inner.len());
                assert!(
                    lengths.clone().all(|length| length < tail.len()),
                    "a wrapper's command is shorter: the pass reaches it later, unless it is empty"
                );
                reached.extend(lengths);
            }
            None => readings.push(rest),
        }
    }
    let longest_first = readings.is_sorted_by(|longer, shorter| longer.len() >= shorter.len());
    assert!(longest_first, "the tails are read longest first");
    readings
}

/// Every reading of the command that the wrapper starting `words` runs ([`WRAPPERS`]): after the
/// wrapper's options, its subcommand and that subcommand's options, if it has one, and the words
/// it takes. `None` if no wrapper starts `words`.
fn wrapped<'w, 'a>(words: &'w [&'a str]) -> Option<Vec<&'w [&'a str]>> {
    let (first, after) = words.split_first()?;
    let starts = |name: &&(&str, usize)| name.0.split(' ').next() == Some(*first);
    let (name, positional) = WRAPPERS.iter().find(starts)?;
    let mut readings = after_options(after);
    if let Some((_, subcommand)) = name.split_once(' ') {
        let tails =
            readings.iter().filter_map(|reading| reading.strip_prefix([subcommand].as_slice()));
        readings = tails.flat_map(after_options).collect();
    }
    let inner: Vec<&[&str]> =
        readings.iter().map(|reading| reading.get(*positional..).unwrap_or_default()).collect();
    assert!(inner.iter().all(|tail| words.ends_with(tail)), "a wrapped command is a tail");
    assert!(inner.iter().all(|tail| tail.len() < words.len()), "the wrapper itself is dropped");
    Some(inner)
}

/// Every reading of the command after the leading options in `words`: from the first word that
/// is no option and, while a word may instead be the value of the option before it, as in
/// `--color always clippy`, from the next word too.
fn after_options<'w, 'a>(words: &'w [&'a str]) -> Vec<&'w [&'a str]> {
    let is_option = |word: &str| word.starts_with('-') || word.starts_with('+');
    let mut readings = Vec::new();
    for (index, word) in words.iter().enumerate() {
        if is_option(word) {
            continue;
        }
        readings.extend(words.get(index..));
        let before = index.checked_sub(1).and_then(|previous| words.get(previous));
        if !before.is_some_and(|previous| is_option(previous)) {
            break;
        }
    }
    let starts_with_a_command =
        |reading: &&[&str]| reading.first().is_some_and(|first| !is_option(first));
    assert!(readings.iter().all(starts_with_a_command), "a reading starts after the options");
    readings
}

/// True if `phrase` occurs in `text` as whole words: not inside a longer identifier or word. A
/// dash ends a word, so `clippy-clean` names `clippy`, and `cargo-deny` is one name.
fn contains_word(text: &str, phrase: &str) -> bool {
    assert!(!phrase.is_empty(), "an empty phrase is in every text");
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    text.match_indices(phrase).any(|(start, _)| {
        let before = text.get(..start).and_then(|head| head.chars().next_back());
        let after = text.get(start + phrase.len()..).and_then(|tail| tail.chars().next());
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// True if a backticked `[content]` is meant as a tag, not as code such as `[f64; NVAR]`: a
/// lowercase word, alone or followed by a colon, or anything that starts with a mechanism's
/// name. A misspelt tag such as `[tydy:usize]` or `[review needed]` is then reported, not
/// skipped.
fn is_tag(content: &str) -> bool {
    let head_length = content.chars().take_while(char::is_ascii_lowercase).count();
    let (head, rest) = content.split_at_checked(head_length).unwrap_or((content, ""));
    let is_mechanism = PLAIN_MECHANISMS.contains(&head)
        || NAMED_MECHANISMS.contains(&head)
        || RETIRED_MECHANISMS.iter().any(|(retired, _)| *retired == head);
    !head.is_empty() && (rest.is_empty() || rest.starts_with(':') || is_mechanism)
}

/// True if the tag `content` is `[tidy:<name>]` or `[planned:<name>]`, whose name only this
/// binary's registry can check. A bare `[tidy]` is malformed in any revision.
fn names_a_registry_entry(content: &str) -> bool {
    assert!(
        REGISTRY_MECHANISMS.iter().all(|mechanism| NAMED_MECHANISMS.contains(mechanism)),
        "a mechanism whose names the registry decides takes a name"
    );
    let named = content.split_once(':').map(|(mechanism, _)| mechanism);
    named.is_some_and(|mechanism| REGISTRY_MECHANISMS.contains(&mechanism))
}

/// What is wrong with a tag, and how to fix it. `None` if the tag is valid.
fn problem(content: &str, mechanisms: &Mechanisms) -> Option<String> {
    let (mechanism, name) = match content.split_once(':') {
        Some((mechanism, name)) => (mechanism, Some(name)),
        None => (content, None),
    };
    if let Some((_, advice)) = RETIRED_MECHANISMS.iter().find(|(retired, _)| *retired == mechanism)
    {
        return Some(format!("tag `[{content}]` is no longer a mechanism: {advice}"));
    }
    if PLAIN_MECHANISMS.contains(&mechanism) {
        let advice = format!("tag `[{content}]`: `[{mechanism}]` takes no name; write it alone");
        return name.map(|_| advice);
    }
    if !NAMED_MECHANISMS.contains(&mechanism) {
        return Some(format!(
            "unknown tag `[{content}]`; the tags are `[tidy:<rule-id>]`, `[clippy:<lint>]`, \
             `[rustc:<lint>]`, `[dylint:<lint>]`, `[planned:<id>]`, `[compiler]`, `[fmt]`, \
             `[deny]` and `[review]`. If this is code, write it so that it does not read as a tag"
        ));
    }
    let Some(named) = name else {
        return Some(format!(
            "tag `[{mechanism}]` does not say which one; write `[{mechanism}:<name>]`, so that \
             tidy can check that it exists"
        ));
    };
    named_problem(mechanism, named, mechanisms)
}

/// Checks a `[mechanism:name]` tag against what exists.
fn named_problem(mechanism: &str, name: &str, mechanisms: &Mechanisms) -> Option<String> {
    let lists = |lints: &[String]| lints.iter().any(|lint| lint == name);
    let (exists, missing) = match mechanism {
        "tidy" => {
            (registry::is_registered(name), "is not a tidy rule in `cargo xtask rules`".to_owned())
        }
        "planned" => (
            registry::is_planned(name),
            "is not in PLANNED in xtask/src/tidy/registry.rs; add it there with a task".to_owned(),
        ),
        "dylint" => (
            lists(&mechanisms.dylint),
            "is not declared at `Deny` in lints/src/, so `just dylint` does not enforce it"
                .to_owned(),
        ),
        "clippy" => (lists(&mechanisms.clippy), lint_table_advice("clippy")),
        "rustc" => (lists(&mechanisms.rustc), lint_table_advice("rust")),
        other => panic!("`{other}` is not a named mechanism"),
    };
    let advice = "A tag may claim only what the tooling does today: restore the mechanism, or \
                  retag the rule `[review]` or `[planned:<id>]`";
    (!exists).then(|| format!("tag `[{mechanism}:{name}]`: `{name}` {missing}. {advice}"))
}

/// What is missing when a tag names a lint that `[workspace.lints.<table>]` does not enforce.
fn lint_table_advice(table: &str) -> String {
    format!("is not set to `warn` or `deny` under `[workspace.lints.{table}]` in Cargo.toml")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        Mechanisms, Tag, TagScope, check, check_tool_names, contains_word, is_command_of, is_tag,
        review_count, split_code_spans, tags,
    };
    use crate::tidy::registry;

    /// A planned mechanism to name in tags. The tests do not depend on which one it is, so
    /// they survive the day it is built and leaves the table.
    fn planned_id() -> &'static str {
        registry::PLANNED.first().expect("something is planned").identifier
    }

    fn mechanisms() -> Mechanisms {
        Mechanisms {
            clippy: vec!["pedantic".to_owned(), "unwrap_used".to_owned()],
            rustc: vec!["missing_docs".to_owned()],
            dylint: vec!["nami_recursion".to_owned()],
        }
    }

    /// The messages that `doc-tag` reports for a rule line that carries `tags`. Tags are code
    /// spans, never prose, so no other rule may fire on that line.
    fn problems(tags: &str) -> Vec<String> {
        let text = format!("## Rules\n\n- A rule. {tags}\n");
        let violations =
            check(Path::new("docs/TIGER_STYLE.md"), &text, &mechanisms(), TagScope::All);
        assert!(violations.iter().all(|violation| violation.line == 3), "the tag's line");
        let rules: Vec<&str> = violations.iter().map(|violation| violation.rule).collect();
        assert!(!rules.contains(&"doc-tool-name"), "a tag is not tool prose: {rules:?}");
        assert!(rules.iter().all(|rule| *rule == "doc-tag"), "only doc-tag: {rules:?}");
        violations.into_iter().map(|violation| violation.message).collect()
    }

    // Goal: every valid form passes: plain tags, and named tags whose target exists.
    #[test]
    fn valid_tags_pass() {
        let valid = "`[compiler]` `[fmt]` `[deny]` `[review]` `[tidy:usize]` `[tidy:direct-libm]` \
                     `[clippy:unwrap_used]` `[clippy:pedantic]` `[rustc:missing_docs]` \
                     `[dylint:nami_recursion]`";
        assert_eq!(problems(valid), Vec::<String>::new());
        assert_eq!(problems(&format!("`[planned:{}]`", planned_id())), Vec::<String>::new());
    }

    // Goal: a named tag whose target does not exist is reported, with the place to look.
    #[test]
    fn tags_that_name_nothing_are_reported() {
        let missing = [
            ("`[tidy:no-such-rule]`", "is not a tidy rule"),
            ("`[planned:no-such-plan]`", "is not in PLANNED"),
            ("`[planned:usize]`", "is not in PLANNED"),
            ("`[dylint:nami_float_reduction]`", "is not declared at `Deny` in lints/src/"),
            ("`[clippy:float_cmp]`", "under `[workspace.lints.clippy]`"),
            ("`[clippy:missing_docs]`", "under `[workspace.lints.clippy]`"),
            ("`[rustc:unwrap_used]`", "under `[workspace.lints.rust]`"),
            ("`[tidy:]`", "is not a tidy rule"),
        ];
        for (tag, expected) in missing {
            let found = problems(tag);
            assert_eq!(found.len(), 1, "{tag}");
            assert!(found[0].contains(expected), "{tag}: {}", found[0]);
            assert!(found[0].ends_with("(TIGER_STYLE.md, How rules are enforced)"), "{tag}");
        }
        let planned_as_built = problems(&format!("`[tidy:{}]`", planned_id()));
        assert_eq!(planned_as_built.len(), 1, "a planned mechanism is not a tidy rule yet");
    }

    // Goal: tags of an unknown, bare, retired or misspelt form are reported, each with the fix.
    #[test]
    fn malformed_tags_are_reported() {
        let malformed = [
            ("`[tidy]`", "does not say which one; write `[tidy:<name>]`"),
            ("`[clippy]`", "does not say which one"),
            ("`[dylint]`", "does not say which one"),
            ("`[planned]`", "does not say which one"),
            ("`[hook]`", "no longer a mechanism: hooks only give feedback"),
            ("`[reference]`", "write the `[planned:<id>]` that covers it"),
            ("`[reference:euler]`", "no longer a mechanism"),
            ("`[review:later]`", "takes no name"),
            ("`[tydy:usize]`", "unknown tag `[tydy:usize]`"),
            ("`[reveiw]`", "unknown tag `[reveiw]`"),
            ("`[review needed]`", "unknown tag `[review needed]`"),
            ("`[tidy usize]`", "unknown tag `[tidy usize]`"),
            ("`[Tidy:usize]`", ""),
        ];
        for (tag, expected) in malformed {
            let found = problems(tag);
            let count = usize::from(!expected.is_empty());
            assert_eq!(found.len(), count, "{tag}: {found:?}");
            assert!(found.iter().all(|problem| problem.contains(expected)), "{tag}: {found:?}");
        }
        assert_eq!(problems("`[tidy]` `[hook]` `[review]`").len(), 2, "each tag is checked");
    }

    // Goal: code in backticks is not a tag; a lowercase word in brackets is.
    #[test]
    fn code_is_not_a_tag() {
        for code in ["f64; NVAR", "u8", "T", "0.0; N", "a, b", "workspace.lints.clippy", ""] {
            assert!(!is_tag(code), "`[{code}]` is code");
        }
        for tag in ["review", "tidy:usize", "tidy:", "bool", "hook", "review needed", "tidy usize"]
        {
            assert!(is_tag(tag), "`[{tag}]` reads as a tag");
        }
    }

    // Goal: tags are read from the first `## ` heading on, with their line numbers, and not
    // from the legend above it, from code blocks, or from brackets without backticks.
    #[test]
    fn tags_are_read_from_the_rules_only() {
        let text = "# Title\n\nLegend: `[tidy:<rule-id>]` and `[review]`.\n\n## Rules\n\n\
                    - One. `[review]` `[tidy:usize]`\n- Two, with `[f64; NVAR]` states.\n  \
                    `[review]`\n\n```rust\n// `[review]` in a code block\n```\n\n\
                    - Three [review] and `field[CellIndex]`. `[fmt]`\n";
        let expected = [
            Tag { line: 7, content: "review" },
            Tag { line: 7, content: "tidy:usize" },
            Tag { line: 9, content: "review" },
            Tag { line: 15, content: "fmt" },
        ];
        assert_eq!(tags(text), expected);
        assert_eq!(review_count(text), 2);
        assert_eq!(tags("`[review]` before any heading\n"), []);
        assert_eq!(review_count(""), 0);
    }

    /// The lines on which `doc-tool-name` reports a tool name in `text`, one per name.
    fn tool_names(text: &str) -> Vec<u32> {
        let violations = check_tool_names(Path::new("docs/TIGER_STYLE.md"), text);
        assert!(violations.iter().all(|violation| violation.rule == "doc-tool-name"));
        violations.into_iter().map(|violation| violation.line).collect()
    }

    // Goal: rule prose that names a checking tool is reported once per name and line, in any
    // case, and the message says where the text goes instead.
    #[test]
    fn tool_names_in_rule_prose_are_reported() {
        let both = check(
            Path::new("x.md"),
            "## R\n\n- Tidy sees it. `[tidy]`\n",
            &mechanisms(),
            TagScope::All,
        );
        let fired: Vec<&str> = both.iter().map(|violation| violation.rule).collect();
        assert_eq!(fired, ["doc-tool-name", "doc-tag"], "the style guide runs both rules");
        let text = "## Rules\n\n- A rule. The lint sees `sum`. `[review]`\n- Tidy checks it.\n\
                    - Clippy's `float_cmp` and rustfmt.\n- `cargo deny` and cargo-deny.\n\
                    - The workspace lints, and dylint.\n\
                    - `cargo xtask tidy --policy`, rustc, nextest, Miri, `cargo mutants`.\n\
                    - `cargo clippy`, `cargo-mutants`, a clippy-clean and tidy-checked build.\n\
                    - `just dylint` and the rustfmt-default width.\n";
        assert_eq!(tool_names(text), [3, 4, 5, 5, 6, 6, 7, 7, 8, 8, 8, 8, 8, 9, 9, 9, 10, 10]);
        let violations = check_tool_names(Path::new("docs/TIGER_STYLE.md"), text);
        assert!(violations[0].message.contains("`the lint`"), "{}", violations[0].message);
        assert!(violations[0].message.contains("registry.rs"), "names where the text goes");
        assert!(violations[0].message.ends_with("(TIGER_STYLE.md, How rules are enforced)"));
    }

    // Goal: the nightly's mutation tool is a tool name in rule prose, under both its names.
    #[test]
    fn the_mutation_tool_is_a_tool_name() {
        let text =
            "## Rules\n\n- Run `cargo gamma run`. `[review]`\n- And cargo-gamma. `[review]`\n";
        assert_eq!(tool_names(text), [3, 4], "`cargo gamma` and `cargo-gamma` are reported");
        let violations = check_tool_names(Path::new("docs/TIGER_STYLE.md"), text);
        assert!(violations[0].message.contains("`cargo gamma`"), "{}", violations[0].message);
    }

    // Goal: a rule line whose backticks do not pair up is reported once, whatever it names, so
    // that a code span across lines cannot swap code and prose on the next line.
    #[test]
    fn unpaired_backticks_are_reported() {
        let text = "## Rules\n\n- A span that opens `here and\n  closes` here; tidy.\n- `ok`.\n";
        assert_eq!(tool_names(text), [3, 4]);
        let violations = check_tool_names(Path::new("docs/TIGER_STYLE.md"), text);
        assert!(violations[1].message.contains("odd number of backticks"), "says what is wrong");
        assert!(violations[1].message.contains("on one line"), "says how to fix it");
    }

    // Goal: tags, the legend, code blocks, and words that merely contain a tool name are not
    // rule prose that names a tool.
    #[test]
    fn tags_code_and_longer_words_are_not_tool_names() {
        let fence = "```";
        let text = format!(
            "# Title\n\nTidy checks the tags.\n\n## Rules\n\n\
             - Never silence a lint. `[tidy:expect-budget]` `[clippy:pedantic]`\n\
             - Untidy code, `tidying`, `my_clippy` and `lints_x`. `[dylint:nami_recursion]`\n\
             - `clippy.toml`, `clippy::float_cmp`, `[Tidy:usize]` and `cargo fmt`.\n\
             {fence}rust\n// tidy and clippy in a code block\n{fence}\n"
        );
        assert_eq!(tool_names(&text), Vec::<u32>::new());
        assert_eq!(tool_names("- tidy before any heading\n"), Vec::<u32>::new());
    }

    // Goal: a line splits into prose, with a space for each code span, and the spans.
    #[test]
    fn code_spans_are_split_from_prose() {
        let tagged = ("A rule.    ".to_owned(), vec!["[tidy:usize]", "[review]"]);
        assert_eq!(split_code_spans("A rule. `[tidy:usize]` `[review]`"), tagged);
        let ends = ("  and  ".to_owned(), vec!["a", ""]);
        assert_eq!(split_code_spans("`a` and ``"), ends, "spans at either end, and empty");
        assert_eq!(split_code_spans(""), (String::new(), Vec::new()));
    }

    // Goal: a code span is a tool's command only when it runs the tool: directly, or after
    // environment assignments, a runner (`just`, `cargo`, `cargo xtask`) and cargo's options.
    #[test]
    fn commands_are_told_from_paths() {
        assert!(is_command_of("tidy", "tidy"), "the name alone");
        assert!(is_command_of(" cargo deny check ", "cargo deny"), "with arguments, trimmed");
        assert!(is_command_of("cargo xtask tidy", "tidy"), "through cargo xtask");
        assert!(!is_command_of("just xtask tidy", "tidy"), "xtask is a runner after cargo only");
        assert!(!is_command_of("cargo run tidy", "tidy"), "no tool after cargo but xtask is one");
        assert!(is_command_of("cargo clippy --workspace", "clippy"), "through cargo");
        assert!(is_command_of("just dylint", "dylint"), "through just");
        assert!(is_command_of("just clippy", "clippy"), "another just recipe");
        assert!(is_command_of("cargo +nightly clippy", "clippy"), "after a toolchain");
        assert!(is_command_of("cargo --locked clippy", "clippy"), "after a flag");
        assert!(is_command_of("cargo -q xtask --locked tidy", "tidy"), "flags around xtask");
        assert!(is_command_of("cargo --locked deny check", "cargo deny"), "the cargo phrase");
        assert!(is_command_of("RUSTC_WRAPPER= cargo clippy", "clippy"), "after an empty variable");
        assert!(is_command_of("A=1 B=2 just dylint", "dylint"), "after two variables");
        assert!(is_command_of("cargo mutants --in-diff", "cargo mutants"), "a two-word name");
        assert!(!is_command_of("clippy.toml", "clippy"), "a file");
        assert!(!is_command_of("clippy::float_cmp", "clippy"), "a path");
        assert!(!is_command_of("tidying", "tidy"), "a longer word");
        assert!(!is_command_of("cargo fmt", "tidy"), "another tool");
        assert!(!is_command_of("just check", "tidy"), "another recipe");
        assert!(!is_command_of("deny check", "cargo deny"), "no runner, no cargo phrase");
        assert!(!is_command_of("just deny", "cargo deny"), "just is not cargo");
        assert!(!is_command_of("cargo xtask", "tidy"), "a runner without a tool");
        assert!(!is_command_of("x=tidy", "tidy"), "an assignment only");
        assert!(!is_command_of("--flag=x tidy", "tidy"), "an option is no assignment");
        assert!(!is_command_of("make tidy", "tidy"), "another runner");
    }

    // Goal: more command forms are read: an option with a value, a quoted assignment, the
    // wrappers `env` and `rustup run`, and each command of a compound span.
    #[test]
    fn compound_and_wrapped_commands_are_read() {
        assert!(is_command_of("cargo --color always clippy", "clippy"), "an option's value");
        assert!(is_command_of("cargo --color always xtask tidy", "tidy"), "then xtask");
        assert!(is_command_of("cargo -c x deny check", "cargo deny"), "the cargo phrase");
        assert!(is_command_of("rustflags=\"-d warnings\" cargo clippy", "clippy"), "quoted");
        assert!(is_command_of("a='x y' b=\"z\" just dylint", "dylint"), "two quoted");
        assert!(is_command_of("rustup run nightly cargo clippy", "clippy"), "rustup run");
        assert!(is_command_of("env tidy", "tidy"), "env");
        assert!(is_command_of("env -i a=1 cargo xtask tidy", "tidy"), "env with an option");
        assert!(is_command_of("env -u NAME cargo clippy", "clippy"), "env with an option's value");
        assert!(is_command_of("env rustup run x env cargo clippy", "clippy"), "nested wrappers");
        assert!(is_command_of("cargo clippy; cargo xtask tidy", "tidy"), "after `;`");
        assert!(is_command_of("cd x && cargo xtask tidy", "tidy"), "after `&&`");
        assert!(is_command_of("cargo check || cargo clippy", "clippy"), "after `||`");
        assert!(is_command_of("echo x | tidy", "tidy"), "after `|`");
        assert!(!is_command_of("cargo --locked build", "tidy"), "another tool after a flag");
        assert!(!is_command_of("env x=tidy", "tidy"), "an assignment under env");
        assert!(!is_command_of("rustup run tidy", "tidy"), "a toolchain named like the tool");
        assert!(!is_command_of("cd tidy && make", "tidy"), "an argument of another command");
        assert!(is_command_of("cargo build & cargo clippy", "clippy"), "after `&`");
        assert!(is_command_of("a='b cargo clippy", "clippy"), "a quote that never closes");
        assert!(is_command_of("x=it's tidy", "tidy"), "an apostrophe");
        assert!(!is_command_of("cargo", "clippy"), "a runner alone");
        assert!(!is_command_of("cargo --locked", "tidy"), "a runner with an option alone");
        assert!(!is_command_of("just", "dylint"), "just alone");
        assert!(!is_command_of("env", "tidy"), "a wrapper alone");
    }

    // Goal: a wrapper's option values, other wrappers, subshells, quoted command words and
    // quoted separators are read as a shell reads them.
    #[test]
    fn wrappers_and_quotes_are_read_as_a_shell_reads_them() {
        assert!(is_command_of("env -u rustc_wrapper cargo clippy", "clippy"), "env -u name");
        assert!(is_command_of("env -c dir tidy", "tidy"), "env -c dir");
        assert!(is_command_of("timeout 10 cargo clippy", "clippy"), "timeout's duration");
        assert!(is_command_of("timeout -s kill 10 cargo clippy", "clippy"), "and its options");
        assert!(is_command_of("time nice -n 5 sudo cargo clippy", "clippy"), "nested");
        assert!(is_command_of("exec command tidy", "tidy"), "exec and command");
        assert!(is_command_of("(cargo clippy)", "clippy"), "a subshell");
        assert!(is_command_of("x=$(cargo clippy)", "clippy"), "a command substitution");
        assert!(is_command_of("\"cargo\" xtask tidy", "tidy"), "a quoted runner");
        assert!(is_command_of("'just' dylint", "dylint"), "a quoted runner in single quotes");
        assert!(is_command_of("x='a;b' cargo xtask tidy", "tidy"), "a quoted separator");
        assert!(!is_command_of("echo 'a; tidy'", "tidy"), "a separator inside quotes");
        assert!(!is_command_of("timeout tidy", "tidy"), "a duration named like the tool");
        assert!(!is_command_of("rustup component add clippy", "clippy"), "rustup without run");
        assert!(is_command_of("'tidy", "tidy"), "an unclosed quote is still dropped");
        assert!(is_command_of("\"cargo clippy", "clippy"), "an unclosed quote before a runner");
        assert!(is_command_of("rustup -v run stable cargo clippy", "clippy"), "rustup's options");
        assert!(is_command_of("rustup run --install x cargo clippy", "clippy"), "run's options");
        assert!(!is_command_of("rustup -v component add clippy", "clippy"), "no run after options");
    }

    // Goal: code blocks end as in CommonMark, so a longer or tilde fence that holds a shorter
    // fence line does not swap code and prose for the rest of the guide; and every fence line
    // that readers may take differently is reported, so no rule line is read as code silently.
    #[test]
    fn fences_close_as_in_commonmark_and_odd_fences_are_reported() {
        let guide = |fence: &str, inner: &str| {
            format!(
                "## Rules\n\n{fence}md\n{inner}\ntidy\n{fence}\n- tidy. `[tidy:no-such-rule]`\n"
            )
        };
        let cases = [
            ("````", "```", vec![3, 4, 6, 7]),
            ("~~~", "```", vec![3, 4, 6, 7]),
            ("```", "~~~", vec![4, 7]),
            ("```", "```rust", vec![4, 7]),
        ];
        for (fence, inner, expected) in cases {
            let text = guide(fence, inner);
            assert_eq!(tool_names(&text), expected, "{fence} around {inner}");
            assert_eq!(tags(&text), [Tag { line: 7, content: "tidy:no-such-rule" }], "{fence}");
        }
        let plain = "## R\n\n  ```rust excerpt=x\n  tidy `[tidy]`\n  ```\n- clippy.\n";
        assert_eq!(tool_names(plain), [6], "plain fences, indented, are not reported");
        assert_eq!(tags(plain), [], "a tag in a code block is no tag");
        let longer_close = "## R\n\n```\ntidy\n`````\n- tidy.\n";
        assert_eq!(tool_names(longer_close), [5, 6], "a longer fence closes, and is reported");
        let inline = "## R\n\n```tidy``` here\n- clippy.\n```\ncode\n```\n";
        assert_eq!(tool_names(inline), [3, 3, 4], "inline code that starts like a fence");
        let unclosed = "## R\n\n- tidy.\n```\ntidy\n";
        assert_eq!(tool_names(unclosed), [3, 4], "an unclosed block is reported where it opens");
        let indented = "## R\n\n    ~~~\n- clippy. `[tidy:no-such-rule]`\n    ~~~\n";
        let tilde_lines = [3, 3, 4, 5, 5];
        assert_eq!(tool_names(indented), tilde_lines, "both reasons, and the line between");
        let backticks = "## R\n\n    ```\n- clippy. `[tidy:no-such-rule]`\n    ```\n";
        assert_eq!(tool_names(backticks), [3, 4, 5], "and so is an indented backtick pair");
        assert_eq!(
            tool_names("\t```\n## R\n- tidy.\n\t```\n"),
            [1, 2, 3, 4],
            "a tab is four columns"
        );
        let legend = "# Guide\n\n~~~\nlegend\n~~~\n\n## R\n";
        assert_eq!(tool_names(legend), [3, 5], "fences in the legend are checked too");
        let violations = check_tool_names(Path::new("x.md"), indented);
        let message = &violations[0].message;
        assert!(message.contains("indented four or more"), "says what is wrong: {message}");
        assert!(message.contains("bare lines of three backticks"), "says the fix: {message}");
        let second = &violations[1].message;
        assert!(second.contains("not three backticks"), "and the other reason: {second}");
        let other = &check_tool_names(Path::new("x.md"), &guide("~~~", "x"))[0].message;
        assert!(other.contains("not three backticks"), "says what is wrong: {other}");
    }

    // Goal: a fence that a container opens, a fence after an odd space, a line that leaves its
    // block's indentation and a fence indented into a list item are reported, each with the
    // reason, so that no reader's code block can hide a rule line silently.
    #[test]
    fn fences_in_containers_are_reported() {
        let messages = |text: &str| -> Vec<(u32, String)> {
            let found = check_tool_names(Path::new("x.md"), text);
            found.into_iter().map(|violation| (violation.line, violation.message)).collect()
        };
        let says = |text: &str, line: u32, reason: &str| {
            let found = messages(text);
            let hit = found
                .iter()
                .any(|(found_line, message)| *found_line == line && message.contains(reason));
            assert!(hit, "line {line} should say `{reason}`: {found:?}");
        };
        let marker = "## R\n\n- ```rust\n  let x = 1;\n  ```\n\n- A. `[tidy:no-such]`\n\n  ```\n";
        says(marker, 3, "list or block-quote marker");
        says(marker, 7, "indented less than the fence");
        assert_eq!(tool_names(marker), [3, 3, 7], "the rule line the closer would hide");
        for opener in ["* ```", "1. ```", "2) ~~~", "> ```", "> - ```", "  -\t```"] {
            says(&format!("## R\n\n{opener}\ncode\n"), 3, "list or block-quote marker");
        }
        assert_eq!(tool_names("## R\n\n- ``tidy`` and ```x```.\n"), [3], "inline code only");
        let odd_space = "## R\n\n\u{a0}```\n- tidy.\n\u{a0}```\n";
        says(odd_space, 3, "other than a space or a tab");
        says(odd_space, 5, "other than a space or a tab");
        let odd_closer = "## R\n\n```\ncode\n```\u{a0}\n- tidy.\n```\n";
        says(odd_closer, 5, "inside a code block");
        let closer = "## R\n\n```\nx\n``` \t\n- tidy.\n";
        assert_eq!(tool_names(closer), [6], "spaces and tabs after a closer still close");
        let outdented = "## R\n\n- A.\n\n  ```rust\n  let x = 1;\nfn f() {}\n  ```\n";
        says(outdented, 7, "indented less than the fence");
        assert_eq!(tool_names(outdented), [7], "only the outdented line");
        let nbsp_line = "## R\n\n- A.\n\n  ```rust\n  x\n\u{a0}\n  - C. `[tidy:x]`\n  ```\n";
        says(nbsp_line, 7, "indented less than the fence");
        let html = "## R\n\n<details>\n```rust\nx\n</details>\n\n- A. `[tidy:x]`\n\n```\n";
        says(html, 3, "HTML block");
        assert_eq!(tool_names(html), [3], "only the line that starts the HTML block");
        for start in ["<div>", "<div> -->", "- <pre>", "> <!-- a", "</p>", "<?x", "<!x"] {
            says(&format!("## R\n\n{start}\n"), 3, "HTML block");
        }
        let not_html = "<!-- a -->\n## R\n\n- A < B, <1 and <\n<!-- b -->\n<!-->\n";
        assert_eq!(tool_names(not_html), Vec::<u32>::new(), "closed comments and no tags");
        let in_item = "## R\n\n- A.\n\n    ```\n    code\n    ```\n";
        says(in_item, 5, "as a fence in a list item");
        let real_form = "## R\n\n- A.\n\n  ```rust excerpt=x\n  let x = 1;\n\n  ```\n- B.\n";
        assert_eq!(tool_names(real_form), Vec::<u32>::new(), "the guide's own form passes");
    }

    // Goal: `doc-tag` reports every odd fence line too, in either scope, so that it fails every
    // guide in which a fence could hide a tag from it.
    #[test]
    fn doc_tag_reports_odd_fences() {
        let text = "## Rules\n\n~~~\n- A. `[tidy:no-such]`\n~~~\n";
        for scope in [TagScope::All, TagScope::WithoutRegistry] {
            let found = check(Path::new("docs/TIGER_STYLE.md"), text, &mechanisms(), scope);
            let tag_lines: Vec<u32> = found
                .iter()
                .filter(|violation| violation.rule == "doc-tag")
                .map(|violation| violation.line)
                .collect();
            assert_eq!(tag_lines, [3, 5], "{scope:?}");
        }
    }

    // Goal: a foreign gate checks every tag but those that name an entry of this binary's
    // registry, `[tidy:<name>]` and `[planned:<name>]`, whose names another revision decides.
    #[test]
    fn a_foreign_gate_checks_the_lint_tags() {
        let text = "## Rules\n\n- A. `[tidy:no-such]` `[planned:no-such]`\n\
                    - B. `[clippy:no_such]` `[rustc:no_such]` `[dylint:no_such]` `[tidy]`\n";
        let lines = |scope| {
            let found = check(Path::new("docs/TIGER_STYLE.md"), text, &mechanisms(), scope);
            assert!(found.iter().all(|violation| violation.rule == "doc-tag"), "{found:?}");
            found.iter().map(|violation| violation.line).collect::<Vec<u32>>()
        };
        assert_eq!(lines(TagScope::All), [3, 3, 4, 4, 4, 4]);
        assert_eq!(lines(TagScope::WithoutRegistry), [4, 4, 4, 4], "the lint tags still count");
    }

    // Goal: a phrase matches only as whole words, at either end of the text too.
    #[test]
    fn phrases_match_whole_words() {
        assert!(contains_word("tidy", "tidy"), "the whole text");
        assert!(contains_word("so tidy checks", "tidy"), "between spaces");
        assert!(contains_word("clippy's lint", "clippy"), "before an apostrophe");
        assert!(contains_word("(tidy)", "tidy"), "between brackets");
        assert!(!contains_word("untidy", "tidy"), "the end of a word");
        assert!(!contains_word("tidying", "tidy"), "the start of a word");
        assert!(contains_word("a clippy-clean build", "clippy"), "a dash ends a word");
        assert!(contains_word("tidy-checked", "tidy"), "a compound names the tool");
        assert!(contains_word("run cargo-deny.", "cargo-deny"), "a dashed name is one name");
        assert!(contains_word("cargo-mutants", "cargo-mutants"), "the whole dashed name");
        assert!(!contains_word("cargo-mutantsx", "cargo-mutants"), "a letter continues it");
        assert!(!contains_word("my_tidy", "tidy"), "an underscore continues a word");
        assert!(contains_word("untidy and tidy", "tidy"), "a later match counts");
    }
}

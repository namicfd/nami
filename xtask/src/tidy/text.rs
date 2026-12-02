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
    violations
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
/// it (#140). Tidy has no YAML parser (ADR-0001), so this reads the shapes of `on:` that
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
        if depth == 0 && !(level == 0 && items && is_item) {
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
    assert!(pairs.all(|[(a, _), (b, _)]| a < b), "at most one trigger per line, in line order");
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
            for (at, message) in unlocked_commands(&words) {
                violations.push(Violation::new(path, to_line_number(at), CARGO_LOCKED, message));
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
        unlocked.iter().all(|&(at, _)| words.iter().any(|&(index, _)| index == at)),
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

    // Goal: issue #140: an unsupported event in a block of keys is reported on its own line,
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
    // step below `runs:` is code, and its other keys, such as `shell` and `using`, are not. That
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

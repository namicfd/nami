//! `cargo xtask protected` and `cargo xtask pr-body`: what a pull request must say about itself.
//!
//! `AGENTS.md` requires a PR description to list every protected file that the PR changes, and
//! the issues that the work filed for what it found outside its task (ADR-0020, ADR-0021).
//! These commands check both, so that the rule does not depend on anyone remembering it.
//!
//! - `protected` prints the changed paths that `.github/CODEOWNERS` protects, one per line.
//! - `pr-body` checks the description in the environment variable `PR_BODY`. On the branch of a
//!   claimed issue, `task/issue-<number>` (from `PR_BRANCH`, or git), the description must close
//!   that issue. Every problem reads `error[pr-body]: what; fix`, like a tidy violation.

use std::cell::OnceCell;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs};

use crate::issue;
use crate::issue::github::{GitHub, GitHubCli};
use crate::issue::trust::Trust;
use crate::ratchet::scope;
use crate::task::claims;

/// The file that lists the protected paths, relative to the workspace root.
const CODEOWNERS_FILE: &str = ".github/CODEOWNERS";

/// The ref that a PR is compared with unless `--base` names another.
pub(crate) const BASE_DEFAULT: &str = "origin/main";

/// The section of a PR description that lists the protected files the PR changes.
const HEADING_PROTECTED: &str = "## Protected files";

/// The section of a PR description that lists the issues the work filed (ADR-0021).
const HEADING_FOLLOW_UPS: &str = "## Follow-up issues";

/// How the attribution line starts that Claude Code appends to every PR description it writes.
/// The line is not part of the section it lands in, which is the template's last.
const ATTRIBUTION_PREFIX: &str = "🤖 Generated with";

/// The prefix of a branch that works on a task or a claimed issue (ADR-0011).
const TASK_BRANCH_PREFIX: &str = "task/";

/// Words that close an issue when `#<number>` follows them in a merged PR's description.
const CLOSING_WORDS: [&str; 9] =
    ["close", "closed", "closes", "fix", "fixed", "fixes", "resolve", "resolved", "resolves"];

/// Characters that make a CODEOWNERS pattern a glob, a negation or an escape. Outside the
/// leading `**/`, none of them is supported.
const GLOB_CHARACTERS: [char; 6] = ['*', '?', '[', ']', '!', '\\'];

/// Markdown punctuation that may surround a path in a PR description.
const MENTION_DELIMITERS: [char; 13] =
    ['`', '\'', '"', '(', ')', '[', ']', '<', '>', ',', ';', ':', '*'];

/// One CODEOWNERS pattern, in one of the three forms that nami's file uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// `/path/file`: that path from the root. Stored without the leading slash.
    File(String),
    /// `/dir/`: everything below that directory. Stored as `dir/`.
    Directory(String),
    /// `**/name`: that name at any depth.
    AnyDepth(String),
}

impl Pattern {
    /// True if the pattern covers `path`, which is relative to the repository root.
    ///
    /// As on GitHub, a pattern that names a directory covers everything below it, also when the
    /// pattern has no trailing slash.
    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Self::File(file) => path
                .strip_prefix(file.as_str())
                .is_some_and(|below| below.is_empty() || below.starts_with('/')),
            Self::Directory(directory) => path.starts_with(directory.as_str()),
            Self::AnyDepth(name) => path.split('/').any(|component| component == name),
        }
    }
}

/// One line of a CODEOWNERS file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The paths it covers; where several lines cover a path, the last of them decides.
    pub pattern: Pattern,
    /// False for a line without an owner, which takes the protection off what it covers.
    pub is_owned: bool,
}

/// Parses the lines of a CODEOWNERS file.
///
/// # Errors
///
/// Returns the line and the reason if a pattern is not in one of the three supported forms, or
/// has no owner although it is not one of the ratchet's rule paths. An unsupported form is an
/// error, not skipped, and only the rule paths may be unowned (ADR-0022), so that no path loses
/// its protection silently.
pub fn parse_codeowners(text: &str) -> Result<Vec<Line>, String> {
    let rule_paths = scope::rule_patterns();
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace().take_while(|word| !word.starts_with('#'));
        let Some(pattern) = words.next() else {
            continue;
        };
        let line_number = index + 1;
        let Some(parsed) = parse_pattern(pattern) else {
            return Err(format!(
                "{CODEOWNERS_FILE}:{line_number}: unsupported pattern `{pattern}`; use \
                 `/path/file`, `/dir/` or `**/name`, or teach xtask/src/pull_request.rs the \
                 new form"
            ));
        };
        let is_owned = words.next().is_some();
        if !is_owned && !rule_paths.contains(&parsed) {
            return Err(format!(
                "{CODEOWNERS_FILE}:{line_number}: pattern `{pattern}` has no owner, and only \
                 the ratchet's rule paths may be unowned (ADR-0022); name the owner, or remove \
                 the line"
            ));
        }
        lines.push(Line { pattern: parsed, is_owned });
    }
    Ok(lines)
}

/// Parses one CODEOWNERS pattern in a supported form: `/path/file`, `/dir/` or `**/name`.
#[must_use]
pub fn parse_pattern(pattern: &str) -> Option<Pattern> {
    if let Some(name) = pattern.strip_prefix("**/") {
        let is_name = is_plain_path(name) && !name.contains('/');
        return is_name.then(|| Pattern::AnyDepth(name.to_owned()));
    }
    let path = pattern.strip_prefix('/').filter(|path| is_plain_path(path))?;
    if path.ends_with('/') {
        Some(Pattern::Directory(path.to_owned()))
    } else {
        Some(Pattern::File(path.to_owned()))
    }
}

/// True for a relative path that is spelled out: not empty, no glob characters and no empty
/// components.
fn is_plain_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(GLOB_CHARACTERS)
        && !path.starts_with('/')
        && !path.contains("//")
}

/// The paths of `changed` that the CODEOWNERS `lines` protect, sorted and without duplicates.
///
/// As on GitHub, the last line that matches a path decides: a line without an owner after a
/// broader owned one takes the protection off.
#[must_use]
pub fn protected_paths(lines: &[Line], changed: &[String]) -> Vec<String> {
    let is_protected = |path: &&String| {
        let last = lines.iter().rev().find(|line| line.pattern.matches(path));
        last.is_some_and(|line| line.is_owned)
    };
    let mut protected: Vec<String> = changed.iter().filter(is_protected).cloned().collect();
    protected.sort();
    protected.dedup();
    assert!(protected.len() <= changed.len(), "protected paths are changed paths");
    protected
}

/// The lines of the section of `body` under `heading`, or `None` if there is no such heading.
///
/// HTML comments, blank lines and thematic breaks (`---`) are left out, so they neither count
/// as content nor end the section: what follows them is still checked. So are the attribution
/// lines at the end of the section, after its last other line; an attribution line in the
/// middle is content. The section ends at the next `#` or `##` heading.
#[must_use]
pub fn section(body: &str, heading: &str) -> Option<Vec<String>> {
    let visible = without_comments(body);
    let mut lines = visible.lines().map(str::trim).skip_while(|line| *line != heading);
    let _heading = lines.next()?;
    let is_next_section = |line: &&str| line.starts_with("# ") || line.starts_with("## ");
    let is_filler = |line: &&str| line.is_empty() || is_thematic_break(line);
    let mut content: Vec<String> = lines
        .take_while(|line| !is_next_section(line))
        .filter(|line| !is_filler(line))
        .map(str::to_owned)
        .collect();
    let footer_start = content
        .iter()
        .rposition(|line| !line.starts_with(ATTRIBUTION_PREFIX))
        .map_or(0, |last| last + 1);
    content.truncate(footer_start);
    assert!(
        content.last().is_none_or(|line| !line.starts_with(ATTRIBUTION_PREFIX)),
        "the trailing attribution lines are cut off"
    );
    Some(content)
}

/// True for a line of three or more `-` and nothing else.
fn is_thematic_break(line: &str) -> bool {
    line.len() >= 3 && line.chars().all(|character| character == '-')
}

/// Removes HTML comments. A comment that is never closed runs to the end of the text.
fn without_comments(text: &str) -> String {
    let mut pieces = text.split("<!--");
    let mut visible = String::from(pieces.next().unwrap_or(""));
    for piece in pieces {
        if let Some((_comment, after)) = piece.split_once("-->") {
            visible.push_str(after);
        }
    }
    visible
}

/// The branch a PR comes from, and the repository it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head<'a> {
    /// The PR's branch.
    pub branch: &'a str,
    /// This repository's `owner/name`, if known, for `Fixes <owner>/<name>#<n>`.
    pub repository: Option<&'a str>,
}

/// Checks a PR description. Returns one line per problem, and nothing if it is complete.
///
/// `protected` holds the protected paths that the PR changes, and `head` is where the PR comes
/// from. `issue_problem` says why an issue that the description lists is not a follow-up
/// issue, or `None` if it is one; it is asked about each number under `## Follow-up issues`.
#[must_use]
pub fn check_body<IssueProblem: Fn(u32) -> Option<String>>(
    body: &str,
    protected: &[String],
    head: Head<'_>,
    issue_problem: IssueProblem,
) -> Vec<String> {
    let follow_ups = section(body, HEADING_FOLLOW_UPS);
    let mut problems = follow_up_problems(follow_ups.as_deref(), issue_problem);
    problems.extend(closing_problem(body, head.branch, head.repository));
    let listed = section(body, HEADING_PROTECTED);
    problems.extend(protected_file_problems(listed.as_deref(), protected));
    problems.iter().map(|problem| format!("error[pr-body]: {problem}")).collect()
}

/// The problems with the follow-up issues section, whose lines are `section` if it is present.
///
/// It must say only `None`, or name issues for which `issue_problem` finds nothing wrong.
fn follow_up_problems(
    section: Option<&[String]>,
    issue_problem: impl Fn(u32) -> Option<String>,
) -> Vec<String> {
    let how = "write `None`, or list each issue that this work filed with `cargo xtask issue \
               file`, as `#<number>`";
    let Some(lines) = section else {
        return vec![format!("the section `{HEADING_FOLLOW_UPS}` is missing; add it and {how}")];
    };
    if let [line] = lines
        && is_none(line)
    {
        return Vec::new();
    }
    if let [first, second, ..] = lines
        && is_none(first)
    {
        return vec![format!(
            "the section `{HEADING_FOLLOW_UPS}` says `None` and then `{second}`; write only \
             `None` there and move the rest to another section, or list each issue that this \
             work filed with `cargo xtask issue file`, as `#<number>`, without `None`"
        )];
    }
    let numbers = issue_numbers(&lines.join("\n"));
    if numbers.is_empty() {
        return vec![format!("the section `{HEADING_FOLLOW_UPS}` names no issue; {how}")];
    }
    numbers
        .iter()
        .filter_map(|&number| {
            let problem = issue_problem(number)?;
            Some(format!(
                "#{number}, listed under `{HEADING_FOLLOW_UPS}`, is not a follow-up issue: \
                 {problem}; list only issues filed with `cargo xtask issue file`"
            ))
        })
        .collect()
}

/// True for `None` in any case, with or without a full stop.
fn is_none(line: &str) -> bool {
    let word = line.trim();
    word.strip_suffix('.').unwrap_or(word).eq_ignore_ascii_case("none")
}

/// The issue numbers that the description `body` lists under `## Follow-up issues`, sorted
/// and without duplicates: none when the section is missing or says `None`.
#[must_use]
pub fn follow_up_numbers(body: &str) -> Vec<u32> {
    let lines = section(body, HEADING_FOLLOW_UPS).unwrap_or_default();
    issue_numbers(&lines.join("\n"))
}

/// Every issue number that `text` mentions, sorted and without duplicates.
///
/// A mention is `#<number>`, which `<owner>/<name>#<number>` includes, or an issue URL's
/// `/issues/<number>`. It is any reference that a closing word could make close on merge, read
/// without the closing word, so that no form of closing is missed: the reader of the list
/// decides which mentions close.
#[must_use]
pub fn mentioned_numbers(text: &str) -> Vec<u32> {
    let numbers = issue_numbers(&text.replace("/issues/", "#"));
    assert!(numbers.is_sorted(), "sorted, so that the list is the same for the same text");
    numbers
}

/// Every issue number that `text` writes as `#<number>`, sorted and without duplicates.
fn issue_numbers(text: &str) -> Vec<u32> {
    let mut numbers: Vec<u32> = text
        .split('#')
        .skip(1)
        .filter_map(|after| {
            let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
            issue::canonical_number(&digits)
        })
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// On the branch of a claimed issue, `task/issue-<number>`, the description must close it, so
/// that the merge marks the issue as done (ADR-0021).
fn closing_problem(body: &str, branch: &str, repository: Option<&str>) -> Option<String> {
    let task_id = branch.strip_prefix(TASK_BRANCH_PREFIX)?;
    let number = issue::number_of_id(task_id).ok().flatten()?;
    (!closes(body, number, repository)).then(|| {
        format!(
            "the branch `{branch}` works on issue #{number}, but the description does not close \
             it; add the line `Fixes #{number}` (ADR-0021)"
        )
    })
}

/// Markdown emphasis that may wrap a closing word or the issue reference: `**Fixes #3**`.
const EMPHASIS: [char; 2] = ['*', '_'];

/// Punctuation that may follow the issue reference.
const TRAILING: [char; 4] = ['.', ',', ';', ')'];

/// True if the PR description `body` closes issue `number` on merge: a closing word such as
/// `Fixes`, then a reference to the issue, outside HTML comments and fenced code blocks.
///
/// The reference is `#<number>`, possibly in parentheses, or, when `repository` is this
/// repository's `owner/name`, `<owner>/<name>#<number>` or the issue's URL. A pair of emphasis
/// markers around a word or around both words counts, as on GitHub; an unpaired marker does
/// not. A reference to another repository's issue closes nothing here.
#[must_use]
pub fn closes(body: &str, number: u32, repository: Option<&str>) -> bool {
    let slug = repository.map(str::to_ascii_lowercase);
    let references: Vec<String> = [
        Some(format!("#{number}")),
        slug.as_ref().map(|name| format!("{name}#{number}")),
        slug.as_ref().map(|name| format!("https://github.com/{name}/issues/{number}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let visible = without_fences(&without_comments(body));
    let words: Vec<&str> = visible.split_whitespace().collect();
    words.array_windows().any(|&[word, next]| {
        let across = paired_across(word, next.trim_end_matches(TRAILING));
        [Some((word, next)), across].into_iter().flatten().any(|(first, second)| {
            let keyword = unwrapped(first.trim_end_matches(':')).trim_end_matches(':');
            let written = unwrapped(second.trim_end_matches(['.', ',', ';']));
            let parenthesised = written.strip_prefix('(').and_then(|inner| inner.strip_suffix(')'));
            let bare = parenthesised.unwrap_or(written);
            let reference = bare.trim_end_matches(TRAILING).to_ascii_lowercase();
            CLOSING_WORDS.contains(&keyword.to_ascii_lowercase().as_str())
                && references.contains(&reference)
        })
    })
}

/// The emphasis markers that `word` starts with, such as `**`; empty if none.
fn leading_marker(word: &str) -> &str {
    let rest = word.trim_start_matches(EMPHASIS);
    word.strip_suffix(rest).unwrap_or_default()
}

/// `word` without one pair of emphasis markers around it, such as `**Fixes**`, or `word` as it
/// is when its markers do not pair up.
fn unwrapped(word: &str) -> &str {
    let marker = leading_marker(word);
    if marker.is_empty() {
        return word;
    }
    let stripped = word.strip_prefix(marker).and_then(|rest| rest.strip_suffix(marker));
    let inner = stripped.filter(|text| !text.is_empty() && !text.ends_with(EMPHASIS));
    inner.unwrap_or(word)
}

/// The two words without the pair of emphasis markers that opens before `word` and closes
/// after `next`, such as `**Fixes #3**`, or `None` if there is no such pair.
fn paired_across<'text>(word: &'text str, next: &'text str) -> Option<(&'text str, &'text str)> {
    let marker = leading_marker(word);
    if marker.is_empty() {
        return None;
    }
    let inner_next = next.strip_suffix(marker).filter(|inner| !inner.ends_with(EMPHASIS))?;
    Some((word.strip_prefix(marker)?, inner_next))
}

/// Removes fenced code blocks, opened and closed by a line that starts with three backticks or
/// three tildes. A block that is never closed runs to the end of the text.
fn without_fences(text: &str) -> String {
    let mut open: Option<&str> = None;
    let mut kept = Vec::new();
    for line in text.lines() {
        let found = ["```", "~~~"].into_iter().find(|fence| line.trim_start().starts_with(fence));
        match (open, found) {
            (None, Some(fence)) => open = Some(fence),
            (Some(opened), Some(fence)) if opened == fence => open = None,
            (None, None) => kept.push(line),
            _ => {}
        }
    }
    kept.join("\n")
}

/// Why issue `number` is not a follow-up issue, or `None` if it is one: GitHub has it, it is
/// an issue and not a pull request, and the bot or a code owner opened it.
#[must_use]
pub fn listed_issue_problem(github: &dyn GitHub, trust: &Trust, number: u32) -> Option<String> {
    match github.issue(number) {
        Ok(found) => issue::trust::refused(&found, trust),
        Err(error) => Some(format!("cannot look it up: {error}")),
    }
}

/// One problem per path of `protected` that the protected-files section does not list.
///
/// `section` holds the section's lines, if it is present; a missing section is one problem. A
/// listed directory that ends in `/` lists every path below it.
fn protected_file_problems(section: Option<&[String]>, protected: &[String]) -> Vec<String> {
    if protected.is_empty() {
        return Vec::new();
    }
    let Some(lines) = section else {
        return vec![format!(
            "the section `{HEADING_PROTECTED}` is missing, and this PR changes protected paths; \
             add it and list every path that `cargo xtask protected` prints, with the reason"
        )];
    };
    let text = lines.join("\n");
    let mentions: Vec<&str> = text
        .split(|character: char| {
            character.is_whitespace() || MENTION_DELIMITERS.contains(&character)
        })
        .map(|word| word.strip_suffix('.').unwrap_or(word))
        .collect();
    let unlisted = protected.iter().filter(|path| !is_mentioned(path, &mentions));
    unlisted
        .map(|path| {
            format!(
                "the protected path `{path}` is not listed under `{HEADING_PROTECTED}`; list it \
                 there with the reason, or list a directory above it with a trailing `/`"
            )
        })
        .collect()
}

/// True if `mentions` holds `path` itself, or a directory above it that ends in `/`.
fn is_mentioned(path: &str, mentions: &[&str]) -> bool {
    mentions
        .iter()
        .any(|mention| *mention == path || (mention.ends_with('/') && path.starts_with(mention)))
}

/// Prints the protected paths that differ between the merge base with the base ref and `HEAD`.
// #[gamma::skip(reason = "process glue (stdin, env, exit codes); everything it calls is tested")]
pub fn run_protected(options: &[&str]) -> ExitCode {
    match changed_protected(&crate::workspace_root(), options) {
        Ok(paths) => {
            for path in &paths {
                println!("{path}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error[protected]: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Checks the PR description in the environment variable `PR_BODY` and prints its problems.
/// The branch is `PR_BRANCH`, or else git's current branch.
// #[gamma::skip(reason = "process glue (stdin, env, exit codes); everything it calls is tested")]
pub fn run_body(options: &[&str]) -> ExitCode {
    let root = crate::workspace_root();
    let body = env::var("PR_BODY").ok();
    let given_branch = env::var("PR_BRANCH").ok().filter(|branch| !branch.is_empty());
    let branch = given_branch.unwrap_or_else(|| {
        let current = claims::git(&root, &["branch", "--show-current"], &[], None);
        current.map_or_else(|_| String::new(), |name| name.trim().to_owned())
    });
    let description = Description { body: body.as_deref(), branch: &branch };
    let problems = body_problems(&root, options, &description, &GitHubCli::new(&root));
    for problem in &problems {
        eprintln!("{problem}");
    }
    if problems.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// A PR description, and the branch of its PR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Description<'a> {
    /// The description, or `None` if `PR_BODY` is not set.
    pub body: Option<&'a str>,
    /// The PR's branch.
    pub branch: &'a str,
}

/// The problems of `description`, for the checkout at `root`, one line each. The issues it
/// lists are looked up on `github`, and the code owners come from the base.
///
/// `options` are the options of `pr-body`. Whatever keeps the check from running is a problem
/// too, so that a check that cannot run never passes.
#[must_use]
pub fn body_problems(
    root: &Path,
    options: &[&str],
    description: &Description<'_>,
    github: &dyn GitHub,
) -> Vec<String> {
    let Some(text) = description.body else {
        return vec![
            "error[pr-body]: the environment variable PR_BODY is not set; set it to the PR \
             description, for example `PR_BODY=\"$(gh pr view --json body --jq .body)\" cargo \
             xtask pr-body`"
                .to_owned(),
        ];
    };
    let protected = match changed_protected(root, options) {
        Ok(protected) => protected,
        Err(error) => return vec![format!("error[pr-body]: {error}")],
    };
    let base = base_of(options).expect("changed_protected accepted the options");
    // Loaded only when the description lists an issue: `None` needs neither git nor GitHub.
    let cached = OnceCell::new();
    let repository = issue::github::repository_of(root, "origin");
    let head = Head { branch: description.branch, repository: repository.as_deref() };
    check_body(text, &protected, head, |number| {
        match cached.get_or_init(|| issue::trust::load(root, base)) {
            Ok(trust) => listed_issue_problem(github, trust, number),
            Err(error) => Some(error.clone()),
        }
    })
}

/// Reads the base ref from the options of `protected` and `pr-body`.
fn base_of<'a>(options: &[&'a str]) -> Result<&'a str, String> {
    match options {
        [] => Ok(BASE_DEFAULT),
        // A ref that starts with a dash would reach git as an option.
        ["--base", base] if !base.is_empty() && !base.starts_with('-') => Ok(base),
        _ => Err(format!(
            "cannot read the options `{}`; the only option is `--base <ref>`",
            options.join(" ")
        )),
    }
}

/// The paths that differ between the merge base with the base ref and `HEAD`, and that the
/// CODEOWNERS file of the checkout at `root` protects. Sorted, without duplicates.
///
/// `options` are the options of `protected`: nothing, or `--base <ref>`.
///
/// # Errors
///
/// Returns what failed and how to fix it if the options are not understood, if git cannot
/// compare the two commits, or if the CODEOWNERS file is unreadable or has an unsupported
/// pattern.
pub fn changed_protected(root: &Path, options: &[&str]) -> Result<Vec<String>, String> {
    let base = base_of(options)?;
    let codeowners = fs::read_to_string(root.join(CODEOWNERS_FILE))
        .map_err(|error| format!("cannot read {CODEOWNERS_FILE}: {error}; restore the file"))?;
    let lines = parse_codeowners(&codeowners)?;
    let changed = changed_paths(root, base, "HEAD")?;
    let protected = protected_paths(&lines, &changed);
    assert!(protected.len() <= changed.len(), "the protected paths are some of the changed ones");
    Ok(protected)
}

/// The paths that `head` changed since its merge base with `base`, in git's order.
///
/// `base` and `head` are refs in the repository of the checkout at `root`. git sorts the
/// paths. A file moved counts at its old and its new path.
///
/// # Errors
///
/// Returns what failed and how to fix it if git cannot compare the two commits.
pub fn changed_paths(root: &Path, base: &str, head: &str) -> Result<Vec<String>, String> {
    // A ref that starts with a dash would reach git as an option.
    assert!(!base.is_empty(), "the base is a ref");
    assert!(!base.starts_with('-'), "git must read the base as a ref, not as an option");
    assert!(!head.is_empty(), "the head is a ref");
    assert!(!head.starts_with('-'), "git must read the head as a ref, not as an option");
    let range = format!("{base}...{head}");
    // Without rename detection a file moved out of a protected directory still shows its old
    // path. `-z` keeps unusual file names unquoted.
    let output = Command::new("git")
        .args(["diff", "--name-only", "--no-renames", "-z", &range, "--"])
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run git: {error}; install git"))?;
    if !output.status.success() {
        return Err(format!(
            "`git diff --name-only {range}` failed: {}; fetch the base with `git fetch origin \
             main`, or pass `--base <ref>`",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let names = String::from_utf8_lossy(&output.stdout);
    let changed: Vec<String> =
        names.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();
    assert!(changed.iter().all(|path| !path.starts_with('/')), "git names paths from the root");
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        Head, Line, Pattern, base_of, check_body, listed_issue_problem, parse_codeowners,
        protected_paths, section,
    };
    use crate::issue::github::{Comment, Edits, GitHub, Issue, LabelEvent};
    use crate::issue::trust::Trust;
    use crate::ratchet::scope;

    /// A description that passes when `xtask/src/hook.rs` and `justfile` are the protected
    /// changes and issue 12 is a follow-up issue.
    const BODY: &str = "## Summary\n\nFix the stop hook.\n\n## Rule changes\n\nNone\n\n\
                        ## Protected files\n\n- `xtask/`: the hook lives there.\n\
                        - justfile: new recipe.\n\n## Follow-up issues\n\n- #12\n";

    fn paths(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn body_with_follow_ups(follow_ups: &str) -> String {
        format!("## Summary\n\nText.\n\n## Follow-up issues\n{follow_ups}\n")
    }

    fn body_with_protected(listed: &str) -> String {
        format!("## Protected files\n{listed}\n\n## Follow-up issues\n\nNone\n")
    }

    /// A PR from `branch`, in a repository whose name is not known.
    fn head_on(branch: &str) -> Head<'_> {
        Head { branch, repository: None }
    }

    /// Issue 12 is a follow-up issue; no other number is.
    fn exists(number: u32) -> Option<String> {
        (number != 12).then(|| "it is not #12".to_owned())
    }

    /// GitHub holding issue 1, pull request 2 and issue 3 by an outsider.
    struct Issues;

    impl GitHub for Issues {
        fn issue(&self, number: u32) -> Result<Issue, String> {
            let (author, is_pull_request) = match number {
                1 => ("nami-agent[bot]", false),
                2 => ("owner", true),
                3 => ("outsider", false),
                _ => return Err("not found".to_owned()),
            };
            Ok(Issue {
                number,
                title: String::new(),
                author: author.to_owned(),
                is_open: true,
                is_pull_request,
                labels: Vec::new(),
                body: String::new(),
            })
        }

        fn open_issues(&self) -> Result<Vec<Issue>, String> {
            Err("not used".to_owned())
        }

        fn comments(&self, _number: u32) -> Result<Vec<Comment>, String> {
            Err("not used".to_owned())
        }

        fn label_events(&self, _number: u32) -> Result<Vec<LabelEvent>, String> {
            Err("not used".to_owned())
        }

        fn edits(&self, _read: &Issue, _comments: &[Comment]) -> Result<Edits, String> {
            Err("not used".to_owned())
        }

        fn create(&self, _title: &str, _body: &str, _labels: &[&str]) -> Result<u32, String> {
            Err("not used".to_owned())
        }

        fn comment(&self, _number: u32, _body: &str) -> Result<Comment, String> {
            Err("not used".to_owned())
        }

        fn remove_label(&self, _number: u32, _label: &str) -> Result<(), String> {
            Err("not used".to_owned())
        }

        fn repository_labels(&self) -> Result<Vec<String>, String> {
            Err("not used".to_owned())
        }

        fn is_queued(&self, _number: u32) -> Result<bool, String> {
            Err("not used".to_owned())
        }

        fn head_is_here(&self, _number: u32) -> Result<bool, String> {
            Err("not used".to_owned())
        }
    }

    fn owned(pattern: Pattern) -> Line {
        Line { pattern, is_owned: true }
    }

    fn real_codeowners() -> Vec<Line> {
        let text = fs::read_to_string(crate::workspace_root().join(super::CODEOWNERS_FILE))
            .expect("CODEOWNERS is readable");
        parse_codeowners(&text).expect("CODEOWNERS uses only supported forms")
    }

    // Goal: the real CODEOWNERS file parses, and its patterns protect every kind of path that
    // AGENTS.md says is protected (ADR-20261222-1353). A pattern in a new form fails this test.
    #[test]
    fn real_codeowners_protects_the_documented_paths() {
        let changed = paths(&[
            ".cargo/mutants.toml",
            ".claude/settings.json",
            ".config/nextest.toml",
            ".github/workflows/ci.yml",
            "AGENTS.md",
            "CLAUDE.md",
            "Cargo.lock",
            "Cargo.toml",
            "MODULE.bazel",
            "MODULE.bazel.lock",
            "apps/deny.toml",
            "apps/taskui/tests/golden.rs",
            "apps/taskui/tests/golden/board.png",
            "apps/viewer-core/tests/golden.rs",
            "apps/viewer-core/tests/golden/profile.svg",
            "apps/viewer/tests/golden.rs",
            "apps/viewer/tests/golden/profile.png",
            "bazel/dylint/Cargo.lock",
            "clippy.toml",
            "crates/base/Cargo.toml",
            "crates/ndf/tests/fixtures/index.toml",
            "crates/reference/src/lib.rs",
            "crates/solver/build.rs",
            "deny.toml",
            "docs/TIGER_STYLE.md",
            "docs/design/0001-dependency-policy.md",
            "docs/operations/github-setup.md",
            "lints/.cargo/config.toml",
            "lints/Cargo.lock",
            "lints/Cargo.toml",
            "lints/rust-toolchain.toml",
            "rust-toolchain.toml",
            "rustfmt.toml",
            "task-model/Cargo.toml",
            "tools/reference-gen/main.py",
            "xtask/agent-token/BUILD.bazel",
            "xtask/agent-token/src/jwt.rs",
            "xtask/expect-budget.txt",
            "xtask/fixtures/ratchet/xtask/src/tidy/registry.rs.frozen",
            "xtask/src/issue/trust.rs",
            "xtask/src/ratchet.rs",
            "xtask/src/ratchet/scope.rs",
            "xtask/tests/ratchet.rs",
        ]);
        assert_eq!(protected_paths(&real_codeowners(), &changed), changed);
    }

    // Goal: the real CODEOWNERS protects nothing next to the documented paths: not the rest of
    // the tooling (ADR-20261222-1353, point 2), not the rule paths, and no ordinary source.
    #[test]
    fn real_codeowners_leaves_the_rest_without_an_owner() {
        let changed = paths(&[
            ".bazelignore",
            ".bazeliskrc",
            ".bazelrc",
            ".bazelversion",
            "BUILD.bazel",
            "README.md",
            "REPO.bazel",
            "WORKSPACE",
            "WORKSPACE.bazel",
            "WORKSPACE.bzlmod",
            "apps/taskui/BUILD.bazel",
            "bazel/cargo_package.bzl",
            "crates/base/BUILD.bazel",
            "crates/base/src/lib.rs",
            "docs/research/notes.md",
            "justfile",
            "lints/BUILD.bazel",
            "lints/src/lib.rs",
            "lints/ui/main.rs",
            "task-model/BUILD.bazel",
            "task-model/src/plan.rs",
            "xtask/BUILD.bazel",
            "xtask/agent-token/tests/agent_token.rs",
            "xtask/fixtures/clippy/iter_over_hash_type.rs",
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/src/hook.rs",
            "xtask/src/issue/github.rs",
            "xtask/src/tidy.rs",
            "xtask/src/tidy/registry.rs",
            "xtask/tests/workflows.rs",
        ]);
        assert_eq!(protected_paths(&real_codeowners(), &changed), Vec::<String>::new());
    }

    // Goal: the lines without an owner are exactly the ratchet's rule paths, as the policy flip
    // of ADR-0022 left them, and they free nothing beside them, such as a manifest.
    #[test]
    fn real_codeowners_unowns_exactly_the_rule_paths() {
        let lines = real_codeowners();
        let unowned: Vec<&Pattern> =
            lines.iter().filter(|line| !line.is_owned).map(|line| &line.pattern).collect();
        let rule_paths = scope::rule_patterns();
        assert_eq!(unowned, rule_paths.iter().collect::<Vec<_>>(), "unowned lines, in order");
        let examples = paths(&[
            "docs/RULES.md",
            "lints/Cargo.toml",
            "lints/src/lib.rs",
            "lints/ui/main.stderr",
            "xtask/fixtures/tidy/usize.fires.fixture",
            "xtask/src/tidy.rs",
            "xtask/src/tidy/registry.rs",
            "xtask/src/tidy/rust_source.rs",
        ]);
        assert_eq!(protected_paths(&lines, &examples), paths(&["lints/Cargo.toml"]));
    }

    // Goal: the real CODEOWNERS is the flip that the ratchet's verdict with the rule paths
    // unowned assumes: its owned lines, with an owner-less line for each rule path appended,
    // give the same lines, so that verdict is the one this file gives.
    #[test]
    fn the_real_codeowners_is_the_ratchets_flip() {
        let text = fs::read_to_string(crate::workspace_root().join(super::CODEOWNERS_FILE))
            .expect("CODEOWNERS is readable");
        let owned_lines: Vec<&str> = text
            .lines()
            .filter(|line| {
                let mut words = line.split_whitespace().take_while(|word| !word.starts_with('#'));
                words.next().is_none() || words.next().is_some()
            })
            .collect();
        let owned = owned_lines.join("\n");
        let flipped = scope::flipped_codeowners(&owned);
        let expected = parse_codeowners(&flipped).expect("the flip of the owned lines parses");
        let real = parse_codeowners(&text).expect("the real CODEOWNERS parses");
        assert_eq!(real, expected);
    }

    // Goal: each of the three supported forms parses to its own variant; comments, blank lines
    // and trailing comments are skipped, and a rule path may have no owner.
    #[test]
    fn supported_patterns_are_parsed() {
        let text = "# Comment.\n\n/Cargo.lock @a\n/docs/design/  @a @b # why\n**/Cargo.toml\t@a\n\
                    /lints/ui/ # merges on the ratchet's proof\n";
        let unowned = Line { pattern: Pattern::Directory("lints/ui/".to_owned()), is_owned: false };
        assert_eq!(
            parse_codeowners(text),
            Ok(vec![
                owned(Pattern::File("Cargo.lock".to_owned())),
                owned(Pattern::Directory("docs/design/".to_owned())),
                owned(Pattern::AnyDepth("Cargo.toml".to_owned())),
                unowned,
            ])
        );
    }

    // Goal: every other pattern form is an error that names the line, and so is a pattern
    // without an owner that is not a rule path, which on GitHub would remove the protection.
    #[test]
    fn unsupported_patterns_are_errors() {
        let unsupported = [
            "*.rs",
            "docs/",
            "justfile",
            "/src/*.rs",
            "/a/**/b",
            "**/a/b",
            "**/",
            "**/*.toml",
            "/",
            "//",
            "/a//b",
            "!/a",
            "/a?",
            "/[ab]",
            "/a\\b",
            "**",
            "*",
        ];
        for pattern in unsupported {
            let error = parse_codeowners(&format!("/ok @a\n{pattern} @a\n"))
                .expect_err("the pattern is not in a supported form");
            assert!(error.starts_with(".github/CODEOWNERS:2: unsupported pattern"), "{error}");
            assert!(error.contains(&format!("`{pattern}`")), "{error}");
        }
        let error = parse_codeowners("/a # @owner\n").expect_err("a comment is not an owner");
        assert!(error.starts_with(".github/CODEOWNERS:1: pattern `/a` has no owner"), "{error}");
        let near = parse_codeowners("/lints/\n").expect_err("only the rule paths themselves");
        assert!(near.contains("only the ratchet's rule paths may be unowned"), "{near}");
    }

    // Goal: each form covers exactly its paths. Method: for each pattern, paths on both sides of
    // every boundary: the name as a prefix of another name, as a directory, and at depth.
    #[test]
    fn patterns_cover_exactly_their_paths() {
        let file = Pattern::File("docs/TIGER_STYLE.md".to_owned());
        assert!(file.matches("docs/TIGER_STYLE.md"), "the file itself");
        assert!(file.matches("docs/TIGER_STYLE.md/part"), "a directory of that name");
        assert!(!file.matches("docs/TIGER_STYLE.md.bak"), "a longer name");
        assert!(!file.matches("old/docs/TIGER_STYLE.md"), "the pattern is anchored");
        assert!(!file.matches("docs/TIGER_STYLE"), "a shorter name");

        let directory = Pattern::Directory("xtask/".to_owned());
        assert!(directory.matches("xtask/src/hook.rs"), "a file below the directory");
        assert!(!directory.matches("xtask"), "a file of that name is not below it");
        assert!(!directory.matches("xtask2/src/hook.rs"), "a longer directory name");
        assert!(!directory.matches("crates/xtask/src/hook.rs"), "the pattern is anchored");

        let any_depth = Pattern::AnyDepth("Cargo.toml".to_owned());
        assert!(any_depth.matches("Cargo.toml"), "at the root");
        assert!(any_depth.matches("crates/base/Cargo.toml"), "at depth");
        assert!(any_depth.matches("Cargo.toml/part"), "a directory of that name");
        assert!(!any_depth.matches("crates/base/Cargo.toml.orig"), "a longer name");
        assert!(!any_depth.matches("crates/base/myCargo.toml"), "a name that ends the same");
    }

    // Goal: the protected paths come back sorted and once each, whatever the input order.
    #[test]
    fn protected_paths_are_sorted_and_unique() {
        let patterns = [owned(Pattern::Directory("xtask/".to_owned()))];
        let changed = paths(&["xtask/b.rs", "src/a.rs", "xtask/a.rs", "xtask/b.rs"]);
        assert_eq!(protected_paths(&patterns, &changed), paths(&["xtask/a.rs", "xtask/b.rs"]));
        assert_eq!(protected_paths(&[], &changed), Vec::<String>::new());
    }

    // Goal: the last line that matches decides, as on GitHub: an unowned line after an owned
    // directory frees what it covers, and an owned line after it protects again.
    #[test]
    fn the_last_matching_line_decides() {
        let free = |pattern: Pattern| Line { pattern, is_owned: false };
        let lines = [
            owned(Pattern::Directory("xtask/".to_owned())),
            free(Pattern::Directory("xtask/fixtures/".to_owned())),
            owned(Pattern::File("xtask/fixtures/kept.txt".to_owned())),
        ];
        let changed = paths(&["xtask/a.rs", "xtask/fixtures/b.fixture", "xtask/fixtures/kept.txt"]);
        assert_eq!(
            protected_paths(&lines, &changed),
            paths(&["xtask/a.rs", "xtask/fixtures/kept.txt"])
        );
        let reversed = [lines[1].clone(), lines[0].clone()];
        let all = paths(&["xtask/a.rs", "xtask/fixtures/b.fixture"]);
        assert_eq!(protected_paths(&reversed, &all), all, "an earlier unowned line is overruled");
    }

    // Goal: a section is the text between its heading and the next `#` or `##` heading, without
    // blank lines, comments, `---` lines and the attribution line; a heading inside a comment
    // does not count, and a `---` line does not end the section.
    #[test]
    fn sections_are_cut_out_of_the_body() {
        let body = "# Title\n## A\n\none\n<!-- hidden\n## B\n-->\n### Detail\n two \n## B\nthree\n";
        assert_eq!(section(body, "## A"), Some(paths(&["one", "### Detail", "two"])));
        assert_eq!(section(body, "## B"), Some(paths(&["three"])));
        assert_eq!(section(body, "## C"), None);
        assert_eq!(section("## A\none\n# Next\ntwo\n", "## A"), Some(paths(&["one"])));
        assert_eq!(section("## A\r\none\r\n", "## A"), Some(paths(&["one"])));
        assert_eq!(section("## A\n<!-- only a comment -->\n", "## A"), Some(Vec::new()));
        assert_eq!(section("## A\none <!-- open\ntwo\n", "## A"), Some(paths(&["one"])));
        assert_eq!(section("## A and more\none\n", "## A"), None);
        assert_eq!(section("## A\none\n---\ntwo\n", "## A"), Some(paths(&["one", "two"])));
        assert_eq!(section("## A\n-----\n", "## A"), Some(Vec::new()));
        assert_eq!(section("## A\none\n--\n", "## A"), Some(paths(&["one", "--"])));
        let attribution = "## A\n🤖 Generated with [Claude Code](x)\n";
        assert_eq!(section(attribution, "## A"), Some(Vec::new()));
    }

    // Goal: a complete description has no problems, and each problem is one line in the
    // documented form.
    #[test]
    fn complete_body_passes() {
        let protected = paths(&["justfile", "xtask/src/hook.rs"]);
        assert_eq!(check_body(BODY, &protected, head_on("work"), exists), Vec::<String>::new());
        let problems = check_body("", &protected, head_on("work"), exists);
        assert_eq!(problems.len(), 2, "one per missing section: {problems:?}");
        for problem in &problems {
            assert!(problem.starts_with("error[pr-body]: the section `## "), "{problem}");
            assert!(problem.contains(" is missing"), "{problem}");
            assert!(problem.contains("; add it and "), "a problem says how to fix it: {problem}");
            assert!(!problem.contains('\n'), "one line per problem: {problem}");
        }
    }

    // Goal: the follow-up section accepts `None` in any case with an optional full stop.
    #[test]
    fn follow_ups_may_be_none() {
        for none in ["None", "none", "NONE.", "  None.  ", "<!-- say why -->\n\nNone\n"] {
            let problems = check_body(&body_with_follow_ups(none), &[], head_on("work"), exists);
            assert_eq!(problems, Vec::<String>::new(), "`{none}` means no follow-ups");
        }
    }

    // Goal: the attribution line that Claude Code appends to a PR description, and a `---` line
    // before it, are not part of the last section: they neither count as content nor make an
    // empty section pass.
    #[test]
    fn attribution_is_not_part_of_the_section() {
        let footer = "🤖 Generated with [Claude Code](https://claude.com/claude-code)";
        let passing = [
            format!("\nNone.\n\n{footer}"),
            format!("\nNone.\n\n---\n\n{footer}"),
            format!("\n- #12\n\n{footer}"),
            format!("- #12\n---\n{footer}"),
            "---\n- #12".to_owned(),
        ];
        for follow_ups in passing {
            let body = body_with_follow_ups(&follow_ups);
            assert_eq!(
                check_body(&body, &[], head_on("work"), exists),
                Vec::<String>::new(),
                "{body}"
            );
        }
        let more_footers = format!("None.\n{footer}\n\n---\n<!-- end -->\n{footer}\n");
        let body = body_with_follow_ups(&more_footers);
        assert_eq!(check_body(&body, &[], head_on("work"), exists), Vec::<String>::new(), "{body}");
        let failing = [format!("\n{footer}"), format!("\n---\n\n{footer}"), "---".to_owned()];
        for follow_ups in failing {
            let problems =
                check_body(&body_with_follow_ups(&follow_ups), &[], head_on("work"), exists);
            assert_eq!(problems.len(), 1, "`{follow_ups}`: {problems:?}");
            assert!(problems[0].contains("names no issue; write `None`, or"), "{problems:?}");
        }
    }

    // Goal: only the attribution lines at the end of a section are left out; one in the middle
    // is content and is checked like any other line.
    #[test]
    fn attribution_in_the_middle_is_content() {
        let middle = "🤖 Generated with #3";
        assert_eq!(
            section(&format!("## A\n- #12\n{middle}\n- #13\n"), "## A"),
            Some(paths(&["- #12", middle, "- #13"]))
        );
        let follow_ups = format!("- #12\n{middle}\n- #13");
        let problems = check_body(&body_with_follow_ups(&follow_ups), &[], head_on("work"), exists);
        assert_eq!(problems.len(), 2, "#3 and #13 are checked: {problems:?}");
        assert!(problems[0].contains("#3, listed under"), "{problems:?}");
        assert!(problems[1].contains("#13, listed under"), "{problems:?}");
        let after_none = format!("None.\n{middle}\n---\nA footer.");
        let none_problems =
            check_body(&body_with_follow_ups(&after_none), &[], head_on("work"), exists);
        assert_eq!(none_problems.len(), 1, "{none_problems:?}");
        let expected = format!("says `None` and then `{middle}`;");
        assert!(none_problems[0].contains(&expected), "{none_problems:?}");
    }

    // Goal: `None` followed by more text is reported as such, not as a section that names no
    // issue, and the message names the extra line. A `---` line between them hides nothing,
    // and an issue after `None` does not make the section pass, not even a follow-up issue.
    #[test]
    fn none_with_more_text_names_the_extra_line() {
        let cases = [
            ("None\nNone", "None"),
            ("None.\n\nA footer.", "A footer."),
            ("None.\n---\nSee #99", "See #99"),
            ("None.\n\n---\n\n- #12", "- #12"),
        ];
        for (follow_ups, extra) in cases {
            let problems =
                check_body(&body_with_follow_ups(follow_ups), &[], head_on("work"), exists);
            assert_eq!(problems.len(), 1, "`{follow_ups}`: {problems:?}");
            let expected = format!("says `None` and then `{extra}`;");
            assert!(problems[0].contains(&expected), "{problems:?}");
        }
    }

    // Goal: anything else must name follow-up issues as `#<number>`. Method: text without a
    // number, a number only inside a comment or with a leading zero, and numbers that are not
    // follow-up issues, each reported once.
    #[test]
    fn follow_ups_must_name_follow_up_issues() {
        let no_issue = [
            "",
            "N/A",
            "None so far, but see below.",
            "<!-- #12 -->",
            "#",
            "#012",
            "issue 12",
            "### Details",
        ];
        for follow_ups in no_issue {
            let problems =
                check_body(&body_with_follow_ups(follow_ups), &[], head_on("work"), exists);
            assert_eq!(problems.len(), 1, "`{follow_ups}`: {problems:?}");
            assert!(problems[0].contains("names no issue; write `None`, or"), "{problems:?}");
        }
        for follow_ups in ["See #12.", "- #12 (the loop rule)", "#12#12"] {
            let body = body_with_follow_ups(follow_ups);
            assert_eq!(
                check_body(&body, &[], head_on("work"), exists),
                Vec::<String>::new(),
                "{body}"
            );
        }
        let follow_ups = "- #13\n- #12, #11\n- #13 again\n";
        let problems = check_body(&body_with_follow_ups(follow_ups), &[], head_on("work"), exists);
        assert_eq!(problems.len(), 2, "one per wrong issue, each once: {problems:?}");
        assert!(problems[0].contains("#11, listed under"), "{problems:?}");
        assert!(problems[1].contains("#13, listed under"), "{problems:?}");
        assert!(problems[1].contains("is not a follow-up issue: it is not #12;"), "{problems:?}");
    }

    // Goal: the closing forms that GitHub honours count: a pair of emphasis markers around the
    // keyword, the reference or both, `(#n)`, and `owner/name#n` or the issue's URL for this
    // repository only, in any case. A comment, a fenced code block, an unpaired marker, another
    // repository's issue, and a qualified reference when the repository is unknown do not.
    #[test]
    fn closing_forms_that_github_honours() {
        let here = Some("namicfd/nami");
        for text in [
            "**Fixes #3**",
            "**Fixes #3.**",
            "**Fixes** #3",
            "_Fixes_ #3.",
            "**Fixes:** **#3**",
            "**Fixes** **#3**.",
            "Fixes (#3)",
            "Fixes (#3).",
            "Closes namicfd/nami#3",
            "Fixes NamiCFD/Nami#3.",
            "*Resolves namicfd/nami#3*",
            "Fixes https://github.com/namicfd/nami/issues/3",
            "Fixes https://github.com/NamiCFD/Nami/issues/3.",
            "```\ncode\n```\nFixes #3",
            "~~~\nFixes #2\n~~~\n\nFixes #3",
        ] {
            assert!(super::closes(text, 3, here), "`{text}` closes #3");
        }
        for text in [
            "<!-- **Fixes #3** -->",
            "```\nFixes #3\n```",
            "  ```rust\nFixes #3\n  ```",
            "~~~\nFixes #3\n```\nstill code\n",
            "~~~\n```\nFixes #3, still inside the tilde block\n",
            "**Fixes #3",
            "Fixes #3**",
            "*Fixes** #3",
            "**Fixes*** #3",
            "Fixes (#3",
            "Fixes #3(",
            "Fixes other/repo#3",
            "Fixes namicfd/nami#30",
            "Fixes namicfd/nami3",
            "Fixes https://github.com/other/repo/issues/3",
            "Fixes https://github.com/namicfd/nami/pull/3",
            "Fixes https://github.com/namicfd/nami/issues/30",
            "**Fixes #30**",
            "Fixes **#",
            "Fixes ****",
        ] {
            assert!(!super::closes(text, 3, here), "`{text}` does not close #3");
        }
        assert!(!super::closes("Fixes namicfd/nami#3", 3, None), "unknown repository");
        let url = "Fixes https://github.com/namicfd/nami/issues/3";
        assert!(!super::closes(url, 3, None), "unknown repository");
        assert!(super::closes("**Fixes #3**", 3, None), "a local reference needs no repository");
    }

    // Goal: on a claimed issue's branch the description closes that issue, with any of GitHub's
    // closing words, outside a comment; other branches need nothing.
    #[test]
    fn issue_branches_close_their_issue() {
        let closes = |text: &str, branch: &str| {
            let body = format!("{text}\n\n{}", body_with_follow_ups("None"));
            check_body(&body, &[], head_on(branch), exists).is_empty()
        };
        for text in ["Fixes #12", "fixes: #12.", "Work.\nCloses #12)", "RESOLVED #12,", "fix #12"] {
            assert!(closes(text, "task/issue-12"), "`{text}` closes #12");
        }
        for text in ["", "#12", "Fixes 12", "Fixes #120", "<!-- Fixes #12 -->", "Fixes  issue #12"]
        {
            assert!(!closes(text, "task/issue-12"), "`{text}` does not close #12");
        }
        for branch in ["work", "task/a", "task/issue-x", "issue-12", "task/issue-012", "req/a"] {
            assert!(closes("", branch), "`{branch}` is not a claimed issue's branch");
        }
        let body = body_with_follow_ups("None");
        let qualified = format!("Fixes NamiCFD/Nami#12\n\n{body}");
        let repository = Some("namicfd/nami");
        assert_eq!(
            check_body(&qualified, &[], Head { branch: "task/issue-12", repository }, exists),
            Vec::<String>::new()
        );
        let problems = check_body(&body, &[], head_on("task/issue-12"), exists);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("add the line `Fixes #12` (ADR-0021)"), "{problems:?}");
    }

    // Goal: a listed issue must exist, be an issue and come from the bot or a code owner.
    #[test]
    fn listed_issues_must_be_trusted_issues() {
        let trust = Trust::from_codeowners("/xtask/ @owner\n");
        assert_eq!(listed_issue_problem(&Issues, &trust, 1), None);
        let problem = |number| listed_issue_problem(&Issues, &trust, number).expect("a problem");
        assert!(problem(2).contains("is a pull request"), "{}", problem(2));
        assert!(problem(3).contains("neither the bot nor a code owner"), "{}", problem(3));
        assert!(problem(4).contains("cannot look it up: not found"), "{}", problem(4));
    }

    // Goal: a changed protected path must be listed, by itself or by a directory above it that
    // ends in `/`. A name that merely contains or starts the path does not count.
    #[test]
    fn protected_paths_must_be_listed() {
        let protected = paths(&["Cargo.toml", "xtask/src/hook.rs"]);
        let is_complete = |listed: &str| {
            check_body(&body_with_protected(listed), &protected, head_on("work"), exists).is_empty()
        };
        assert!(is_complete("- `Cargo.toml`: x\n- `xtask/src/hook.rs`: y"), "each path itself");
        assert!(is_complete("Cargo.toml, xtask/."), "a directory, then a full stop");
        assert!(is_complete("Changed (Cargo.toml) and **xtask/src/**."), "inside punctuation");
        assert!(!is_complete("None"), "`None` lists nothing");
        assert!(!is_complete("Cargo.toml and xtask"), "a directory needs its trailing slash");
        assert!(!is_complete("Cargo.toml and xtask/src/hook.rs.bak"), "a longer name");
        assert!(!is_complete("xtask/Cargo.toml and xtask/"), "the same name elsewhere");
        assert!(!is_complete("Cargo.toml and task/"), "a directory that only ends the same");
        assert!(!is_complete("Cargo.toml <!-- xtask/ -->"), "a comment lists nothing");

        let problems =
            check_body(&body_with_protected("xtask/"), &protected, head_on("work"), exists);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0]
                .starts_with("error[pr-body]: the protected path `Cargo.toml` is not listed"),
            "{problems:?}"
        );
    }

    // Goal: without protected changes the protected-files section is free: `None`, anything
    // else, or no section at all.
    #[test]
    fn protected_section_is_free_without_protected_changes() {
        for body in
            [body_with_protected("None"), body_with_protected(""), body_with_follow_ups("None")]
        {
            assert_eq!(
                check_body(&body, &[], head_on("work"), exists),
                Vec::<String>::new(),
                "{body}"
            );
        }
    }

    // Goal: the base ref defaults to `origin/main`; anything but `--base <ref>` is an error, and
    // so is a ref that git would read as an option.
    #[test]
    fn base_option_is_read() {
        assert_eq!(base_of(&[]), Ok("origin/main"));
        assert_eq!(base_of(&["--base", "main"]), Ok("main"));
        for options in [&["--base"][..], &["--base", ""], &["--base", "--output=x"], &["main"]] {
            assert!(base_of(options).is_err(), "{options:?} is not `--base <ref>`");
        }
        assert!(base_of(&["--base", "main", "more"]).is_err(), "one ref only");
    }
}

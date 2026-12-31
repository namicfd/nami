//! Rules about documents: the ADRs (ADR-0000), and what every file cites (`cross-ref`).

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use super::Violation;
// Which files are ADRs decides which files the ADR rules check, so it is core (ADR-0022).
pub(crate) use super::is_adr_file_name;
use crate::adr::identifier::AdrId;
use crate::adr::index;
use crate::task::plan;

/// Sections every ADR must have (ADR-0000).
const ADR_SECTIONS: [&str; 6] = [
    "## Context",
    "## Decision",
    "## Enforcement",
    "## Consequences",
    "## Alternatives considered",
    "## Evidence",
];

/// The well-formed beginning of an ADR status line (ADR-0000). An ADR needs none: one on
/// `main` is in force, so the only status is `Superseded by` (ADR-20261129-1613). This per-file
/// rule rejects `Proposed`, `Accepted` and `Deprecated` as the file is saved, before the
/// workspace rule `adr-in-force` sees them. A status line in another form, such as
/// `- **Status:** Superseded by ADR-<id>`, `* Status:` or an indented one, is malformed too.
const ADR_STATUSES: [&str; 1] = ["- Status: Superseded by ADR-"];

/// Checks one ADR: any status line it has is well formed, and it has every section (ADR-0000,
/// ADR-20261129-1613). Whether it is indexed is not checked: the index is printed from the ADR
/// files, so it lists every one (ADR-20261201-1517).
pub(crate) fn check_adr(relative: &Path, text: &str) -> Vec<Violation> {
    let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
    assert!(is_adr_file_name(&name), "check_adr is called on ADR files only");
    let mut violations = Vec::new();
    let is_malformed = |line: &&str| {
        index::status_value(line).is_some()
            && !ADR_STATUSES.iter().any(|status| line.starts_with(status))
    };
    if text.lines().any(|line| is_malformed(&line)) {
        let message = "ADR has a malformed status line; delete it, because an ADR on `main` is \
                       in force, or write `- Status: Superseded by ADR-<id>` once a later ADR \
                       supersedes it (ADR-0000, ADR-20261129-1613)";
        violations.push(Violation::new(relative, 0, "adr-status", message));
    }
    for section in ADR_SECTIONS.iter().filter(|section| !text.lines().any(|line| line == **section))
    {
        let message = format!("ADR is missing the `{section}` section (ADR-0000)");
        violations.push(Violation::new(relative, 0, "adr-section", message));
    }
    violations.extend(check_changed(relative, text));
    violations
}

/// Checks the lines that record the edits in place of one ADR, the rule `adr-changed`: each
/// stands in the header and has the one form
/// `- Changed: YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>`.
///
/// Whether an edited ADR has its line is not checked, since that needs the text on `main`:
/// review checks it.
fn check_changed(relative: &Path, text: &str) -> Vec<Violation> {
    let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
    assert!(is_adr_file_name(&name), "check_changed is called on ADR files only");
    let mut violations = Vec::new();
    let mut is_header = true;
    for (line, number) in text.lines().zip(1_u32..) {
        is_header = is_header && !line.starts_with("## ");
        if !is_changed_line(line) {
            continue;
        }
        let misplaced =
            "it stands below the header; move it into the header, after the other items";
        let found = if is_header { changed_problem(line) } else { Some(misplaced) };
        let Some(problem) = found else {
            continue;
        };
        let message = format!(
            "malformed `Changed` line: {problem}. An edit in place is recorded as `- Changed: \
             YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>` (ADR-20261222-1352)"
        );
        violations.push(Violation::new(relative, number, "adr-changed", message));
    }
    violations
}

/// Whether `line` records an edit in place, in the one form or in a near miss of it, in any case,
/// at any indentation, and with or without emphasis:
///
/// - a list item, with any bullet, whose key is `Changed`, before a colon, or before a date where
///   the colon was forgotten;
/// - a line with the key `Changed`, `Change` or `Changes`, a colon and a date, a list item or not.
fn is_changed_line(line: &str) -> bool {
    let is_mark = |character: char| character.is_whitespace() || matches!(character, '*' | '_');
    let is_year = |start: &str| start.len() == 4 && start.bytes().all(|byte| byte.is_ascii_digit());
    let content = line.trim_start();
    let item =
        content.strip_prefix(['-', '*', '+']).filter(|rest| rest.starts_with(char::is_whitespace));
    let text = item.unwrap_or(content).trim_start_matches(is_mark);
    let key_length = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (key, after_key) = text.split_at(key_length);
    let rest = after_key.trim_start_matches(is_mark);
    let has_colon = rest.starts_with(':');
    let value = rest.trim_start_matches(':').trim_start_matches(is_mark);
    let is_dated = value.split_once('-').is_some_and(|(start, _)| is_year(start));
    let is_key = key.eq_ignore_ascii_case("changed");
    let is_near_key = ["change", "changes"].iter().any(|near| key.eq_ignore_ascii_case(near));
    (item.is_some() && is_key && (has_colon || is_dated))
        || ((is_key || is_near_key) && has_colon && is_dated)
}

/// What is wrong with the `Changed` line `line`, if anything. The one form is
/// `- Changed: YYYY-MM-DD, #<pull request>, ruled by <who>: <what changed>`, with a date that
/// exists. What changed may go on in the next lines.
fn changed_problem(line: &str) -> Option<&'static str> {
    let other_form = "it has another form; open the draft pull request first to get its number";
    let fields = line.strip_prefix("- Changed: ").and_then(|value| {
        let (date, rest) = value.split_once(", #")?;
        let (pull, ruling) = rest.split_once(", ruled by ")?;
        let is_number =
            pull.parse::<u32>().is_ok_and(|number| number > 0 && number.to_string() == pull);
        is_number.then_some((date, ruling))
    });
    let Some((date, ruling)) = fields else {
        return Some(other_form);
    };
    // A line that was wrapped too early ends in the name of who ruled, or right after its colon.
    let (who, what) = ruling.split_once(':').unwrap_or((ruling, ""));
    if who.trim().is_empty() {
        Some(other_form)
    } else if !is_calendar_date(date) {
        Some("its date is no day from 2026 on, written `YYYY-MM-DD`; write the edit's UTC date")
    } else if what.trim().is_empty() {
        Some("nothing follows `ruled by <who>: ` on it; start `<what changed>` on this line")
    } else if what.starts_with(' ') {
        None
    } else {
        Some(other_form)
    }
}

/// Whether `text` is a date that exists, written `YYYY-MM-DD`, from 2026 on: no ADR is older.
fn is_calendar_date(text: &str) -> bool {
    let is_shaped = text.split('-').map(str::len).eq([4, 2, 2])
        && text.bytes().all(|byte| byte == b'-' || byte.is_ascii_digit());
    // An ADR's file name starts with its date and time, so its parser knows the calendar.
    is_shaped && AdrId::of_file_name(&format!("{}-0000-x.md", text.replace('-', ""))).is_some()
}

/// The paths of the ADR files of both kinds in the tree, relative to the root and sorted: the
/// context of the rule `adr-number`. Both kinds share one ID space (ADR-20261129-0742).
pub(crate) fn adr_file_names(root: &Path) -> io::Result<Vec<String>> {
    let is_adr = |path: &&PathBuf| {
        path.file_name().is_some_and(|name| is_adr_file_name(&name.to_string_lossy()))
    };
    let mut paths: Vec<String> = super::adr_directory_entries(root)?
        .iter()
        .filter(is_adr)
        .map(|path| path.display().to_string())
        .collect();
    paths.sort();
    assert!(paths.iter().all(|path| path.starts_with("docs/")), "the paths are relative");
    Ok(paths)
}

/// Checks that an ADR's ID is its own (ADR-0000, ADR-20261128-1856): no other ADR file of
/// either kind has the same ID, and the title repeats the ID of the file name. `adr_paths` are
/// the ADR files' paths, relative to the root.
///
/// Two branches that each start an ADR in the same UTC minute merge without a conflict,
/// because the slugs differ. This rule sees the clash, in the merge queue at the latest. The
/// title check catches an ADR that was moved by renaming its file alone.
pub(crate) fn check_adr_number(
    relative: &Path,
    text: &str,
    adr_paths: &[String],
) -> Vec<Violation> {
    let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
    let parsed = AdrId::of_file_name(&name);
    let adr_id = parsed.expect("check_adr_number is called on ADR files only");
    let mut violations = Vec::new();
    let id_of = |path: &str| {
        let file = Path::new(path).file_name().map_or_default(|file| file.to_string_lossy());
        AdrId::of_file_name(&file)
    };
    let is_same =
        |other: &&String| Path::new(other.as_str()) != relative && id_of(other) == Some(adr_id);
    for other in adr_paths.iter().filter(is_same) {
        let message = format!(
            "ADR ID {adr_id} is also used by `{other}`; move the newer ADR to a free UTC minute: \
             rename its file, and change its title and every reference (ADR-20261128-1856)"
        );
        violations.push(Violation::new(relative, 0, "adr-number", message));
    }
    let title = format!("# ADR-{adr_id}: ");
    let heading = text.lines().find(|line| line.starts_with("# "));
    if !heading.is_some_and(|line| line.starts_with(&title)) {
        let message = format!(
            "ADR title must be `{title}<title>`, with the ID of the file name; fix the title, \
             or the file name if the title is right (ADR-0000)"
        );
        violations.push(Violation::new(relative, 0, "adr-number", message));
    }
    violations
}

/// The rule `markdown-title` (ADR-0033, point 10): the Markdown document `text` at `relative` has
/// exactly one H1, `# <title>`, on its first line. The row of the rule says what counts as an H1.
///
/// A file that starts with YAML frontmatter is exempt. In a fixture, the line that names its path
/// comes before the first line.
///
/// The style guide's own rule, `review-ratchet`, is reported from here too, with frontmatter or
/// without, and so is `glossary`, the rule of `docs/glossary.md`.
pub(crate) fn check_markdown_title(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(relative.is_relative(), "the path is relative to the root");
    if has_frontmatter(text) {
        let mut violations = review_ratchet(relative, text);
        violations.extend(check_glossary(relative, text));
        return violations;
    }
    let is_fixture = text.lines().next().and_then(super::fixture_virtual_path).is_some();
    let first = if is_fixture { 2 } else { 1 };
    let headings = title_lines(text);
    let is_titled = text.lines().zip(1_u32..).any(|(line, number)| {
        number == first && line.strip_prefix("# ").is_some_and(|title| !title.trim().is_empty())
    });
    let mut violations = Vec::new();
    if !is_titled {
        let message = "the document does not start with its title; make its first line the one H1, \
                       `# <title>` (ADR-0033, point 10)";
        violations.push(Violation::new(relative, first, "markdown-title", message));
    }
    // The first H1 is the title, or the one to move to the first line. Every other is one too many.
    for &number in headings.iter().skip(1) {
        let message = "a second H1; a document has one, its title, so write this heading as \
                       `## <heading>` or lower (ADR-0033, point 10)";
        violations.push(Violation::new(relative, number, "markdown-title", message));
    }
    violations.extend(review_ratchet(relative, text));
    violations.extend(check_glossary(relative, text));
    violations
}

/// An entry of the glossary: a heading `## <term>` and the text below it.
struct GlossaryEntry {
    /// The number of the heading's line, from 1.
    line: u32,
    /// The term in lower case, as the entries are compared.
    term: String,
    /// Whether text stands below the heading, before the next one.
    is_defined: bool,
}

/// The rule `glossary` (`TIGER_STYLE.md`, Naming): `docs/glossary.md` has one entry per term, each
/// with a definition, in alphabetical order. The row of the rule says how an entry is read.
fn check_glossary(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(relative.is_relative(), "the path is relative to the root");
    if relative != Path::new("docs/glossary.md") {
        return Vec::new();
    }
    let entries = glossary_entries(text);
    let mut violations = Vec::new();
    if entries.is_empty() {
        let message = "the glossary defines no term; write each one as a heading `## <term>` with \
                       its definition below (TIGER_STYLE.md, Naming)";
        violations.push(Violation::new(relative, 0, "glossary", message));
    }
    for (index, entry) in entries.iter().enumerate() {
        let term = &entry.term;
        let mut report = |message: String| {
            violations.push(Violation::new(relative, entry.line, "glossary", message));
        };
        if !entry.is_defined {
            report(format!(
                "`{term}` has no definition; write its one meaning below the heading, and where \
                 it is written down (TIGER_STYLE.md, Naming)"
            ));
        }
        let mut earlier = entries.iter().take(index);
        if let Some(first) = earlier.clone().find(|other| other.term == *term) {
            report(format!(
                "`{term}` is already defined at line {}; a word has one meaning, so keep one \
                 entry (TIGER_STYLE.md, Naming)",
                first.line
            ));
        } else if let Some(previous) = earlier.next_back().filter(|other| other.term > *term) {
            report(format!(
                "`{term}` stands after `{}`; move the entry to its place in alphabetical order \
                 (TIGER_STYLE.md, Naming)",
                previous.term
            ));
        }
    }
    violations
}

/// The entries of the glossary `text`, in the order of their lines.
fn glossary_entries(text: &str) -> Vec<GlossaryEntry> {
    let mut entries: Vec<GlossaryEntry> = Vec::new();
    for (line, number) in text.lines().zip(1_u32..) {
        if let Some(heading) = line.strip_prefix("## ") {
            let term = heading.trim().to_lowercase();
            entries.push(GlossaryEntry { line: number, term, is_defined: false });
        } else if let Some(entry) = entries.last_mut() {
            entry.is_defined |= !line.trim().is_empty() && !line.starts_with('#');
        }
    }
    assert!(entries.is_sorted_by_key(|entry| entry.line), "the lines are read in order");
    entries
}

/// The rule `review-ratchet` (ADR-0033, point 10): the style guide has at most as many `[review]`
/// tags as the number written here. Raising it is a deliberate loosening (ADR-20261222-1448).
///
/// A tag is counted as `cargo xtask rules` counts it: below the guide's first section heading,
/// since the text before it explains the tags. The report names no line, because any of the tags
/// may be the one too many.
fn review_ratchet(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(relative.is_relative(), "the path is relative to the root");
    let limit = 56;
    if relative != Path::new(super::STYLE_GUIDE) {
        return Vec::new();
    }
    let (_, sections) = text.split_once("\n## ").unwrap_or_default();
    let count = sections.matches("`[review]`").count();
    if count <= limit {
        return Vec::new();
    }
    let message = format!(
        "{count} `[review]` tags, and at most {limit} are allowed; give the new rule a mechanism \
         and tag it with that instead (docs/playbooks/add-a-guardrail.md). If only review can hold \
         it, raising `limit` in `review_ratchet` in xtask/src/tidy/docs.rs loosens this rule: it \
         needs a policy ADR that lists the cut, and a code owner's approval (that playbook, \
         A deliberate loosening; ADR-0033, point 10)"
    );
    vec![Violation::new(relative, 0, "review-ratchet", message)]
}

/// Whether `text` starts with YAML frontmatter: a first line `---`, and a later one that closes it.
fn has_frontmatter(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim_end);
    lines.next() == Some("---") && lines.any(|line| line == "---")
}

/// The numbers of the lines of `text` that are an H1 outside fenced code blocks, from 1: a line
/// `# <heading>`, or the line of `=` that underlines a heading.
fn title_lines(text: &str) -> Vec<u32> {
    let mut found = Vec::new();
    // The mark that opened the code block around the line, and how often it stands there.
    let mut open: Option<(char, usize)> = None;
    let mut is_after_prose = false;
    for (line, number) in text.lines().zip(1_u32..) {
        let content = line.trim_start_matches(' ');
        // Four spaces make a line code, or the continuation of a paragraph.
        let is_indented = line.len() - content.len() > 3 || content.starts_with('\t');
        let fence = if is_indented { None } else { fence_of(content) };
        if let Some((mark, length)) = open {
            let is_closed = fence.is_some_and(|(other, count, rest)| {
                other == mark && count >= length && rest.trim().is_empty()
            });
            open = if is_closed { None } else { open };
            is_after_prose = false;
            continue;
        }
        open = fence.map(|(mark, length, _)| (mark, length));
        let after_mark = content.strip_prefix('#').filter(|_| !is_indented);
        let is_heading =
            after_mark.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']));
        let is_underline = !is_indented
            && content.starts_with('=')
            && content.trim_end().bytes().all(|byte| byte == b'=');
        if is_heading || (is_underline && is_after_prose) {
            found.push(number);
        }
        is_after_prose = !content.trim().is_empty() && !content.starts_with('#') && open.is_none();
    }
    assert!(found.is_sorted(), "the lines are read in order");
    found
}

/// The code fence that `content`, a line without its indentation, starts with: its mark, how often
/// the mark stands there, at least three times, and the rest of the line. As in Markdown, a run
/// of backticks with another backtick after it is no fence.
fn fence_of(content: &str) -> Option<(char, usize, &str)> {
    let mark = content.chars().next().filter(|mark| matches!(mark, '`' | '~'))?;
    let rest = content.trim_start_matches(mark);
    let length = content.len() - rest.len();
    (length >= 3 && !(mark == '`' && rest.contains('`'))).then_some((mark, length, rest))
}

/// A path that files may cite though the tree does not hold it (`cross-ref`).
struct AbsentPath {
    /// The path, relative to the root. What lies below it may be cited too.
    path: &'static str,
    /// Which files may cite it.
    cited_in: CitedIn,
    /// Why the tree does not hold it.
    reason: &'static str,
}

/// The files that may cite an [`AbsentPath`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CitedIn {
    /// Every file.
    Everywhere,
    /// The files below `docs/`: records of a decision or a plan, true when they were written.
    Records,
}

/// The rows of [`AbsentPath`], sorted by path. A citation of a file that never was is wrong, so a
/// row names a path that a tool makes, that another repository or an example holds, or that
/// this tree once held or that is planned or a record names as an idea.
const ABSENT_PATHS: &[AbsentPath] = &[
    AbsentPath {
        path: ".cargo/config",
        cited_in: CitedIn::Everywhere,
        reason: "cargo's older name of `.cargo/config.toml`, which it still reads",
    },
    AbsentPath {
        path: ".cargo/mutants.toml",
        cited_in: CitedIn::Records,
        reason: "removed with cargo-mutants (ADR-20261204-1926)",
    },
    AbsentPath {
        path: ".claude/settings.local.json",
        cited_in: CitedIn::Everywhere,
        reason: "Claude Code's settings of one machine",
    },
    AbsentPath {
        path: ".claude/worktrees",
        cited_in: CitedIn::Everywhere,
        reason: "Claude Code's worktrees, which git ignores",
    },
    AbsentPath {
        path: ".github/workflows/gpui-apps.yml",
        cited_in: CitedIn::Records,
        reason: "removed with the macOS jobs (ADR-20261231-1643)",
    },
    AbsentPath {
        path: ".github/workflows/mutants.yml",
        cited_in: CitedIn::Records,
        reason: "folded into the nightly (ADR-20261204-2002)",
    },
    AbsentPath {
        path: ".github/workflows/passes.yml",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261129-1827)",
    },
    AbsentPath {
        path: ".github/workflows/queue.yml",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2013)",
    },
    AbsentPath {
        path: ".github/workflows/ratchet-review.yml",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-1448)",
    },
    AbsentPath {
        path: "apps/viewer-core/tests",
        cited_in: CitedIn::Records,
        reason: "planned snapshots of the core (ADR-20261217-0002, point 5)",
    },
    AbsentPath {
        path: "bazel/measure.sh",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2121)",
    },
    AbsentPath {
        path: "crates/a",
        cited_in: CitedIn::Everywhere,
        reason: "the made-up crate of examples and tests",
    },
    AbsentPath {
        path: "crates/demo",
        cited_in: CitedIn::Everywhere,
        reason: "the made-up crate of tidy's fixtures",
    },
    AbsentPath {
        path: "crates/fabric",
        cited_in: CitedIn::Records,
        reason: "built in M7 (ADR-0040)",
    },
    AbsentPath {
        path: "crates/gpui",
        cited_in: CitedIn::Records,
        reason: "a crate of gpui's repository",
    },
    AbsentPath {
        path: "crates/new.rs",
        cited_in: CitedIn::Records,
        reason: "an untracked file of a scratch repository",
    },
    AbsentPath {
        path: "crates/solver/src/ffi",
        cited_in: CitedIn::Records,
        reason: "the made-up module of an example in ADR-0022",
    },
    AbsentPath {
        path: "crates/solver/src/io",
        cited_in: CitedIn::Records,
        reason: "the made-up module of an example in ADR-0022",
    },
    AbsentPath {
        path: "docs/CMDLINE.md",
        cited_in: CitedIn::Everywhere,
        reason: "a document of cargo-gamma's repository",
    },
    AbsentPath {
        path: "docs/CONFIG.md",
        cited_in: CitedIn::Everywhere,
        reason: "a document of cargo-gamma's repository",
    },
    AbsentPath {
        path: "docs/DESIGN.md",
        cited_in: CitedIn::Everywhere,
        reason: "a document of cargo-gamma's repository",
    },
    AbsentPath {
        path: "docs/RULES.md",
        cited_in: CitedIn::Everywhere,
        reason: "no longer committed (ADR-20261201-1517): `rules-doc` refuses it",
    },
    AbsentPath {
        path: "docs/bazel.md",
        cited_in: CitedIn::Records,
        reason: "a document of the build host's repository",
    },
    AbsentPath {
        path: "docs/design/index",
        cited_in: CitedIn::Records,
        reason: "an alternative that ADR-20261201-1517 turned down",
    },
    AbsentPath { path: "docs/learnings", cited_in: CitedIn::Records, reason: "retired (ADR-0021)" },
    AbsentPath {
        path: "docs/metrics",
        cited_in: CitedIn::Records,
        reason: "planned with the runner (ADR-0012)",
    },
    AbsentPath {
        path: "lints/src/build.rs",
        cited_in: CitedIn::Records,
        reason: "the made-up build script of an example in ADR-20261205-1758",
    },
    AbsentPath {
        path: "lints/src/generated_indirection.rs",
        cited_in: CitedIn::Records,
        reason: "removed with its lint (ADR-20261223-0701)",
    },
    AbsentPath {
        path: "lints/target",
        cited_in: CitedIn::Everywhere,
        reason: "the lint library's build output",
    },
    AbsentPath {
        path: "lints/ui/generated_indirection.rs",
        cited_in: CitedIn::Records,
        reason: "removed with its lint (ADR-20261223-0701)",
    },
    AbsentPath {
        path: "lints/ui/generated_indirection_test.rs",
        cited_in: CitedIn::Records,
        reason: "removed with its lint (ADR-20261223-0701)",
    },
    AbsentPath {
        path: "xtask/agent-token.sh",
        cited_in: CitedIn::Everywhere,
        reason: "now the crate `xtask/agent-token` (ADR-20261206-1451)",
    },
    AbsentPath {
        path: "xtask/src/deny.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2121)",
    },
    AbsentPath {
        path: "xtask/src/json.rs",
        cited_in: CitedIn::Records,
        reason: "now `task-model/src/json.rs` (ADR-20261207-0532)",
    },
    AbsentPath {
        path: "xtask/src/queue.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2013)",
    },
    AbsentPath {
        path: "xtask/src/queue/requeue.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261205-1116)",
    },
    AbsentPath {
        path: "xtask/src/queue/shape.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2013)",
    },
    AbsentPath {
        path: "xtask/src/ratchet/carry.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261205-1116)",
    },
    AbsentPath {
        path: "xtask/src/ratchet/mutants.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261205-1116)",
    },
    AbsentPath {
        path: "xtask/src/tidy/macro_match.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261223-0701)",
    },
    AbsentPath {
        path: "xtask/src/tidy/naming.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261223-0701)",
    },
    AbsentPath {
        path: "xtask/tests/ci_gate_recipes.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261222-2121)",
    },
    AbsentPath {
        path: "xtask/tests/style_guide_examples.rs",
        cited_in: CitedIn::Records,
        reason: "removed (ADR-20261223-0701)",
    },
];

/// The names that a record below `docs/` may cite though no rule or command has them: tidy's rule
/// for learnings, which ADR-0021 retired, the command that ADR-20261206-1451 turned down, the
/// commands `deny`, `test` and `way-out`, which ADR-20261222-2121 deleted, and the rules and the
/// command that ADR-20261223-0701 removed.
const RECORDED_NAMES: [&str; 11] = [
    "abbreviation",
    "agent-token",
    "comment-sentence",
    "deny",
    "doc-tag",
    "ignore-reason",
    "learning-format",
    "planned-task",
    "test",
    "ui-clippy",
    "way-out",
];

/// What a file may cite, read from the tree that is judged (`cross-ref`).
pub(crate) struct Citable {
    /// Every file and directory, relative to the root with `/` separators.
    paths: BTreeSet<String>,
    /// The paths that the unfinished tasks own, which they may still create.
    planned: Vec<String>,
    /// The tidy rules that the unfinished tasks build, by their acceptance tests: the test
    /// `usize_rule_fires` names the rule `usize`.
    planned_rules: BTreeSet<String>,
    /// The style guide's headings, and the bold leads of its paragraphs, without the full stop.
    sections: Vec<String>,
    /// The ids of tidy's rules, from the snapshots in `xtask/fixtures/tidy/`, one per rule.
    rules: BTreeSet<String>,
    /// The commands that `xtask/src/main.rs` dispatches.
    commands: BTreeSet<String>,
}

impl Citable {
    /// Reads what the tree at `root`, whose files are `files`, holds.
    ///
    /// # Errors
    ///
    /// When the style guide, `xtask/src/main.rs` or a plan is there and cannot be read.
    pub(crate) fn of_tree(root: &Path, files: &[PathBuf]) -> io::Result<Self> {
        let read = |relative: &str| {
            let path = root.join(relative);
            if path.is_file() { fs::read_to_string(path) } else { Ok(String::new()) }
        };
        let mut paths = BTreeSet::new();
        let mut rules = BTreeSet::new();
        for file in files {
            let above = file.ancestors().filter(|path| !path.as_os_str().is_empty());
            paths.extend(above.map(|path| path.display().to_string()));
            if file.parent() == Some(Path::new("xtask/fixtures/tidy"))
                && file.extension().is_some_and(|extension| extension == "snapshot")
            {
                rules.extend(file.file_stem().map(|stem| stem.to_string_lossy().into_owned()));
            }
        }
        // A tree without plans, such as a scratch one, plans nothing.
        let has_plans = root.join("docs/exec-plans/active").is_dir();
        let tasks = if has_plans { plan::load(root)?.0 } else { Vec::new() };
        let (mut planned, mut planned_rules) = (Vec::new(), BTreeSet::new());
        for task in tasks.into_iter().filter(|task| !task.passes) {
            planned.extend(task.owner_paths);
            planned_rules.extend(task.acceptance.iter().filter_map(|test| tested_rule(test)));
        }
        let citable = Self {
            paths,
            planned,
            planned_rules,
            sections: sections_of(&read(super::STYLE_GUIDE)?),
            rules,
            commands: commands_of(&read("xtask/src/main.rs")?),
        };
        assert!(files.is_empty() || !citable.paths.is_empty(), "a file is a path");
        Ok(citable)
    }

    /// True if `path`, which `relative` cites, is in the tree, is one that an open task may
    /// create and a document names, or has a row in [`ABSENT_PATHS`] for that file.
    fn holds_path(&self, relative: &Path, path: &str) -> bool {
        assert!(!path.is_empty(), "a citation names a path");
        let is_record = relative.starts_with("docs");
        let cited = Path::new(path);
        let is_planned = is_record && self.planned.iter().any(|owned| cited.starts_with(owned));
        let is_listed = ABSENT_PATHS.iter().any(|row| {
            assert!(!row.reason.is_empty(), "a row says why: {}", row.path);
            cited.starts_with(row.path) && (row.cited_in == CitedIn::Everywhere || is_record)
        });
        self.paths.contains(path) || is_planned || is_listed
    }

    /// True if `text` starts with the name of a section of the style guide, as a whole.
    fn starts_with_section(&self, text: &str) -> bool {
        self.sections.iter().any(|section| {
            let after = text.strip_prefix(section.as_str());
            after.is_some_and(|rest| !rest.starts_with(|next: char| next.is_alphanumeric()))
        })
    }

    /// True if `error[<identifier>]` is printed by a tool of this repository or by rustc: a tidy
    /// rule, a check of the ratchet, an xtask command that prints its own name, or `E0308`.
    fn prints_error(&self, identifier: &str) -> bool {
        let digits = identifier.strip_prefix('E').unwrap_or_default();
        let is_rustc = digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit());
        let is_ratchet = identifier.starts_with("ratchet-");
        let is_known = self.rules.contains(identifier) || self.commands.contains(identifier);
        is_rustc || is_ratchet || is_known
    }
}

/// The tidy rule whose firing the acceptance test `test` checks: `xtask::tidy::a::b_c_rule_fires`
/// checks `b-c`. Only the part after the last `::` is checked: `None` means that this part is not
/// `<rule>_rule_fires`, and what stands before it is not read.
fn tested_rule(test: &str) -> Option<String> {
    let name = test.rsplit("::").next().unwrap_or_default();
    let rule = name.strip_suffix("_rule_fires")?.replace('_', "-");
    (!rule.is_empty() && leading_word(&rule) == rule).then_some(rule)
}

/// The section names of the style guide `text`: its headings, and the bold leads of its
/// paragraphs, such as `**How rules are enforced.**`, without the full stop.
fn sections_of(text: &str) -> Vec<String> {
    let mut sections = Vec::new();
    for line in text.lines() {
        let lead = line.strip_prefix("**").and_then(|rest| rest.split_once("**"));
        if line.starts_with('#') {
            sections.push(line.trim_start_matches('#').trim().to_owned());
        } else if let Some((name, _)) = lead {
            sections.push(name.trim_end_matches(['.', ':']).to_owned());
        } else {
            // Prose names no section.
        }
    }
    sections.retain(|section| !section.is_empty());
    assert!(sections.len() <= text.lines().count(), "a line names one section at most");
    sections
}

/// The commands that `main`, the text of `xtask/src/main.rs`, dispatches: the first word of each
/// match arm that starts with `["<word>"`.
fn commands_of(main: &str) -> BTreeSet<String> {
    let commands: BTreeSet<String> = main
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("[\"")?.split_once('"'))
        .map(|(command, _)| command.to_owned())
        .collect();
    assert!(commands.len() <= main.lines().count(), "a line dispatches one command at most");
    commands
}

/// A run of prose that is read as one text: a paragraph of a document, a block of comments or
/// a string literal. A citation may wrap from one of its lines to the next.
struct Passage {
    /// The lines, joined with spaces.
    text: String,
    /// The offset in `text` at which each line starts, with the line's number.
    starts: Vec<(usize, u32)>,
    /// True for a string literal, whose `error[..]` is output and cites nothing.
    is_literal: bool,
}

impl Passage {
    /// The passage of `lines`, each with its number.
    fn of_lines<'text>(lines: impl IntoIterator<Item = (u32, &'text str)>) -> Self {
        let mut passage = Self { text: String::new(), starts: Vec::new(), is_literal: false };
        for (number, line) in lines {
            assert!(number > 0, "lines count from 1");
            passage.starts.push((passage.text.len(), number));
            passage.text.push_str(line.trim());
            passage.text.push(' ');
        }
        assert!(passage.starts.is_sorted(), "the lines are in order");
        passage
    }

    /// The number of the line that holds the byte at `offset`.
    fn line_at(&self, offset: usize) -> u32 {
        assert!(offset <= self.text.len(), "the offset is in the passage");
        let started = self.starts.partition_point(|&(start, _)| start <= offset);
        let line = started.checked_sub(1).and_then(|index| self.starts.get(index));
        line.map(|&(_, number)| number).expect("the first line starts at offset 0")
    }

    /// The code spans, each with its offset and its text: what lies between two runs of
    /// backticks of one length, as `CommonMark` pairs them in one paragraph. An unpaired run opens
    /// nothing. Known limit: list items and table rows without a blank line between them are one
    /// passage here, and an escaped backtick counts, so a stray one shifts the pairs after it.
    fn code_spans(&self) -> Vec<(usize, &str)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (offset, _) in self.text.match_indices('`') {
            match runs.last_mut() {
                Some((start, length)) if *start + *length == offset => *length += 1,
                _ => runs.push((offset, 1)),
            }
        }
        let mut spans = Vec::new();
        let mut resume = 0;
        for (index, &(start, length)) in runs.iter().enumerate() {
            if index < resume {
                continue;
            }
            let after = runs.iter().enumerate().skip(index + 1);
            let mut closing = after.filter(|(_, run)| run.1 == length);
            if let Some((closer, &(end, _))) = closing.next() {
                spans.push((start + length, &self.text[start + length..end]));
                resume = closer + 1;
            }
        }
        assert!(spans.len() <= runs.len(), "each span has a run that opens it");
        spans
    }
}

/// The paragraphs of the Markdown document `text`, split at blank lines.
fn paragraphs(text: &str) -> Vec<Passage> {
    let numbered: Vec<(u32, &str)> = (1_u32..).zip(text.lines()).collect();
    let passages: Vec<Passage> = numbered
        .split(|(_, line)| line.trim().is_empty())
        .filter(|lines| !lines.is_empty())
        .map(|lines| Passage::of_lines(lines.iter().copied()))
        .collect();
    assert!(passages.len() <= numbered.len(), "a paragraph has a line");
    passages
}

/// The passages of the Rust source `text` at `relative`: its blocks of line comments and, unless
/// it is test code, its string literals outside attributes and test modules. A test's literals
/// are its inputs, not citations.
fn source_passages(relative: &Path, text: &str) -> Vec<Passage> {
    let mut passages: Vec<Passage> =
        super::text::comment_passages(text).into_iter().map(Passage::of_lines).collect();
    let is_test =
        |part: Component<'_>| part.as_os_str() == "tests" || part.as_os_str() == "tests.rs";
    // A path or a rule is cited in backticks, a section by the guide's name and a command by
    // xtask's, so a text without any of the three cites nothing and is not lexed.
    let may_cite = ["`", "TIGER_STYLE.md", "xtask"].iter().any(|mark| text.contains(mark));
    if !may_cite || relative.components().any(is_test) {
        return passages;
    }
    for (line, value) in super::tokens::message_literals(text) {
        let mut passage = Passage::of_lines([(line, value.as_str())]);
        passage.is_literal = true;
        passages.push(passage);
    }
    passages
}

/// The rule `cross-ref`: every repository path, section of the style guide, rule id and xtask
/// command that `text`, the file at `relative`, cites is in `citable` (ADR-0033, point 10).
/// Reads Rust sources and Markdown; any other file yields nothing.
pub(crate) fn check_cross_refs(relative: &Path, text: &str, citable: &Citable) -> Vec<Violation> {
    let extension = relative.extension().map_or_default(|extension| extension.to_string_lossy());
    let passages = match extension.as_ref() {
        "rs" => source_passages(relative, text),
        "md" => paragraphs(text),
        _ => return Vec::new(),
    };
    let mut violations = Vec::new();
    for passage in &passages {
        let mut problems = path_problems(relative, passage, citable);
        problems.extend(name_problems(relative, passage, citable));
        for (offset, problem) in problems {
            let message = format!("{problem} (ADR-0033, point 10)");
            violations.push(Violation::new(relative, passage.line_at(offset), CROSS_REF, message));
        }
    }
    violations.sort_by_key(|violation| violation.line);
    assert!(violations.iter().all(|violation| violation.line > 0), "each names its line");
    violations
}

/// The rule that a citation names something that exists.
const CROSS_REF: &str = "cross-ref";

/// The paths that `passage` of the file at `relative` cites and `citable` does not hold, each
/// with its offset: a code span without spaces whose first component is a directory at the
/// root, and in a document the target of a link, relative to the document.
fn path_problems(relative: &Path, passage: &Passage, citable: &Citable) -> Vec<(usize, String)> {
    let mut problems = Vec::new();
    for (offset, span) in passage.code_spans() {
        let Some(path) = cited_path(span) else {
            continue;
        };
        let (first, _) = path.split_once('/').unwrap_or((path.as_str(), ""));
        let is_repository = span.contains('/') && citable.paths.contains(first);
        if is_repository && !citable.holds_path(relative, &path) {
            problems.push((offset, missing_path(&path)));
        }
    }
    let is_document = relative.extension().is_some_and(|extension| extension == "md");
    let links = passage.text.match_indices("](").filter(|_| is_document);
    for (offset, opening) in links {
        let rest = &passage.text[offset + opening.len()..];
        let target = rest.split([')', ' ']).next().unwrap_or_default();
        let file = target.split('#').next().unwrap_or_default();
        if file.is_empty() || file.contains(':') || file.contains(['<', '`']) {
            continue;
        }
        let directory = relative.parent().unwrap_or_else(|| Path::new(""));
        let is_held = joined(directory, file)
            .is_some_and(|path| path.is_empty() || citable.holds_path(relative, &path));
        if !is_held {
            problems.push((offset, missing_path(file)));
        }
    }
    problems
}

/// What is wrong with a citation of `path`, which is not in the tree, and how to fix it.
fn missing_path(path: &str) -> String {
    format!(
        "`{path}` is not in the tree; cite a file or directory that exists. A record may cite one \
         that is gone, and any file one that a tool makes, with a row in `ABSENT_PATHS` in \
         xtask/src/tidy/docs.rs"
    )
}

/// The path that the code span `span` cites, without its line number, its anchor and what follows
/// a placeholder: `crates/*/src` cites `crates`. `None` for a span that is no path.
fn cited_path(span: &str) -> Option<String> {
    if span.is_empty() || span.starts_with('/') || span.contains(char::is_whitespace) {
        return None;
    }
    let path = span.split(['#', ':']).next().unwrap_or_default();
    let is_placeholder = |part: &&str| {
        let is_pattern = part.contains(['<', '>', '*', '{', '}', '$', '[', ']', '\\', '…']);
        is_pattern || part.contains("..") || part.starts_with("NNNN") || part.starts_with("YYYY")
    };
    let known: Vec<&str> = path
        .split('/')
        .take_while(|part| !is_placeholder(part))
        .filter(|part| !part.is_empty())
        .collect();
    assert!(known.len() <= path.len() + 1, "a part takes a byte or a separator");
    (!known.is_empty()).then(|| known.join("/"))
}

/// The path of `target` from `directory`, relative to the root, with each `..` resolved, or `None`
/// if it leaves the root.
fn joined(directory: &Path, target: &str) -> Option<String> {
    let mut parts: Vec<String> = directory
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let _: String = parts.pop()?;
            }
            name => parts.push(name.to_owned()),
        }
    }
    assert!(!parts.iter().any(|part| part == ".."), "every `..` is resolved");
    Some(parts.join("/"))
}

/// The sections, rule ids and commands that `passage` cites and `citable` does not hold, each
/// with its offset. A tree without rules or commands of its own has none to compare with.
fn name_problems(relative: &Path, passage: &Passage, citable: &Citable) -> Vec<(usize, String)> {
    let text = passage.text.as_str();
    let mut problems = Vec::new();
    let is_record = relative.starts_with("docs");
    let is_recorded = |name: &str| is_record && RECORDED_NAMES.contains(&name);
    for (offset, found) in text.match_indices("TIGER_STYLE.md") {
        let Some(section) = cited_section(&text[offset + found.len()..]) else {
            continue;
        };
        let is_name = section.starts_with(char::is_uppercase) && !section.starts_with("ADR-");
        if is_name && !citable.starts_with_section(section) {
            let ends = ['.', ',', ';', ':', ')', '`', '"', '”'];
            let name = section.split(ends).next().unwrap_or_default();
            problems.push((
                offset,
                format!("docs/TIGER_STYLE.md has no section `{name}`; name one of its headings"),
            ));
        }
    }
    if !citable.commands.is_empty() {
        for (offset, found) in text.match_indices("cargo xtask ") {
            let command = leading_word(&text[offset + found.len()..]);
            if !command.is_empty() && !citable.commands.contains(command) && !is_recorded(command) {
                problems.push((
                    offset,
                    format!(
                        "xtask/src/main.rs dispatches no command `{command}`; cite one that \
                         `cargo xtask` lists, or put `cargo xtask` alone in backticks"
                    ),
                ));
            }
        }
    }
    if citable.rules.is_empty() {
        return problems;
    }
    let is_planned = |rule: &str| is_record && citable.planned_rules.contains(rule);
    for (offset, rule) in cited_rules(text) {
        if !citable.rules.contains(rule) && !is_recorded(rule) && !is_planned(rule) {
            problems.push((offset, missing_rule(rule)));
        }
    }
    for (offset, found) in text.match_indices("error[").filter(|_| !passage.is_literal) {
        let rule = text[offset + found.len()..].split(']').next().unwrap_or_default();
        let is_name = rule.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        if is_name && !rule.is_empty() && !citable.prints_error(rule) {
            problems.push((offset, missing_rule(rule)));
        }
    }
    problems
}

/// What a citation names of the style guide, if `after`, the text after the guide's file name,
/// goes on with a comma or a possessive: `, Naming`, `, "Naming"` and `'s "Naming"` name
/// `Naming`. The name is the start of the text returned.
fn cited_section(after: &str) -> Option<&str> {
    let rest = after.trim_start_matches('`');
    let section = rest.strip_prefix(", ").or_else(|| rest.strip_prefix("'s "))?;
    let name = section.strip_prefix(['"', '“']).unwrap_or(section);
    assert!(after.ends_with(name), "the name is the rest of the text");
    Some(name)
}

/// The rule ids that `text` cites, each with its offset: the code span after the words tidy rule,
/// in any case, and each code span of the list after the words tidy rules.
fn cited_rules(text: &str) -> Vec<(usize, &str)> {
    let lower = text.to_ascii_lowercase();
    let mut rules = Vec::new();
    for (offset, found) in lower.match_indices("tidy rule `") {
        rules.push((offset, leading_word(&text[offset + found.len()..])));
    }
    for (offset, found) in lower.match_indices("tidy rules `") {
        // The odd pieces lie between two backticks, and the even ones after them join the list.
        let list = text[offset + found.len()..].split('`').collect::<Vec<&str>>();
        for (index, pair) in list.chunks(2).enumerate() {
            let is_joined =
                |joint: &&str| [", ", " and ", ", and ", " or ", ", or "].contains(joint);
            let before = index.checked_sub(1).and_then(|previous| list.get(previous * 2 + 1));
            if index > 0 && !before.is_some_and(is_joined) {
                break;
            }
            rules.extend(pair.first().map(|rule| (offset, leading_word(rule))));
        }
    }
    rules.retain(|(_, rule)| !rule.is_empty());
    let is_after = |&(offset, rule): &(usize, &str)| text[offset..].contains(rule);
    assert!(rules.iter().all(is_after), "each rule follows the words that cite it");
    rules
}

/// What is wrong with a citation of `rule`, which is no registered tidy rule.
fn missing_rule(rule: &str) -> String {
    format!(
        "no tidy rule is called `{rule}`; `cargo xtask rules` lists them. A file below `docs/` \
         may cite a planned one after the words tidy rule, if an acceptance test of an \
         unfinished task ends in `{}_rule_fires`",
        rule.replace('-', "_")
    )
}

/// The lower-case letters, digits and dashes that `text` starts with.
fn leading_word(text: &str) -> &str {
    let is_word = |next: char| next.is_ascii_lowercase() || next.is_ascii_digit() || next == '-';
    let end = text.find(|next: char| !is_word(next)).unwrap_or(text.len());
    assert!(text.is_char_boundary(end), "the word ends at a character");
    &text[..end]
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        ABSENT_PATHS, Citable, adr_file_names, check_adr, check_adr_number, check_cross_refs,
    };
    use crate::tidy::scratch::Scratch;
    use crate::tidy::{entries_of, tree_files};

    fn rules(violations: &[super::Violation]) -> Vec<&'static str> {
        violations.iter().map(|violation| violation.rule).collect()
    }

    /// The lines of `cross-ref`'s reports on `text` at `relative`, in a tree with a file, a style
    /// guide, one command, one rule and one open task.
    fn cross_ref_lines(relative: &str, text: &str) -> Vec<u32> {
        let tree = Scratch::new("cross-ref");
        tree.write("docs/a.md", "# A\n");
        tree.write(
            "docs/TIGER_STYLE.md",
            "## Safety\n\n**How it works.** Prose.\n### Off, by one\n",
        );
        tree.write("xtask/src/main.rs", "    match words {\n        [\"tidy\", rest @ ..] => {}\n");
        tree.write("xtask/fixtures/tidy/usize.snapshot", "rule Source\n");
        tree.write("docs/exec-plans/active/p/plan.md", "### next\n");
        let task = "{\"tasks\": [{\"id\": \"next\", \"title\": \"T\", \"depends_on\": [], \
                    \"owner_paths\": [\"xtask/new\"], \
                    \"acceptance\": [\"x::soon_built_rule_fires\"], \"passes\": false}]}";
        tree.write("docs/exec-plans/active/p/tasks.json", task);
        let files = tree_files(tree.root()).unwrap();
        let citable = Citable::of_tree(tree.root(), &files).unwrap();
        let violations = check_cross_refs(Path::new(relative), text, &citable);
        assert!(violations.iter().all(|violation| violation.rule == "cross-ref"), "one rule");
        violations.iter().map(|violation| violation.line).collect()
    }

    // Goal: a path, a link, a section, a rule and a command that the tree does not hold are each
    // reported at their line, in a document, a comment and a message, wrapped ones too, and those
    // that it holds are not. Method: one citation of each kind, first missing, then found.
    #[test]
    fn cross_ref_rule_fires() {
        let none: Vec<u32> = Vec::new();
        let document = |text: &str| cross_ref_lines("docs/b.md", text);
        let missing = [
            "`docs/gone.md`",
            "``docs/gone.md``",
            "`docs/gone.md:3`",
            "`docs/gone/<id>.md`",
            "[a](gone.md)",
            "[a](../gone.md#b)",
            "[a](../../a.md)",
            "`TIGER_STYLE.md`, Gone",
            "TIGER_STYLE.md, Safetynet",
            "`cargo xtask gone`",
            "the tidy rule `gone`",
            "`error[gone]`",
        ];
        for text in missing {
            assert_eq!(document(&format!("# B\n\nOne line, then\n{text}.\n")), [4], "{text}");
        }
        let found = [
            "`docs/a.md`",
            "`docs/`",
            "`docs/*.md`",
            "`docs/a.md:3`",
            "`docs/a.md#top`",
            "`a/gone.md`",
            "`gone.md`",
            "`docs/gone.md and more`",
            "`docs/design/YYYYMMDD-HHMM-a.md`",
            "[a](a.md)",
            "[a](../docs/a.md#b)",
            "[a](#b)",
            "[a](https://a.org/gone.md)",
            "`TIGER_STYLE.md`, Safety",
            "TIGER_STYLE.md, How it works",
            "TIGER_STYLE.md, Off, by one",
            "`TIGER_STYLE.md`, which",
            "`cargo xtask tidy`",
            "`cargo xtask`",
            "`cargo xtask <command>`",
            "the tidy rule `usize`",
            "`error[usize]`",
            "`error[ratchet-class]`",
            "`error[E0308]`",
            "`error[<rule>]`",
        ];
        for text in found {
            // `docs/design/` is not in the scratch tree, so the placeholder's row names `docs/`.
            let cited = text.replace("docs/design/", "docs/");
            assert_eq!(document(&format!("{cited}\n")), none, "{text}");
        }
        assert_eq!(document("TIGER_STYLE.md, Off,\nby one, `docs/a.md`\n"), none, "wrapped");
        assert_eq!(document("Fine.\nTIGER_STYLE.md,\nGone.\n"), [2], "wrapped, at its start");
        let source = |text: &str| cross_ref_lines("xtask/src/a.rs", text);
        assert_eq!(source("/// See\n/// `docs/gone.md`.\nfn a() {}\n"), [2], "a doc comment");
        assert_eq!(source("fn a() {} // `docs/gone.md`\n"), [1], "a trailing comment");
        let message = "fn a() {\n    panic!(\"see `docs/gone.md`\");\n}\n";
        assert_eq!(source(message), [2], "a message, in a macro's arguments");
        let plain = "fn a() {\n    eprintln!(\"run cargo xtask gone\");\n}\n";
        assert_eq!(source(plain), [2], "a command, in a source without a backtick");
        assert_eq!(cross_ref_lines("xtask/tests/a.rs", message), none, "a test's input");
        assert_eq!(source(&format!("#[cfg(test)]\nmod tests {{\n{message}}}\n")), none, "as well");
        assert_eq!(source("fn a() { format!(\"error[gone]\") }\n"), none, "output, no citation");
        assert_eq!(cross_ref_lines("docs/a.txt", "`docs/gone.md`\n"), none, "neither kind of file");
    }

    // Goal: a rule is cited in any case and in a list, and a section in quotes and after a
    // possessive; quoted prose, which starts with a small letter, names no section, and a code
    // span that a list does not join is no rule of it.
    #[test]
    fn cross_ref_reads_each_form_of_a_name() {
        let missing = [
            "Tidy rule `gone`",
            "tidy rules `gone` and `usize`",
            "Tidy rules `usize`, `usize`, and `gone`",
            "tidy rules `usize` or `usize`, `gone`",
            "`TIGER_STYLE.md`, \"Gone\"",
            "`TIGER_STYLE.md`'s \"Gone\"",
            "TIGER_STYLE.md's “Gone”",
            "TIGER_STYLE.md's Gone",
            "`TIGER_STYLE.md`, \"Safetynet\"",
        ];
        for text in missing {
            assert_eq!(cross_ref_lines("docs/b.md", &format!("{text}.\n")), [1], "{text}");
        }
        let found = [
            "Tidy rule `usize`",
            "tidy rules `usize` and `usize`",
            "tidy rules `usize` read `gone`",
            "TIGER_STYLE.md, \"Safety\"",
            "`TIGER_STYLE.md`'s \"How it works\"",
            "`TIGER_STYLE.md`'s \"say what you mean\"",
            "`TIGER_STYLE.md`'s rule",
        ];
        for text in found {
            let lines = cross_ref_lines("docs/b.md", &format!("{text}.\n"));
            assert_eq!(lines, [0; 0], "{text}");
        }
    }

    // Goal: a rule that an unfinished task builds, as its acceptance test `<rule>_rule_fires`
    // says, is cited by documents only, in each form; a rule that no test names is reported.
    #[test]
    fn cross_ref_knows_the_planned_rules() {
        let none: Vec<u32> = Vec::new();
        let planned = ["Tidy rule `soon-built`.\n", "tidy rules `usize` and `soon-built`\n"];
        for text in planned {
            assert_eq!(cross_ref_lines("docs/b.md", text), none, "{text}");
            assert_eq!(cross_ref_lines("bazel/a.md", text), [1], "not below docs/: {text}");
        }
        assert_eq!(cross_ref_lines("xtask/src/a.rs", "// Tidy rule `soon-built`.\n"), [1], "code");
        assert_eq!(cross_ref_lines("docs/b.md", "Tidy rule `soon`.\n"), [1], "in no test");
    }

    // Goal: a name in a plan whose part after the last `::` is not `<rule>_rule_fires` plans no
    // rule, and does not stop tidy: that part holds a single colon, a space or a capital, or
    // names no rule. Only that part is checked, not the path before it.
    #[test]
    fn only_a_rule_test_plans_a_rule() {
        assert_eq!(super::tested_rule("xtask::tidy::a::b_c_rule_fires"), Some("b-c".to_owned()));
        let others = ["xtask:foo_rule_fires", "x::a b_rule_fires", "x::Foo_rule_fires"];
        for name in others.into_iter().chain(["x::_rule_fires", "x::foo", ""]) {
            assert_eq!(super::tested_rule(name), None, "{name}");
        }
    }

    // Goal: a path that an open task may create is cited by documents only; a path of the table is
    // cited by the files its row names; and the rows are sorted, each once, with a reason.
    #[test]
    fn cross_ref_knows_the_absent_paths() {
        let none: Vec<u32> = Vec::new();
        assert_eq!(cross_ref_lines("docs/b.md", "`xtask/new/a.rs`\n"), none, "an open task's");
        assert_eq!(cross_ref_lines("xtask/src/a.rs", "// `xtask/new/a.rs`.\n"), [1], "in code");
        assert_eq!(cross_ref_lines("docs/b.md", "`docs/learnings/a.md`\n"), none, "a record");
        assert_eq!(cross_ref_lines("xtask/src/a.rs", "// `docs/learnings/`.\n"), [1], "in code");
        assert_eq!(cross_ref_lines("xtask/src/a.rs", "// `docs/RULES.md`.\n"), none, "anywhere");
        assert_eq!(cross_ref_lines("docs/b.md", "tidy rule `learning-format`\n"), none, "retired");
        assert_eq!(cross_ref_lines("bazel/a.md", "tidy rule `learning-format`\n"), [1], "not here");
        let is_ordered = ABSENT_PATHS.is_sorted_by(|left, right| left.path < right.path);
        assert!(is_ordered, "the rows are sorted by path, each once");
        assert!(ABSENT_PATHS.iter().all(|row| !row.reason.is_empty()), "each row says why");
    }

    // Goal: two ADR files with the same number, of either kind, are both reported, each naming
    // the other, because git merges them without a conflict. A number that is used once passes.
    #[test]
    fn adr_numbers_are_unique() {
        let names = [
            "docs/design/0001-first.md",
            "docs/design/0002-clash.md",
            "docs/decisions/0002-second.md",
        ]
        .map(str::to_owned);
        let first = Path::new("docs/design/0001-first.md");
        assert_eq!(check_adr_number(first, "# ADR-0001: A title\n", &names), Vec::new());
        let text = "# ADR-0002: A title\n";
        let clash = check_adr_number(Path::new("docs/design/0002-clash.md"), text, &names);
        assert_eq!(rules(&clash), ["adr-number"]);
        assert!(clash[0].to_string().contains("`docs/decisions/0002-second.md`"), "{}", clash[0]);
        let second = check_adr_number(Path::new("docs/decisions/0002-second.md"), text, &names);
        assert_eq!(rules(&second), ["adr-number"]);
        assert!(second[0].to_string().contains("`docs/design/0002-clash.md`"), "both are reported");
        let copied =
            ["docs/design/0002-clash.md", "docs/decisions/0002-clash.md"].map(str::to_owned);
        let both = check_adr_number(Path::new("docs/design/0002-clash.md"), text, &copied);
        assert_eq!(rules(&both), ["adr-number"], "one file in both directories clashes");
    }

    // Goal: the title repeats the number of the file name, so that an ADR cannot be renumbered
    // by renaming its file alone. A missing or malformed title is reported too.
    #[test]
    fn adr_title_repeats_the_file_number() {
        let names = ["docs/design/0003-renamed.md".to_owned()];
        let path = Path::new("docs/design/0003-renamed.md");
        let fired = |text: &str| rules(&check_adr_number(path, text, &names));
        assert_eq!(fired("# ADR-0003: A title\n"), Vec::<&str>::new());
        assert_eq!(fired("<!-- a comment -->\n# ADR-0003: A title\n"), Vec::<&str>::new());
        assert_eq!(fired("# ADR-0002: The old number\n"), ["adr-number"]);
        assert_eq!(fired("# ADR-0003 without a colon\n"), ["adr-number"]);
        assert_eq!(fired("## ADR-0003: Not the title\n"), ["adr-number"]);
        assert_eq!(fired("- Status: Accepted\n"), ["adr-number"]);
    }

    // Goal: a stamp clashes only with the same minute, never with a legacy number that shares its
    // first digits, and the title repeats the whole stamp.
    #[test]
    fn adr_stamps_are_unique() {
        let names =
            ["2026-old.md", "20261128-1903-a.md", "20261128-1903-b.md", "20261128-1904-c.md"]
                .map(|name| format!("docs/design/{name}"));
        // The titles are built at run time, so that this file cites no missing ADR itself.
        let check = |name: &str, adr_id: &str| {
            let text = format!("# ADR-{adr_id}: A title\n");
            check_adr_number(&Path::new("docs/design").join(name), &text, &names)
        };
        assert_eq!(check("2026-old.md", "2026"), Vec::new(), "no prefix match");
        let clash = check("20261128-1903-a.md", "20261128-1903");
        assert_eq!(rules(&clash), ["adr-number"]);
        assert!(clash[0].to_string().contains("`docs/design/20261128-1903-b.md`"), "{}", clash[0]);
        assert_eq!(check("20261128-1904-c.md", "20261128-1904"), Vec::new());
        let moved = check("20261128-1904-c.md", "20261128-1903");
        assert_eq!(rules(&moved), ["adr-number"], "the title has another minute");
        let short = check("20261128-1904-c.md", "20261128");
        assert_eq!(rules(&short), ["adr-number"], "the title has no time");
    }

    // Goal: the ADR paths come from the tree, sorted, without the indexes. The tree has no
    // technical ADR yet; the scratch trees of `adr::rules` and `tidy`'s workspace tests cover
    // `docs/decisions/`.
    #[test]
    fn adr_file_names_are_listed() {
        let names = adr_file_names(&crate::workspace_root()).unwrap();
        assert!(names.contains(&"docs/design/0000-architecture-decision-records.md".to_owned()));
        assert!(!names.iter().any(|name| name.ends_with("README.md")), "an index is no ADR");
        assert!(names.is_sorted(), "the names are sorted");
        let own = check_adr_number(
            Path::new("docs/design/0000-architecture-decision-records.md"),
            "# ADR-0000: Record decisions as ADRs\n",
            &names,
        );
        assert_eq!(own, Vec::new(), "no ADR in this repository shares number 0000");
    }

    // Goal: an ADR must have every section, and a status line, which it needs no longer, must
    // be well formed. No index is read (ADR-20261201-1517).
    #[test]
    fn adr_rules_fire() {
        let sections = "## Context\n## Decision\n## Enforcement\n## Consequences\n\
                        ## Alternatives considered\n## Evidence\n";
        let good = format!("# ADR-0001: x\n\n- Date: 2026-11-29\n\n{sections}");
        let path = Path::new("docs/design/0001-x.md");
        assert_eq!(rules(&check_adr(path, &good)), Vec::<&str>::new());
        let superseded = good.replace("- Date:", "- Status: Superseded by ADR-0002\n- Date:");
        assert_eq!(rules(&check_adr(path, &superseded)), Vec::<&str>::new());
        let bad = "# ADR-0002: y\n\n- Status: Maybe\n## Context\n";
        let violations = check_adr(Path::new("docs/design/0002-y.md"), bad);
        assert_eq!(rules(&violations)[..1], ["adr-status"]);
        assert_eq!(violations.len(), 6, "status and five missing sections");
        let forms = ["- **Status:** Accepted", "* Status: Accepted", "+ Status: Proposed"];
        let others = [
            "  - Status: Accepted",
            "- status: Accepted",
            "* Status: Superseded by ADR-0002",
            "- - Status: A",
            "- Status: Accepted",
            "- Status: Proposed",
            "- Status: Deprecated",
        ];
        for form in forms.into_iter().chain(others) {
            let malformed = good.replace("- Date:", &format!("{form}\n- Date:"));
            assert_eq!(rules(&check_adr(path, &malformed)), ["adr-status"], "{form}");
        }
    }

    // Goal: well-formed `Changed` lines in the header pass, one per edit; one in another form,
    // without its bullet, with a key such as `Changes`, with a field missing or malformed, or below
    // the header is reported at its line, with the hint that fits; an item or prose that only
    // mentions a change is no such line.
    #[test]
    fn changed_lines_have_one_form() {
        let path = Path::new("docs/design/0001-x.md");
        let sections = "## Context\n## Decision\n## Enforcement\n## Consequences\n\
                        ## Alternatives considered\n## Evidence\n";
        let with = |lines: &str| format!("# ADR-0001: x\n\n{lines}\n\n{sections}");
        let fired = |text: &str| -> Vec<(&'static str, u32)> {
            check_adr(path, text).iter().map(|found| (found.rule, found.line)).collect()
        };
        let good = "- Changed: 2026-12-22, #1061, ruled by the maintainer: point 4 says so.";
        let second = "- Changed: 2028-02-29, #7, ruled by the review: point 1, and\n  point 2.";
        let others = "- Summary: Changed: no key.\n- Changed files: two.\n- Changed 3 files.\n\
                      Changed: prose.\n- Change: prose.\n- Changes 2026-12-22, by hand.";
        assert_eq!(fired(&with(&format!("{good}\n{second}\n{others}"))), []);
        let fields = [
            "today, #1061, ruled by the maintainer: x",
            "2027-02-29, #1061, ruled by the maintainer: x",
            "2026-1-022, #1061, ruled by the maintainer: x",
            "2026-12-+2, #1061, ruled by the maintainer: x",
            "2026-12-22, 1061, ruled by the maintainer: x",
            "2026-12-22, #<pr>, ruled by the maintainer: x",
            "2026-12-22, #0, ruled by the maintainer: x",
            "2026-12-22, #+61, ruled by the maintainer: x",
            "2026-12-22, #1061: x",
            "2026-12-22, #1061, ruled by : x",
            "2026-12-22, #1061, ruled by the maintainer",
            "2026-12-22, #1061, ruled by the maintainer: ",
        ];
        for value in fields {
            assert_eq!(
                fired(&with(&format!("- Changed: {value}"))),
                [("adr-changed", 3)],
                "{value}"
            );
        }
        let value = "2026-12-22, #1061, ruled by the maintainer: x";
        for key in [
            "Changed:",
            "**Changed:**",
            "- Change:",
            "- Changes:",
            "Change:",
            "- changed:",
            "* Changed:",
            "+ Changed:",
            "  - Changed:",
            "- **Changed:**",
            "- Changed",
        ] {
            assert_eq!(fired(&with(&format!("{key} {value}"))), [("adr-changed", 3)], "{key}");
        }
        let below = format!("{}{good}\n", with("- Summary: S."));
        let violations = check_adr(path, &below);
        assert_eq!(rules(&violations), ["adr-changed"]);
        assert!(violations[0].message.contains("below the header"), "{}", violations[0]);
        let dated = check_adr(path, &with(&good.replace("2026-12-22", "2027-02-29")));
        assert!(dated[0].message.contains("its date is no day"), "{}", dated[0]);
        let numberless = check_adr(path, &with(&good.replace("#1061, ", "")));
        assert!(numberless[0].message.contains("another form"), "{}", numberless[0]);
    }

    // Goal: a `Changed` line that was wrapped before or right after the colon that follows who
    // ruled is reported, with the hint to start what changed on that line.
    #[test]
    fn changed_lines_wrapped_too_early_say_so() {
        let path = Path::new("docs/design/0001-x.md");
        let line = "- Changed: 2026-12-22, #1061, ruled by the maintainer";
        for rest in [":\n  point 4", "\n  : point 4"] {
            let text = format!(
                "# ADR-0001: x\n\n{line}{rest}\n\n## Context\n## Decision\n## Enforcement\n\
                 ## Consequences\n\n## Alternatives considered\n## Evidence\n"
            );
            let violations = check_adr(path, &text);
            assert_eq!(rules(&violations), ["adr-changed"], "{rest:?}");
            let message = &violations[0].message;
            assert!(message.contains("start `<what changed>` on this line"), "{message}");
        }
    }

    // Goal: a document has one H1, on its first line. A title that is missing, late, empty or in
    // another form is reported at the first line, and each further H1 at its own. Lines in code
    // blocks are no headings, and a file with frontmatter is exempt. Method: the lines reported.
    #[test]
    fn markdown_title_rule_fires() {
        let lines = |text: &str| -> Vec<u32> {
            let found = super::check_markdown_title(Path::new("docs/a.md"), text);
            assert_eq!(rules(&found), vec!["markdown-title"; found.len()], "one rule");
            found.iter().map(|violation| violation.line).collect()
        };
        let good = [
            "# A\n",
            "# A\n\n## B\n\n#hashtag\n",
            "<!-- path: docs/a.md -->\n# A\n",
            "---\nname: a\n---\n\nNo title.\n\n# B\n\n# C\n",
            "# A\n\n```sh\n# a comment\n```\n",
            "# A\n\n  ~~~\n# a comment\n```\n# another\n  ~~~~\n",
            "# A\n\n````\n```\n# a comment\n````\n",
            "# A\n\n```\n``` sh\n# a comment\n```\n",
            "# A\n\n```\n# a block that nothing closes\n",
            "# A\n\n    # indented code\n",
            "# A\n\n===\n",
        ];
        for text in good {
            assert_eq!(lines(text), Vec::<u32>::new(), "{text:?}");
        }
        for text in ["", "A\n", "\n# A\n", "## A\n", "#A\n", "# \n", " # A\n", "A\n===\n"] {
            assert_eq!(lines(text), [1], "{text:?}");
        }
        assert_eq!(lines("<!-- path: docs/a.md -->\n\n# A\n"), [2], "after the fixture's path");
        assert_eq!(lines("---\n# A\n"), [1], "a rule is no frontmatter");
        assert_eq!(lines("# A\n\n# B\n\n## C\n\n   # D\n"), [3, 7]);
        assert_eq!(lines("# A\n\n#\n\n#\tB\n"), [3, 5], "an empty heading, and a tab");
        assert_eq!(lines("# A\n\nB\n===\n"), [4], "an underlined heading");
        assert_eq!(lines("# A\n\n```\n```\n# B\n"), [5], "after a code block");
        assert_eq!(lines("# A\n\n``` a ` b\n# B\n"), [4], "a run of backticks in prose");
        assert_eq!(lines("A\n\n# B\n\n# C\n"), [1, 5], "the first H1 is the one to move");
    }

    // Goal: the style guide may hold as many `[review]` tags as the rule allows and not one more,
    // tags before the first section and tags in other documents do not count, and the message
    // names both numbers. Frontmatter exempts the guide from `markdown-title` only. The firing
    // fixture holds one tag more than allowed, so that the ratchet sees any raise as a loosening.
    // Method: search for the first count that fires, so that lowering the number needs no change
    // here.
    #[test]
    fn review_ratchet_rule_fires() {
        let guide = |count: usize| {
            format!(
                "# A\n\n`[review]`: judgement.\n\n## B\n\n{}",
                "- C. `[review]`\n".repeat(count)
            )
        };
        let check = |path: &str, text: &str| super::check_markdown_title(Path::new(path), text);
        let style_guide = "docs/TIGER_STYLE.md";
        let first = (0..1000)
            .find(|&count| !check(style_guide, &guide(count)).is_empty())
            .expect("a guide with too many tags is reported");
        assert!(first > 1, "some tags are allowed");
        let found = check(style_guide, &guide(first));
        assert_eq!(rules(&found), ["review-ratchet"], "one report for the whole guide");
        assert_eq!(found[0].line, 0, "no line is the one too many");
        let numbers = format!("{first} `[review]` tags, and at most {} are allowed", first - 1);
        assert!(found[0].message.starts_with(&numbers), "{}", found[0].message);
        assert_eq!(check("docs/a.md", &guide(first)), Vec::new(), "another document");
        let with_frontmatter = |count: usize| format!("---\nname: a\n---\n\n{}", guide(count));
        assert_eq!(check(style_guide, &with_frontmatter(first)), found, "after frontmatter");
        assert_eq!(check(style_guide, &with_frontmatter(first - 1)), Vec::new(), "allowed there");
        let fixture =
            crate::workspace_root().join("xtask/fixtures/tidy/review-ratchet.fires.fixture");
        let fixture_text =
            std::fs::read_to_string(fixture).expect("the firing fixture is readable");
        let (_, sections) = fixture_text.split_once("\n## ").expect("the fixture has a section");
        let tag_count = sections.matches("`[review]`").count();
        assert_eq!(tag_count, first, "the firing fixture holds one tag more than is allowed");
        let explained = format!("# A\n\n{}\n## B\n", "`[review]`\n".repeat(first));
        assert_eq!(check(style_guide, &explained), Vec::new(), "before the first section");
    }

    // Goal: the glossary defines each term once, in alphabetical order, whatever the case of its
    // letters. A second entry, one out of place, one without a definition and a glossary without
    // entries are each reported, and other documents are not read. Method: the lines reported,
    // and what the messages name.
    #[test]
    fn glossary_defines_each_term_once() {
        let check = |text: &str| {
            let found = super::check_markdown_title(Path::new("docs/glossary.md"), text);
            assert_eq!(rules(&found), vec!["glossary"; found.len()], "one rule");
            found
        };
        let lines = |text: &str| -> Vec<u32> { check(text).iter().map(|one| one.line).collect() };
        let good = "# G\n\nProse.\n\n## block\n\nA.\n\n## block face\n\nB.\n\n## Flux\n\nC.\n";
        assert_eq!(lines(good), Vec::<u32>::new(), "sorted, each once, whatever the case");
        let twice = check("# G\n\n## cell\nA.\n## Cell\nB.\n");
        assert_eq!(twice.len(), 1, "a second entry is one report: {twice:?}");
        assert_eq!(twice[0].line, 5, "the second entry is the one reported");
        assert!(twice[0].message.contains("already defined at line 3"), "{}", twice[0].message);
        assert_eq!(lines("# G\n\n## a\nA.\n## b\nB.\n## a\nA.\n"), [7], "apart, still twice");
        let unsorted = check("# G\n\n## row\nA.\n## block\nB.\n## cell\nC.\n");
        assert_eq!(unsorted.len(), 1, "only the entry out of place: {unsorted:?}");
        assert_eq!(unsorted[0].line, 5, "the entry after a later term");
        assert!(unsorted[0].message.contains("`block` stands after `row`"), "names both");
        assert_eq!(lines("# G\n\n## a\n\n## b\n### c\n\n## d\nD.\n"), [3, 5], "no definition");
        assert_eq!(lines("# G\n\n## a\n"), [3], "no definition at the end");
        assert_eq!(lines("# G\n\nProse.\n"), [0], "no entry");
        let after_frontmatter = "---\nname: g\n---\n\n# G\n\n## b\nB.\n## a\nA.\n";
        assert_eq!(lines(after_frontmatter), [9], "frontmatter exempts from `markdown-title` only");
        let other = super::check_markdown_title(Path::new("docs/a.md"), "# A\n\n## b\n## a\n");
        assert_eq!(other, Vec::new(), "another document");
    }

    // Goal: a directory lists as sorted relative paths, and a missing directory is an error.
    #[test]
    fn directories_list_as_relative_paths() {
        let root = crate::workspace_root();
        let adrs = entries_of(&root, "docs/design").unwrap();
        assert!(adrs.is_sorted(), "paths are sorted");
        assert!(adrs.contains(&Path::new("docs/design/README.md").to_path_buf()));
        assert!(entries_of(&root, "docs/no-such-directory").is_err(), "missing directory");
    }
}

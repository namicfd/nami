//! The workspace rules about ADR IDs and kinds (ADR-20261128-1856, ADR-20261129-0742).
//!
//! Every file in `docs/design/` and `docs/decisions/` is named by a valid ID (`adr-id`), every
//! `ADR-` reference in the repository names an ADR of either kind that exists
//! (`adr-reference`), no technical ADR amends or supersedes a policy ADR (`adr-kind`), and no
//! ADR has a status but `Superseded by` (`adr-in-force`, ADR-20261129-1613).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use super::identifier::{AdrId, Reference, is_slug};
use super::index::{Entry, references};
use super::{Kind, README_NAME};
use crate::tidy;
use crate::tidy::Violation;

/// Agent configuration at the root: checked for references, except the worktrees in it, which
/// are other checkouts.
const AGENT_DIRECTORY: &str = ".claude";

/// Claude Code's worktrees, inside [`AGENT_DIRECTORY`].
const WORKTREES: &str = "worktrees";

/// The extensions of scratch files that quote old text, such as the `pr.diff` that CI writes
/// for cargo-mutants. They are not the repository's, so their references are not checked.
const SCRATCH_EXTENSIONS: [&str; 4] = ["diff", "orig", "patch", "rej"];

/// The directories that cargo-mutants writes its output and logs to, which quote old text too.
const SCRATCH_DIRECTORIES: [&str; 2] = ["mutants.out", "mutants.out.old"];

/// The rule `adr-id`: every file in an ADR directory but its index is named
/// `YYYYMMDD-HHMM-<slug>.md`, after a valid UTC minute, or carries one of the legacy numbers.
///
/// # Errors
///
/// When the directory cannot be read.
pub fn check_file_names(root: &Path) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for path in tidy::adr_directory_entries(root)? {
        let name = path.file_name().map_or_default(|name| name.to_string_lossy().into_owned());
        if name == README_NAME || !root.join(&path).is_file() {
            continue;
        }
        let adr_id = AdrId::of_file_name(&name);
        let problem = match adr_id {
            None => "it is not `YYYYMMDD-HHMM-<slug>.md`, named after a UTC minute",
            Some(parsed) if !parsed.is_assignable() => {
                "its number is no ADR's: numbers ended at 0043, and new ADRs are named after \
                 the UTC minute they are written in"
            }
            Some(_) if !AdrId::slug_of_file_name(&name).is_some_and(is_slug) => {
                "its slug is not lower-case words joined by dashes"
            }
            Some(_) => continue,
        };
        let message = format!(
            "`{name}` is no ADR file name: {problem}; create an ADR with `cargo xtask adr new \
             <slug>`, which names it after the current UTC minute (ADR-20261128-1856)"
        );
        violations.push(Violation::new(&path, 0, "adr-id", message));
    }
    Ok(violations)
}

/// The rule `adr-kind`: no technical ADR amends or supersedes a policy ADR.
///
/// A technical ADR merges without the code owner, so one that changed a policy ADR would change
/// policy without them (ADR-20261129-0742). It amends one when its `- Amends` line, in any case,
/// names it outside parentheses, and supersedes one when the policy ADR's status is
/// `Superseded by` it.
#[must_use]
pub fn check_kinds(entries: &[Entry]) -> Vec<Violation> {
    // One ID in both directories keeps only the later kind here; `adr-number` reports that
    // clash, so this rule need not.
    let kinds: BTreeMap<AdrId, Kind> =
        entries.iter().map(|entry| (entry.identifier, entry.kind)).collect();
    let technical = |adr_id: AdrId| {
        entries.iter().find(|entry| entry.identifier == adr_id && entry.kind == Kind::Technical)
    };
    let mut violations = Vec::new();
    for entry in entries.iter().filter(|entry| entry.kind == Kind::Technical) {
        for amended in entry.amends.iter().filter(|adr_id| kinds.get(adr_id) == Some(&Kind::Policy))
        {
            violations.push(kind_violation(entry, &format!("amends the policy ADR-{amended}")));
        }
    }
    for policy in entries.iter().filter(|entry| entry.kind == Kind::Policy) {
        let Some(successors) = policy.status.strip_prefix("Superseded by") else {
            continue;
        };
        for reference in references(successors) {
            let Reference::WellFormed(successor) = reference else {
                continue;
            };
            if let Some(entry) = technical(successor) {
                let what = format!("supersedes the policy ADR-{}", policy.identifier);
                violations.push(kind_violation(entry, &what));
            }
        }
    }
    assert!(
        violations.iter().all(|violation| violation.rule == "adr-kind"),
        "only this rule is reported"
    );
    violations
}

/// The rule `adr-in-force`: an ADR's only status is `Superseded by`, in its header.
///
/// An ADR has at most one status line, anywhere in the file and in any case or form, and that
/// one is `- Status: Superseded by ADR-<id>` in the header, naming an ADR. The pull request is
/// the proposal and its merge the decision, so an ADR on `main` is in force, and a `Proposed` or
/// `Accepted` line would mislead (ADR-20261129-1613). `adr-kind` and the index read the header's
/// status alone, so a status anywhere else is reported too.
#[must_use]
pub fn check_in_force(entries: &[Entry]) -> Vec<Violation> {
    let mut violations = Vec::new();
    for entry in entries {
        // `in_force_problem` takes the first status line for the header's one, so the lines
        // must come in file order.
        assert!(
            entry.status_lines.is_sorted_by(|(first, _), (second, _)| first < second),
            "an entry's status lines are in file order, each once"
        );
        for (position, (number, line)) in entry.status_lines.iter().enumerate() {
            let Some(problem) = in_force_problem(entry, position, line) else {
                continue;
            };
            let message = format!(
                "`{line}`: {problem}; the only status is `- Status: Superseded by ADR-<id>`, \
                 once in the header, written when a later ADR supersedes this one \
                 (ADR-20261129-1613)"
            );
            violations.push(Violation::new(&entry.path(), *number, "adr-in-force", message));
        }
    }
    violations
}

/// What is wrong with `line`, the status line at `position` among `entry`'s, if anything.
fn in_force_problem(entry: &Entry, position: usize, line: &str) -> Option<&'static str> {
    const SUPERSEDED: &str = "- Status: Superseded by ADR-";
    const SUCCESSOR: &str = "superseded";
    assert!(
        entry.status_lines.get(position).is_some_and(|(_, found)| found == line),
        "`line` is the entry's status line at `position`"
    );
    let status = super::index::status_value(line).expect("each status line has a value");
    // A status whose first word, without punctuation, is `superseded` is a successor in any
    // wording, so that the message for a first status line asks to rewrite it, not drop it.
    let first_word = status
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| c.is_ascii_punctuation()))
        .find(|word| !word.is_empty());
    let is_successor = first_word.is_some_and(|word| word.eq_ignore_ascii_case(SUCCESSOR));
    let named = references(&entry.status)
        .iter()
        .any(|reference| matches!(reference, Reference::WellFormed(_)));
    let in_header = line
        .strip_prefix("- Status: ")
        .is_some_and(|value| !value.trim().is_empty() && entry.status.starts_with(value.trim()));
    let problem = if !is_successor {
        "an ADR on `main` is in force, because its pull request is the proposal and the merge \
         decides it. Delete the line"
    } else if position > 0 {
        "an ADR has one status line at most. Delete this one"
    } else if !line.starts_with(SUPERSEDED) {
        "this rule asks for the one form `- Status: Superseded by ADR-<id>`, which `adr-kind` and \
         the index read: a dash and one space at the start of the line, this case, wording and \
         spacing, without emphasis. Rewrite the line in that form"
    } else if !in_header {
        "a status line below the header is not read by `adr-kind` or the index. Move it into \
         the header"
    } else if !named {
        "it names no ADR. Write the successor's ID"
    } else {
        return None;
    };
    Some(problem)
}

/// The violation of `adr-kind` for the technical ADR `entry`, which does `what` to a policy ADR.
fn kind_violation(entry: &Entry, what: &str) -> Violation {
    assert_eq!(entry.kind, Kind::Technical, "only a technical ADR is misfiled this way");
    let message = format!(
        "this technical ADR {what}, and a decision that changes policy is a policy ADR: move it \
         to {}/, where the code owner approves it, or split the change to the policy ADR into a \
         policy ADR of its own (ADR-20261129-0742)",
        Kind::Policy.directory()
    );
    Violation::new(&entry.path(), 0, "adr-kind", message)
}

/// The rule `adr-reference`: every `ADR-` followed by a digit, in every text file that tidy
/// walks, in `docs/` and in the agent configuration, names an ADR in `ids`.
///
/// # Errors
///
/// When a directory or file cannot be read.
pub fn check_references(root: &Path, ids: &BTreeSet<AdrId>) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for relative in reference_files(root)? {
        let Ok(text) = String::from_utf8(fs::read(root.join(&relative))?) else {
            continue;
        };
        violations.extend(references_in(&relative, &text, ids));
    }
    assert!(
        violations.iter().all(|violation| !violation.path.starts_with("xtask/fixtures")),
        "tidy's fixtures cite missing ADRs on purpose and are never judged"
    );
    Ok(violations)
}

/// The violations of `adr-reference` in one file.
#[must_use]
pub fn references_in(relative: &Path, text: &str, ids: &BTreeSet<AdrId>) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (line, number) in text.lines().zip(1_u32..) {
        for (offset, _) in line.match_indices("ADR-") {
            let after = line.get(offset + "ADR-".len()..).unwrap_or_default();
            let problem = match super::identifier::reference_after(after) {
                None => continue,
                Some(Reference::WellFormed(adr_id)) if ids.contains(&adr_id) => continue,
                Some(Reference::WellFormed(adr_id)) => format!(
                    "`ADR-{adr_id}` names no ADR in docs/design/ or docs/decisions/; cite one that \
                     exists. For an ADR of another repository or a closed pull request, drop \
                     the `ADR-` prefix"
                ),
                Some(Reference::Malformed) => {
                    let digits: String = after
                        .chars()
                        .take_while(|character| character.is_ascii_digit() || *character == '-')
                        .collect();
                    format!(
                        "`ADR-{digits}` is no ADR ID; an ID is `YYYYMMDD-HHMM`, or `NNNN` for \
                         ADRs 0000 to 0043"
                    )
                }
            };
            let message = format!("{problem} (ADR-20261128-1856)");
            violations.push(Violation::new(relative, number, "adr-reference", message));
        }
    }
    violations
}

/// The files whose references are checked: what tidy's walk reads, everything below `docs/`,
/// and the agent configuration without its worktrees. Tidy's own fixtures stay out: they cite
/// ADRs that do not exist on purpose.
fn reference_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = tidy::files_below(root, Path::new(""))?;
    files.extend(tidy::files_below(root, Path::new("docs"))?);
    if root.join(AGENT_DIRECTORY).is_dir() {
        for path in tidy::entries_of(root, AGENT_DIRECTORY)? {
            if path.ends_with(WORKTREES) {
                continue;
            }
            if root.join(&path).is_dir() {
                files.extend(tidy::files_below(root, &path)?);
            } else {
                files.push(path);
            }
        }
    }
    files.retain(|file| is_reference_source(file));
    files.sort();
    files.dedup();
    assert!(files.iter().all(|file| file.is_relative()), "paths are relative to the root");
    Ok(files)
}

/// True for a file of the repository, as opposed to a scratch file: its extension is none of
/// [`SCRATCH_EXTENSIONS`], and it lies in none of [`SCRATCH_DIRECTORIES`].
fn is_reference_source(file: &Path) -> bool {
    let extension = file.extension().map_or_default(|extension| extension.to_string_lossy());
    let in_scratch = file
        .components()
        .any(|part| SCRATCH_DIRECTORIES.contains(&part.as_os_str().to_string_lossy().as_ref()));
    !SCRATCH_EXTENSIONS.contains(&extension.as_ref()) && !in_scratch
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use super::{check_file_names, check_in_force, check_kinds, check_references, references_in};
    use crate::adr::Kind;
    use crate::adr::identifier::AdrId;
    use crate::adr::index::entry_of;
    use crate::tidy::Violation;
    use crate::tidy::scratch::Scratch;

    fn rules(violations: &[Violation]) -> Vec<(&'static str, u32)> {
        violations.iter().map(|violation| (violation.rule, violation.line)).collect()
    }

    // Goal: the technical directory's names are checked like the policy directory's, its index
    // is no ADR, and a tree without it passes.
    #[test]
    fn technical_file_names_are_checked() {
        let scratch = Scratch::new("adr-technical-names");
        scratch.write("docs/design/README.md", "");
        assert_eq!(check_file_names(scratch.root()).unwrap(), Vec::new(), "no technical ADRs");
        for name in ["README.md", "0035-scope.md", "notes.md"] {
            scratch.write(&format!("docs/decisions/{name}"), "");
        }
        let violations = check_file_names(scratch.root()).unwrap();
        let named: Vec<String> =
            violations.iter().map(|violation| violation.path.display().to_string()).collect();
        assert_eq!(named, ["docs/decisions/notes.md"]);
    }

    // Goal: a technical ADR that amends a policy ADR outside parentheses, with the `Amends` key
    // in any case, or that a policy ADR names as its successor, is reported; one that
    // amends a technical ADR, or cites a policy ADR as context, passes, and so does a policy
    // ADR that amends either kind.
    #[test]
    fn technical_adrs_never_change_policy() {
        let adr = |number: u32, kind: Kind, header: &str| {
            let text = format!("# ADR-{number:04}: T\n\n{header}\n- Summary: S.\n");
            entry_of(AdrId::Legacy(number), kind, &format!("{number:04}-x.md"), &text)
        };
        let clean = [
            adr(1, Kind::Policy, "- Amends: ADR-0035"),
            adr(2, Kind::Policy, "- Status: Superseded by ADR-0003"),
            adr(3, Kind::Policy, "- Date: 2026-11-29"),
            adr(35, Kind::Technical, "- Amends: ADR-0036 (see ADR-0001)"),
            adr(36, Kind::Technical, "- Status: Superseded by ADR-0035"),
            adr(37, Kind::Technical, "- Context: ADR-0001"),
        ];
        assert_eq!(check_kinds(&clean), Vec::new());
        let misfiled = [
            adr(1, Kind::Policy, "- Status: Superseded by ADR-0037"),
            adr(2, Kind::Policy, "- Date: 2026-11-29"),
            adr(36, Kind::Technical, "- Amends, once accepted: ADR-0002 (a)"),
            adr(37, Kind::Technical, "- Date: 2026-11-29"),
            adr(38, Kind::Technical, "- amends: ADR-0002"),
            adr(39, Kind::Technical, "- AMENDS, once accepted: ADR-0002"),
        ];
        let violations = check_kinds(&misfiled);
        let found: Vec<(String, &str)> = violations
            .iter()
            .map(|violation| (violation.path.display().to_string(), violation.rule))
            .collect();
        let expected = ["0036-x.md", "0038-x.md", "0039-x.md", "0037-x.md"]
            .map(|file| (format!("docs/decisions/{file}"), "adr-kind"));
        assert_eq!(found, expected);
        for amending in &violations[..3] {
            assert!(amending.message.contains("amends the policy ADR-0002"), "{amending}");
        }
        assert!(
            violations[3].message.contains("supersedes the policy ADR-0001"),
            "{}",
            violations[3]
        );
    }

    // Goal: where `adr-kind` and the index cannot see a `Superseded by` line, `adr-in-force`
    // reports it: below the header, or as a second status line. Either could name a technical
    // ADR, here ADR-0035, that would then supersede a policy ADR unseen; the rule does not read
    // the kind, so policy ADRs alone show it. A successor without an ID is reported too.
    #[test]
    fn hidden_successors_are_reported() {
        let adr = |number: u32, header: &str, body: &str| {
            let text = format!("# ADR-{number:04}: T\n\n{header}- Summary: S.\n\n## A\n{body}");
            entry_of(AdrId::Legacy(number), Kind::Policy, &format!("{number:04}-x.md"), &text)
        };
        let superseded = "- Status: Superseded by ADR-0035\n";
        let entries = [
            adr(1, superseded, ""),
            adr(2, "", superseded),
            adr(3, &format!("- Status: Superseded by ADR-0001\n{superseded}"), ""),
            adr(4, "- Status: Superseded by ADR-\n", ""),
        ];
        let violations = check_in_force(&entries);
        let found: Vec<(String, u32)> = violations
            .iter()
            .map(|violation| (violation.path.display().to_string(), violation.line))
            .collect();
        let expected = [("0002", 6), ("0003", 4), ("0004", 3)];
        assert_eq!(
            found,
            expected.map(|(adr_id, line)| (format!("docs/design/{adr_id}-x.md"), line))
        );
        assert!(violations[0].message.contains("below the header"), "{}", violations[0]);
        assert!(violations[1].message.contains("one status line at most"), "{}", violations[1]);
        assert!(violations[2].message.contains("names no ADR"), "{}", violations[2]);
    }

    // Goal: an ADR without a status line, or superseded, of either kind, passes; every other
    // status line is reported at its line, with the fix: `Proposed`, `Accepted`, a second line
    // after `Superseded by`, one below the header, and one in another case.
    #[test]
    fn adrs_on_main_are_in_force() {
        let adr = |number: u32, kind: Kind, status: &str| {
            let text = format!("# ADR-{number:04}: T\n\n{status}- Summary: S.\n\n## Context\n");
            entry_of(AdrId::Legacy(number), kind, &format!("{number:04}-x.md"), &text)
        };
        let entries = [
            adr(1, Kind::Policy, ""),
            adr(2, Kind::Policy, "- Status: Superseded by ADR-0001\n"),
            adr(3, Kind::Policy, "- Status: Proposed\n"),
            adr(4, Kind::Policy, "- Status: Superseded by ADR-0001\n- Status: Accepted\n"),
            adr(5, Kind::Policy, "- Summary: T.\n\n## Context\n\n- Status: Accepted\n"),
            adr(35, Kind::Technical, "- status: Accepted (2026-11-28)\n"),
            adr(36, Kind::Technical, "- Status: Superseded by ADR-0035\n"),
        ];
        let violations = check_in_force(&entries);
        let found: Vec<(String, u32)> = violations
            .iter()
            .map(|violation| (violation.path.display().to_string(), violation.line))
            .collect();
        let expected = [
            ("docs/design/0003-x.md", 3),
            ("docs/design/0004-x.md", 4),
            ("docs/design/0005-x.md", 7),
            ("docs/decisions/0035-x.md", 3),
        ];
        assert_eq!(found, expected.map(|(path, line)| (path.to_owned(), line)));
        assert!(
            violations.iter().all(|violation| violation.rule == "adr-in-force"),
            "{violations:?}"
        );
        assert!(violations[0].message.contains("`- Status: Proposed`"), "{}", violations[0]);
        assert!(violations[3].message.contains("Delete the line"), "{}", violations[3]);
    }

    // Goal: a status line in another form, which the index and `adr-kind` do not read, is
    // reported too: another status is deleted, and a successor in another form, which
    // `adr-kind` would miss, is written in the one form they read.
    #[test]
    fn status_lines_in_other_forms_are_reported() {
        let adr = |number: u32, status: &str| {
            let text = format!("# ADR-{number:04}: T\n\n{status}\n- Summary: S.\n\n## Context\n");
            entry_of(AdrId::Legacy(number), Kind::Policy, &format!("{number:04}-x.md"), &text)
        };
        let entries = [
            adr(1, "- **Status:** Accepted"),
            adr(2, "* Status: Accepted"),
            adr(3, "+ Status: Proposed"),
            adr(4, "  - Status: Accepted"),
            adr(5, "* Status: Superseded by ADR-0035"),
            adr(6, "- **Status:** superseded by ADR-0035"),
            adr(7, "- - Status: Superseded by ADR-0035"),
            adr(8, "- **Status **: Superseded by ADR-0035"),
            adr(9, "- **Status:** Superseded  by ADR-0035"),
            adr(10, "- Status: **Superseded** by ADR-0035"),
            adr(11, "- **Status:** **Superseded by ADR-0035**"),
            adr(12, "- Status: Superseded by: ADR-0035"),
            adr(13, "- Status: `Superseded by ADR-0035`"),
            adr(14, "- Status:Superseded by ADR-0035"),
            adr(15, "- Status: Superseded"),
            adr(16, "- Status: (Superseded by ADR-0035)"),
        ];
        let violations = check_in_force(&entries);
        let lines: Vec<u32> = violations.iter().map(|violation| violation.line).collect();
        assert_eq!(lines, [3; 16], "one violation for each ADR, at its status line");
        for deleted in &violations[..4] {
            assert!(deleted.message.contains("Delete the line"), "{deleted}");
        }
        for rewritten in &violations[4..] {
            let message = &rewritten.message;
            assert!(message.contains("asks for the one form"), "{rewritten}");
            assert!(message.contains("Rewrite the line in that form"), "{rewritten}");
        }
    }

    // Goal: the index and well-formed names pass; a name without an ID, a number that no ADR had,
    // a bad slug and a stamp that is no minute are reported, one each.
    #[test]
    fn adr_file_names_are_checked() {
        let scratch = Scratch::new("adr-file-names");
        for name in ["README.md", "0013-lint-table.md", "20261128-1903-adr-ids.md"] {
            scratch.write(&format!("docs/design/{name}"), "");
        }
        assert_eq!(check_file_names(scratch.root()).unwrap(), Vec::new());
        let bad =
            ["notes.md", "0044-next.md", "0016-gap.md", "0013-Upper.md", "20261131-1200-x.md"];
        for name in bad {
            scratch.write(&format!("docs/design/{name}"), "");
        }
        let violations = check_file_names(scratch.root()).unwrap();
        let named: Vec<String> =
            violations.iter().map(|violation| violation.path.display().to_string()).collect();
        assert_eq!(
            named,
            ["0013-Upper.md", "0016-gap.md", "0044-next.md", "20261131-1200-x.md", "notes.md"]
                .map(|name| format!("docs/design/{name}"))
        );
        assert!(violations[0].message.contains("slug"), "{}", violations[0].message);
        assert!(violations[1].message.contains("ended at 0043"), "{}", violations[1].message);
        assert!(violations[4].message.contains("cargo xtask adr new"), "{}", violations[4]);
    }

    // Goal: a reference to an existing ADR passes, one to a missing ADR or with malformed digits
    // is reported at its line, and a placeholder is no reference.
    #[test]
    fn references_must_resolve() {
        let ids = BTreeSet::from([AdrId::Legacy(1)]);
        // Built at run time, so that this file cites no missing ADR itself.
        let (missing, malformed) = (format!("ADR-{}", "0044"), format!("ADR-{}", "123"));
        let text = format!("ADR-0001 and ADR-NNNN.\n{missing}, {malformed}.\n");
        let violations = references_in(Path::new("a.md"), &text, &ids);
        assert_eq!(rules(&violations), [("adr-reference", 2), ("adr-reference", 2)]);
        assert!(violations[0].message.contains("names no ADR"), "{}", violations[0]);
        let expected = format!("`{malformed}` is no ADR ID");
        assert!(violations[1].message.contains(&expected), "{}", violations[1]);
    }

    // Goal: references are checked in sources, documents, configuration and agent files, but not
    // in fixtures, build output, worktrees or scratch files such as CI's `pr.diff`, and a file
    // that is not UTF-8 is skipped.
    #[test]
    fn references_are_checked_across_the_tree() {
        let scratch = Scratch::new("adr-references");
        let missing = format!("See ADR-{}.\n", "0044");
        let checked = ["AGENTS.md", "docs/plan.md", "docs/design/x.md", ".claude/agents/r.md"];
        let more = [".claude/settings.json", "xtask/src/a.rs", "justfile", "tools/a.py", "notes"];
        for file in checked.iter().chain(&more) {
            scratch.write(file, &missing);
        }
        let skipped = ["xtask/fixtures/tidy/a.fixture", "target/a.md", ".claude/worktrees/w/a.md"];
        for file in skipped.iter().chain(&["pr.diff", "a.patch", "mutants.out/log/a.md"]) {
            scratch.write(file, &missing);
        }
        fs::write(scratch.root().join("docs/binary.md"), [0xFF, 0xFE]).unwrap();
        let violations = check_references(scratch.root(), &BTreeSet::new()).unwrap();
        let files: BTreeSet<String> =
            violations.iter().map(|violation| violation.path.display().to_string()).collect();
        let expected = checked.iter().chain(&more).map(|file| (*file).to_owned());
        assert_eq!(files, expected.collect::<BTreeSet<_>>());
    }
}

//! `docs/design/README.md` and `docs/decisions/README.md`: the indexes of the policy and the
//! technical ADRs, generated from their files (ADR-20261128-1856, ADR-20261129-0742).
//!
//! Each row comes from one ADR: its ID and file name, the title after `# ADR-<id>: `, the ADRs
//! that its `- Status: Superseded by` line names, its `- Summary:` line, and, from every other
//! ADR's `- Amends` line, the ADRs that amend it, of either kind. An ADR on `main` is in force,
//! so no other status is shown (ADR-20261129-1613). Two pull requests that add an ADR each then
//! change no common line, and an amendment needs no edit of the ADR it amends. The rule
//! `adr-index-doc` fails when a committed index differs from what [`render`] generates, so it
//! cannot drift.

use super::Kind;
use super::id::{AdrId, Reference};
use crate::tidy::Violation;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The command that regenerates the indexes.
pub const WRITE_COMMAND: &str = "cargo xtask adr index --write";

/// The summary that `cargo xtask adr new` writes, which the rule `adr-summary` rejects, so that
/// an unedited template cannot merge.
pub const PLACEHOLDER_SUMMARY: &str =
    "The one line the index shows: the rule, as an agent would follow it.";

/// What the index shows of one ADR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The ID that the file name gives.
    pub id: AdrId,
    /// The kind, which the directory gives.
    pub kind: Kind,
    /// The file name, inside the kind's directory.
    pub file: String,
    /// The title after `# ADR-<id>: `, or the whole first heading if it has another form.
    pub title: String,
    /// The text of the `- Status:` line, or empty. The only status is `Superseded by ADR-<id>`
    /// (ADR-20261129-1613).
    pub status: String,
    /// Every status line of the file, wherever it stands and whatever its case: each line that
    /// starts with `- status:` in any case, with its number. The rule `adr-in-force` judges
    /// them all, so that a second status line, or one below the header, is seen too.
    pub status_lines: Vec<(u32, String)>,
    /// The text of the `- Summary:` line, or `None`.
    pub summary: Option<String>,
    /// The ADRs that the `- Amends` lines name.
    pub amends: Vec<AdrId>,
}

impl Entry {
    /// The ADR's file, relative to the root.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        Path::new(self.kind.directory()).join(&self.file)
    }

    /// The link to the ADR's file from the index of `kind`: the bare file name in its own
    /// directory, and `../<directory>/<file>` from the other one.
    #[must_use]
    pub fn link_from(&self, kind: Kind) -> String {
        if kind == self.kind {
            return self.file.clone();
        }
        let directory = Path::new(self.kind.directory()).file_name().map(|name| name.display());
        let directory = directory.expect("an ADR directory has a name").to_string();
        assert!(!directory.is_empty(), "the link names the other directory");
        format!("../{directory}/{}", self.file)
    }
}

/// The ADRs in the tree at `root`, of both kinds, sorted by ID: every file in an ADR
/// directory whose name gives an ID.
///
/// # Errors
///
/// When a directory or a file in one cannot be read.
pub fn entries(root: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for path in crate::tidy::adr_directory_entries(root)? {
        let name = path.file_name().map_or_default(|name| name.to_string_lossy().into_owned());
        let kind = path.parent().and_then(Kind::of_directory);
        let kind = kind.expect("the ADR directories are the kinds' directories");
        if let Some(id) = AdrId::of_file_name(&name) {
            entries.push(entry_of(id, kind, &name, &fs::read_to_string(root.join(&path))?));
        }
    }
    entries.sort_by(|a, b| (a.id, a.kind, &a.file).cmp(&(b.id, b.kind, &b.file)));
    Ok(entries)
}

/// The entry of the ADR `id` of kind `kind` in the file `file` with the text `text`.
#[must_use]
pub fn entry_of(id: AdrId, kind: Kind, file: &str, text: &str) -> Entry {
    let heading = text.lines().find_map(|line| line.strip_prefix("# ")).unwrap_or_default();
    let prefix = format!("ADR-{id}: ");
    let title = heading.strip_prefix(&prefix).unwrap_or(heading).trim().to_owned();
    let items = header_items(text);
    let value_of =
        |key: &str| items.iter().find_map(|candidate| candidate.strip_prefix(key)).map(str::trim);
    let amends: Vec<AdrId> = items
        .iter()
        .filter(|item| item.starts_with("Amends"))
        .flat_map(|item| references(&outside_parentheses(item)))
        .filter_map(|reference| match reference {
            Reference::Id(amended) => Some(amended),
            Reference::Malformed => None,
        })
        .collect();
    Entry {
        id,
        kind,
        file: file.to_owned(),
        title,
        status: value_of("Status:").unwrap_or_default().to_owned(),
        status_lines: status_lines(text),
        summary: value_of("Summary:").map(str::to_owned),
        amends,
    }
}

/// Every line of `text` that starts with `- status:` in any case, with its 1-based number.
#[must_use]
pub fn status_lines(text: &str) -> Vec<(u32, String)> {
    const PREFIX: &str = "- status:";
    let is_status = |line: &str| {
        line.get(..PREFIX.len()).is_some_and(|start| start.eq_ignore_ascii_case(PREFIX))
    };
    let found: Vec<(u32, String)> = text
        .lines()
        .zip(1_u32..)
        .filter(|(line, _)| is_status(line))
        .map(|(line, number)| (number, line.to_owned()))
        .collect();
    assert!(found.is_sorted(), "the lines are in file order");
    found
}

/// The items of an ADR's header: each top-level `- ` line between the title and the first
/// `## ` heading, without the dash, joined with its indented continuation lines.
#[must_use]
pub fn header_items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    let mut is_open = false;
    let body = text.lines().skip_while(|line| !line.starts_with("# ")).skip(1);
    for line in body.take_while(|line| !line.starts_with("## ")) {
        if let Some(item) = line.strip_prefix("- ") {
            items.push(item.trim().to_owned());
            is_open = true;
        } else if is_open && line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
            let last = items.last_mut().expect("an open item exists");
            last.push(' ');
            last.push_str(line.trim());
        } else {
            is_open = false;
        }
    }
    items
}

/// `text` without what stands in parentheses, at any depth. In an `Amends` line, a
/// parenthesis says what is amended, and an ADR cited there is context, not amended.
#[must_use]
pub fn outside_parentheses(text: &str) -> String {
    let mut depth: u32 = 0;
    let mut kept = String::new();
    for character in text.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => kept.push(character),
            _ => {}
        }
    }
    kept
}

/// Every `ADR-` reference in `text`, in order.
#[must_use]
pub fn references(text: &str) -> Vec<Reference> {
    text.split("ADR-").skip(1).filter_map(super::id::reference_after).collect()
}

/// Renders the index of the ADRs of `kind` among `entries`, which hold both kinds, so that the
/// Amended by column names the amending ADRs of either kind.
#[must_use]
pub fn render(entries: &[Entry], kind: Kind) -> String {
    let mut lines = header(kind);
    lines.push(row(&["ADR", "Title", "Superseded by", "Amended by", "Summary"]));
    lines.push(row(&["---"; 5]));
    for entry in entries.iter().filter(|entry| entry.kind == kind) {
        let amenders: Vec<String> = entries
            .iter()
            .filter(|other| other.id != entry.id && other.amends.contains(&entry.id))
            .map(|other| {
                let link = format!("[{}]({})", other.id, other.link_from(kind));
                if other.status.starts_with("Superseded by") {
                    format!("{link} (superseded)")
                } else {
                    link
                }
            })
            .collect();
        let link = format!("[{}]({})", entry.id, entry.file);
        let successors = entry.status.strip_prefix("Superseded by").unwrap_or_default();
        let summary = entry.summary.as_deref().unwrap_or_default();
        lines.push(row(&[&link, &entry.title, successors.trim(), &amenders.join(", "), summary]));
    }
    lines.push(String::new());
    lines.push(
        "Research behind these decisions: [the report]\
         (../research/ai-agent-swarm-repo-readiness.md) and [its source notes]\
         (../research/ai-agent-swarm-repo-readiness-notes/)."
            .to_owned(),
    );
    lines.join("\n") + "\n"
}

fn header(kind: Kind) -> Vec<String> {
    let (title, scope) = match kind {
        Kind::Policy => (
            "# Architecture decision records: policy",
            "The rules for how nami is written, tested, reviewed, merged and paid for, and why: \
             review, merging, CI, protected paths, the rules and checks, the agents' workflow, \
             and anything else that could loosen a safeguard. The code owner approves every \
             change here. The decisions made within these rules are the technical ADRs, in \
             [`docs/decisions/`](../decisions/README.md).",
        ),
        Kind::Technical => (
            "# Architecture decision records: technical",
            "Decisions made within the rules of [the policy ADRs](../design/README.md): numerics, \
             data layout, architecture and interfaces. They merge like any change, once the AI \
             review is clean. A technical ADR never amends or supersedes a policy ADR; a \
             decision that has to is a policy ADR.",
        ),
    };
    vec![
        title.to_owned(),
        String::new(),
        format!(
            "<!-- Generated by `{WRITE_COMMAND}` from the ADR files in this directory. Do not \
             edit: the tidy rule `adr-index-doc` fails when this file is stale. -->"
        ),
        String::new(),
        scope.to_owned(),
        String::new(),
        "The process is defined in ADR-0000, amended by ADR-20261128-1856, ADR-20261129-0742 and \
         ADR-20261129-1613. Every ADR on `main` is in force: its pull request was the proposal, \
         and the merge was the decision. An ADR on `main` is not edited; a new ADR amends or \
         supersedes it. The exceptions are a `- Status: Superseded by ADR-…` line, links, and a \
         mechanical change that is applied to every ADR and recorded in the ADR that makes it \
         (ADR-0015, ADR-20261128-1856, ADR-20261129-1613)."
            .to_owned(),
        String::new(),
        "**A new ADR** starts with `cargo xtask adr new --policy <slug>` or `cargo xtask adr new \
         --technical <slug>`. Its ID is the UTC minute it was started, `ADR-YYYYMMDD-HHMM`, and \
         its file is `YYYYMMDD-HHMM-<slug>.md`. ADRs 0000 to 0043 keep their numbers. Each row \
         below comes from one ADR: its title, its `- Summary:` line, and the successors that its \
         `- Status: Superseded by ADR-…` line names, if it has one. An ADR that changes another \
         says so in a `- Amends: ADR-…` line, which fills the other's Amended by column. After \
         changing any of these, run `cargo xtask adr index --write`."
            .to_owned(),
        String::new(),
    ]
}

fn row(cells: &[&str]) -> String {
    let cells: Vec<String> = cells.iter().map(|cell| cell.replace('|', "\\|")).collect();
    format!("| {} |", cells.join(" | "))
}

/// The kinds whose directory exists below `root`, and so have an index. The policy directory
/// always does.
#[must_use]
pub fn present_kinds(root: &Path) -> Vec<Kind> {
    let kinds: Vec<Kind> = Kind::ALL
        .into_iter()
        .filter(|kind| *kind == Kind::Policy || root.join(kind.directory()).is_dir())
        .collect();
    assert!(kinds.first() == Some(&Kind::Policy), "the policy index is always checked");
    kinds
}

/// The rule `adr-index-doc`: each committed index is what [`render`] generates from the ADRs.
///
/// # Errors
///
/// When the ADRs cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    let all = entries(root)?;
    let mut violations = Vec::new();
    for kind in present_kinds(root) {
        violations.extend(check_index(root, &all, kind));
    }
    Ok(violations)
}

fn check_index(root: &Path, all: &[Entry], kind: Kind) -> Option<Violation> {
    let expected = render(all, kind);
    let path = kind.index();
    let index = path.display();
    let Ok(actual) = fs::read_to_string(root.join(&path)) else {
        let message = format!(
            "{index} is missing; run `{WRITE_COMMAND}` and commit the result (ADR-20261128-1856)"
        );
        return Some(Violation::new(&path, 0, "adr-index-doc", message));
    };
    if actual == expected {
        return None;
    }
    let same_lines = actual.lines().zip(expected.lines()).take_while(|(a, b)| a == b).count();
    let line = u32::try_from(same_lines + 1).expect("documents have < 2^32 lines");
    let message = format!(
        "{index} is stale: it differs from the ADRs from this line on. Do not edit it by hand; \
         run `{WRITE_COMMAND}` and commit the result (ADR-20261128-1856)"
    );
    Some(Violation::new(&path, line, "adr-index-doc", message))
}

/// The rule `adr-summary`: every ADR has a `- Summary:` line, which is its row's last column.
#[must_use]
pub fn check_summaries(entries: &[Entry]) -> Vec<Violation> {
    let mut violations = Vec::new();
    for entry in entries {
        let problem = match entry.summary.as_deref() {
            None | Some("") => "ADR has no `- Summary:` line; add one at the end of its header",
            Some(PLACEHOLDER_SUMMARY) => "ADR still has the template's summary; replace it",
            Some(_) => continue,
        };
        let path = entry.path();
        let message = format!(
            "{problem}, with the one line the index shows, then run `{WRITE_COMMAND}` \
             (ADR-20261128-1856)"
        );
        violations.push(Violation::new(&path, 0, "adr-summary", message));
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::{Entry, entry_of, header_items, references, render};
    use crate::adr::Kind;
    use crate::adr::id::{AdrId, Reference};

    const TEXT: &str = "<!-- a comment -->\n# ADR-0007: A title\n\n- Status: Accepted\n\
                        - Date: 2026-11-24\n- Amends, once accepted: ADR-0003 (point 2 of \
                        ADR-0002 (twice)) and\n  ADR-0005\n- Summary: One line\n  that \
                        wraps.\n\nA paragraph.\n\n\
                        ## Context\n\n- Amends: ADR-0001\n";

    // Goal: the header items are the top-level dashes between the title and the first section,
    // with their continuation lines; a list in a section is no header.
    #[test]
    fn header_items_join_their_continuation_lines() {
        assert_eq!(
            header_items(TEXT),
            [
                "Status: Accepted",
                "Date: 2026-11-24",
                "Amends, once accepted: ADR-0003 (point 2 of ADR-0002 (twice)) and ADR-0005",
                "Summary: One line that wraps.",
            ]
        );
        assert_eq!(header_items("- Status: Accepted\n"), Vec::<String>::new(), "no title");
    }

    // Goal: an entry has the title without its ID, the status, the summary and every ADR that
    // its `Amends` lines name outside parentheses, and nothing from the sections.
    #[test]
    fn entries_come_from_the_header() {
        let entry = entry_of(AdrId::Legacy(7), Kind::Policy, "0007-a.md", TEXT);
        assert_eq!(entry.title, "A title");
        assert_eq!(entry.status, "Accepted");
        assert_eq!(entry.summary.as_deref(), Some("One line that wraps."));
        assert_eq!(entry.amends, [AdrId::Legacy(3), AdrId::Legacy(5)]);
        let bare = entry_of(AdrId::Legacy(8), Kind::Technical, "0008-b.md", "# Another title\n");
        assert_eq!((bare.title.as_str(), bare.status.as_str()), ("Another title", ""));
        assert_eq!(bare.summary, None);
    }

    // Goal: every status line counts, in the header or below it and in any case, with its line
    // number; an indented one, or one that only mentions a status, does not.
    #[test]
    fn status_lines_are_found_anywhere() {
        let text = "# ADR-0001: T\n\n- Status: Superseded by ADR-0002\n- STATUS: Accepted\n\n\
                    ## Context\n\n- status: proposed\n  - Status: quoted\n- A status: no\n";
        let found = super::status_lines(text);
        let expected = [
            (3, "- Status: Superseded by ADR-0002"),
            (4, "- STATUS: Accepted"),
            (8, "- status: proposed"),
        ];
        assert_eq!(found, expected.map(|(number, line)| (number, line.to_owned())));
        assert_eq!(super::status_lines("- Stat"), Vec::new(), "a short line is no status");
    }

    // Goal: references are read after each prefix, and placeholders are skipped.
    #[test]
    fn references_are_found_in_text() {
        // Built at run time, so that this file cites no malformed ID itself.
        let found = references(&format!("ADR-0001, ADR-NNNN and ADR-{} (ADR-0002)", "123"));
        let expected = [AdrId::Legacy(1)].map(Reference::Id).into_iter();
        let expected: Vec<Reference> =
            expected.chain([Reference::Malformed, Reference::Id(AdrId::Legacy(2))]).collect();
        assert_eq!(found, expected);
        assert_eq!(references("no reference"), Vec::new());
    }

    fn entry(number: u32, kind: Kind, status: &str, amends: &[u32]) -> Entry {
        Entry {
            id: AdrId::Legacy(number),
            kind,
            file: format!("{number:04}-x.md"),
            title: format!("Title {number}"),
            status: status.to_owned(),
            status_lines: Vec::new(),
            summary: Some(format!("Rule {number} | piped")),
            amends: amends.iter().map(|&amended| AdrId::Legacy(amended)).collect(),
        }
    }

    // Goal: a row links the ADR and shows its title, the successors that its status names, and
    // its summary, with pipes escaped, and names the ADRs of either kind that amend it, a
    // superseded one marked so. An ADR on `main` is in force, so no other status shows, not even
    // a stray `Proposed` that `adr-in-force` reports. Each index lists only its own kind, and
    // links into the other directory.
    #[test]
    fn rows_name_the_amending_adrs() {
        let entries = [
            entry(1, Kind::Policy, "", &[]),
            entry(2, Kind::Policy, "", &[1]),
            entry(3, Kind::Technical, "Superseded by ADR-0004", &[1, 3]),
            entry(4, Kind::Technical, "Proposed", &[1]),
        ];
        let text = render(&entries, Kind::Policy);
        assert!(text.starts_with("# Architecture decision records: policy\n"), "{text}");
        let head = "| ADR | Title | Superseded by | Amended by | Summary |\n";
        assert!(text.contains(head), "{text}");
        assert!(
            text.contains(
                "| [0001](0001-x.md) | Title 1 |  | [0002](0002-x.md), \
                 [0003](../decisions/0003-x.md) (superseded), [0004](../decisions/0004-x.md) \
                 | Rule 1 \\| piped |\n"
            ),
            "{text}"
        );
        assert!(!text.contains("| [0003]"), "the policy index lists no technical ADR: {text}");
        assert!(text.ends_with("readiness-notes/).\n"), "{text}");
        let technical = render(&entries, Kind::Technical);
        assert!(technical.starts_with("# Architecture decision records: technical\n"));
        let row = "| [0003](0003-x.md) | Title 3 | ADR-0004 |  |";
        assert!(technical.contains(row), "{technical}");
        assert!(technical.contains("| [0004](0004-x.md) | Title 4 |  |  |"), "{technical}");
        assert!(!technical.contains("| [0001]"), "{technical}");
    }
}

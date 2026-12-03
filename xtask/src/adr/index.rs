//! The indexes of the policy and the technical ADRs, printed by `cargo xtask adr index`.
//!
//! They are generated from the ADR files (ADR-20261128-1856, ADR-20261129-0742) and not
//! committed (ADR-20261201-1517): a committed index made every two open ADR pull requests
//! conflict, because each appended a row after the same last one.
//!
//! Each row comes from one ADR: its ID and file name, the title after `# ADR-<id>: `, the ADRs
//! that its `- Status: Superseded by` line names, its `- Summary:` line, and, from every other
//! ADR's `- Amends` line, its key in any case, the ADRs that amend it, of either kind. An ADR
//! on `main` is in force, so no other status is shown (ADR-20261129-1613). The `README.md` of
//! each ADR directory is written by hand, and the rule `adr-index-doc` fails when it holds a
//! table, so that no copy of the index is committed to go stale or to conflict.

use std::path::{Path, PathBuf};
use std::{fs, io};

use super::Kind;
use super::identifier::{AdrId, Reference};
use crate::tidy;
use crate::tidy::Violation;

/// The command that prints the indexes.
pub const PRINT_COMMAND: &str = "cargo xtask adr index";

/// The summary that `cargo xtask adr new` writes, which the rule `adr-summary` rejects, so that
/// an unedited template cannot merge.
pub const PLACEHOLDER_SUMMARY: &str =
    "The one line the index shows: the rule, as an agent would follow it.";

/// What the index shows of one ADR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The ID that the file name gives.
    pub identifier: AdrId,
    /// The kind, which the directory gives.
    pub kind: Kind,
    /// The file name, inside the kind's directory.
    pub file: String,
    /// The title after `# ADR-<id>: `, or the whole first heading if it has another form.
    pub title: String,
    /// The text of the `- Status:` line, or empty. The only status is `Superseded by ADR-<id>`
    /// (ADR-20261129-1613).
    pub status: String,
    /// Every status line of the file, wherever it stands and whatever its form
    /// ([`status_value`]), with its number. The rule `adr-in-force` judges them all, so that a
    /// second status line, one below the header, or one in another form, is seen too.
    pub status_lines: Vec<(u32, String)>,
    /// The text of the `- Summary:` line, or `None`.
    pub summary: Option<String>,
    /// The ADRs that the `- Amends` lines name, the key in any case.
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
        let name = Path::new(self.kind.directory()).file_name().map(|name| name.display());
        let directory = name.expect("an ADR directory has a name").to_string();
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
    for path in tidy::adr_directory_entries(root)? {
        let name = path.file_name().map_or_default(|name| name.to_string_lossy().into_owned());
        let parent_kind = path.parent().and_then(Kind::of_directory);
        let kind = parent_kind.expect("the ADR directories are the kinds' directories");
        if let Some(adr_id) = AdrId::of_file_name(&name) {
            entries.push(entry_of(adr_id, kind, &name, &fs::read_to_string(root.join(&path))?));
        }
    }
    entries.sort_by(|left, right| {
        (left.identifier, left.kind, &left.file).cmp(&(right.identifier, right.kind, &right.file))
    });
    Ok(entries)
}

/// The entry of the ADR `adr_id` of kind `kind` in the file `file` with the text `text`.
#[must_use]
pub fn entry_of(adr_id: AdrId, kind: Kind, file: &str, text: &str) -> Entry {
    let heading = text.lines().find_map(|line| line.strip_prefix("# ")).unwrap_or_default();
    let prefix = format!("ADR-{adr_id}: ");
    let title = heading.strip_prefix(&prefix).unwrap_or(heading).trim().to_owned();
    let items = header_items(text);
    let value_of =
        |key: &str| items.iter().find_map(|candidate| candidate.strip_prefix(key)).map(str::trim);
    let amends: Vec<AdrId> = items
        .iter()
        .filter(|item| is_amends(item))
        .flat_map(|item| references(&outside_parentheses(item)))
        .filter_map(|reference| match reference {
            Reference::WellFormed(amended) => Some(amended),
            Reference::Malformed => None,
        })
        .collect();
    Entry {
        identifier: adr_id,
        kind,
        file: file.to_owned(),
        title,
        status: value_of("Status:").unwrap_or_default().to_owned(),
        status_lines: status_lines(text),
        summary: value_of("Summary:").map(str::to_owned),
        amends,
    }
}

/// Whether the header item `item` has the key `Amends` in any case: `- amends:` amends as
/// surely as `- Amends:` does, so `adr-kind` and the index read both.
fn is_amends(item: &str) -> bool {
    const KEY: &str = "amends";
    item.get(..KEY.len()).is_some_and(|start| start.eq_ignore_ascii_case(KEY))
}

/// Every status line of `text`, in any form ([`status_value`]), with its 1-based number.
#[must_use]
pub fn status_lines(text: &str) -> Vec<(u32, String)> {
    let found: Vec<(u32, String)> = text
        .lines()
        .zip(1_u32..)
        .filter(|(line, _)| status_value(line).is_some())
        .map(|(line, number)| (number, line.to_owned()))
        .collect();
    assert!(found.is_sorted(), "the lines are in file order");
    found
}

/// The value of `line` if it is a status line in any form, or `None`.
///
/// A status line is a list item, its bullet `-`, `*` or `+` at any indentation, nested in up to
/// [`MAX_BULLETS`] bullets (`- - Status:`), whose key is `status` in any case, with or without
/// emphasis (`**`, `__`, `*`, `_`) and spacing around it, followed by a colon. So `- **Status:**
/// Accepted`, `* Status: Accepted`, `- **Status **: Accepted` and `  - Status : Accepted` all have
/// the value `Accepted`, and `adr-in-force` and `adr-status` see every one of them.
#[must_use]
pub fn status_value(line: &str) -> Option<&str> {
    const KEY: &str = "status";
    fn status_value_trim(text: &str) -> &str {
        text.trim_start().trim_start_matches(['*', '_']).trim_start()
    }
    let mut item = line;
    let mut bullets: u32 = 0;
    for _ in 0..MAX_BULLETS {
        let Some(after) = item.trim_start().strip_prefix(['-', '*', '+']) else { break };
        if !after.starts_with(char::is_whitespace) {
            break;
        }
        (item, bullets) = (after, bullets + 1);
    }
    if bullets == 0 {
        return None;
    }
    let key = status_value_trim(item);
    let after_key = key.get(..KEY.len()).filter(|start| start.eq_ignore_ascii_case(KEY));
    let rest = after_key.and_then(|_| key.get(KEY.len()..))?;
    let value = status_value_trim(rest).strip_prefix(':')?;
    Some(value.trim().trim_matches(['*', '_']).trim())
}

/// The most bullets that [`status_value`] strips before the key: a status line nests in a list
/// a few levels deep at most, and the loop that strips them is bounded.
pub const MAX_BULLETS: u32 = 4;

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
    text.split("ADR-").skip(1).filter_map(super::identifier::reference_after).collect()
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
            .filter(|other| {
                other.identifier != entry.identifier && other.amends.contains(&entry.identifier)
            })
            .map(|other| {
                let link = format!("[{}]({})", other.identifier, other.link_from(kind));
                if other.status.starts_with("Superseded by") {
                    format!("{link} (superseded)")
                } else {
                    link
                }
            })
            .collect();
        let link = format!("[{}]({})", entry.identifier, entry.file);
        let successors = entry.status.strip_prefix("Superseded by").unwrap_or_default();
        let summary = entry.summary.as_deref().unwrap_or_default();
        lines.push(row(&[&link, &entry.title, successors.trim(), &amenders.join(", "), summary]));
    }
    lines.join("\n") + "\n"
}

/// The lines above the table of the index of `kind`: its title and where it comes from.
fn header(kind: Kind) -> Vec<String> {
    let title = match kind {
        Kind::Policy => "# Architecture decision records: policy",
        Kind::Technical => "# Architecture decision records: technical",
    };
    vec![
        title.to_owned(),
        String::new(),
        format!(
            "Printed by `{PRINT_COMMAND}` from the ADR files in `{}`, which the links are \
             relative to. Not committed (ADR-20261201-1517).",
            kind.directory()
        ),
        String::new(),
    ]
}

/// One Markdown table row of `cells`, with each `|` in a cell escaped.
fn row(cells: &[&str]) -> String {
    let escaped: Vec<String> = cells.iter().map(|cell| cell.replace('|', "\\|")).collect();
    format!("| {} |", escaped.join(" | "))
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

/// The rule `adr-index-doc`: the `README.md` of an ADR directory holds no table, so that no
/// copy of the index is committed (ADR-20261201-1517). A missing `README.md` is no violation.
///
/// # Errors
///
/// When a `README.md` exists but cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for kind in Kind::ALL {
        let path = kind.readme();
        let text = match fs::read_to_string(root.join(&path)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            read => read?,
        };
        let Some(row) = text.lines().position(is_table_line) else {
            continue;
        };
        let line = u32::try_from(row + 1).expect("documents have < 2^32 lines");
        let message = format!(
            "{} holds a table, but the ADR index is not committed: delete the table, and run \
             `{PRINT_COMMAND}` to read the index (ADR-20261201-1517)",
            path.display()
        );
        violations.push(Violation::new(&path, line, "adr-index-doc", message));
    }
    let is_readme =
        |violation: &Violation| Kind::ALL.iter().any(|kind| violation.path == kind.readme());
    assert!(
        violations.iter().all(|violation| is_readme(violation) && violation.line >= 1),
        "a line of a README.md"
    );
    Ok(violations)
}

/// True for a line of a Markdown table: one that starts with a pipe, indented or not, or a
/// delimiter row, which a table without outer pipes has too, such as `--- | :---`.
fn is_table_line(line: &str) -> bool {
    let trimmed = line.trim();
    let is_delimiter = trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed.chars().all(|character| matches!(character, '-' | ':' | '|' | ' '));
    trimmed.starts_with('|') || is_delimiter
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
            "{problem}, with the one line that `{PRINT_COMMAND}` shows (ADR-20261128-1856)"
        );
        violations.push(Violation::new(&path, 0, "adr-summary", message));
    }
    violations
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Entry, entry_of, header_items, references, render};
    use crate::adr::Kind;
    use crate::adr::identifier::{AdrId, Reference};
    use crate::tidy::scratch::Scratch;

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

    // Goal: every status line counts, in the header or below it, in any case and any form,
    // with its line number; one that only mentions a status, or is no list item, does not.
    #[test]
    fn status_lines_are_found_anywhere() {
        let text = "# ADR-0001: T\n\n- Status: Superseded by ADR-0002\n- STATUS: Accepted\n\n\
                    ## Context\n\n- status: proposed\n  - Status: quoted\n- A status: no\n\
                    Status: prose\n-Status: no space\n- Statuses: no\n";
        let found = super::status_lines(text);
        let expected = [
            (3, "- Status: Superseded by ADR-0002"),
            (4, "- STATUS: Accepted"),
            (8, "- status: proposed"),
            (9, "  - Status: quoted"),
        ];
        assert_eq!(found, expected.map(|(number, line)| (number, line.to_owned())));
        assert_eq!(super::status_lines("- Stat"), Vec::new(), "a short line is no status");
    }

    // Goal: a status line in any form (bullet, nesting, case, emphasis, spacing) has its
    // value, without the emphasis and spacing around it; a line that is no status line has
    // none.
    #[test]
    fn status_values_are_read_in_any_form() {
        let forms = [
            "- Status: Accepted",
            "- **Status:** Accepted",
            "- **Status**: Accepted",
            "- __status__: Accepted",
            "* Status: Accepted",
            "+ Status: Accepted",
            "  - Status: Accepted",
            "-  Status : Accepted",
            "- Status: **Accepted**",
            "- **Status **: Accepted",
            "- Status **: Accepted",
            "- ** Status:** Accepted",
            "- - Status: Accepted",
            "- * Status: Accepted",
            "* - Status: Accepted",
            "  + - * - Status: Accepted",
        ];
        for form in forms {
            assert_eq!(super::status_value(form), Some("Accepted"), "{form}");
        }
        let others = ["Status: Accepted", "-Status: Accepted", "- Statuses: A", "- Status A", ""];
        let lists = ["- * * *", "- - - - - Status: too deep"];
        for other in others.into_iter().chain(lists) {
            assert_eq!(super::status_value(other), None, "{other}");
        }
        assert_eq!(super::status_value("- Status:"), Some(""), "an empty status is one too");
    }

    // Goal: references are read after each prefix, and placeholders are skipped.
    #[test]
    fn references_are_found_in_text() {
        // Built at run time, so that this file cites no malformed ID itself.
        let found = references(&format!("ADR-0001, ADR-NNNN and ADR-{} (ADR-0002)", "123"));
        let first = [AdrId::Legacy(1)].map(Reference::WellFormed).into_iter();
        let expected: Vec<Reference> =
            first.chain([Reference::Malformed, Reference::WellFormed(AdrId::Legacy(2))]).collect();
        assert_eq!(found, expected);
        assert_eq!(references("no reference"), Vec::new());
    }

    fn entry(number: u32, kind: Kind, status: &str, amends: &[u32]) -> Entry {
        Entry {
            identifier: AdrId::Legacy(number),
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
        assert!(text.ends_with("| Rule 2 \\| piped |\n"), "the table ends it: {text}");
        assert!(text.contains("files in `docs/design`, which the links are relative to"));
        let technical = render(&entries, Kind::Technical);
        assert!(technical.starts_with("# Architecture decision records: technical\n"));
        let row = "| [0003](0003-x.md) | Title 3 | ADR-0004 |  |";
        assert!(technical.contains(row), "{technical}");
        assert!(technical.contains("| [0004](0004-x.md) | Title 4 |  |  |"), "{technical}");
        assert!(!technical.contains("| [0001]"), "{technical}");
    }

    // Goal: a `README.md` of an ADR directory that holds a table, even an indented one or one
    // without outer pipes, fails at the table's first line it sees, with the command that
    // prints the index; prose passes, and so does a missing `README.md`. One that cannot be
    // read is an error.
    #[test]
    fn a_committed_index_is_reported() {
        let scratch = Scratch::new("adr-index-doc");
        assert_eq!(super::check(scratch.root()).unwrap(), Vec::new(), "no README.md at all");
        scratch.write("docs/design/README.md", "# Policy\n\nProse about ADR-0001 | and a pipe.\n");
        assert_eq!(super::check(scratch.root()).unwrap(), Vec::new(), "prose is no table");
        scratch.write("docs/decisions/README.md", "# Technical\n\n  | ADR | Title |\n| --- |\n");
        let violations = super::check(scratch.root()).unwrap();
        let found: Vec<(String, u32, &str)> = violations
            .iter()
            .map(|violation| (violation.path.display().to_string(), violation.line, violation.rule))
            .collect();
        assert_eq!(found, [("docs/decisions/README.md".to_owned(), 3, "adr-index-doc")]);
        assert!(violations[0].message.contains("`cargo xtask adr index`"), "names the command");
        let pipeless = "# Policy\n\nADR | Title\n--- | :---\n0001 | A rule\n- a list - item\n";
        scratch.write("docs/design/README.md", pipeless);
        let lines: Vec<u32> =
            super::check(scratch.root()).unwrap().iter().map(|violation| violation.line).collect();
        assert_eq!(lines, [4, 3], "a table without outer pipes, by its delimiter row");
        fs::remove_file(scratch.root().join("docs/design/README.md")).unwrap();
        fs::create_dir(scratch.root().join("docs/design/README.md")).unwrap();
        assert!(super::check(scratch.root()).is_err(), "an unreadable README.md is an error");
    }
}

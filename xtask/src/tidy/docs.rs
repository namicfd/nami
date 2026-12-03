//! Rules about documents: the ADRs (ADR-0000).

use std::io;
use std::path::{Path, PathBuf};

use super::Violation;
// Which files are ADRs decides which files the ADR rules check, so it is core (ADR-0022).
pub(crate) use super::is_adr_file_name;
use crate::adr::identifier::AdrId;
use crate::adr::index;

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
    violations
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{adr_file_names, check_adr, check_adr_number};
    use crate::tidy::entries_of;

    fn rules(violations: &[super::Violation]) -> Vec<&'static str> {
        violations.iter().map(|violation| violation.rule).collect()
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

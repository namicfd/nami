//! Rules about documents: the ADRs (ADR-0000).

use std::path::Path;
use std::{fs, io};

use super::Violation;
// Which files are ADRs decides which files the ADR rules check, so it is core (ADR-0022).
pub use super::is_adr_file_name;

/// Sections every ADR must have (ADR-0000).
const ADR_SECTIONS: [&str; 6] = [
    "## Context",
    "## Decision",
    "## Enforcement",
    "## Consequences",
    "## Alternatives considered",
    "## Evidence",
];

/// Well-formed beginnings of an ADR status line (ADR-0000). An ADR needs none: one on `main` is
/// in force, and the workspace rule `adr-in-force` allows only `Superseded by` in the tree
/// (ADR-20261129-1613). The other forms stay well-formed here so that this per-file rule judges
/// the form alone.
const ADR_STATUSES: [&str; 4] = [
    "- Status: Proposed",
    "- Status: Accepted",
    "- Status: Superseded by ADR-",
    "- Status: Deprecated",
];

/// The index of the ADR at `relative`, in its own directory, which it must be listed in. A
/// missing index is empty, so that the rule `adr-index` says how to write it.
///
/// # Errors
///
/// When the index exists but cannot be read.
pub fn adr_index(root: &Path, relative: &Path) -> io::Result<String> {
    let directory = relative.parent().expect("an ADR is inside an ADR directory");
    assert!(super::is_adr_directory(directory), "adr_index is called on ADR files only");
    match fs::read_to_string(root.join(directory).join("README.md")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        read => read,
    }
}

/// Checks one ADR: it is indexed, any status line it has is well formed, and it has every
/// section (ADR-0000, ADR-20261129-1613).
pub fn check_adr(relative: &Path, text: &str, index: &str) -> Vec<Violation> {
    let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
    assert!(is_adr_file_name(&name), "check_adr is called on ADR files only");
    let mut violations = Vec::new();
    if !index.contains(&format!("({name})")) {
        let message = "ADR is missing from the README.md of its directory; run `cargo xtask adr \
                       index --write`, which generates the index (ADR-0000, ADR-20261128-1856)";
        violations.push(Violation::new(relative, 0, "adr-index", message));
    }
    let is_malformed = |line: &&str| {
        line.starts_with("- Status:") && !ADR_STATUSES.iter().any(|status| line.starts_with(status))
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
pub fn adr_file_names(root: &Path) -> io::Result<Vec<String>> {
    let is_adr = |path: &&std::path::PathBuf| {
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
pub fn check_adr_number(relative: &Path, text: &str, adr_paths: &[String]) -> Vec<Violation> {
    let name = relative.file_name().map_or_default(|name| name.to_string_lossy());
    let parsed = crate::adr::id::AdrId::of_file_name(&name);
    let id = parsed.expect("check_adr_number is called on ADR files only");
    let mut violations = Vec::new();
    let id_of = |path: &str| {
        let file = Path::new(path).file_name().map_or_default(|file| file.to_string_lossy());
        crate::adr::id::AdrId::of_file_name(&file)
    };
    let is_same =
        |other: &&String| Path::new(other.as_str()) != relative && id_of(other) == Some(id);
    for other in adr_paths.iter().filter(is_same) {
        let message = format!(
            "ADR ID {id} is also used by `{other}`; move the newer ADR to a free UTC minute: \
             rename its file, change its title and every reference, then run `cargo xtask adr \
             index --write` (ADR-20261128-1856)"
        );
        violations.push(Violation::new(relative, 0, "adr-number", message));
    }
    let title = format!("# ADR-{id}: ");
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
        let check = |name: &str, id: &str| {
            let text = format!("# ADR-{id}: A title\n");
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

    // Goal: an ADR's index is the README.md of its own directory; a missing one reads as empty,
    // so that `adr-index` says how to write it, and one that cannot be read is an error.
    #[test]
    fn adr_index_is_read_from_the_adr_directory() {
        let scratch = crate::tidy::scratch::Scratch::new("adr-index-read");
        scratch.write("docs/design/README.md", "policy\n");
        let read = |path: &str| super::adr_index(scratch.root(), Path::new(path));
        assert_eq!(read("docs/design/0001-x.md").unwrap(), "policy\n");
        assert_eq!(read("docs/decisions/0035-x.md").unwrap(), "", "a missing index is empty");
        std::fs::create_dir_all(scratch.root().join("docs/decisions/README.md")).unwrap();
        assert!(read("docs/decisions/0035-x.md").is_err(), "an unreadable index is an error");
    }

    // Goal: an ADR must be indexed and have every section, and a status line, which it needs
    // no longer, must be well formed.
    #[test]
    fn adr_rules_fire() {
        let sections = "## Context\n## Decision\n## Enforcement\n## Consequences\n\
                        ## Alternatives considered\n## Evidence\n";
        let good = format!("# ADR-0001: x\n\n- Date: 2026-11-29\n\n{sections}");
        let index = "| [0001](0001-x.md) |";
        let path = Path::new("docs/design/0001-x.md");
        assert_eq!(rules(&check_adr(path, &good, index)), Vec::<&str>::new());
        let superseded = good.replace("- Date:", "- Status: Superseded by ADR-0002\n- Date:");
        assert_eq!(rules(&check_adr(path, &superseded, index)), Vec::<&str>::new());
        let bad = "# ADR-0002: y\n\n- Status: Maybe\n## Context\n";
        let violations = check_adr(Path::new("docs/design/0002-y.md"), bad, index);
        assert_eq!(rules(&violations)[..2], ["adr-index", "adr-status"]);
        assert_eq!(violations.len(), 7, "index, status and five missing sections");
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

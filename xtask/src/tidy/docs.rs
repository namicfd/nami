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

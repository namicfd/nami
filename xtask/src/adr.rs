//! `cargo xtask adr`: ADR IDs, new ADRs and the printed indexes (ADR-20261128-1856,
//! ADR-20261129-0742).
//!
//! - `adr new --policy <slug>` writes `docs/design/YYYYMMDD-HHMM-<slug>.md` from the template,
//!   named after the current UTC minute; `--technical` writes it in `docs/decisions/`. Agents never
//!   type an ID: two branches then clash only if they start an ADR in the same minute, and tidy's
//!   `adr-number` fails the second of them, in the merge queue at the latest. The kind has no
//!   default, so that every new ADR is classified on purpose.
//! - `adr index` prints the index of each kind. It is not committed (ADR-20261201-1517).
//!
//! A new ADR is only for a new decision. An ADR on `main` is edited in place, with a
//! `- Changed:` line that tidy's `adr-changed` reads (ADR-20261222-1352).
//!
//! ADRs 0000 to 0043 keep their numbers ([`identifier::LEGACY_NUMBERS`]). Both kinds share one ID
//! space.

use std::time::{SystemTime, UNIX_EPOCH};

pub mod identifier;
pub mod index;
pub mod rules;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{fs, io};

use identifier::{AdrId, Stamp, is_slug};

use crate::tidy::{ADR_DIRECTORIES, Violation};

/// The usage line that ends `cargo xtask adr`'s errors for unknown or malformed arguments.
const USAGE: &str = "usage: cargo xtask adr new --policy <slug> | new --technical <slug> | index";

/// Minutes that [`new_adr`] tries after the current one when that one is taken.
const MINUTES_MAX: u32 = 1000;

/// The name of each directory's `README.md`, which is written by hand and holds no index
/// (ADR-20261201-1517).
pub const README_NAME: &str = "README.md";

/// The two kinds of ADR (ADR-20261129-0742), each in its own directory of [`ADR_DIRECTORIES`]
/// with its own index. They share one ID space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Review, merging, CI, protected paths, the rules and checks, the agents' workflow, or
    /// anything else that could loosen a safeguard: `docs/design/`, owned by the code owner.
    Policy,
    /// Numerics, data layout, architecture and interfaces, decided within the rules:
    /// `docs/decisions/`, which has no owner.
    Technical,
}

impl Kind {
    /// Both kinds, policy first.
    pub const ALL: [Self; 2] = [Self::Policy, Self::Technical];

    /// The kind's directory, relative to the root.
    #[must_use]
    pub const fn directory(self) -> &'static str {
        match self {
            Self::Policy => ADR_DIRECTORIES[0],
            Self::Technical => ADR_DIRECTORIES[1],
        }
    }

    /// The kind whose directory is `directory`, relative to the root.
    #[must_use]
    pub fn of_directory(directory: &Path) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| directory == Path::new(kind.directory()))
    }

    /// The kind's `README.md`, relative to the root: prose by hand, never the index.
    #[must_use]
    pub fn readme(self) -> PathBuf {
        Path::new(self.directory()).join(README_NAME)
    }

    /// The kind as `adr new` takes it: `--policy` or `--technical`.
    #[must_use]
    pub fn of_flag(flag: &str) -> Option<Self> {
        match flag {
            "--policy" => Some(Self::Policy),
            "--technical" => Some(Self::Technical),
            _ => None,
        }
    }
}

/// Runs one `cargo xtask adr` command in the checkout around the current directory.
pub fn run(arguments: &[&str]) -> ExitCode {
    let root = crate::workspace_root();
    let result = match arguments {
        ["new", flag, slug] if Kind::of_flag(flag).is_some() => {
            let kind = Kind::of_flag(flag).expect("the guard found the kind");
            now().and_then(|stamp| new_adr(&root, kind, slug, stamp)).map(|path| {
                format!("adr: wrote {}; write its title, summary and sections\n", path.display())
            })
        }
        ["new", ..] => Err(format!(
            "say which kind of ADR: `--policy` for review, merging, CI, protected paths, the \
             rules and checks, the agents' workflow or anything that could loosen a safeguard; \
             `--technical` for numerics, data layout, architecture and interfaces within the \
             rules (ADR-20261129-0742). A new ADR is only for a new decision: to correct or \
             change one on `main`, edit it in place and add a `- Changed:` line to its header \
             (ADR-20261222-1352); {USAGE}"
        )),
        ["index"] => print_index(&root),
        ["index", "--write"] => Err(format!(
            "the ADR index is no longer written to a file, because a committed index made every \
             two open ADR pull requests conflict; `{}` prints it (ADR-20261201-1517)",
            index::PRINT_COMMAND
        )),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(output) => {
            print!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("adr: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The current UTC minute.
///
/// # Errors
///
/// When the clock is before 2026 or after 9999, which makes no ID.
#[expect(
    clippy::disallowed_methods,
    reason = "an ADR's ID is the UTC minute it is written in; nothing else in xtask reads the \
              clock (ADR-20261128-1856)"
)]
fn now() -> Result<Stamp, String> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = since
        .map_err(|_| "the clock is before 1970, which no ADR ID names; set the clock".to_owned())?
        .as_secs();
    Stamp::from_unix_seconds(seconds).ok_or_else(|| {
        format!("the clock says {seconds} s after 1970, which no ADR ID names; set the clock")
    })
}

/// Writes a new ADR named `slug` in the directory of `kind` in the tree at `root`.
///
/// Its ID is `now`, or the first later minute that no ADR of either kind has. Apart from that
/// directory, if it is missing, nothing else is written. Returns the new file, relative to
/// `root`.
///
/// # Errors
///
/// When the slug is malformed, or a directory cannot be read or written.
pub fn new_adr(root: &Path, kind: Kind, slug: &str, now: Stamp) -> Result<PathBuf, String> {
    if !is_slug(slug) {
        return Err(format!(
            "`{slug}` is no slug: write lower-case words joined by dashes, such as \
             `adr-ids-are-minutes`; {USAGE}"
        ));
    }
    let read = |error: io::Error| format!("cannot read the ADRs: {error}");
    let taken: BTreeSet<AdrId> =
        index::entries(root).map_err(read)?.iter().map(|e| e.identifier).collect();
    let mut stamp = now;
    for _ in 0..MINUTES_MAX {
        if !taken.contains(&AdrId::Stamp(stamp)) {
            break;
        }
        stamp = stamp.next_minute();
    }
    let adr_id = AdrId::Stamp(stamp);
    assert!(!taken.contains(&adr_id), "{MINUTES_MAX} minutes after {now:?} are all taken");
    let relative = Path::new(kind.directory()).join(format!("{adr_id}-{slug}.md"));
    let write = |error: io::Error| format!("cannot write {}: {error}", relative.display());
    fs::create_dir_all(root.join(kind.directory())).map_err(write)?;
    fs::write(root.join(&relative), template(adr_id, stamp, slug)).map_err(write)?;
    assert!(relative.starts_with(kind.directory()), "the ADR is in its kind's directory");
    assert!(relative.extension().is_some_and(|extension| extension == "md"), "a Markdown file");
    Ok(relative)
}

/// The text of a new ADR: the header and the six sections that ADR-0000 asks for, each with
/// what belongs in it.
fn template(adr_id: AdrId, stamp: Stamp, slug: &str) -> String {
    let mut title = slug.replace('-', " ");
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let text = format!(
        "# ADR-{adr_id}: {title}\n\n\
         - Date: {date}\n\
         - Deciders: maintainer\n\
         - Summary: {summary}\n\n\
         ## Context\n\nWhat forces the decision: the problem, what happened, what it cost.\n\n\
         ## Decision\n\nWhat is decided, as numbered rules.\n\n\
         ## Enforcement\n\nThe mechanism that makes each rule hold: a lint, a tidy rule, a \
         dylint lint, a hook, a CI job or CODEOWNERS. A rule without one says so.\n\n\
         ## Consequences\n\nWhat changes, what gets harder, and the known gaps.\n\n\
         ## Alternatives considered\n\nEach alternative and why it lost.\n\n\
         ## Evidence\n\nWhat the decision rests on: measurements, incidents, sources.\n",
        date = stamp.date(),
        summary = index::PLACEHOLDER_SUMMARY
    );
    assert!(text.starts_with(&format!("# ADR-{adr_id}: ")), "the title carries the ID");
    text
}

/// The index of each kind whose directory exists in the tree at `root`, as `adr index` prints
/// them: policy first, a blank line between them.
fn print_index(root: &Path) -> Result<String, String> {
    let entries = index::entries(root).map_err(|error| format!("cannot read the ADRs: {error}"))?;
    let kinds = index::present_kinds(root);
    let printed: Vec<String> = kinds.iter().map(|kind| index::render(&entries, *kind)).collect();
    let text = printed.join("\n");
    assert!(text.starts_with("# Architecture decision records: policy\n"), "policy comes first");
    Ok(text)
}

/// The workspace rules about the ADRs themselves, which read only the ADR directories.
///
/// They are `adr-id`, `adr-index-doc`, `adr-in-force`, `adr-kind` and `adr-summary`; none
/// compares the tree with this binary. `adr-reference`, which reads every file, is
/// [`check_references`].
///
/// # Errors
///
/// When a directory or file cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    let entries = index::entries(root)?;
    let mut violations = rules::check_file_names(root)?;
    violations.extend(index::check_summaries(&entries));
    violations.extend(rules::check_kinds(&entries));
    violations.extend(rules::check_in_force(&entries));
    violations.extend(index::check(root)?);
    assert!(
        violations.iter().all(|violation| violation.rule != "adr-reference"),
        "references are judged by check_references"
    );
    Ok(violations)
}

/// The rule `adr-reference`: every `ADR-` followed by a digit, in every text file that tidy
/// walks, in `docs/` and in the agent configuration, names an ADR of the tree at `root`.
///
/// # Errors
///
/// When a directory or file cannot be read.
pub fn check_references(root: &Path) -> io::Result<Vec<Violation>> {
    let entries = index::entries(root)?;
    let ids: BTreeSet<AdrId> = entries.iter().map(|entry| entry.identifier).collect();
    // Two ADRs may share an ID: `adr-id` in [`check`] reports it.
    assert!(ids.len() <= entries.len(), "an ID per ADR at most");
    let violations = rules::check_references(root, &ids)?;
    assert!(
        violations.iter().all(|violation| violation.rule == "adr-reference"),
        "only the reference rule runs here"
    );
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::ExitCode;

    use super::identifier::{Date, Stamp, TimeOfDay};
    use super::{Kind, check, index, new_adr};
    use crate::tidy;
    use crate::tidy::scratch::Scratch;

    /// The ID stamp of 2026-11-28 at `clock`, its hour and minute written as in an ID: `1856` is
    /// 18:56.
    fn stamp(clock: u32) -> Stamp {
        let (hour, minute) = (clock.div_euclid(100), clock.rem_euclid(100));
        assert!(hour < 24, "{clock} has an hour of the day before its minute");
        assert!(minute < 60, "{clock} ends in a minute of the hour");
        Stamp::new(Date { year: 2026, month: 11, day: 28 }, TimeOfDay { hour, minute })
            .expect("a valid minute")
    }

    // Goal: a new ADR gets the current minute, or the next free one when an ADR of either kind
    // has it, starts from the template with its ID in the title, goes in its kind's directory,
    // and is in that kind's printed index. No `README.md` is written (ADR-20261201-1517).
    #[test]
    fn new_adrs_take_a_free_minute() {
        let scratch = Scratch::new("adr-new");
        scratch.write("docs/design/README.md", "");
        let first = new_adr(scratch.root(), Kind::Policy, "first-rule", stamp(1856)).unwrap();
        assert_eq!(first.to_string_lossy(), "docs/design/20261128-1856-first-rule.md");
        let text = fs::read_to_string(scratch.root().join(&first)).unwrap();
        assert!(text.starts_with("# ADR-20261128-1856: First rule\n\n- Date: 2026-11-28\n"));
        assert!(!text.contains("Status:"), "an ADR on main is in force: {text}");
        let second = new_adr(scratch.root(), Kind::Technical, "second", stamp(1856)).unwrap();
        assert_eq!(second.to_string_lossy(), "docs/decisions/20261128-1857-second.md");
        let readme = fs::read_to_string(scratch.root().join(Kind::Policy.readme())).unwrap();
        assert_eq!(readme, "", "the README.md is left as it was");
        assert!(!scratch.root().join(Kind::Technical.readme()).exists(), "and none is made");
        let printed = super::print_index(scratch.root()).unwrap();
        let (policy, technical) = printed.split_once("\n\n# ").expect("two indexes");
        assert!(policy.contains("| [20261128-1856](20261128-1856-first-rule.md) |"), "{policy}");
        assert!(technical.contains("| [20261128-1857](20261128-1857-second.md) |"), "{printed}");
        assert!(!policy.contains("1857"), "{printed}");
        assert!(!technical.contains("1856"), "{printed}");
        let unedited = check(scratch.root()).unwrap();
        let rules: Vec<&str> = unedited.iter().map(|violation| violation.rule).collect();
        assert_eq!(rules, ["adr-summary"; 2], "an unedited summary cannot merge");
        assert!(unedited[0].message.contains("the template's summary"), "{}", unedited[0]);
        let edited = text.replace(index::PLACEHOLDER_SUMMARY, "A rule.");
        scratch.write(&first.to_string_lossy(), &edited);
        assert_eq!(check(scratch.root()).unwrap().len(), 1, "only the second is unedited");
        let error = new_adr(scratch.root(), Kind::Policy, "Bad_Slug", stamp(1903)).unwrap_err();
        assert!(error.contains("is no slug"), "{error}");
    }

    // Goal: `adr index --write` is refused and writes nothing; `adr index` prints.
    #[test]
    fn the_index_is_printed_not_written() {
        let root = crate::workspace_root();
        let readme = fs::read_to_string(root.join(Kind::Policy.readme())).unwrap();
        let code = |arguments: &[&str]| format!("{:?}", super::run(arguments));
        let failure = format!("{:?}", ExitCode::FAILURE);
        assert_eq!(code(&["index", "--write"]), failure, "`--write` is refused");
        assert_eq!(fs::read_to_string(root.join(Kind::Policy.readme())).unwrap(), readme);
        assert_ne!(code(&["index"]), failure, "printing succeeds");
        let printed = super::print_index(&root).unwrap();
        let row = "| [0000](0000-architecture-decision-records.md) |";
        assert!(printed.contains(row), "the printed index lists the ADRs: {printed}");
    }

    // Goal: the template has the six sections and the header that the per-file ADR rules ask
    // for, so the edit hook is quiet while the author writes; only the workspace rule
    // `adr-summary` asks for the real summary.
    #[test]
    fn the_template_passes_the_per_file_adr_rules() {
        let scratch = Scratch::new("adr-template");
        scratch.write("docs/design/README.md", "");
        for (kind, clock) in Kind::ALL.into_iter().zip([2358, 2359]) {
            let path = new_adr(scratch.root(), kind, "x", stamp(clock)).unwrap();
            assert!(path.starts_with(kind.directory()), "{}", path.display());
            let text = fs::read_to_string(scratch.root().join(&path)).unwrap();
            let violations = tidy::check_single_file(scratch.root(), &path, &text).unwrap();
            assert_eq!(violations, Vec::new());
        }
    }
}

//! `cargo xtask adr`: ADR IDs, new ADRs and the generated indexes (ADR-20261128-1856,
//! ADR-20261129-0742).
//!
//! - `adr new --policy <slug>` writes `docs/design/YYYYMMDD-HHMM-<slug>.md` from the template,
//!   named after the current UTC minute, and regenerates the indexes; `--technical` writes it
//!   in `docs/decisions/`. Agents never type an ID: two branches then clash only if they start
//!   an ADR in the same minute, and the `adr clashes` check on each pull request fails the one
//!   that moves. The kind has no default, so that every new ADR is classified on purpose.
//! - `adr index [--write]` prints or writes `docs/design/README.md` and
//!   `docs/decisions/README.md`.
//!
//! ADRs 0000 to 0043 keep their numbers ([`id::LEGACY_NUMBERS`]). Both kinds share one ID
//! space.

pub mod id;
pub mod index;
pub mod rules;

use crate::tidy::{ADR_DIRECTORIES, Violation};
use id::{AdrId, Stamp, is_slug};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str =
    "usage: cargo xtask adr new --policy <slug> | new --technical <slug> | index [--write]";

/// Minutes that [`new_adr`] tries after the current one when that one is taken.
const MINUTES_MAX: u32 = 1000;

/// The name of each directory's index.
pub const INDEX_NAME: &str = "README.md";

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

    /// The kind's index, relative to the root.
    #[must_use]
    pub fn index(self) -> PathBuf {
        Path::new(self.directory()).join(INDEX_NAME)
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
                format!(
                    "adr: wrote {}; write its title, summary and sections, then run `{}`\n",
                    path.display(),
                    index::WRITE_COMMAND
                )
            })
        }
        ["new", ..] => Err(format!(
            "say which kind of ADR: `--policy` for review, merging, CI, protected paths, the \
             rules and checks, the agents' workflow or anything that could loosen a safeguard; \
             `--technical` for numerics, data layout, architecture and interfaces within the \
             rules (ADR-20261129-0742); {USAGE}"
        )),
        ["index"] => index::entries(&root)
            .map(|entries| {
                let kinds = index::present_kinds(&root);
                kinds.iter().map(|kind| index::render(&entries, *kind)).collect::<String>()
            })
            .map_err(|e| format!("cannot read the ADRs: {e}")),
        ["index", "--write"] => write_index(&root).map(|written| {
            let names: Vec<String> =
                written.iter().map(|path| path.display().to_string()).collect();
            format!("adr: wrote {}\n", names.join(" and "))
        }),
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
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let seconds = since
        .map_err(|_| "the clock is before 1970, which no ADR ID names; set the clock".to_owned())?
        .as_secs();
    Stamp::from_unix_seconds(seconds).ok_or_else(|| {
        format!("the clock says {seconds} s after 1970, which no ADR ID names; set the clock")
    })
}

/// Writes a new ADR named `slug` in the tree at `root`, with the ID `now`, or the first later
/// minute that no ADR of either kind has, in the directory of `kind`, and regenerates the
/// indexes. Returns the new file, relative to `root`.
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
    let taken: BTreeSet<AdrId> = index::entries(root).map_err(read)?.iter().map(|e| e.id).collect();
    let mut stamp = now;
    for _ in 0..MINUTES_MAX {
        if !taken.contains(&AdrId::Stamp(stamp)) {
            break;
        }
        stamp = stamp.next_minute();
    }
    let id = AdrId::Stamp(stamp);
    assert!(!taken.contains(&id), "{MINUTES_MAX} minutes after {now:?} are all taken");
    let relative = Path::new(kind.directory()).join(format!("{id}-{slug}.md"));
    let write = |error: io::Error| format!("cannot write {}: {error}", relative.display());
    fs::create_dir_all(root.join(kind.directory())).map_err(write)?;
    fs::write(root.join(&relative), template(id, stamp, slug)).map_err(write)?;
    let _ = write_index(root)?;
    Ok(relative)
}

/// The text of a new ADR: the header and the six sections that ADR-0000 asks for, each with
/// what belongs in it.
fn template(id: AdrId, stamp: Stamp, slug: &str) -> String {
    let mut title = slug.replace('-', " ");
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let text = format!(
        "# ADR-{id}: {title}\n\n\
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
    assert!(text.starts_with(&format!("# ADR-{id}: ")), "the title carries the ID");
    text
}

/// Writes the generated index of each kind whose directory exists into the tree at `root`.
/// Returns the indexes written, relative to `root`.
fn write_index(root: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = index::entries(root).map_err(|error| format!("cannot read the ADRs: {error}"))?;
    let mut written = Vec::new();
    for kind in index::present_kinds(root) {
        let path = kind.index();
        fs::write(root.join(&path), index::render(&entries, kind))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        written.push(path);
    }
    assert!(!written.is_empty(), "the policy index is always written");
    Ok(written)
}

/// The workspace rules about ADRs that do not compare the tree with this binary: `adr-id`,
/// `adr-in-force`, `adr-kind`, `adr-reference` and `adr-summary`. The index rule,
/// `adr-index-doc`, is [`index::check`].
///
/// # Errors
///
/// When a directory or file cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    let entries = index::entries(root)?;
    let ids: BTreeSet<AdrId> = entries.iter().map(|entry| entry.id).collect();
    let mut violations = rules::check_file_names(root)?;
    violations.extend(rules::check_references(root, &ids)?);
    violations.extend(index::check_summaries(&entries));
    violations.extend(rules::check_kinds(&entries));
    violations.extend(rules::check_in_force(&entries));
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use super::id::Stamp;
    use super::{Kind, check, index, new_adr};
    use crate::tidy::scratch::Scratch;
    use std::fs;

    fn stamp(hour: u32, minute: u32) -> Stamp {
        Stamp::new(2026, 11, 28, hour, minute).expect("a valid minute")
    }

    // Goal: a new ADR gets the current minute, or the next free one when an ADR of either kind
    // has it, starts from the template with its ID in the title, goes in its kind's directory,
    // and is in that kind's regenerated index.
    #[test]
    fn new_adrs_take_a_free_minute() {
        let scratch = Scratch::new("adr-new");
        scratch.write("docs/design/README.md", "");
        // The indexes' preamble cites these four, and the first new ADR below.
        let cited = [("0000", "records"), ("0015", "names"), ("20261129-0742", "k")];
        for (number, name) in cited.into_iter().chain([("20261129-1613", "in-force")]) {
            let text = format!("# ADR-{number}: T\n\n- Summary: S.\n");
            scratch.write(&format!("docs/design/{number}-{name}.md"), &text);
        }
        let first = new_adr(scratch.root(), Kind::Policy, "first-rule", stamp(18, 56)).unwrap();
        assert_eq!(first.to_string_lossy(), "docs/design/20261128-1856-first-rule.md");
        let text = fs::read_to_string(scratch.root().join(&first)).unwrap();
        assert!(text.starts_with("# ADR-20261128-1856: First rule\n\n- Date: 2026-11-28\n"));
        assert!(!text.contains("Status:"), "an ADR on main is in force: {text}");
        assert!(text.contains("- Date: 2026-11-28\n"), "{text}");
        let second = new_adr(scratch.root(), Kind::Technical, "second", stamp(18, 56)).unwrap();
        assert_eq!(second.to_string_lossy(), "docs/decisions/20261128-1857-second.md");
        let entries = index::entries(scratch.root()).unwrap();
        for kind in Kind::ALL {
            let written = fs::read_to_string(scratch.root().join(kind.index())).unwrap();
            assert_eq!(written, index::render(&entries, kind));
            let row = "[20261128-1857](20261128-1857-second.md)";
            assert_eq!(written.contains(row), kind == Kind::Technical, "{written}");
        }
        assert_eq!(index::check(scratch.root()).unwrap(), Vec::new(), "the indexes are current");
        let unedited = check(scratch.root()).unwrap();
        let rules: Vec<&str> = unedited.iter().map(|violation| violation.rule).collect();
        assert_eq!(rules, ["adr-summary"; 2], "an unedited summary cannot merge");
        assert!(unedited[0].message.contains("the template's summary"), "{}", unedited[0]);
        let edited = text.replace(index::PLACEHOLDER_SUMMARY, "A rule.");
        scratch.write(&first.to_string_lossy(), &edited);
        assert_eq!(check(scratch.root()).unwrap().len(), 1, "only the second is unedited");
        let error = new_adr(scratch.root(), Kind::Policy, "Bad_Slug", stamp(19, 3)).unwrap_err();
        assert!(error.contains("is no slug"), "{error}");
    }

    // Goal: the template has the six sections and the header that the per-file ADR rules ask
    // for, so the edit hook is quiet while the author writes; only the workspace rule
    // `adr-summary` asks for the real summary.
    #[test]
    fn the_template_passes_the_per_file_adr_rules() {
        let scratch = Scratch::new("adr-template");
        scratch.write("docs/design/README.md", "");
        for (kind, minute) in Kind::ALL.into_iter().zip([58, 59]) {
            let path = new_adr(scratch.root(), kind, "x", stamp(23, minute)).unwrap();
            assert!(path.starts_with(kind.directory()), "{}", path.display());
            let text = fs::read_to_string(scratch.root().join(&path)).unwrap();
            let violations = crate::tidy::check_single_file(scratch.root(), &path, &text).unwrap();
            assert_eq!(violations, Vec::new());
        }
    }
}

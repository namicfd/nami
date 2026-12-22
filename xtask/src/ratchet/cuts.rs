//! Listed cuts: a loosening that the pull request's policy ADR names, and that a code owner
//! approves (ADR-0022, point 8, as ADR-20261222-1448 amends it).
//!
//! Each way in which a finding says that the head is looser than the base is a [`Cut`], one line
//! of text: `tidy rule line-length: removed`. A pull request that cuts on purpose lists these
//! lines in its policy ADR, in a fenced block that starts at the first column with
//! [`FENCE`], one cut a line; blank lines and lines that start with `#` are left out. The
//! summary prints the lines of the cuts that no list names, ready to copy.
//!
//! The list and the cuts found must be the same, in both directions ([`judge`]). A cut that is
//! not listed stays the finding it is, and a listed line that nothing in the head cuts is a
//! finding of its own; no approval lifts either. The cuts that are listed are then unproven until
//! a code owner approves the head commit: the reviewer app's approval does not count for them,
//! nor does a review that CODEOWNERS will ask for.
//!
//! **What a line stands for.** Removing a rule or a lint also loses every report of it, so all of
//! those are the one cut `removed`, and only those: a report of another rule that is lost on the
//! same case is a cut of that rule. Every other line names one loosening: what is no longer
//! reported, and where, or one field of a ban. It leaves out the path that a case was planted at,
//! since the placements are drawn again for each head commit, so it covers the loss at any path;
//! the findings behind the listed cuts are printed with their placements.
//!
//! **What is no cut.** A finding without a [`Cut`] cannot be listed: a rule without a case, a
//! rule that fires on correct code, a UI case that its library does not reproduce, a file that
//! cannot be read, and every finding of the review gate. The fix is in the pull request.
//!
//! **Which lines are the pull request's.** Those that the head's policy ADRs hold more often than
//! the base's do. So the lists of merged ADRs count for nothing, also when an ADR is renamed, and
//! a rule that came back can be cut again by a new ADR.
//!
//! Known limit: a rule narrowed only for paths that few placements reach may be found on one head
//! commit and not on the next, and the list then fails on one of them. The committed snapshots name
//! such a cut each time only if it shows at one of their fixed paths.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{fmt, fs, io, mem};

use super::{Check, Finding, Reason, Step, Tools, Verdict, source};

/// The directory of the policy ADRs, which a code owner approves; the lists are read there only.
const POLICY_DIRECTORY: &str = "docs/design";

/// The line that opens a list of cuts.
pub const FENCE: &str = "```ratchet-cuts";

/// The line that closes it.
const FENCE_END: &str = "```";

/// What a cut says of a rule or lint that is gone.
const REMOVED: &str = "removed";

/// What a cut says of a rule that the committed snapshots lack ([`Cut::in_snapshots`]).
const UNRECORDED: &str = "not in the snapshots";

/// One way in which the head is looser than the base. Its text is the line that lists it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cut {
    /// What is loosened: a rule, a lint, or the module that lost a call.
    subject: String,
    /// What it lost.
    what: String,
}

impl Cut {
    /// The cut `what` of the tidy rule or ban `rule_id`.
    #[must_use]
    pub fn of_rule<Lost: fmt::Display>(rule_id: &str, what: Lost) -> Self {
        Self::new(format!("tidy rule {rule_id}"), what)
    }

    /// The cut `what` of the dylint lint `name`.
    #[must_use]
    pub fn of_lint<Lost: fmt::Display>(name: &str, what: Lost) -> Self {
        Self::new(format!("lint {name}"), what)
    }

    /// The cut `what` of the module at `path`.
    #[must_use]
    pub fn of_module<Lost: fmt::Display>(path: &str, what: Lost) -> Self {
        Self::new(path.to_owned(), what)
    }

    /// The tidy rule or ban `rule_id` is gone.
    #[must_use]
    pub fn removed_rule(rule_id: &str) -> Self {
        Self::of_rule(rule_id, REMOVED)
    }

    /// The dylint lint `name` is gone.
    #[must_use]
    pub fn removed_lint(name: &str) -> Self {
        Self::of_lint(name, REMOVED)
    }

    /// This cut as the committed snapshots show it. They lack a rule that is gone, but also one
    /// whose snapshot alone is gone, so there a removal only says that they lack it: whether the
    /// rule is `removed` is for the registry to say.
    #[must_use]
    pub fn in_snapshots(self) -> Self {
        if self.what == REMOVED { Self::new(self.subject, UNRECORDED) } else { self }
    }

    /// The cut `what` of `subject`, as one line of a list.
    fn new<Lost: fmt::Display>(subject: String, what: Lost) -> Self {
        let cut = Self { subject, what: what.to_string() };
        assert!(!cut.what.is_empty(), "a cut says what is lost");
        assert!(!cut.to_string().contains('\n'), "a cut is one line of a list");
        cut
    }
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.subject, self.what)
    }
}

/// The lines of the lists in `text`, one ADR, in their order.
///
/// # Errors
///
/// A list that is never closed: what it names is not known.
fn lines_of(text: &str) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut is_open = false;
    for line in text.lines().map(str::trim_end) {
        if is_open {
            if line == FENCE_END {
                is_open = false;
            } else if !line.trim().is_empty() && !line.starts_with('#') {
                found.push(line.trim().to_owned());
            } else {
                // A blank line or a comment.
            }
        } else if line == FENCE {
            is_open = true;
        } else {
            // The ADR's own text.
        }
    }
    if is_open {
        return Err(format!("its `{FENCE}` block is never closed"));
    }
    Ok(found)
}

/// Every line of the lists in the policy ADRs of the tree at `root`: how often it is there, and
/// the last ADR that holds it. A tree without the directory holds none.
///
/// # Errors
///
/// The directory or an ADR cannot be read, an ADR is a symbolic link, or a list is never closed.
fn lists_of(root: &Path) -> Result<BTreeMap<String, (u32, String)>, String> {
    let unreadable = |error: io::Error| format!("cannot read {POLICY_DIRECTORY}: {error}");
    let entries = match fs::read_dir(root.join(POLICY_DIRECTORY)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        listed => listed.map_err(unreadable)?,
    };
    let mut names = Vec::new();
    for entry in entries {
        names.push(entry.map_err(unreadable)?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let is_markdown = |name: &&String| Path::new(name).extension().is_some_and(|end| end == "md");
    for name in names.iter().filter(is_markdown) {
        let relative = format!("{POLICY_DIRECTORY}/{name}");
        let text = source::read_optional(root, &relative)?.unwrap_or_default();
        for line in lines_of(&text).map_err(|reason| format!("{relative}: {reason}"))? {
            let held = found.entry(line).or_default();
            *held = (held.0 + 1, relative.clone());
        }
    }
    assert!(found.values().all(|(count, _)| *count > 0), "a line that is held is counted");
    Ok(found)
}

/// The cuts that the pull request lists, each with its ADR: the lines that the head's policy ADRs
/// hold more often than the base's.
///
/// # Errors
///
/// Either tree's lists cannot be read.
fn listed(base: &Path, head: &Path) -> Result<BTreeMap<String, String>, String> {
    let before = lists_of(base).map_err(|reason| format!("base: {reason}"))?;
    let after = lists_of(head).map_err(|reason| format!("head: {reason}"))?;
    let held = |line: &String| before.get(line).map_or(0, |(count, _)| *count);
    let added: BTreeMap<String, String> = after
        .iter()
        .filter(|(line, (count, _))| *count > held(line))
        .map(|(line, (_, file))| (line.clone(), file.clone()))
        .collect();
    assert!(added.len() <= after.len(), "the pull request lists lines of the head");
    Ok(added)
}

/// The lines that list `finding`: its cuts, with each cut of a rule or lint in `removed` as that
/// removal. None for a finding that is no cut.
fn lines_for(finding: &Finding, removed: &BTreeSet<String>) -> BTreeSet<String> {
    let line = |cut: &Cut| {
        if removed.contains(&cut.subject) {
            Cut { subject: cut.subject.clone(), what: REMOVED.to_owned() }.to_string()
        } else {
            cut.to_string()
        }
    };
    let lines: BTreeSet<String> = finding.cuts.iter().map(line).collect();
    assert_eq!(lines.is_empty(), finding.cuts.is_empty(), "every cut has a line");
    lines
}

/// The step [`Step::Cuts`]: compares the cuts that the pull request lists with those that the
/// steps before it found, and takes out of the findings the ones whose every cut is listed.
///
/// A listed line that nothing cuts is a finding, unless evidence is missing: then what the head
/// cuts is not all known, and the verdict fails or is no verdict whoever approves. What is listed
/// and found is unproven until a code owner approves the head commit ([`Reason::UnapprovedCut`]).
/// Lists that cannot be read are missing evidence, and every finding stays.
pub(super) fn judge(base: &Path, head: &Path, tools: &Tools<'_>, verdict: &mut Verdict) {
    verdict.enter(Step::Cuts);
    verdict.reach(Step::Cuts, tools);
    let listed = match verdict.inject(Step::Cuts, tools, listed(base, head)) {
        Ok(listed) => listed,
        Err(reason) => return verdict.fail(Step::Cuts, reason),
    };
    let all = mem::take(&mut verdict.findings);
    let count = all.len();
    let removed: BTreeSet<String> = all
        .iter()
        .flat_map(|finding| &finding.cuts)
        .filter(|cut| cut.what == REMOVED)
        .map(|cut| cut.subject.clone())
        .collect();
    let (mut cuts, mut unlisted) = (BTreeSet::new(), BTreeSet::new());
    for finding in all {
        let lines = lines_for(&finding, &removed);
        let (named, unnamed): (Vec<String>, Vec<String>) =
            lines.into_iter().partition(|line| listed.contains_key(line));
        let is_listed = !named.is_empty() && unnamed.is_empty();
        cuts.extend(named);
        unlisted.extend(unnamed);
        if is_listed {
            verdict.listed.push(finding);
        } else {
            verdict.findings.push(finding);
        }
    }
    assert_eq!(verdict.findings.len() + verdict.listed.len(), count, "no finding is dropped");
    if verdict.is_settleable() {
        for (line, file) in listed.iter().filter(|(line, _)| !cuts.contains(*line)) {
            let message = format!(
                "it lists the cut `{line}`, which the ratchet does not find in this pull request; \
                 take the line out, or write it as the summary prints the cuts it finds \
                 (ADR-20261222-1448)"
            );
            verdict.record(Finding::new(file, Check::Cuts, message));
        }
    }
    verdict.unlisted = unlisted.into_iter().collect();
    verdict.cuts = cuts.into_iter().collect();
    if !verdict.cuts.is_empty() {
        verdict.ran(Check::Cuts);
        let what = format!(
            "{} listed cut(s) need a code owner's approval of the head commit; the reviewer \
             app's is not enough (ADR-20261222-1448)",
            verdict.cuts.len()
        );
        verdict.needs_owner(Reason::UnapprovedCut, what);
    }
}

#[cfg(test)]
mod tests {
    use super::{Cut, lines_of, listed};
    use crate::tidy::scratch::Scratch;

    // Goal: a list holds the lines between its fences, without blank lines and comments, from
    // each block; a fence that is indented or has another name opens none, and one that is never
    // closed is an error.
    #[test]
    fn lists_are_read() {
        let text = "# An ADR\n\n```ratchet-cuts\n# Why.\ntidy rule a: removed\n\n  lint b: x  \n\
                    ```\ntidy rule c: removed\n```text\ntidy rule d: removed\n```\n   \
                    ```ratchet-cuts\ntidy rule e: removed\n```ratchet-cuts\nlint f: removed\n```\n";
        let expected = ["tidy rule a: removed", "lint b: x", "lint f: removed"];
        assert_eq!(lines_of(text), Ok(expected.map(str::to_owned).to_vec()));
        let open = lines_of("```ratchet-cuts\ntidy rule a: removed\n").unwrap_err();
        assert!(open.contains("never closed"), "{open}");
        assert_eq!(lines_of(""), Ok(Vec::new()));
    }

    // Goal: the pull request lists what its policy ADRs hold beyond the base's: a merged list
    // counts for nothing, renamed or not, a line that a new ADR repeats counts again, and a
    // technical ADR lists nothing.
    #[test]
    fn only_the_pull_request_s_lines_count() {
        let (base, head) = (Scratch::new("cuts-base"), Scratch::new("cuts-head"));
        let list = |lines: &str| format!("```ratchet-cuts\n{lines}```\n");
        let old = list("tidy rule a: removed\ntidy rule b: removed\n");
        base.write("docs/design/0001-old.md", &old);
        head.write("docs/design/0001-renamed.md", &old);
        assert_eq!(listed(base.root(), head.root()).map(|lines| lines.len()), Ok(0));
        head.write("docs/decisions/0002-technical.md", &list("tidy rule c: removed\n"));
        head.write("docs/design/0003-new.md", &list("tidy rule a: removed\nlint d: removed\n"));
        let found = listed(base.root(), head.root()).expect("the lists read");
        let lines: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(lines, ["lint d: removed", "tidy rule a: removed"]);
        assert_eq!(found["lint d: removed"], "docs/design/0003-new.md");
        head.write("docs/design/0004-open.md", "```ratchet-cuts\n");
        let open = listed(base.root(), head.root()).unwrap_err();
        assert!(open.starts_with("head: docs/design/0004-open.md: "), "{open}");
        let empty = Scratch::new("cuts-empty");
        assert_eq!(listed(empty.root(), empty.root()).map(|cuts| cuts.len()), Ok(0));
    }

    // Goal: a cut prints as the line that lists it.
    #[test]
    fn cuts_print_as_their_lines() {
        assert_eq!(Cut::removed_rule("line-length").to_string(), "tidy rule line-length: removed");
        assert_eq!(Cut::removed_lint("nami_fake").to_string(), "lint nami_fake: removed");
        let call = Cut::of_module("xtask/src/tidy/text.rs", "check no longer calls check_a");
        assert_eq!(call.to_string(), "xtask/src/tidy/text.rs: check no longer calls check_a");
        let gone = Cut::removed_rule("line-length").in_snapshots();
        assert_eq!(gone.to_string(), "tidy rule line-length: not in the snapshots");
        assert_eq!(call.clone().in_snapshots(), call, "only a removal reads differently");
    }
}

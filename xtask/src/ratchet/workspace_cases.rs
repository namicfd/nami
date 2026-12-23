//! The workspace corpus: the cases of tidy's workspace rules (ADR-20261204-0428).
//!
//! A workspace rule, such as `expect-budget` or `rules-doc`, reports on a whole tree, so its
//! case is a whole tree, written as one text file in `xtask/fixtures/workspace/<rule-id>/`, the
//! directory that names the rule. A firing case, `<case>.fires.fixture`, is a small broken
//! workspace on which the rule fires; a passing case, `<case>.passes.fixture`, is one on which
//! it does not. The file holds every file of the tree, each after a line `==> <path> <==` that
//! names it, the way `head` prints several files:
//!
//! ```text
//! ==> xtask/expect-budget.txt <==
//! 0
//! ==> docs/RULES.md <==
//! A committed copy.
//! ```
//!
//! A file's text is its lines up to the next such line, each ending in a newline, so a case
//! cannot hold a file with a line of that form or without a final newline. One text file per
//! case keeps rustfmt, the edit hook, cargo, insta and tidy's own walk away from the
//! deliberate violations, and a case may hold a manifest without being a build file
//! (`class::BUILD_FILES`).
//!
//! For each base case the observer writes the tree into a scratch directory and runs the
//! head's `cargo xtask tidy --root` on it ([`observe`]). The judge writes the tree again, runs
//! the base's tidy on it, which is the code running here, and compares what each reports of
//! the case's rule, as `(path, line)` pairs ([`judge`]). On a firing case the head must report
//! every pair the base reports; on a passing case, where the base reports none, the head must
//! report none either. A passing case pins a count from both sides: `expect-budget` fires
//! whether the count is above or below the budget, so only a tree whose count equals its budget
//! shows a head that counts one more or one fewer. Reports of other rules are not compared: a
//! case pins its own rule, and the rules that happen to fire on it as well, such as
//! `planned-task` on every tree without plans, change with the registry.
//!
//! Known limit: the trees are not disguised the way the tidy corpus disguises its fixtures'
//! headers, so a head written to recognise a case could pass it. That takes code whose only
//! purpose is to defeat the check, which the threat model leaves to review (ADR-0022, point 4).

use std::collections::BTreeSet;
use std::path::Path;
use std::{fs, io};

use super::corpus::parse_reports;
use super::cuts::Cut;
use super::observations::{Observations, Run};
use super::tree::is_plain_relative;
use super::{Check, Compared, Finding, Step, Verdict};
use crate::tidy;

/// Where the workspace cases live, relative to the root.
pub(crate) const CASE_DIRECTORY: &str = "xtask/fixtures/workspace";

/// The name ending of a firing case.
const FIRES_SUFFIX: &str = ".fires.fixture";

/// The name ending of a passing case.
const PASSES_SUFFIX: &str = ".passes.fixture";

/// The start and the end of the line that names a file of a case.
const HEADER: (&str, &str) = ("==> ", " <==");

/// The mode of a run of the head's tidy on a case, as the observations record it.
const MODE: &str = "workspace";

/// The exit code of `tidy --root` for a tree that breaks a rule.
const EXIT_TREE_VIOLATIONS: i32 = 1;

/// Lines of a failing tool's output that a failure quotes.
const QUOTED_LINES: usize = 8;

/// A workspace case of the base, which must still hold through the head's tidy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Case {
    /// The id of the rule it is about: the name of its directory.
    pub identifier: String,
    /// True for `<case>.fires.fixture`, false for `<case>.passes.fixture`.
    pub fires: bool,
    /// Its path below the root, which names it in runs and findings.
    pub file: String,
    /// The files of its tree: each path, relative to the tree, with its text.
    pub files: Vec<(String, String)>,
}

/// The files of [`CASE_DIRECTORY`] below `root`, by path below `root`, with their bytes: each a
/// regular file `<rule-id>/<case>.fires.fixture` or `<rule-id>/<case>.passes.fixture`. A tree
/// without the directory has no cases.
///
/// # Errors
///
/// Returns what is wrong: anything else in the directory, such as a link, a file at the top or
/// a nested directory, or a directory that cannot be read.
pub(crate) fn files(root: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let unreadable = |error: io::Error| format!("cannot read {CASE_DIRECTORY}: {error}");
    match fs::symlink_metadata(root.join(CASE_DIRECTORY)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unreadable(error)),
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!("{CASE_DIRECTORY} is not a directory"));
        }
        Ok(_) => {}
    }
    let mut found = Vec::new();
    for rule in sorted_entries(&root.join(CASE_DIRECTORY)).map_err(unreadable)? {
        let directory = format!("{CASE_DIRECTORY}/{rule}");
        let metadata = fs::symlink_metadata(root.join(&directory)).map_err(unreadable)?;
        if !metadata.is_dir() {
            return Err(format!("{directory} is no directory named after a rule"));
        }
        for name in sorted_entries(&root.join(&directory)).map_err(unreadable)? {
            let file = format!("{directory}/{name}");
            let is_file = fs::symlink_metadata(root.join(&file)).map_err(unreadable)?.is_file();
            let stem = name.strip_suffix(FIRES_SUFFIX).or_else(|| name.strip_suffix(PASSES_SUFFIX));
            if !is_file || stem.is_none_or(str::is_empty) {
                return Err(format!(
                    "{file} is no regular file `<case>{FIRES_SUFFIX}` or `<case>{PASSES_SUFFIX}`"
                ));
            }
            found.push((file.clone(), fs::read(root.join(&file)).map_err(unreadable)?));
        }
    }
    let is_case = |file: &str| file.ends_with(FIRES_SUFFIX) || file.ends_with(PASSES_SUFFIX);
    assert!(found.iter().all(|(file, _)| is_case(file)), "only cases are listed");
    Ok(found)
}

/// The names in `directory`, sorted.
///
/// # Errors
///
/// When the directory cannot be read, or a name is not valid UTF-8.
fn sorted_entries(directory: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for listed in fs::read_dir(directory)? {
        let name = listed?.file_name().into_string().map_err(|name| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a name not in UTF-8: {}", name.display()),
            )
        })?;
        names.push(name);
    }
    names.sort();
    assert!(
        names.windows(2).all(|pair| matches!(pair, [first, second] if first < second)),
        "a directory lists a name once"
    );
    Ok(names)
}

/// Every workspace case of the base, sorted by path.
///
/// # Errors
///
/// Returns what is wrong with the directory ([`files`]) or with a case ([`parse`]).
pub(crate) fn cases(base: &Path) -> Result<Vec<Case>, String> {
    let mut found = Vec::new();
    for (file, bytes) in files(base).map_err(|reason| format!("the base's {reason}"))? {
        let rule_id = file
            .strip_prefix(CASE_DIRECTORY)
            .and_then(|rest| rest.split('/').nth(1))
            .expect("a case lies in a directory named after its rule")
            .to_owned();
        let text = String::from_utf8(bytes)
            .map_err(|_| format!("the base's {file} is not valid UTF-8"))?;
        let parsed = parse(&text).map_err(|reason| format!("the base's {file}: {reason}"))?;
        let fires = file.ends_with(FIRES_SUFFIX);
        found.push(Case { identifier: rule_id, fires, file, files: parsed });
    }
    assert!(found.iter().all(|case| !case.files.is_empty()), "every case holds a file");
    Ok(found)
}

/// The files of a case's text: each path, relative to the tree, with its text.
///
/// # Errors
///
/// Returns what is wrong: text before the first file, a line that starts with `==>`, after any
/// leading whitespace, and is no file's line (trailing whitespace aside), a path that is not
/// plain and relative, a path named twice, a path that is both a file and a directory, or no
/// file at all.
pub(crate) fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let (start, end) = HEADER;
    let mut found: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with(start.trim_end()) {
            let header = line.trim_end();
            let path = header
                .strip_prefix(start)
                .and_then(|rest| rest.strip_suffix(end))
                .filter(|path| path.trim() == *path)
                .ok_or_else(|| format!("`{line}` is no line `{start}<path>{end}`"))?;
            if !is_plain_relative(Path::new(path)) {
                return Err(format!("`{path}` is not a plain relative path"));
            }
            if found.iter().any(|(known, _)| known == path) {
                return Err(format!("`{path}` is named twice"));
            }
            found.push((path.to_owned(), String::new()));
            continue;
        }
        let Some((_, content)) = found.last_mut() else {
            return Err(format!("text before the first `{start}<path>{end}` line"));
        };
        content.push_str(line);
        content.push('\n');
    }
    for (path, _) in &found {
        let below = |(other, _): &&(String, String)| Path::new(other).starts_with(path);
        if found.iter().filter(below).count() > 1 {
            return Err(format!("`{path}` is both a file and a directory"));
        }
    }
    if found.is_empty() {
        return Err(format!("it names no file with a line `{start}<path>{end}`"));
    }
    Ok(found)
}

/// Writes the tree of `case` at `destination`, which is emptied first.
///
/// # Errors
///
/// When the directory cannot be emptied or a file cannot be written.
fn write(case: &Case, destination: &Path) -> io::Result<()> {
    assert!(destination.is_absolute(), "a case is written at an absolute path");
    assert!(case.files.iter().all(|(path, _)| is_plain_relative(Path::new(path))), "plain paths");
    if fs::symlink_metadata(destination).is_ok() {
        fs::remove_dir_all(destination)?;
    }
    fs::create_dir_all(destination)?;
    for (relative, text) in &case.files {
        let path = destination.join(relative);
        fs::create_dir_all(path.parent().expect("a file below the tree has a parent"))?;
        fs::write(&path, text)?;
    }
    Ok(())
}

/// True if `root` holds a firing workspace case of the rule `id`: a regular file
/// `<case>.fires.fixture` in `xtask/fixtures/workspace/<id>/`, reached without a symbolic link. An
/// id that is not one plain path component, which the head's registry could hold, has none.
///
/// # Errors
///
/// When a path on the way is a symbolic link, which the judge never follows, or cannot be read.
pub(crate) fn has_case(root: &Path, rule_id: &str) -> Result<bool, String> {
    let is_component =
        is_plain_relative(Path::new(rule_id)) && Path::new(rule_id).components().count() == 1;
    if !is_component {
        return Ok(false);
    }
    let relative = format!("{CASE_DIRECTORY}/{rule_id}");
    let unreadable = |error: io::Error| format!("cannot read {relative}: {error}");
    let mut path = root.to_path_buf();
    for part in Path::new(&relative).components() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(unreadable(error)),
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!("{relative} goes through a symbolic link"));
            }
            Ok(_) => {}
        }
    }
    if !path.is_dir() {
        return Ok(false);
    }
    for name in sorted_entries(&path).map_err(unreadable)? {
        let metadata = fs::symlink_metadata(path.join(&name)).map_err(unreadable)?;
        if metadata.is_file() && name.len() > FIRES_SUFFIX.len() && name.ends_with(FIRES_SUFFIX) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The workspace cases' part of the phase of `observe` for [`Step::TidyCorpus`], which calls
/// it with the head's xtask: writes each base case into a scratch directory and runs the head's
/// `tidy --root` on it, into `observed`. Runs head code; judges nothing. What fails is recorded
/// as the phase's failure, and the runs gathered are kept.
pub(crate) fn observe(compared: &Compared<'_>, head_xtask: &Path, observed: &mut Observations) {
    let Compared { base, tools, .. } = *compared;
    assert!(!head_xtask.as_os_str().is_empty(), "the head's xtask is named");
    let is_case_run = |run: &Run| run.mode == MODE;
    assert!(!observed.runs.iter().any(is_case_run), "the workspace cases are observed once");
    let cases = match cases(base) {
        Ok(cases) => cases,
        Err(reason) => return observed.fail(Step::TidyCorpus, reason),
    };
    for (index, case) in cases.iter().enumerate() {
        let tree = tools.work.join(format!("workspace-{index}"));
        match write(case, &tree) {
            Ok(()) => observed.runs.push(run_tidy(head_xtask, case, &tree)),
            Err(error) => {
                observed.fail(Step::TidyCorpus, format!("cannot write {}: {error}", case.file));
            }
        }
        if let Err(error) = fs::remove_dir_all(&tree) {
            observed.fail(Step::TidyCorpus, format!("cannot remove {}: {error}", tree.display()));
        }
    }
    let runs = observed.runs.iter().filter(|run| is_case_run(run)).count();
    assert!(runs <= cases.len(), "at most one run per case");
}

/// Runs the head's `xtask tidy --root` on the tree at `tree`, written from `case`.
fn run_tidy(head_xtask: &Path, case: &Case, tree: &Path) -> Run {
    assert!(tree.is_dir(), "the case's tree is written before tidy runs on it");
    let mut command = super::command(head_xtask, tree);
    let _command = command.arg("tidy").arg("--root").arg(tree);
    let output = command.output();
    let lossy = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Run {
        subject: case.file.clone(),
        placement: String::new(),
        covers: Vec::new(),
        mode: MODE.to_owned(),
        exit: output.as_ref().ok().and_then(|finished| finished.status.code()),
        stdout: output.as_ref().map_or_else(ToString::to_string, |done| lossy(&done.stdout)),
        stderr: output.as_ref().map_or_else(|_| String::new(), |done| lossy(&done.stderr)),
    }
}

/// The workspace half of [`Step::TidyCorpus`]: judges the recorded runs of the head's tidy on
/// the base's workspace cases, read from the base's own checkout. A case without its run, a run
/// that cannot be read, a case that the base's own tidy does not hold, or a run of no case each
/// fail the step, and none of them drops a finding of another case. Without `observations` of these
/// trees it judges nothing: the tidy corpus's half of the step records that.
pub(crate) fn judge(
    compared: &Compared<'_>,
    observations: Option<&Observations>,
    verdict: &mut Verdict,
) {
    let Compared { base, tools, .. } = *compared;
    let Some(observed) = observations else {
        return;
    };
    let cases = match verdict.inject(Step::TidyCorpus, tools, cases(base)) {
        Ok(cases) => cases,
        Err(reason) => return verdict.fail(Step::TidyCorpus, reason),
    };
    verdict.ran(Check::WorkspaceCorpus);
    for (index, case) in cases.iter().enumerate() {
        let tree = tools.work.join(format!("workspace-base-{index}"));
        let judged = base_reports(case, &tree).and_then(|expected| {
            let run = run_of(observed, case)?;
            Ok(compare(case, &expected, &head_reports(case, run)?))
        });
        match verdict.inject(Step::TidyCorpus, tools, judged) {
            Ok(found) => found.into_iter().for_each(|finding| verdict.record(finding)),
            Err(problem) => verdict.fail(Step::TidyCorpus, problem),
        }
    }
    let recorded = observed.runs.iter().filter(|run| run.mode == MODE).count();
    if recorded != cases.len() {
        let reason = format!(
            "the observations hold {recorded} `tidy --root` run(s) of workspace cases, and the \
             base has {} case(s)",
            cases.len()
        );
        verdict.fail(Step::TidyCorpus, reason);
    }
}

/// The one recorded run of the head's tidy on `case`.
fn run_of<'a>(observed: &'a Observations, case: &'a Case) -> Result<&'a Run, String> {
    let mut runs = observed.runs_of(&case.file, MODE);
    let run = runs.next().ok_or_else(|| format!("no `tidy --root` run of {}", case.file))?;
    if runs.next().is_some() {
        return Err(format!("more than one `tidy --root` run of {}", case.file));
    }
    assert_eq!(run.subject, case.file, "the run is of this case");
    Ok(run)
}

/// The `(path, line)` pairs at which the base's tidy reports the case's rule, on its tree
/// written at `tree`.
///
/// # Errors
///
/// When the tree cannot be written, checked or removed, or the base does not report the rule on
/// a firing case or reports it on a passing one: then the base is broken, and the ratchet
/// cannot judge against it.
fn base_reports(case: &Case, tree: &Path) -> Result<BTreeSet<(String, u32)>, String> {
    write(case, tree).map_err(|error| format!("cannot write {}: {error}", case.file))?;
    let checked = tidy::check(tree);
    let removed = fs::remove_dir_all(tree);
    let violations =
        checked.map_err(|error| format!("the base's tidy cannot check {}: {error}", case.file))?;
    removed.map_err(|error| format!("cannot remove {}: {error}", tree.display()))?;
    let pairs: BTreeSet<(String, u32)> = violations
        .iter()
        .filter(|violation| violation.rule == case.identifier)
        .map(|violation| (violation.path.to_string_lossy().into_owned(), violation.line))
        .collect();
    if pairs.is_empty() == case.fires {
        let what = if case.fires { "does not fire" } else { "fires" };
        return Err(format!(
            "the base's {} {what} `{}` under the base's own tidy; the base is broken, and the \
             ratchet cannot judge against it",
            case.file, case.identifier
        ));
    }
    Ok(pairs)
}

/// The `(path, line)` pairs at which the head's run reports the case's rule, if its exit code
/// agrees with what it printed; otherwise no verdict.
fn head_reports(case: &Case, run: &Run) -> Result<BTreeSet<(String, u32)>, String> {
    let reports = parse_reports(&run.stderr);
    let agrees = match run.exit {
        Some(0) => reports.is_empty(),
        Some(EXIT_TREE_VIOLATIONS) => !reports.is_empty(),
        _ => false,
    };
    if !agrees {
        return Err(format!(
            "the head's `tidy --root` on {} exited with {:?} and printed {} violation(s); a tool \
             that does not answer cannot be judged: {}",
            case.file,
            run.exit,
            reports.len(),
            super::tail(&run.stderr, QUOTED_LINES)
        ));
    }
    let pairs = reports
        .into_iter()
        .filter(|report| report.rule == case.identifier)
        .map(|report| (report.path, report.line))
        .collect();
    Ok(pairs)
}

/// The findings for one case: on a firing case, each pair of `expected` that the head did not
/// report, a cut of its rule; on a passing case, where `expected` is empty, each pair the head
/// reported, which is no cut.
fn compare(
    case: &Case,
    expected: &BTreeSet<(String, u32)>,
    found: &BTreeSet<(String, u32)>,
) -> Vec<Finding> {
    assert!(case.fires || expected.is_empty(), "the base reports nothing on a passing case");
    let rule = &case.identifier;
    let message = |path: &str, line: u32| {
        if case.fires {
            format!(
                "this case breaks `{rule}` at {path}:{line}, which the base's tidy reports and \
                 the head's `cargo xtask tidy` does not, so the PR loosens `{rule}`; make it \
                 report this case again (ADR-20261204-0428)"
            )
        } else {
            format!(
                "the head's `cargo xtask tidy` reports `{rule}` at {path}:{line} on this passing \
                 case, which the base accepts, so the PR changes what `{rule}` counts or makes it \
                 fire on a correct tree; make it accept this case again (ADR-20261204-0428)"
            )
        }
    };
    let differing: Vec<&(String, u32)> = if case.fires {
        expected.difference(found).collect()
    } else {
        found.difference(expected).collect()
    };
    differing
        .into_iter()
        .map(|(path, line)| {
            let place = format!("not reported at {path}:{line} of {}", case.file);
            let cut = case.fires.then(|| Cut::of_rule(rule, place));
            let finding = Finding::new(&case.file, Check::WorkspaceCorpus, message(path, *line));
            finding.with_cuts(cut)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::fs::Permissions;
    use std::os::unix;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use super::{CASE_DIRECTORY, Case, cases, files, has_case, judge, observe, parse, write};
    use crate::ratchet::observations::Observations;
    use crate::ratchet::{Check, Compared, Tools, Verdict, plain_tools, source};
    use crate::tidy;
    use crate::tidy::registry::{self, RuleKind};
    use crate::tidy::scratch::Scratch;

    /// The violations of the case's own rule that tidy reports on its tree, as
    /// `path:line: message`.
    fn fired(case: &Case, work: &Path) -> Vec<String> {
        let tree = work.join("tree");
        write(case, &tree).unwrap();
        let violations = tidy::check(&tree).unwrap();
        violations
            .iter()
            .filter(|violation| violation.rule == case.identifier)
            .map(|violation| {
                format!("{}:{}: {}", violation.path.display(), violation.line, violation.message)
            })
            .collect()
    }

    // Goal: every workspace case on `main` holds under `main`'s tidy, so that the ratchet can
    // judge against it: a firing case fires its rule, a passing one does not. The counting cases
    // sit one step from the line: each density crate holds one function of one kind with one
    // assertion, so a head that counts one assertion more or drops that kind of function stops
    // firing it, and the budget's passing case catches a count one off either way.
    #[test]
    fn every_workspace_case_holds() {
        let all = cases(&crate::workspace_root()).unwrap();
        let ids: Vec<&str> =
            all.iter().filter(|case| case.fires).map(|case| case.identifier.as_str()).collect();
        for rule_id in ["assertion-density", "expect-budget", "planned-task", "rules-doc"] {
            assert!(ids.contains(&rule_id), "{rule_id} has a firing workspace case");
        }
        assert!(all.iter().any(|case| !case.fires), "a passing case");
        let registered: Vec<&str> = registry::rule_ids_of(RuleKind::Workspace).collect();
        for case in &all {
            assert!(
                registered.contains(&case.identifier.as_str()),
                "{}: no such workspace rule",
                case.file
            );
        }
        let work = Scratch::new("workspace-cases-hold");
        let mut messages = Vec::new();
        for case in &all {
            let found = fired(case, work.root());
            assert_eq!(
                !found.is_empty(),
                case.fires,
                "{} on `{}`: {found:?}",
                case.file,
                case.identifier
            );
            messages.extend(found);
        }
        let pinned = [
            "crates/default:0: 1 assertions across 1 non-trivial functions",
            "crates/free:0: 1 assertions across 1 non-trivial functions",
            "crates/method:0: 1 assertions across 1 non-trivial functions",
            "xtask/expect-budget.txt:1: 7 suppressions, `#[expect]` and cargo-gamma \
             directives, but the budget is 6",
            "xtask/expect-budget.txt:1: only 7 suppressions, `#[expect]` and cargo-gamma \
             directives, remain",
            "xtask/expect-budget.txt:1: the budget file must contain a single",
            "xtask/expect-budget.txt:1: 8 suppressions, `#[expect]` and cargo-gamma \
             directives, but the budget is 7",
        ];
        let is_density = |message: &&String| {
            message.starts_with("crates/") && message.contains(" assertions across ")
        };
        let density = messages.iter().filter(is_density).count();
        assert_eq!(density, 3, "only the three thin crates fall short: {messages:#?}");
        for start in pinned {
            let is_there = messages.iter().any(|message| message.starts_with(start));
            assert!(is_there, "a case reports `{start}`: {messages:#?}");
        }
    }

    // Goal: every rule whose code is in a rule path has a case on `main`, a fixture or a
    // workspace case (ADR-0022, ADR-20261204-0428); the workspace rules of `workspace.rs` and
    // `rules_doc.rs` need theirs.
    #[test]
    fn every_rule_in_a_rule_path_has_a_case_on_main() {
        let root = crate::workspace_root();
        assert_eq!(source::rules_without_cases(&root, &root), Ok(Vec::new()));
        for rule_id in ["assertion-density", "expect-budget", "planned-task", "rules-doc"] {
            assert_eq!(has_case(&root, rule_id), Ok(true), "{rule_id}");
        }
    }

    // Goal: a case's text is read into its files, empty ones included, each line ending in a
    // newline.
    #[test]
    fn cases_are_parsed_into_files() {
        let text = "==> a/b.txt <==\none\ntwo\n==> empty <==\n==> c.rs <==\nfn c() {}";
        let parsed = parse(text).unwrap();
        let written = [("a/b.txt", "one\ntwo\n"), ("empty", ""), ("c.rs", "fn c() {}\n")];
        let expected: Vec<(String, String)> =
            written.iter().map(|(path, body)| ((*path).to_owned(), (*body).to_owned())).collect();
        assert_eq!(parsed, expected);
        let spaced = parse("==> a <==  \nA\n==> b <==\t\n").unwrap();
        let spaced_files = [("a".to_owned(), "A\n".to_owned()), ("b".to_owned(), String::new())];
        assert_eq!(spaced, spaced_files, "trailing whitespace on a file's line is no text");
    }

    // Goal: a case that does not say plainly which files it holds is refused.
    #[test]
    fn malformed_cases_are_refused() {
        let refused = [
            ("text\n==> a <==\n", "text before the first"),
            ("==> a <==\n==> a <==\n", "named twice"),
            ("==> ../a <==\n", "not a plain relative path"),
            ("==> /a <==\n", "not a plain relative path"),
            ("==> a <==\n==> a/b <==\n", "both a file and a directory"),
            ("", "names no file"),
            ("==> a <==\n==>b <==\n", "is no line"),
            ("==> a <==\n  ==> b <==\n", "is no line"),
            ("==> a <==\n==> b<==\n", "is no line"),
            ("==> a <==\n==>  b <==\n", "is no line"),
            ("==> a <==\n==> b <== \n==>\n", "is no line"),
        ];
        for (text, why) in refused {
            let error = parse(text).unwrap_err();
            assert!(error.contains(why), "{text:?}: {error}");
        }
    }

    // Goal: the case directory holds only `<rule-id>/<case>.fires.fixture` and
    // `<rule-id>/<case>.passes.fixture`; anything else is refused, and a tree without it has no
    // cases.
    #[test]
    fn the_case_directory_is_read_strictly() {
        let tree = Scratch::new("workspace-cases-layout");
        assert_eq!(files(tree.root()), Ok(Vec::new()), "no directory, no cases");
        let committed = format!("{CASE_DIRECTORY}/rules-doc/a.fires.fixture");
        tree.write(&committed, "==> docs/RULES.md <==\n");
        tree.write(&format!("{CASE_DIRECTORY}/rules-doc/b.passes.fixture"), "==> x <==\n");
        let listed = files(tree.root()).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].0, committed);
        let read = cases(tree.root()).unwrap();
        let summary: Vec<(&str, bool, usize)> = read
            .iter()
            .map(|case| (case.identifier.as_str(), case.fires, case.files.len()))
            .collect();
        assert_eq!(summary, [("rules-doc", true, 1), ("rules-doc", false, 1)]);
        let strays = [
            ("rules-doc/notes.md", "no regular file"),
            ("rules-doc/a.fixture", "no regular file"),
            ("rules-doc/.fires.fixture", "no regular file"),
            ("rules-doc/.passes.fixture", "no regular file"),
            ("rules-doc/deeper/a.fires.fixture", "no regular file"),
            ("top.fires.fixture", "no directory named after a rule"),
        ];
        for (stray, why) in strays {
            let other = Scratch::new("workspace-cases-stray");
            other.write(&format!("{CASE_DIRECTORY}/{stray}"), "==> a <==\n");
            let error = files(other.root()).unwrap_err();
            assert!(error.contains(why), "{stray}: {error}");
        }
        let linked = Scratch::new("workspace-cases-link");
        linked.write(&format!("{CASE_DIRECTORY}/rules-doc/a.fires.fixture"), "==> a <==\n");
        let target = linked.root().join(CASE_DIRECTORY).join("rules-doc/a.fires.fixture");
        unix::fs::symlink(&target, target.with_file_name("b.fires.fixture")).unwrap();
        assert!(files(linked.root()).unwrap_err().contains("no regular file"), "a link");
        let garbled = Scratch::new("workspace-cases-garbled");
        garbled.write(&format!("{CASE_DIRECTORY}/rules-doc/a.fires.fixture"), "no header\n");
        assert!(cases(garbled.root()).unwrap_err().contains("rules-doc/a.fires.fixture"));
    }

    // Goal: only a case directory that is not there means no cases: one that cannot be reached
    // is an error, for the listing and for the lookup by rule, and so is a file in its place.
    #[test]
    fn an_unreadable_case_directory_is_no_empty_one() {
        let tree = Scratch::new("workspace-cases-unreadable");
        tree.write(&format!("{CASE_DIRECTORY}/a/one.fires.fixture"), "==> x <==\n");
        let parent = tree.root().join("xtask/fixtures");
        fs::set_permissions(&parent, Permissions::from_mode(0o000)).unwrap();
        let listed = files(tree.root());
        let found = has_case(tree.root(), "a");
        fs::set_permissions(&parent, Permissions::from_mode(0o755)).unwrap();
        assert!(listed.unwrap_err().contains("cannot read"), "the listing fails");
        assert!(found.unwrap_err().contains("cannot read"), "the lookup fails");
        let plain = Scratch::new("workspace-cases-file");
        plain.write(CASE_DIRECTORY, "a file where the directory belongs\n");
        assert_eq!(files(plain.root()), Err(format!("{CASE_DIRECTORY} is not a directory")));
    }

    // Goal: a rule has a firing case only through a regular `.fires.fixture` file in its own
    // directory, reached without a link; a passing case alone is none, and an id that is no
    // single path component has none.
    #[test]
    fn cases_are_found_by_rule() {
        let tree = Scratch::new("workspace-cases-has");
        tree.write(&format!("{CASE_DIRECTORY}/a/one.fires.fixture"), "==> x <==\n");
        tree.write(&format!("{CASE_DIRECTORY}/b/notes.md"), "not a case\n");
        tree.write(&format!("{CASE_DIRECTORY}/c"), "a file, not a directory\n");
        tree.write(&format!("{CASE_DIRECTORY}/f/one.passes.fixture"), "==> x <==\n");
        tree.write(&format!("{CASE_DIRECTORY}/g/.fires.fixture"), "==> x <==\n");
        assert_eq!(has_case(tree.root(), "a"), Ok(true));
        for rule_id in ["b", "c", "d", "f", "g", "", "a/one.fires.fixture", "..", "."] {
            assert_eq!(has_case(tree.root(), rule_id), Ok(false), "{rule_id:?}");
        }
        let directory = tree.root().join(CASE_DIRECTORY);
        unix::fs::symlink(directory.join("a"), directory.join("e")).unwrap();
        assert!(has_case(tree.root(), "e").unwrap_err().contains("symbolic link"));
    }

    /// A stand-in for the head's xtask, in `bin`: run as `tidy --root <tree>` in the tree, with
    /// `<tree>` an absolute path, it runs `body`. It compares the tree with its working directory
    /// as physical paths: the temporary directory can lie behind a symbolic link, as macOS's
    /// `/var` does, and the shell sets `$PWD` to the resolved one.
    fn stand_in(bin: &Scratch, body: &str) -> PathBuf {
        let guard = "[ $# = 3 ] && [ \"$1 $2\" = \"tidy --root\" ] && [ \"${3#/}\" != \"$3\" ] \
                     && [ \"$(cd \"$3\" && pwd -P)\" = \"$(pwd -P)\" ]";
        bin.write_program("xtask", &format!("#!/bin/sh\n{guard} || exit 9\n{body}\n"))
    }

    /// Observes the base `base` with the head's xtask `head_xtask`, and judges it.
    fn observe_and_judge(base: &Path, head_xtask: &Path, extra: Option<&str>) -> Verdict {
        let work = Scratch::new("workspace-cases-work");
        let tools = Tools { work: work.root().to_path_buf(), ..plain_tools() };
        let compared = Compared { base, head: base, tools: &tools };
        let mut observed = Observations::default();
        observe(&compared, head_xtask, &mut observed);
        if let Some(subject) = extra {
            let mut run = observed.runs.last().unwrap().clone();
            run.subject = subject.to_owned();
            observed.runs.push(run);
        }
        let mut verdict = Verdict::default();
        judge(&compared, Some(&observed), &mut verdict);
        assert!(observed.failures.is_empty(), "{:?}", observed.failures);
        assert_eq!(fs::read_dir(work.root()).unwrap().count(), 0, "no tree is left behind");
        verdict
    }

    // Goal: the head's `tidy --root` runs on the case's tree, and the judge requires every
    // report of the case's rule that the base gives: a head that reports it passes, one that
    // does not is a finding, and one that does not answer, a run of no case, or a base whose
    // own tidy does not fire the case is no verdict.
    #[test]
    fn the_head_must_report_each_firing_case() {
        let base = Scratch::new("workspace-cases-base");
        let file = format!("{CASE_DIRECTORY}/rules-doc/committed.fires.fixture");
        base.write(&file, &format!("{TREE}==> docs/RULES.md <==\nA copy.\n"));
        let bin = Scratch::new("workspace-cases-bin");
        let verdict = observe_and_judge(base.root(), &stand_in(&bin, REPORTS), None);
        assert_eq!((verdict.findings.len(), verdict.failed.len()), (0, 0), "{verdict:?}");
        assert!(verdict.checks.contains(&Check::WorkspaceCorpus), "the check ran");
        let silent = observe_and_judge(base.root(), &stand_in(&bin, "exit 0"), None);
        assert_eq!(silent.findings.len(), 1, "{silent:?}");
        assert!(silent.findings[0].message.contains("loosens `rules-doc`"));
        assert_eq!(silent.findings[0].place, file);
        let other = "echo 'docs/RULES.md:0: error[other]: x' >&2; exit 1";
        let elsewhere = observe_and_judge(base.root(), &stand_in(&bin, other), None);
        assert_eq!(elsewhere.findings.len(), 1, "another rule does not stand in for it");
        let broken = observe_and_judge(base.root(), &stand_in(&bin, "exit 1"), None);
        assert!(broken.failed[0].contains("exited with Some(1)"), "{broken:?}");
        let stray = observe_and_judge(base.root(), &stand_in(&bin, REPORTS), Some("x.fixture"));
        assert!(stray.failed[0].contains("2 `tidy --root` run(s)"), "{stray:?}");
        base.write(&file, TREE);
        let unfired = observe_and_judge(base.root(), &stand_in(&bin, REPORTS), None);
        assert!(unfired.failed[0].contains("does not fire `rules-doc`"), "{unfired:?}");
    }

    // Goal: on a passing case, the head must report nothing of the case's rule: a head that
    // reports the rule there is a finding, another rule's report is not, and a base whose own
    // tidy fires the passing case is no verdict.
    #[test]
    fn the_head_must_accept_each_passing_case() {
        let base = Scratch::new("workspace-cases-passing");
        let file = format!("{CASE_DIRECTORY}/rules-doc/absent.passes.fixture");
        base.write(&file, TREE);
        let bin = Scratch::new("workspace-cases-passing-bin");
        let verdict = observe_and_judge(base.root(), &stand_in(&bin, REPORTS), None);
        assert_eq!((verdict.findings.len(), verdict.failed.len()), (0, 0), "{verdict:?}");
        let always = "echo 'docs/RULES.md:0: error[rules-doc]: x' >&2; exit 1";
        let eager = observe_and_judge(base.root(), &stand_in(&bin, always), None);
        assert_eq!(eager.findings.len(), 1, "{eager:?}");
        assert!(eager.findings[0].message.contains("on this passing case"));
        assert_eq!(eager.findings[0].place, file);
        let other = "echo 'docs/RULES.md:0: error[other]: x' >&2; exit 1";
        let elsewhere = observe_and_judge(base.root(), &stand_in(&bin, other), None);
        assert_eq!(elsewhere.findings.len(), 0, "another rule is not this case's");
        base.write(&file, &format!("{TREE}==> docs/RULES.md <==\nA copy.\n"));
        let fired = observe_and_judge(base.root(), &stand_in(&bin, REPORTS), None);
        assert!(fired.failed[0].contains("fires `rules-doc`"), "{fired:?}");
    }

    /// The smallest tree that tidy checks: a budget and the ADR directory.
    const TREE: &str = "==> xtask/expect-budget.txt <==\n0\n==> docs/design/README.md <==\n# P\n";

    /// A stand-in's body that reports `rules-doc` when the tree holds a rules document.
    const REPORTS: &str = "[ -f docs/RULES.md ] && echo 'docs/RULES.md:0: error[rules-doc]: x' \
                           >&2 && exit 1; exit 0";

    // Goal: a judge without observations of these trees judges nothing here, and a base whose
    // cases cannot be read fails the phase and the step without a run.
    #[test]
    fn missing_inputs_are_recorded() {
        let base = Scratch::new("workspace-cases-inputs");
        let tools = plain_tools();
        let compared = Compared { base: base.root(), head: base.root(), tools: &tools };
        let mut verdict = Verdict::default();
        judge(&compared, None, &mut verdict);
        assert_eq!(verdict, Verdict::default(), "nothing judged");
        base.write(&format!("{CASE_DIRECTORY}/stray.fires.fixture"), "==> a <==\n");
        let mut observed = Observations::default();
        observe(&compared, Path::new("/no/xtask"), &mut observed);
        assert_eq!(observed.failures.len(), 1, "{:?}", observed.failures);
        assert!(observed.runs.is_empty(), "nothing ran");
        judge(&compared, Some(&observed), &mut verdict);
        assert!(verdict.failed[0].contains("no directory named after a rule"), "{verdict:?}");
    }
}
